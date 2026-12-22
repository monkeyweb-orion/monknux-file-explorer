//! Texto de documentos de escritório: docx, pptx, odt, odp e epub.
//!
//! São arquivos zip com XML. O XML vira os mesmos eventos do Markdown e passa
//! pelo mesmo desenho, o que dá títulos, listas e tabelas iguais aos dele.
//!
//! Como nos PDFs, a leitura é feita em um processo separado e com memória
//! limitada: poucos KB compactados podem virar gigabytes.

use super::markdown::Renderer;
use super::pdf::{child_output, feed, run_child};
use super::{Msg, Sink, notice, sheet};
use crate::doc::{Doc, Line};
use pulldown_cmark::{BlockQuoteKind, CodeBlockKind, Event as Ev, HeadingLevel, Tag, TagEnd};
use quick_xml::escape::resolve_xml_entity;
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use ratatui::style::{Color, Modifier, Style};
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::Path;
use std::process::{Command, ExitCode};
use std::sync::atomic::AtomicU64;
use std::sync::mpsc::channel;
use zip::ZipArchive;

pub const CHILD_FLAG: &str = "--extract-office-child";
/// Máximo recebido do processo filho.
const OUTPUT_CAP: usize = 64 << 20;
/// Máximo lido de cada parte do documento, já descompactada.
const PART_CAP: u64 = 64 << 20;
const MAX_LINES: usize = 100_000;
/// Extensões cuja busca em conteúdo precisa passar por este módulo.
const EXTENSIONS: &[&str] = &[
    "docx", "docm", "dotx", "pptx", "pptm", "ppsx", "odt", "odp", "ott", "epub", "xlsx", "xlsm", "xlsb", "xls", "ods",
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Docx,
    Pptx,
    Odt,
    Odp,
    Epub,
    Sheet,
    /// Formatos binários antigos (.doc, .ppt), sem leitor aqui.
    Legacy,
}

type Zip = ZipArchive<BufReader<File>>;

pub fn by_name(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Reconhece pelo conteúdo; `None` para um zip comum ou outro formato.
pub fn detect(path: &Path, head: &[u8]) -> Option<Kind> {
    if head.starts_with(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]) {
        let xls = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("xls"));
        return Some(if xls { Kind::Sheet } else { Kind::Legacy });
    }
    if !crate::archive::is_zip(head) {
        return None;
    }
    let mut z = open(path)?;
    for (name, kind) in [
        ("word/document.xml", Kind::Docx),
        ("ppt/presentation.xml", Kind::Pptx),
        ("xl/workbook.xml", Kind::Sheet),
        ("xl/workbook.bin", Kind::Sheet),
        ("META-INF/container.xml", Kind::Epub),
    ] {
        if z.index_for_name(name).is_some() {
            return Some(kind);
        }
    }
    let mut mime = String::new();
    z.by_name("mimetype").ok()?.take(256).read_to_string(&mut mime).ok()?;
    let mime = mime.trim().strip_prefix("application/vnd.oasis.opendocument.")?;
    [("text", Kind::Odt), ("presentation", Kind::Odp), ("spreadsheet", Kind::Sheet)]
        .into_iter()
        .find(|(m, _)| mime.starts_with(m))
        .map(|x| x.1)
}

fn open(path: &Path) -> Option<Zip> {
    ZipArchive::new(BufReader::new(File::open(path).ok()?)).ok()
}

fn part(z: &mut Zip, name: &str) -> Option<String> {
    let mut data = vec![];
    z.by_name(name).ok()?.take(PART_CAP).read_to_end(&mut data).ok()?;
    Some(super::decode(data).0)
}

pub fn preview(path: &Path, kind: Kind, width: usize, sink: &Sink) {
    let name = match kind {
        Kind::Docx => "Word",
        Kind::Pptx => "PowerPoint",
        Kind::Odt => "ODT",
        Kind::Odp => "ODP",
        Kind::Epub => "EPUB",
        Kind::Sheet => return sheet::preview(path, sink),
        Kind::Legacy => {
            let text = tr!("Old Office format, no preview.\nSave it as .docx or .pptx to read it here.");
            return sink.send(Msg::Start(notice(path, tr!("old Office"), text)));
        }
    };
    let mut data = vec![];
    let ok = if cfg!(test) {
        // Nos testes o executável atual não é o programa: lê aqui mesmo.
        extract(path, kind, width, sink, &mut data).is_ok()
    } else {
        std::env::current_exe().is_ok_and(|exe| {
            let mut own = Command::new(exe);
            own.arg(CHILD_FLAG).arg(width.to_string()).arg(path);
            feed(own, sink, OUTPUT_CAP, |b| data.extend_from_slice(b))
        })
    };
    if sink.cancelled() {
        return;
    }
    let (mut lines, end) = decode(&data);
    if lines.is_empty() {
        let text = if ok && end == Some(END) {
            tr!("Document without text.")
        } else {
            tr!("Document damaged, password protected or too large.")
        };
        return sink.send(Msg::Start(notice(path, name, text)));
    }
    if end != Some(END) {
        lines.push(Line::styled(
            format!("[{}]", tr!("document too long: preview limited")),
            Style::new().fg(Color::Yellow),
        ));
    }
    let width = Some(width);
    sink.send(Msg::Start(Doc { path: path.into(), kind: name.into(), lines, width, ..Default::default() }));
}

// ------------------------------------------------------ processo separado

/// Lado do processo filho.
pub fn child(width: &str, path: &Path) -> ExitCode {
    let Some(out) = child_output() else { return ExitCode::FAILURE };
    let (width, path) = (width.parse().unwrap_or(80), path.to_owned());
    run_child(move || {
        let kind = detect(&path, b"PK\x03\x04")?;
        // Aqui ninguém cancela: quem pediu encerra o processo.
        let (latest, (tx, _rx)) = (AtomicU64::new(0), channel());
        let sink = Sink { id: 0, latest: &latest, tx: &tx };
        let mut out = BufWriter::new(out);
        extract(&path, kind, width, &sink, &mut out).ok()?;
        out.flush().ok()
    })
}

const LINE: u8 = b'L';
/// Fim do documento completo ou cortado por ser grande demais.
const END: u8 = b'E';
const CUT: u8 = b'C';
/// Cores usadas pelo `Renderer`; a posição, mais um, é o código transmitido.
const COLORS: [Color; 6] = [Color::DarkGray, Color::Magenta, Color::Cyan, Color::Yellow, Color::Green, Color::Blue];

