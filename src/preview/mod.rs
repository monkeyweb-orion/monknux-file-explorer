//! Geração de previews em uma thread própria.
//!
//! A interface nunca espera: pede um preview, continua respondendo ao teclado
//! e recebe o resultado em partes. Um pedido novo cancela o anterior.

mod highlight;
mod json;
mod log;
mod markdown;
pub mod office;
mod pdf;
mod sheet;
mod source;

pub use office::{CHILD_FLAG as OFFICE_FLAG, by_name as is_office, child as office_child};
pub use pdf::{CHILD_FLAG, INFO_FLAG, extract_child as pdf_child, info_child as pdf_info_child};
pub use sheet::{CHILD_FLAG as SHEET_FLAG, child as sheet_child};
pub use source::{At, WINDOW};

use crate::archive;
use crate::doc::{Doc, Line, Spans, Window, sanitize};
use crate::files::human_size;
use highlight::{Block, Highlighter};
use ratatui::style::{Color, Style};
use source::Source;
use std::fs;
use std::io;
use std::os::unix::fs::FileTypeExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

/// Textos maiores que isto são mostrados por trechos.
pub const READ_CAP: usize = 4 * 1024 * 1024;
const HEAD: u64 = 8192;
const WINDOW_LINES: usize = 100_000;

pub struct Request {
    pub id: u64,
    pub path: PathBuf,
    /// Mostrar o código-fonte em vez do documento renderizado.
    pub raw: bool,
    pub width: usize,
    /// Trecho desejado, em arquivos grandes.
    pub at: At,
}

pub enum Msg {
    /// Substitui o documento atual.
    Start(Doc),
    Append(Vec<Line>),
    /// Aplica cores às linhas a partir do índice.
    Style(usize, Vec<Spans>),
    /// Número da primeira linha do trecho mostrado.
    FirstLine(u64),
    /// A busca no arquivo inteiro não achou nada; o documento continua igual.
    NotFound,
    Done,
}

/// Saída de um pedido; some silenciosamente se ele foi cancelado.
pub struct Sink<'a> {
    id: u64,
    latest: &'a AtomicU64,
    tx: &'a Sender<(u64, Msg)>,
}

impl Sink<'_> {
    pub fn cancelled(&self) -> bool {
        self.latest.load(Ordering::Relaxed) != self.id
    }
    pub fn send(&self, m: Msg) {
        let _ = self.tx.send((self.id, m));
    }
}

pub struct Previewer {
    latest: Arc<AtomicU64>,
    tx: Sender<Request>,
    pub rx: Receiver<(u64, Msg)>,
}

impl Previewer {
    pub fn new() -> Self {
        let latest = Arc::new(AtomicU64::new(0));
        let (tx, req_rx) = channel::<Request>();
        let (msg_tx, rx) = channel();
        let seen = latest.clone();
        std::thread::Builder::new()
            .name("preview".into())
            .stack_size(16 * 1024 * 1024)
            .spawn(move || {
                let mut worker = Worker::default();
                while let Ok(mut req) = req_rx.recv() {
                    while let Ok(newer) = req_rx.try_recv() {
                        req = newer;
                    }
                    if req.path.as_os_str().is_empty() {
                        worker.source = None;
                        continue;
                    }
                    let sink = Sink { id: req.id, latest: &seen, tx: &msg_tx };
                    let ok = catch_unwind(AssertUnwindSafe(|| generate(&req, &sink, &mut worker)));
                    if ok.is_err() {
                        worker = Worker::default();
                        sink.send(Msg::Start(notice(
                            &req.path,
                            tr!("error"),
                            tr!("Internal failure while generating the preview."),
                        )));
                    }
                    sink.send(Msg::Done);
                }
            })
            .expect("não foi possível criar a thread de preview");
        Previewer { latest, tx, rx }
    }