/// Lê o documento e escreve suas linhas no formato que `decode` entende.
fn extract(path: &Path, kind: Kind, width: usize, sink: &Sink, w: &mut impl Write) -> io::Result<()> {
    let mut out = Out::new(width, sink);
    let ok = open(path).is_some_and(|mut z| {
        match kind {
            Kind::Docx => docx(&mut z, &mut out),
            Kind::Pptx => pptx(&mut z, &mut out),
            Kind::Epub => epub(&mut z, &mut out),
            _ => odf(&mut z, &mut out),
        }
        .is_some()
    });
    let cut = out.full();
    let lines = out.finish();
    if !ok && lines.is_empty() {
        return Err(io::Error::other(tr!("damaged document")));
    }
    for l in lines {
        w.write_all(&[LINE])?;
        for n in [l.text.len(), l.indent, l.spans.len()] {
            w.write_all(&(n as u32).to_le_bytes())?;
        }
        for (end, style) in &l.spans {
            let color = style.fg.and_then(|c| COLORS.iter().position(|x| *x == c)).map_or(0, |i| i as u8 + 1);
            w.write_all(&(*end as u32).to_le_bytes())?;
            w.write_all(&[color])?;
            w.write_all(&style.add_modifier.bits().to_le_bytes())?;
        }
        w.write_all(l.text.as_bytes())?;
    }
    w.write_all(&[if cut { CUT } else { END }])
}

/// Linhas recebidas e a marca de fim, ausente se a saída foi interrompida.
fn decode(mut b: &[u8]) -> (Vec<Line>, Option<u8>) {
    fn take<'a>(b: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
        let (head, tail) = b.split_at_checked(n)?;
        *b = tail;
        Some(head)
    }
    fn size(b: &mut &[u8]) -> Option<usize> {
        take(b, 4).map(|v| u32::from_le_bytes([v[0], v[1], v[2], v[3]]) as usize)
    }
    fn line(b: &mut &[u8]) -> Option<Line> {
        let (len, indent, count) = (size(b)?, size(b)?, size(b)?);
        let mut spans = vec![];
        for _ in 0..count {
            let end = size(b)?;
            let v = take(b, 3)?;
            let mut st = Style::new().add_modifier(Modifier::from_bits_truncate(u16::from_le_bytes([v[1], v[2]])));
            st.fg = COLORS.get(usize::from(v[0]).wrapping_sub(1)).copied();
            spans.push((end, st));
        }
        let text = String::from_utf8(take(b, len)?.to_vec()).ok()?;
        Some(Line { text, spans, indent })
    }
    let mut lines = vec![];
    loop {
        match take(&mut b, 1).map(|t| t[0]) {
            Some(LINE) => match line(&mut b) {
                Some(l) => lines.push(l),
                None => return (lines, None),
            },
            end => return (lines, end),
        }
    }
}

// ---------------------------------------------------------------- saída

#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Fmt {
    bold: bool,
    italic: bool,
    strike: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Block {
    Para,
    Head(u8),
    /// Nível, número da lista numerada e se abre um item novo.
    Item(usize, Option<u64>),
    /// Parágrafo seguinte do mesmo item de lista.
    More,
}

/// Traduz parágrafos, listas e tabelas em eventos para o `Renderer`.
struct Out<'a> {
    r: Renderer,
    sink: &'a Sink<'a>,
    /// Níveis das listas abertas.
    levels: Vec<(usize, bool)>,
    open: Option<Block>,
    /// Tabelas abertas e linhas já iniciadas; as internas viram texto corrido.
    tables: Vec<usize>,
    cell_text: bool,
    pending_space: bool,
}

fn level(n: u8) -> HeadingLevel {
    HeadingLevel::try_from(usize::from(n.clamp(1, 6))).unwrap_or(HeadingLevel::H6)
}

impl<'a> Out<'a> {
    fn new(width: usize, sink: &'a Sink<'a>) -> Self {
        Out {
            r: Renderer::new(width),
            sink,
            levels: vec![],
            open: None,
            tables: vec![],
            cell_text: false,
            pending_space: false,
        }
    }

    fn full(&self) -> bool {
        self.r.len() > MAX_LINES || self.r.full() || self.sink.cancelled()
    }

    fn finish(mut self) -> Vec<Line> {
        self.close();
        while !self.tables.is_empty() {
            self.table_end();
        }
        self.end_lists(0);
        self.r.finish().0
    }

    /// Fecha as listas com nível maior ou igual a `from`.
    fn end_lists(&mut self, from: usize) {
        while let Some(&(l, ordered)) = self.levels.last()
            && l >= from
        {
            self.r.event(Ev::End(TagEnd::Item));
            self.r.event(Ev::End(TagEnd::List(ordered)));
            self.levels.pop();
        }
    }

    fn begin(&mut self, b: Block) {
        self.close();
        if !self.tables.is_empty() {
            // Dentro de uma célula só cabe texto corrido.
            if self.cell_text {
                self.r.event(Ev::Text(" ".into()));
            }
            if let Block::Item(..) = b {
                self.r.event(Ev::Text("• ".into()));
            }
            self.open = Some(Block::Para);
            return;
        }
        match b {
            Block::Item(l, number) => {
                self.end_lists(l + 1);
                let ordered = number.is_some();
                match self.levels.last() {
                    Some(&(top, o)) if top == l && o == ordered => self.r.event(Ev::End(TagEnd::Item)),
                    last => {
                        if last.is_some_and(|x| x.0 == l) {
                            self.end_lists(l);
                        }
                        self.r.event(Ev::Start(Tag::List(number)));
                        self.levels.push((l, ordered));
                    }
                }
                self.r.event(Ev::Start(Tag::Item));
            }
            Block::More => self.r.event(Ev::HardBreak),
            Block::Para => {
                self.end_lists(0);
                self.r.event(Ev::Start(Tag::Paragraph));
            }
            Block::Head(n) => {
                self.end_lists(0);
                self.r.event(Ev::Start(Tag::Heading { level: level(n), id: None, classes: vec![], attrs: vec![] }));
            }
        }
        self.open = Some(b);
    }

    fn close(&mut self) {
        self.pending_space = false;
        let Some(b) = self.open.take() else { return };
        if !self.tables.is_empty() {
            return;
        }
        match b {
            Block::Para => self.r.event(Ev::End(TagEnd::Paragraph)),
            Block::Head(n) => self.r.event(Ev::End(TagEnd::Heading(level(n)))),
            _ => {}
        }
    }

    fn text(&mut self, s: &str, f: Fmt) {
        if s.is_empty() {
            return;
        }
        if self.open.is_none() {
            if s.trim().is_empty() {
                return;
            }
            self.begin(Block::Para);
        }
        let tags = [
            (f.bold, Tag::Strong, TagEnd::Strong),
            (f.italic, Tag::Emphasis, TagEnd::Emphasis),
            (f.strike, Tag::Strikethrough, TagEnd::Strikethrough),
        ];
        for (_, t, _) in tags.iter().filter(|t| t.0) {
            self.r.event(Ev::Start(t.clone()));
        }
        self.r.event(Ev::Text(s.to_string().into()));
        for (_, _, t) in tags.iter().filter(|t| t.0) {
            self.r.event(Ev::End(*t));
        }
        self.cell_text = true;
    }

    /// Texto em que vários espaços valem um, como no HTML.
    fn flowing(&mut self, s: &str, f: Fmt) {
        let mut out = String::new();
        for c in s.chars() {
            if c.is_ascii_whitespace() {
                self.pending_space = true;
            } else {
                if std::mem::take(&mut self.pending_space) && (self.open.is_some() || !out.is_empty()) {
                    out.push(' ');
                }
                out.push(c);
            }
        }
        // `begin` zera o espaço pendente, que pertence ao texto seguinte.
        let pending = self.pending_space;
        self.text(&out, f);
        self.pending_space = pending;
    }

    fn line_break(&mut self) {
        if self.open.is_some() {
            self.r.event(Ev::HardBreak);
            self.pending_space = false;
        }
    }

    fn table(&mut self) {
        self.close();
        if self.tables.is_empty() {
            self.end_lists(0);
            self.r.event(Ev::Start(Tag::Table(vec![])));
        }
        self.tables.push(0);
    }

    fn row(&mut self) {
        if self.tables.len() == 1 {
            self.r.event(Ev::Start(if self.tables[0] == 0 { Tag::TableHead } else { Tag::TableRow }));
        }
    }

    fn row_end(&mut self) {
        if self.tables.len() == 1 {
            if self.tables[0] == 0 {
                self.r.event(Ev::End(TagEnd::TableHead));
            }
            self.tables[0] += 1;
        }
    }

    fn cell(&mut self) {
        if self.tables.len() == 1 {
            self.close();
            self.cell_text = false;
        }
    }

    /// `span`: colunas que a célula ocupa.
    fn cell_end(&mut self, span: usize) {
        if self.tables.len() == 1 {
            self.close();
            for _ in 0..span.clamp(1, 50) {
                self.r.event(Ev::End(TagEnd::TableCell));
            }
            self.cell_text = false;
        }
    }

    fn table_end(&mut self) {
        self.close();
        if self.tables.len() == 1 {
            self.r.event(Ev::End(TagEnd::Table));
        }
        self.tables.pop();
    }

    fn image(&mut self, alt: &str) {
        let alt = alt.split_whitespace().collect::<Vec<_>>().join(" ");
        let image = tr!("image");
        let t = if alt.is_empty() { format!("[{image}] ") } else { format!("[{image}: {alt}] ") };
        self.text(&t, Fmt { italic: true, ..Default::default() });
    }
}

// ------------------------------------------------------------------ XML