    pub fn request(&self, path: PathBuf, raw: bool, width: usize, at: At) -> u64 {
        let id = self.cancel();
        let _ = self.tx.send(Request { id, path, raw, width, at });
        id
    }

    /// Cancela e libera o arquivo temporário de um compactado.
    pub fn close(&self) -> u64 {
        self.request(PathBuf::new(), false, 0, At::Start)
    }

    /// Cancela o que estiver em andamento e devolve o novo id vigente.
    pub fn cancel(&self) -> u64 {
        self.latest.fetch_add(1, Ordering::Relaxed) + 1
    }
}

pub fn dim() -> Style {
    Style::new().fg(Color::DarkGray)
}

fn notice(path: &Path, kind: &str, text: &str) -> Doc {
    Doc {
        path: path.into(),
        kind: kind.into(),
        lines: text.lines().map(|l| Line::styled(sanitize(l), Style::new().fg(Color::Yellow))).collect(),
        ..Default::default()
    }
}

fn generate(req: &Request, sink: &Sink, w: &mut Worker) {
    if let Err(e) = try_generate(req, sink, w) {
        let text = match e.kind() {
            io::ErrorKind::PermissionDenied => tr!("No permission to read.").to_string(),
            io::ErrorKind::NotFound => match fs::read_link(&req.path) {
                Ok(t) => tr!("Broken link: {}", t.display()),
                Err(_) => tr!("The file no longer exists.").to_string(),
            },
            io::ErrorKind::WouldBlock => tr!("No data available to read.").to_string(),
            _ => tr!("Could not read: {}", e),
        };
        sink.send(Msg::Start(notice(&req.path, tr!("error"), &text)));
    }
}

/// O que a thread de preview mantém entre um pedido e outro.
#[derive(Default)]
struct Worker {
    hl: Highlighter,
    source: Option<Source>,
    known: Option<Known>,
}

/// Número de linha já contado, para não recomeçar do início do arquivo.
struct Known {
    path: PathBuf,
    offset: u64,
    line: u64,
    /// Bytes logo antes de `offset`: se mudaram, a contagem não vale mais.
    before: Vec<u8>,
}

fn try_generate(req: &Request, sink: &Sink, w: &mut Worker) -> io::Result<()> {
    let path = &req.path;
    let meta = fs::metadata(path)?;
    if meta.is_dir() {
        sink.send(Msg::Start(notice(path, tr!("folder"), tr!("This item is a folder."))));
        return Ok(());
    }
    if !meta.is_file() {
        let ft = meta.file_type();
        let kind = if ft.is_fifo() {
            "pipe (FIFO)"
        } else if ft.is_socket() {
            "socket"
        } else {
            tr!("device")
        };
        sink.send(Msg::Start(notice(path, kind, tr!("Special file, no preview."))));
        return Ok(());
    }
    if !w.source.as_ref().is_some_and(|s| s.reusable(path)) {
        w.source = None;
        w.source = Some(Source::open(path)?);
    }
    let Some(src) = &mut w.source else { return Ok(()) };
    let stop = || sink.cancelled();
    src.pump(HEAD, &stop);
    let head = src.read(0, HEAD)?;
    if stop() {
        return Ok(());
    }
    if head.is_empty() {
        sink.send(Msg::Start(if src.damaged {
            notice(path, tr!("compressed"), tr!("Damaged compressed file."))
        } else {
            notice(path, tr!("empty"), tr!("Empty file."))
        }));
        return Ok(());
    }
    // `log.gz` é tratado como `log`.
    let packed =
        src.codec.map(|_| path.extension().map_or(tr!("compressed").into(), |e| sanitize(&e.to_string_lossy())));
    let inner = match (&packed, archive::stem(path)) {
        (Some(_), Some(name)) => path.with_file_name(name),
        _ => path.clone(),
    };
    if archive::is_tar(&head) {
        listing(path, archive::list_tar, sink);
        return Ok(());
    }
    if packed.is_none() {
        if is_pdf(path, &head) {
            pdf::preview(path, sink);
            return Ok(());
        }
        if let Some(kind) = office::detect(path, &head) {
            office::preview(path, kind, req.width, sink);
            return Ok(());
        }
        if archive::is_zip(&head) {
            listing(path, archive::list_zip, sink);
            return Ok(());
        }
    }
    if is_binary(&head) {
        let mut doc = hex_dump(path, &head[..head.len().min(4096)], src.complete.then_some(src.len));
        if let Some(p) = packed {
            doc.kind.push_str(&format!(" · {p}"));
        }
        sink.send(Msg::Start(doc));
        return Ok(());
    }

    src.pump(READ_CAP as u64 + 1, &stop);
    let mut data = src.read(0, READ_CAP as u64 + 1)?;
    if stop() {
        return Ok(());
    }
    let ext = inner.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    let is_markdown = matches!(ext.as_str(), "md" | "markdown" | "mdown" | "mkd") && !req.raw;
    let is_json = matches!(ext.as_str(), "json" | "jsonl" | "ndjson" | "geojson" | "webmanifest") && !req.raw;
    let mut note = packed.map_or(String::new(), |p| format!(" · {p}"));
    if src.damaged {
        note.push_str(&format!(" · {}", tr!("damaged")));
    }
    let mut truncated = data.len() > READ_CAP;
    // Estes formatos só fazem sentido desde o começo, e em /proc o tamanho
    // informado é zero: neles continua valendo o limite de leitura.
    let whole = is_markdown
        || data.starts_with(&[0xff, 0xfe])
        || data.starts_with(&[0xfe, 0xff])
        || (is_json && data[..data.len().min(HEAD as usize)].split(|&b| b == b'\n').any(|l| l.len() > 200))
        || src.len <= READ_CAP as u64;
    if truncated && !whole {
        drop(data);
        return windowed(req, &inner, &note, sink, w);
    }
    if truncated {
        data.truncate(READ_CAP);
        if let Some(i) = data.iter().rposition(|&b| b == b'\n') {
            data.truncate(i + 1);
        }
    }
    let mut data_cut = truncated;
    let (mut text, encoding) = decode(data);
    if !encoding.is_empty() {
        note.push_str(&format!(" · {encoding}"));
    }
    let mut doc = Doc { path: path.clone(), numbers: true, ..Default::default() };
    let mut blocks = vec![];
    if is_markdown {
        let (lines, code, cut) = markdown::render(&text, req.width, &stop);
        if stop() {
            return Ok(());
        }
        truncated |= cut;
        doc.lines = lines;
        doc.kind = "Markdown".into();
        doc.numbers = false;
        doc.width = Some(req.width);
        blocks = code;
    } else {
        if is_json && text.lines().any(|l| l.len() > 200) {
            let (pretty, cut) = json::pretty(&text, READ_CAP * 2);
            text = pretty;
            truncated |= cut;
            data_cut |= cut;
            note.push_str(&format!(" · {}", tr!("formatted")));
        }
        let code = plain(&mut doc, &inner, text);
        blocks.extend(code);
    }
    if truncated {
        note.push_str(&format!(" · {}", tr!("truncated")));
        doc.lines.push(Line::styled(
            if data_cut {
                format!("[{}]", tr!("preview limited to the first {}", human_size(READ_CAP as u64)))
            } else {
                format!("[{}]", tr!("document too complex: preview limited"))
            },
            Style::new().fg(Color::Yellow),
        ));
    }
    doc.kind.push_str(&note);
    sink.send(Msg::Start(doc));

    for b in &blocks {
        if sink.cancelled() {
            break;
        }
        w.hl.run(b, &inner, sink);
    }
    Ok(())
}