enum Node<'a, 'b> {
    Open(&'b str, &'b BytesStart<'a>),
    Close(&'b str),
    Text(&'b str),
}

/// Percorre o XML pelos nomes sem prefixo. Para no primeiro erro de sintaxe ou
/// quando `f` devolve `false`; o que já foi lido é aproveitado.
fn walk(xml: &str, mut f: impl FnMut(Node) -> bool) {
    let mut r = Reader::from_str(xml);
    let c = r.config_mut();
    c.check_end_names = false;
    c.allow_unmatched_ends = true;
    c.allow_dangling_amp = true;
    loop {
        let go = match r.read_event() {
            Ok(Event::Start(e)) => f(Node::Open(local(e.name().as_ref()), &e)),
            Ok(Event::Empty(e)) => {
                let name = e.name();
                let name = local(name.as_ref());
                f(Node::Open(name, &e)) && f(Node::Close(name))
            }
            Ok(Event::End(e)) => f(Node::Close(local(e.name().as_ref()))),
            Ok(Event::Text(t)) => f(Node::Text(&t.xml10_content())),
            Ok(Event::CData(t)) => f(Node::Text(&t.xml10_content())),
            Ok(Event::GeneralRef(e)) => {
                let s = match e.resolve_char_ref() {
                    Ok(Some(c)) => c.to_string(),
                    _ => entity(&e.xml10_content()),
                };
                f(Node::Text(&s))
            }
            Ok(Event::Eof) | Err(_) => return,
            Ok(_) => true,
        };
        if !go {
            return;
        }
    }
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

fn entity(name: &str) -> String {
    if let Some(s) = resolve_xml_entity(name) {
        return s.into();
    }
    let s = match name {
        "nbsp" => " ",
        "mdash" => "—",
        "ndash" => "–",
        "hellip" => "…",
        "ldquo" => "“",
        "rdquo" => "”",
        "lsquo" => "‘",
        "rsquo" => "’",
        "laquo" => "«",
        "raquo" => "»",
        "copy" => "©",
        "bull" => "•",
        _ => return format!("&{name};"),
    };
    s.into()
}

fn attr(e: &BytesStart, name: &str) -> Option<String> {
    let a = e.attributes().with_checks(false).flatten().find(|a| local(a.key.as_ref()) == name)?;
    a.normalized_value(XmlVersion::Implicit1_0).ok().map(|v| v.into_owned())
}

fn number<T: std::str::FromStr>(e: &BytesStart, name: &str) -> Option<T> {
    attr(e, name)?.trim().parse().ok()
}

/// Propriedade booleana do Word: presente vale verdadeiro, salvo `val="0"`.
fn on(e: &BytesStart) -> bool {
    !matches!(attr(e, "val").as_deref(), Some("0" | "false" | "none" | "off"))
}

/// Contador de profundidade para ignorar um elemento inteiro.
#[derive(Default)]
struct Skip(usize);

impl Skip {
    /// `true` se este nó está dentro (ou é a borda) do trecho ignorado.
    fn check(&mut self, n: &Node, names: &[&str]) -> bool {
        match n {
            Node::Open(name, _) if self.0 > 0 || names.contains(name) => self.0 += 1,
            Node::Close(_) if self.0 > 0 => self.0 -= 1,
            _ => return self.0 > 0,
        }
        true
    }
}

// ----------------------------------------------------------------- Word

#[derive(Default, Clone)]
struct WordStyle {
    based: Option<String>,
    head: Option<u8>,
    num: Option<String>,
    level: Option<usize>,
}

/// Numeração: para cada lista e nível, o número inicial ou `None` (marcador).
#[derive(Default)]
struct Numbering {
    levels: HashMap<(String, usize), Option<u64>>,
    next: HashMap<(String, usize), u64>,
}

impl Numbering {
    fn load(xml: &str) -> Numbering {
        let mut out = Numbering::default();
        let mut abstracts: HashMap<String, Vec<(usize, Option<u64>)>> = HashMap::new();
        let (mut current, mut num) = (String::new(), None);
        walk(xml, |n| {
            match n {
                Node::Open("abstractNum", e) => current = attr(e, "abstractNumId").unwrap_or_default(),
                Node::Open("lvl", e) if num.is_none() => {
                    abstracts.entry(current.clone()).or_default().push((number(e, "ilvl").unwrap_or(0), Some(1)));
                }
                Node::Open(tag @ ("start" | "numFmt"), e) if num.is_none() => {
                    if let Some(l) = abstracts.get_mut(&current).and_then(|v| v.last_mut()) {
                        if tag == "start" {
                            l.1 = l.1.and(number(e, "val"));
                        } else if matches!(attr(e, "val").as_deref(), Some("bullet" | "none")) {
                            l.1 = None;
                        }
                    }
                }
                Node::Open("num", e) => num = attr(e, "numId"),
                Node::Close("num") => num = None,
                Node::Open("abstractNumId", e) => {
                    if let (Some(id), Some(levels)) = (&num, abstracts.get(&attr(e, "val").unwrap_or_default())) {
                        out.levels.extend(levels.iter().map(|&(l, start)| ((id.clone(), l), start)));
                    }
                }
                _ => {}
            }
            true
        });
        out
    }

    fn item(&mut self, id: &str, level: usize) -> Block {
        let key = (id.to_string(), level);
        let start = self.levels.get(&key).copied().flatten();
        let n = start.map(|s| {
            let next = self.next.entry(key).or_insert(s);
            *next += 1;
            *next - 1
        });
        self.next.retain(|k, _| k.0 != id || k.1 <= level);
        Block::Item(level, n)
    }
}

fn word_styles(xml: &str) -> HashMap<String, WordStyle> {
    let mut out: HashMap<String, WordStyle> = HashMap::new();
    let mut id = String::new();
    walk(xml, |n| {
        let Node::Open(tag, e) = n else { return true };
        if tag == "style" {
            id = attr(e, "styleId").unwrap_or_default();
            out.insert(id.clone(), WordStyle::default());
            return true;
        }
        let Some(s) = out.get_mut(&id) else { return true };
        match tag {
            "name" => {
                let name = attr(e, "val").unwrap_or_default().to_lowercase();
                s.head = match name.strip_prefix("heading ").and_then(|n| n.parse().ok()) {
                    None if name == "title" => Some(1),
                    h => h,
                };
            }
            "basedOn" => s.based = attr(e, "val"),
            "outlineLvl" if s.head.is_none() => s.head = number(e, "val").filter(|&n: &u8| n < 9).map(|n| n + 1),
            "numId" => s.num = attr(e, "val"),
            "ilvl" => s.level = number(e, "val"),
            _ => {}
        }
        true
    });
    out
}

fn docx(z: &mut Zip, out: &mut Out) -> Option<()> {
    let xml = part(z, "word/document.xml")?;
    let styles = part(z, "word/styles.xml").map(|x| word_styles(&x)).unwrap_or_default();
    let mut numbering = part(z, "word/numbering.xml").map(|x| Numbering::load(&x)).unwrap_or_default();

    /// Parágrafo em leitura; caixas de texto têm parágrafos dentro de outro.
    #[derive(Default, Clone)]
    struct Para {
        style: String,
        num: Option<String>,
        level: Option<usize>,
        head: Option<u8>,
        begun: bool,
    }
    let mut begin = |p: &mut Para, out: &mut Out| {
        if std::mem::replace(&mut p.begun, true) {
            return;
        }
        let (mut head, mut num, mut level) = (p.head, p.num.clone(), p.level);
        let mut style = styles.get(&p.style);
        for _ in 0..10 {
            let Some(s) = style else { break };
            head = head.or(s.head);
            num = num.or_else(|| s.num.clone());
            level = level.or(s.level);
            style = s.based.as_ref().and_then(|b| styles.get(b));
        }
        out.begin(match (head, num.filter(|n| n != "0")) {
            (Some(h), _) => Block::Head(h),
            (_, Some(n)) => numbering.item(&n, level.unwrap_or(0).min(8)),
            _ => Block::Para,
        });
    };
    let mut paras: Vec<Para> = vec![];
    let (mut fmt, mut hidden) = (Fmt::default(), false);
    let (mut in_ppr, mut in_rpr, mut in_t) = (0, 0, false);
    let mut spans = vec![];
    let mut skip = Skip::default();
    walk(&xml, |n| {
        const IGNORED: &[&str] =
            &["Fallback", "instrText", "del", "moveFrom", "delText", "pPrChange", "rPrChange", "pict"];
        if skip.check(&n, IGNORED) {
            return true;
        }
        match n {
            Node::Open("pPr", _) => in_ppr += 1,
            Node::Close("pPr") => in_ppr -= 1,
            Node::Open("rPr", _) => in_rpr += 1,
            Node::Close("rPr") => in_rpr -= 1,
            Node::Open("p", _) => {
                if let Some(p) = paras.last_mut()
                    && std::mem::take(&mut p.begun)
                {
                    out.close();
                }
                paras.push(Para::default());
            }
            Node::Close("p") => {
                if paras.pop().is_some_and(|p| p.begun) {
                    out.close();
                }
            }
            Node::Open(tag, e) if in_ppr > 0 && in_rpr == 0 => {
                if let Some(p) = paras.last_mut() {
                    match tag {
                        "pStyle" => p.style = attr(e, "val").unwrap_or_default(),
                        "numId" => p.num = attr(e, "val"),
                        "ilvl" => p.level = number(e, "val"),
                        "outlineLvl" => p.head = number(e, "val").filter(|&n: &u8| n < 9).map(|n| n + 1),
                        _ => {}
                    }
                }
            }
            Node::Open(tag, e) if in_rpr > 0 && in_ppr == 0 => match tag {
                "b" => fmt.bold = on(e),
                "i" => fmt.italic = on(e),
                "strike" | "dstrike" => fmt.strike = on(e),
                "vanish" => hidden = on(e),
                _ => {}
            },
            Node::Open("r", _) => (fmt, hidden) = (Fmt::default(), false),
            Node::Open("t", _) => in_t = true,
            Node::Close("t") => in_t = false,
            Node::Text(s) if in_t && !hidden => {
                if let Some(p) = paras.last_mut() {
                    begin(p, out);
                    out.text(s, fmt);
                }
            }
            Node::Open(tag @ ("tab" | "br" | "cr" | "noBreakHyphen" | "blip"), e) => {
                if let Some(p) = paras.last_mut().filter(|_| in_ppr == 0)
                    && (tag != "br" || attr(e, "type").is_none_or(|t| t == "textWrapping"))
                {
                    begin(p, out);
                    match tag {
                        "tab" => out.text("    ", fmt),
                        "noBreakHyphen" => out.text("-", fmt),
                        "blip" => out.image(""),
                        _ => out.line_break(),
                    }
                }
            }
            Node::Open("tbl", _) => out.table(),
            Node::Close("tbl") => out.table_end(),
            Node::Open("tr", _) => out.row(),
            Node::Close("tr") => out.row_end(),
            Node::Open("tc", _) => {
                spans.push(1);
                out.cell();
            }
            Node::Open("gridSpan", e) => {
                if let Some(s) = spans.last_mut() {
                    *s = number(e, "val").unwrap_or(1);
                }
            }
            Node::Close("tc") => out.cell_end(spans.pop().unwrap_or(1)),
            _ => {}
        }
        !out.full()
    });
    Some(())
}

// ----------------------------------------------------------- PowerPoint

/// Caminho de `target` relativo à pasta do arquivo `base`, sem `..`.
fn join(base: &str, target: &str) -> String {
    let mut v: Vec<&str> = if target.starts_with('/') { vec![] } else { base.split('/').collect() };
    v.pop();
    for s in target.split('/') {
        match s {
            "" | "." => {}
            ".." => drop(v.pop()),
            s => v.push(s),
        }
    }
    v.join("/")
}

fn pptx(z: &mut Zip, out: &mut Out) -> Option<()> {
    const BASE: &str = "ppt/presentation.xml";
    let (xml, rels) = (part(z, BASE)?, part(z, "ppt/_rels/presentation.xml.rels")?);
    let mut targets = HashMap::new();
    walk(&rels, |n| {
        if let Node::Open("Relationship", e) = n
            && let (Some(id), Some(t)) = (attr(e, "Id"), attr(e, "Target"))
        {
            targets.insert(id, join(BASE, &t));
        }
        true
    });
    let mut slides = vec![];
    walk(&xml, |n| {
        if let Node::Open("sldId", e) = n {
            // Há dois atributos "id"; o da relação é o que tem prefixo.
            let rel = e.attributes().with_checks(false).flatten().find(|a| a.key.as_ref().ends_with(":id"));
            let rel = rel.and_then(|a| a.normalized_value(XmlVersion::Implicit1_0).ok().map(|v| v.into_owned()));
            slides.extend(rel.and_then(|r| targets.get(&r).cloned()));
        }
        true
    });
    for (i, name) in slides.iter().enumerate() {
        if out.full() {
            break;
        }
        out.begin(Block::Head(2));
        out.text(&tr!("Slide {}", i + 1), Fmt::default());
        out.close();
        if let Some(xml) = part(z, name) {
            slide(&xml, out);
        }
    }
    Some(())
}

fn slide(xml: &str, out: &mut Out) {
    /// Papel da forma: define se os parágrafos são título, tópicos ou texto.
    #[derive(Clone, Copy, PartialEq)]
    enum Role {
        Title,
        Body,
        Other,
        Skip,
    }
    let mut role = Role::Other;
    let (mut lvl, mut bullet, mut counter) = (0, None, HashMap::new());
    let (mut fmt, mut begun, mut in_t) = (Fmt::default(), false, false);
    let mut skip = Skip::default();
    walk(xml, |n| {
        if skip.check(&n, &["Fallback"]) {
            return true;
        }
        match n {
            Node::Open("sp" | "graphicFrame", _) => {
                role = Role::Other;
                counter.clear();
            }
            Node::Open("ph", e) => {
                role = match attr(e, "type").as_deref() {
                    Some("title" | "ctrTitle") => Role::Title,
                    Some("sldNum" | "ftr" | "dt") => Role::Skip,
                    None | Some("body" | "obj") => Role::Body,
                    _ => Role::Other,
                }
            }
            _ if role == Role::Skip => {}
            Node::Open("p", _) => (lvl, bullet, begun) = (0, None, false),
            Node::Open("pPr", e) => lvl = number(e, "lvl").unwrap_or(0).min(8),
            Node::Open("buNone", _) => bullet = Some("none"),
            Node::Open("buChar", _) => bullet = Some("char"),
            Node::Open("buAutoNum", _) => bullet = Some("num"),
            Node::Close("p") if begun => out.close(),
            Node::Open("r" | "fld", _) => fmt = Fmt::default(),
            Node::Open("rPr", e) => {
                let yes = |k| matches!(attr(e, k).as_deref(), Some("1" | "true"));
                fmt = Fmt { bold: yes("b"), italic: yes("i"), strike: false };
            }
            Node::Open("t", _) => in_t = true,
            Node::Close("t") => in_t = false,
            Node::Text(s) if in_t => {
                if !std::mem::replace(&mut begun, true) {
                    let listed = bullet.map_or(role == Role::Body, |b| b != "none");
                    let number = (bullet == Some("num")).then(|| {
                        let n = counter.entry(lvl).or_insert(0);
                        *n += 1;
                        *n
                    });
                    out.begin(if listed { Block::Item(lvl, number) } else { Block::Para });
                }
                out.text(s, Fmt { bold: fmt.bold || role == Role::Title, ..fmt });
            }
            Node::Open("br", _) => out.line_break(),
            Node::Open("pic", _) => {
                out.image("");
                out.close();
            }
            Node::Open("tbl", _) => out.table(),
            Node::Close("tbl") => out.table_end(),
            Node::Open("tr", _) => out.row(),
            Node::Close("tr") => out.row_end(),
            Node::Open("tc", _) => out.cell(),
            Node::Close("tc") => out.cell_end(1),
            _ => {}
        }
        !out.full()
    });
}

// --------------------------------------------------------- OpenDocument

#[derive(Default)]
struct OdfStyles {
    fmt: HashMap<String, Fmt>,
    parent: HashMap<String, String>,
    /// Listas numeradas, por nome e nível.
    ordered: HashMap<(String, usize), bool>,
}

impl OdfStyles {
    fn load(&mut self, xml: &str) {
        let (mut name, mut list) = (String::new(), String::new());
        walk(xml, |n| {
            match n {
                Node::Open("style", e) => {
                    name = attr(e, "name").unwrap_or_default();
                    if let Some(p) = attr(e, "parent-style-name") {
                        self.parent.insert(name.clone(), p);
                    }
                }
                Node::Open("text-properties", e) => {
                    let f = Fmt {
                        bold: attr(e, "font-weight")
                            .is_some_and(|w| w == "bold" || w.parse().is_ok_and(|n: u32| n >= 600)),
                        italic: attr(e, "font-style").is_some_and(|s| s == "italic"),
                        strike: attr(e, "text-line-through-style").is_some_and(|s| s != "none"),
                    };
                    self.fmt.insert(name.clone(), f);
                }
                Node::Open("list-style", e) => list = attr(e, "name").unwrap_or_default(),
                Node::Open(tag @ ("list-level-style-number" | "list-level-style-bullet"), e) => {
                    let numbered = tag.ends_with("number") && attr(e, "num-format").is_some_and(|f| !f.is_empty());
                    self.ordered.insert((list.clone(), number(e, "level").unwrap_or(1)), numbered);
                }
                Node::Open("body", _) => return false,
                _ => {}
            }
            true
        });
    }

    fn is_title(&self, name: &str) -> bool {
        name == "Title" || self.parent.get(name).is_some_and(|p| p == "Title")
    }
}

fn odf(z: &mut Zip, out: &mut Out) -> Option<()> {
    let xml = part(z, "content.xml")?;
    let mut st = OdfStyles::default();
    if let Some(s) = part(z, "styles.xml") {
        st.load(&s);
    }
    st.load(&xml);
    let mut fmts = vec![Fmt::default()];
    // Para cada lista aberta: número do próximo item; o estilo é o da primeira.
    let mut lists: Vec<u64> = vec![];
    let mut list_style = String::new();
    let mut new_item = false;
    let (mut depth, mut slides) = (0, 0);
    let (mut row_repeat, mut spans) = (0, vec![]);
    let mut skip = Skip::default();
    walk(&xml, |n| {
        const IGNORED: &[&str] =
            &["automatic-styles", "font-face-decls", "annotation", "tracked-changes", "notes", "note-body", "forms"];
        if skip.check(&n, IGNORED) {
            return true;
        }
        match n {
            Node::Open("page", _) => {
                slides += 1;
                out.begin(Block::Head(2));
                out.text(&tr!("Slide {}", slides), Fmt::default());
                out.close();
            }
            Node::Open(tag @ ("p" | "h"), e) => {
                let style = attr(e, "style-name").unwrap_or_default();
                depth += 1;
                fmts.push(if tag == "p" { st.fmt.get(&style).copied().unwrap_or_default() } else { Fmt::default() });
                let block = if tag == "h" {
                    Block::Head(number(e, "outline-level").unwrap_or(1))
                } else if st.is_title(&style) {
                    Block::Head(1)
                } else if lists.is_empty() {
                    Block::Para
                } else if std::mem::take(&mut new_item) {
                    let l = lists.len();
                    let numbered = st.ordered.get(&(list_style.clone(), l)).copied().unwrap_or(false);
                    lists[l - 1] += 1;
                    Block::Item(l - 1, numbered.then_some(lists[l - 1]))
                } else {
                    Block::More
                };
                out.begin(block);
            }
            Node::Close("p" | "h") => {
                depth -= 1;
                if fmts.len() > 1 {
                    fmts.pop();
                }
                out.close();
            }
            Node::Open("span", e) => {
                let (base, f) = (
                    fmts.last().copied().unwrap_or_default(),
                    attr(e, "style-name").and_then(|s| st.fmt.get(&s).copied()).unwrap_or_default(),
                );
                fmts.push(Fmt {
                    bold: base.bold || f.bold,
                    italic: base.italic || f.italic,
                    strike: base.strike || f.strike,
                });
            }
            Node::Close("span") if fmts.len() > 1 => drop(fmts.pop()),
            Node::Text(s) if depth > 0 => {
                let f = fmts.last().copied().unwrap_or_default();
                out.flowing(s, f);
            }
            Node::Open("s", e) => out.text(&" ".repeat(number(e, "c").unwrap_or(1).min(200)), Fmt::default()),
            Node::Open("tab", _) => out.text("    ", Fmt::default()),
            Node::Open("line-break", _) => out.line_break(),
            Node::Open("image", _) => out.image(""),
            Node::Open("list", e) => {
                if lists.is_empty() {
                    list_style = attr(e, "style-name").unwrap_or_default();
                }
                lists.push(0);
            }
            Node::Close("list") => drop(lists.pop()),
            Node::Open("list-item", _) => new_item = true,
            Node::Open("table", _) => out.table(),
            Node::Close("table") => out.table_end(),
            Node::Open("table-row", e) => {
                row_repeat = number(e, "number-rows-repeated").unwrap_or(1);
                out.row();
            }
            Node::Close("table-row") if row_repeat > 0 => out.row_end(),
            Node::Open("table-cell" | "covered-table-cell", e) => {
                spans.push(number(e, "number-columns-repeated").unwrap_or(1));
                out.cell();
            }
            Node::Close("table-cell" | "covered-table-cell") => out.cell_end(spans.pop().unwrap_or(1)),
            _ => {}
        }
        !out.full()
    });
    Some(())
}

// ----------------------------------------------------------------- EPUB

fn percent_decode(s: &str) -> String {
    let (b, mut out, mut i) = (s.as_bytes(), vec![], 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| s.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn epub(z: &mut Zip, out: &mut Out) -> Option<()> {
    let mut opf = None;
    walk(&part(z, "META-INF/container.xml")?, |n| {
        if let Node::Open("rootfile", e) = n {
            opf = attr(e, "full-path");
        }
        opf.is_none()
    });
    let opf = opf?;
    let (mut items, mut spine) = (HashMap::new(), vec![]);
    walk(&part(z, &opf)?, |n| {
        match n {
            Node::Open("item", e) => {
                if let (Some(id), Some(href)) = (attr(e, "id"), attr(e, "href")) {
                    items.insert(id, join(&opf, &percent_decode(&href)));
                }
            }
            Node::Open("itemref", e) => spine.extend(attr(e, "idref").and_then(|id| items.get(&id).cloned())),
            _ => {}
        }
        true
    });
    let mut first = true;
    for name in spine {
        if out.full() {
            break;
        }
        let Some(xml) = part(z, &name) else { continue };
        let before = out.r.len();
        if !first {
            out.r.event(Ev::Rule);
        }
        let ruled = out.r.len();
        html(&xml, out);
        if out.r.len() > ruled {
            first = false;
        } else {
            // Capítulo só com capa ou vazio: não deixa uma linha solta.
            out.r.truncate(before);
        }
    }
    Some(())
}

fn html(xml: &str, out: &mut Out) {
    let (mut bold, mut italic) = (0usize, 0usize);
    // Uma entrada por lista: o número atual, se numerada.
    let mut lists: Vec<Option<u64>> = vec![];
    let mut pre: Option<String> = None;
    let mut skip = Skip::default();
    walk(xml, |n| {
        if skip.check(&n, &["head", "script", "style", "svg", "math"]) {
            return true;
        }
        if let Some(code) = &mut pre {
            match n {
                Node::Text(s) => code.push_str(s),
                Node::Open("br", _) => code.push('\n'),
                Node::Close("pre") => {
                    let code = pre.take().unwrap_or_default();
                    out.r.event(Ev::Start(Tag::CodeBlock(CodeBlockKind::Indented)));
                    out.r.event(Ev::Text(code.trim_matches('\n').to_string().into()));
                    out.r.event(Ev::End(TagEnd::CodeBlock));
                }
                _ => {}
            }
            return true;
        }
        match n {
            Node::Text(s) => out.flowing(s, Fmt { bold: bold > 0, italic: italic > 0, strike: false }),
            Node::Open(h @ ("h1" | "h2" | "h3" | "h4" | "h5" | "h6"), _) => {
                out.begin(Block::Head(h.as_bytes()[1] - b'0'))
            }
            // Dentro de um item, o parágrafo não abre um bloco próprio.
            Node::Open("p" | "div", _) if lists.is_empty() => out.close(),
            Node::Open("p" | "div", _) => {
                if out.open.is_none() && !out.levels.is_empty() {
                    out.begin(Block::More);
                }
            }
            Node::Close("p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "section" | "dt" | "dd") => out.close(),
            Node::Open("b" | "strong" | "th", _) => {
                bold += 1;
                if matches!(n, Node::Open("th", _)) {
                    out.cell();
                }
            }
            Node::Close("b" | "strong") => bold = bold.saturating_sub(1),
            Node::Open("i" | "em" | "cite", _) => italic += 1,
            Node::Close("i" | "em" | "cite") => italic = italic.saturating_sub(1),
            Node::Open("br", _) => out.line_break(),
            Node::Open("hr", _) => {
                out.close();
                if out.tables.is_empty() {
                    out.end_lists(0);
                    out.r.event(Ev::Rule);
                }
            }
            Node::Open("img" | "image", e) => out.image(&attr(e, "alt").unwrap_or_default()),
            Node::Open("ul", _) => lists.push(None),
            Node::Open("ol", e) => lists.push(Some(number(e, "start").unwrap_or(1).max(1) - 1)),
            Node::Close("ul" | "ol") => {
                out.close();
                lists.pop();
                if lists.is_empty() && out.tables.is_empty() {
                    out.end_lists(0);
                }
            }
            Node::Open("li", _) => {
                let l = lists.len().saturating_sub(1);
                let n = lists.last_mut().and_then(|n| n.as_mut()).map(|n| {
                    *n += 1;
                    *n
                });
                out.begin(Block::Item(l, n));
            }
            Node::Close("li") => out.close(),
            Node::Open("pre", _) => {
                out.close();
                if out.tables.is_empty() {
                    out.end_lists(0);
                    pre = Some(String::new());
                }
            }
            Node::Open("blockquote", _) if out.tables.is_empty() => {
                out.close();
                out.end_lists(0);
                out.r.event(Ev::Start(Tag::BlockQuote(None::<BlockQuoteKind>)));
            }
            Node::Close("blockquote") if out.tables.is_empty() => {
                out.close();
                out.end_lists(0);
                out.r.event(Ev::End(TagEnd::BlockQuote(None)));
            }
            Node::Open("table", _) => out.table(),
            Node::Close("table") => out.table_end(),
            Node::Open("tr", _) => out.row(),
            Node::Close("tr") => out.row_end(),
            Node::Open("td", _) => out.cell(),
            Node::Close(t @ ("td" | "th")) => {
                if t == "th" {
                    bold = bold.saturating_sub(1);
                }
                out.cell_end(1);
            }
            _ => {}
        }
        !out.full()
    });
    out.close();
    while !out.tables.is_empty() {
        out.table_end();
    }
    out.end_lists(0);
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::path::PathBuf;

    /// Monta um documento com as partes dadas.
    pub fn make(name: &str, parts: &[(&str, &str)]) -> PathBuf {
        let d = std::env::temp_dir().join(format!("monknux-office-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join(name);
        let mut z = zip::ZipWriter::new(File::create(&p).unwrap());
        for (n, body) in parts {
            z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(body.as_bytes()).unwrap();
        }
        z.finish().unwrap();
        p
    }

    fn render(p: &Path, want: Kind) -> Vec<String> {
        let head = std::fs::read(p).unwrap();
        assert_eq!(detect(p, &head), Some(want));
        let (latest, (tx, rx)) = (AtomicU64::new(1), channel());
        preview(p, want, 60, &Sink { id: 1, latest: &latest, tx: &tx });
        let mut out = vec![];
        for (_, m) in rx.try_iter() {
            if let Msg::Start(d) = m {
                out = d.lines.into_iter().map(|l| l.text).collect();
            }
        }
        out
    }

    pub const DOCX: &str = r#"<w:document><w:body>
<w:p><w:pPr><w:pStyle w:val="Ttulo1"/></w:pPr><w:r><w:t>Relatório</w:t></w:r></w:p>
<w:p><w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">Vendas </w:t></w:r><w:r><w:rPr><w:b w:val="0"/></w:rPr><w:t>&amp; metas</w:t></w:r><w:del><w:r><w:delText>apagado</w:delText></w:r></w:del></w:p>
<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr></w:pPr><w:r><w:t>um</w:t></w:r></w:p>
<w:p><w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="3"/></w:numPr></w:pPr><w:r><w:t>sub</w:t></w:r></w:p>
<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr></w:pPr><w:r><w:t>dois</w:t></w:r></w:p>
<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Mês</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Total</w:t></w:r></w:p></w:tc></w:tr>
<w:tr><w:tc><w:p><w:r><w:t>Jan</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>10</w:t></w:r></w:p><w:p><w:r><w:t>mil</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
<w:p><w:r><mc:AlternateContent><mc:Choice><w:txbxContent><w:p><w:r><w:t>caixa</w:t></w:r></w:p></w:txbxContent></mc:Choice><mc:Fallback><w:t>caixa</w:t></mc:Fallback></mc:AlternateContent></w:r><w:r><w:t>fim</w:t></w:r></w:p>
</w:body></w:document>"#;

    #[test]
    fn word() {
        let p = make(
            "a.docx",
            &[
                ("word/document.xml", DOCX),
                (
                    "word/styles.xml",
                    r#"<w:styles><w:style w:styleId="Ttulo1"><w:name w:val="heading 1"/></w:style></w:styles>"#,
                ),
                (
                    "word/numbering.xml",
                    r#"<w:numbering><w:abstractNum w:abstractNumId="7"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/></w:lvl></w:abstractNum>
<w:abstractNum w:abstractNumId="8"><w:lvl w:ilvl="1"><w:numFmt w:val="bullet"/></w:lvl></w:abstractNum>
<w:num w:numId="2"><w:abstractNumId w:val="7"/></w:num><w:num w:numId="3"><w:abstractNumId w:val="8"/></w:num></w:numbering>"#,
                ),
            ],
        );
        let want = [
            "Relatório",
            "─────────",
            "",
            "Vendas & metas",
            "",
            "1. um",
            "   • sub",
            "2. dois",
            "",
            "Mês │ Total",
            "────┼───────",
            "Jan │ 10 mil",
            "",
            "caixa",
            "",
            "fim",
        ];
        assert_eq!(render(&p, Kind::Docx), want);
    }

    #[test]
    fn open_document() {
        let xml = r#"<office:document-content><office:automatic-styles>
<style:style style:name="T1"><style:text-properties fo:font-weight="bold"/></style:style>
<text:list-style style:name="L1"><text:list-level-style-number text:level="1" style:num-format="1"/></text:list-style>
</office:automatic-styles><office:body><office:text>
<text:h text:outline-level="2">Plano</text:h>
<text:p>Um<text:s text:c="2"/><text:span text:style-name="T1">forte</text:span>
   texto<office:annotation><text:p>nota</text:p></office:annotation></text:p>
<text:list text:style-name="L1"><text:list-item><text:p>a</text:p><text:list><text:list-item><text:p>b</text:p></text:list-item></text:list></text:list-item><text:list-item><text:p>c</text:p></text:list-item></text:list>
<table:table><table:table-row><table:table-cell><text:p>x</text:p></table:table-cell><table:table-cell><text:p>y</text:p></table:table-cell></table:table-row></table:table>
</office:text></office:body></office:document-content>"#;
        let p = make("a.odt", &[("mimetype", "application/vnd.oasis.opendocument.text"), ("content.xml", xml)]);
        let want = ["Plano", "", "Um  forte texto", "", "1. a", "   • b", "2. c", "", "x │ y", "──┼──"];
        assert_eq!(render(&p, Kind::Odt), want);
    }

    #[test]
    fn powerpoint_and_epub() {
        let slide = |t: &str| {
            format!(
                r#"<p:sld><p:sp><p:nvPr><p:ph type="title"/></p:nvPr><a:p><a:r><a:t>{t}</a:t></a:r></a:p></p:sp>
<p:sp><p:ph idx="1"/><a:p><a:r><a:t>tópico</a:t></a:r></a:p><a:p><a:pPr lvl="1"/><a:r><a:t>sub</a:t></a:r></a:p></p:sp>
<p:sp><p:ph type="sldNum"/><a:p><a:fld><a:t>9</a:t></a:fld></a:p></p:sp></p:sld>"#
            )
        };
        let p = make(
            "a.pptx",
            &[
                (
                    "ppt/presentation.xml",
                    r#"<p:presentation><p:sldIdLst><p:sldId id="256" r:id="r2"/><p:sldId id="257" r:id="r1"/></p:sldIdLst></p:presentation>"#,
                ),
                (
                    "ppt/_rels/presentation.xml.rels",
                    r#"<Relationships><Relationship Id="r1" Target="slides/s1.xml"/><Relationship Id="r2" Target="/ppt/slides/s2.xml"/></Relationships>"#,
                ),
                ("ppt/slides/s1.xml", &slide("B")),
                ("ppt/slides/s2.xml", &slide("A")),
            ],
        );
        let one = |n: u8, t: &str| {
            [format!("Slide {n}"), "".into(), t.into(), "".into(), "• tópico".into(), "  • sub".into()]
        };
        assert_eq!(render(&p, Kind::Pptx), [&one(1, "A")[..], &["".into()], &one(2, "B")[..]].concat());

        let p = make(
            "a.epub",
            &[
                ("META-INF/container.xml", r#"<container><rootfile full-path="OPS/c.opf"/></container>"#),
                (
                    "OPS/c.opf",
                    r#"<package><manifest><item id="a" href="cap%201.xhtml"/><item id="v" href="v.xhtml"/><item id="b" href="../b.xhtml"/></manifest><spine><itemref idref="a"/><itemref idref="v"/><itemref idref="b"/></spine></package>"#,
                ),
                (
                    "OPS/cap 1.xhtml",
                    "<html><head><title>x</title></head><body><h1>Um</h1><p>Era   uma\n <em>vez</em>&nbsp;&mdash; fim</p><ul><li><p>a</p></li><li>b</li></ul></body></html>",
                ),
                ("OPS/v.xhtml", "<html><body> </body></html>"),
                ("b.xhtml", "<html><body><div>solto<br/>linha</div><pre>x\n  y</pre></body></html>"),
            ],
        );
        let got = render(&p, Kind::Epub);
        let rule = "─".repeat(60);
        let want = [
            "Um",
            "──",
            "",
            "Era uma vez — fim",
            "",
            "• a",
            "• b",
            "",
            &rule,
            "",
            "solto",
            "linha",
            "",
            "  x",
            "    y",
        ];
        assert_eq!(got, want);
    }

    #[test]
    fn damaged_documents_do_not_crash() {
        let p =
            make("ruim.docx", &[("word/document.xml", "<w:document><w:p><w:r><w:t>parte</w:t></w:r><w:tbl><w:tr><")]);
        assert_eq!(render(&p, Kind::Docx), ["parte"]);
        let p = make("comum.zip", &[("a.txt", "x")]);
        assert_eq!(detect(&p, &std::fs::read(&p).unwrap()), None);
    }

    #[test]
    fn lines_survive_the_pipe() {
        let p = make("estilo.docx", &[("word/document.xml", DOCX)]);
        let (latest, (tx, _rx)) = (AtomicU64::new(1), channel());
        let mut data = vec![];
        extract(&p, Kind::Docx, 60, &Sink { id: 1, latest: &latest, tx: &tx }, &mut data).unwrap();
        let (lines, end) = decode(&data);
        assert_eq!(end, Some(END));
        let bold = lines.iter().find(|l| l.text == "Vendas & metas").unwrap();
        assert_eq!(bold.spans[0], ("Vendas ".len(), Style::new().add_modifier(Modifier::BOLD)));
        // Cortada em qualquer ponto, entrega só o que chegou inteiro.
        for n in 0..data.len() {
            let (some, end) = decode(&data[..n]);
            assert!(some.len() <= lines.len() && end.is_none());
        }
    }

    #[test]
    fn cell_bomb_is_cut() {
        let cells = r#"<w:tc><w:gridSpan w:val="50"/></w:tc>"#.repeat(100_000);
        let p = make("bomba.docx", &[("word/document.xml", &format!("<w:document><w:tbl><w:tr>{cells}"))]);
        let lines = render(&p, Kind::Docx);
        assert!(lines.last().unwrap().contains("limitado"), "{} linhas", lines.len());
        assert!(lines.iter().map(String::len).sum::<usize>() < 1 << 20);
    }
}