/// Preenche as linhas de um texto. Logs já saem coloridos; o resto devolve o
/// bloco que ainda precisa de realce de sintaxe.
fn plain(doc: &mut Doc, inner: &Path, text: String) -> Option<Block> {
    doc.lines = text.lines().map(|l| Line::plain(sanitize(l))).collect();
    if log::is_log(inner, &text) {
        doc.kind = "log".into();
        doc.lines.iter_mut().for_each(log::paint);
        return None;
    }
    doc.kind = highlight::quick_name(inner);
    Some(Block { first_line: 0, prefix: 0, lang: None, code: text })
}

/// Mostra só o trecho pedido de um arquivo grande.
fn windowed(req: &Request, inner: &Path, note: &str, sink: &Sink, w: &mut Worker) -> io::Result<()> {
    let Some(src) = &mut w.source else { return Ok(()) };
    let stop = || sink.cancelled();
    // `anchor` é a posição que precisa estar no trecho.
    let found = match &req.at {
        At::Start => Some(0),
        At::End => {
            src.pump(u64::MAX, &stop);
            Some(src.len)
        }
        At::Offset(o) => Some(*o),
        At::Line(n) => src.line_offset(*n, &stop),
        At::Find { needle, from, forward } => src.find(needle, *from, *forward, &stop),
    };
    if stop() {
        return Ok(());
    }
    let Some(anchor) = found else {
        sink.send(Msg::NotFound);
        return Ok(());
    };
    let mut start = anchor.saturating_sub(WINDOW / 2);
    src.pump(start + WINDOW + 1, &stop);
    if stop() {
        return Ok(());
    }
    let anchor = anchor.min(src.len);
    start = start.min(src.len.saturating_sub(WINDOW));
    let mut data = src.read(start, WINDOW)?;
    if start > 0 {
        // Começa em uma linha inteira ou, se ela for enorme, em um caractere.
        let before = data.len().min((anchor - start) as usize);
        let cut = match memchr::memchr(b'\n', &data[..before]) {
            Some(i) => i + 1,
            None => data.iter().take(3).take_while(|&&b| b & 0xc0 == 0x80).count(),
        };
        data.drain(..cut);
        start += cut as u64;
    }
    if !src.complete || start + (data.len() as u64) < src.len {
        match memchr::memrchr(b'\n', &data) {
            Some(i) if start + i as u64 >= anchor => data.truncate(i + 1),
            _ => {
                // Não termina no meio de um caractere UTF-8.
                let lead = (1..=3.min(data.len())).find(|&n| data[data.len() - n] & 0xc0 == 0xc0);
                data.truncate(data.len() - lead.unwrap_or(0));
            }
        }
    }
    let mut offsets: Vec<u64> = vec![start];
    offsets.extend(memchr::memchr_iter(b'\n', &data).map(|i| start + i as u64 + 1));
    offsets.pop_if(|o| *o >= start + data.len() as u64);
    if offsets.len() > WINDOW_LINES {
        // Linhas minúsculas: limita a memória usada por elas.
        let at = offsets.partition_point(|&o| o <= anchor);
        let first = at.saturating_sub(WINDOW_LINES / 2).min(offsets.len() - WINDOW_LINES);
        if let Some(&end) = offsets.get(first + WINDOW_LINES) {
            data.truncate((end - start) as usize);
        }
        offsets.truncate(first + WINDOW_LINES);
        offsets.drain(..first);
        data.drain(..(offsets[0] - start) as usize);
        start = offsets[0];
    }
    let end = start + data.len() as u64;
    let size = src.len.max(end);
    let total = if src.complete { size } else { size * 8 };
    let digits = (offsets.len() as u64 * total / data.len().max(1) as u64).max(1).ilog10() as usize + 1;
    let mut window = Window {
        start,
        end,
        size: src.complete.then_some(size),
        offsets,
        first_line: (start == 0).then_some(0),
        digits,
    };
    let target = matches!(req.at, At::Line(_) | At::Find { .. }).then(|| {
        let line = window.line_at(anchor);
        let from = (window.offsets[line] - start) as usize;
        let to = ((anchor - start) as usize).clamp(from, data.len());
        (line, sanitize(&decode(data[from..to].to_vec()).0).len())
    });
    let (text, encoding) = decode(data);
    let mut doc = Doc { path: req.path.clone(), numbers: true, target, ..Default::default() };
    let block = plain(&mut doc, inner, text);
    doc.kind.push_str(note);
    if !encoding.is_empty() {
        doc.kind.push_str(&format!(" · {encoding}"));
    }
    window.offsets.resize(doc.lines.len(), end);
    doc.window = Some(window);
    sink.send(Msg::Start(doc));

    if let Some(n) = first_line(src, &req.path, start, &mut w.known, &stop) {
        sink.send(Msg::FirstLine(n));
    }
    if let Some(b) = block {
        w.hl.run(&b, inner, sink);
    }
    Ok(())
}

/// Conta as linhas antes de `start`, a partir do ponto conhecido mais próximo.
fn first_line(
    src: &Source,
    path: &Path,
    start: u64,
    known: &mut Option<Known>,
    stop: &dyn Fn() -> bool,
) -> Option<u64> {
    let tail = |at: u64| src.read(at.saturating_sub(64), at.min(64)).unwrap_or_default();
    let base = known.as_ref().filter(|k| k.path == path && tail(k.offset) == k.before);
    let line = match base {
        Some(k) if k.offset <= start => k.line + src.count_lines(k.offset, start, stop)?,
        Some(k) if k.offset - start < start => k.line - src.count_lines(start, k.offset, stop)?.min(k.line),
        _ => src.count_lines(0, start, stop)?,
    };
    *known = Some(Known { path: path.into(), offset: start, line, before: tail(start) });
    Some(line)
}

/// Conteúdo de um zip ou tar, mostrado conforme é lido.
fn listing(path: &Path, list: impl Fn(&Path, &mut dyn FnMut(archive::Item) -> bool) -> io::Result<()>, sink: &Sink) {
    const MAX: usize = 20_000;
    let name = path.to_string_lossy().to_lowercase();
    let kind = [".tar.gz", ".tar.xz", ".tar.zst", ".tar.bz2"].iter().find(|e| name.ends_with(**e));
    let kind = kind.map_or_else(|| highlight::quick_name(path), |e| e[1..].to_string());
    sink.send(Msg::Start(Doc {
        path: path.into(),
        kind: format!("{kind} · {}", tr!("X extracts")),
        ..Default::default()
    }));
    let (mut batch, mut count, mut total) = (vec![], 0, 0u64);
    let mut sent = std::time::Instant::now();
    let result = list(path, &mut |i| {
        let mut l = Line::default();
        let size = if i.is_dir { String::new() } else { human_size(i.size) };
        l.push(&format!("{size:>10}  {:<16}  ", i.date), dim());
        l.indent = l.text.len();
        l.push(&i.name, if i.is_dir { Style::new().fg(Color::Blue).bold() } else { Style::default() });
        batch.push(l);
        count += 1;
        total = total.saturating_add(i.size);
        if sent.elapsed() > std::time::Duration::from_millis(40) {
            sink.send(Msg::Append(std::mem::take(&mut batch)));
            sent = std::time::Instant::now();
        }
        count < MAX && !sink.cancelled()
    });
    let yellow = Style::new().fg(Color::Yellow);
    batch.push(Line::default());
    batch.push(match result {
        Err(e) => Line::styled(format!("[{}]", tr!("reading interrupted: {}", sanitize(&e.to_string()))), yellow),
        Ok(()) if count >= MAX => Line::styled(format!("[{}]", tr!("list limited to {} items", MAX)), yellow),
        Ok(()) => {
            let items = trn!(count, "{} item", "{} items");
            Line::styled(tr!("{}, {} after extracting", items, human_size(total)), dim())
        }
    });
    sink.send(Msg::Append(batch));
}

/// Texto de PDFs e documentos de escritório, para a busca em conteúdo.
/// Interrompe quando `state` deixa de valer `running`.
pub fn text_lines(path: &Path, head: &[u8], state: &AtomicU64, running: u64) -> Option<Vec<String>> {
    let (tx, rx) = channel();
    let sink = Sink { id: running, latest: state, tx: &tx };
    if is_pdf(path, head) {
        pdf::preview(path, &sink);
    } else {
        office::preview(path, office::detect(path, head)?, 100, &sink);
    }
    let mut out = vec![];
    for (_, m) in rx.try_iter() {
        match m {
            Msg::Append(l) => out.extend(l.into_iter().map(|l| l.text)),
            Msg::Start(d) => {
                out.clear();
                // Avisos ("nenhum texto") não são conteúdo do arquivo.
                if d.width.is_some() || d.nowrap {
                    out.extend(d.lines.into_iter().map(|l| l.text));
                }
            }
            _ => {}
        }
    }
    Some(out)
}

pub fn is_pdf(path: &Path, data: &[u8]) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
        || data[..data.len().min(1024)].windows(5).any(|w| w == b"%PDF-")
}

/// Binário: tem byte nulo no começo e não é UTF-16.
pub fn is_binary(data: &[u8]) -> bool {
    let utf16 = data.starts_with(&[0xff, 0xfe]) || data.starts_with(&[0xfe, 0xff]);
    !utf16 && data[..data.len().min(8192)].contains(&0)
}

/// UTF-8 e UTF-16; o resto é tratado como Windows-1252/Latin-1.
pub fn decode(data: Vec<u8>) -> (String, &'static str) {
    let utf16 = |f: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = data[2..].chunks_exact(2).map(|c| f([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units)
    };
    if data.starts_with(&[0xff, 0xfe]) {
        return (utf16(u16::from_le_bytes), "UTF-16");
    }
    if data.starts_with(&[0xfe, 0xff]) {
        return (utf16(u16::from_be_bytes), "UTF-16");
    }
    match String::from_utf8(data) {
        Ok(s) => (s, ""),
        // Corte de leitura no meio de um caractere, no fim do texto.
        Err(e) if e.utf8_error().error_len().is_none() => {
            let n = e.utf8_error().valid_up_to();
            let mut b = e.into_bytes();
            b.truncate(n);
            (String::from_utf8(b).unwrap_or_default(), "")
        }
        Err(e) => {
            const C1: [char; 32] = [
                '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}',
                '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
            ];
            let s = e
                .into_bytes()
                .into_iter()
                .map(|b| if (0x80..0xa0).contains(&b) { C1[b as usize - 0x80] } else { b as char })
                .collect();
            (s, "Latin-1")
        }
    }
}

fn hex_dump(path: &Path, data: &[u8], size: Option<u64>) -> Doc {
    let mut lines = Vec::new();
    for (i, chunk) in data.chunks(16).enumerate() {
        let mut l = Line::default();
        l.push(&format!("{:08x}  ", i * 16), dim());
        let hex: String = chunk.iter().map(|b| format!("{b:02x} ")).collect();
        l.push(&format!("{hex:<48} "), Style::default());
        let ascii: String = chunk.iter().map(|&b| if (0x20..0x7f).contains(&b) { b as char } else { '.' }).collect();
        l.push(&ascii, Style::new().fg(Color::Green));
        lines.push(l);
    }
    match size {
        Some(n) if n <= data.len() as u64 => {}
        Some(n) => lines.push(Line::styled(format!("... ({})", tr!("{} in total", human_size(n))), dim())),
        None => lines.push(Line::styled("...", dim())),
    }
    Doc { path: path.into(), kind: tr!("binary").into(), lines, ..Default::default() }
}

#[cfg(test)]
mod tests;
