//! Markdown renderizado para o terminal.

use super::{dim, highlight::Block};
use crate::doc::{Line, sanitize, wrap};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use ratatui::style::{Color, Modifier, Style};
use unicode_width::UnicodeWidthStr;

/// Níveis de citação e lista desenhados; os mais profundos não ganham prefixo,
/// senão cada linha de um arquivo malicioso poderia custar megabytes.
const MAX_NEST: usize = 32;
const MAX_COLS: usize = 200;
/// Memória aproximada, em bytes, a partir da qual o documento é cortado.
const BUDGET: usize = 128 << 20;
/// Custo fixo de uma linha ou célula, além do texto.
const COST: usize = 64;

#[derive(Default)]
pub(super) struct Renderer {
    width: usize,
    /// Quanto do limite `BUDGET` já foi gasto.
    used: usize,
    out: Vec<Line>,
    cur: Line,
    styles: Vec<Style>,
    /// Prefixo de cada nível de citação ou item de lista.
    nest: Vec<Nest>,
    lists: Vec<Option<u64>>,
    links: Vec<(String, usize)>,
    code: Option<(Option<String>, String)>,
    blocks: Vec<Block>,
    table: Option<Table>,
    in_meta: bool,
}

enum Nest {
    Quote,
    /// Marcador ainda não escrito e largura do recuo.
    Item(Option<String>, usize),
}

#[derive(Default)]
struct Table {
    align: Vec<Alignment>,
    rows: Vec<Vec<Line>>,
}

/// Linhas, blocos de código e se o documento foi cortado. `stop` interrompe.
pub fn render(src: &str, width: usize, stop: &dyn Fn() -> bool) -> (Vec<Line>, Vec<Block>, bool) {
    let opts = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    let mut r = Renderer::new(width);
    let mut cut = false;
    for ev in Parser::new_ext(src, opts) {
        if r.full() || stop() {
            cut = true;
            break;
        }
        r.event(ev);
    }
    cut |= r.full();
    let (lines, blocks) = r.finish();
    (lines, blocks, cut)
}

impl Renderer {
    pub(super) fn new(width: usize) -> Self {
        Renderer { width: width.max(20), ..Default::default() }
    }

    pub(super) fn finish(mut self) -> (Vec<Line>, Vec<Block>) {
        // Só há tabela aberta se o documento foi cortado no meio dela.
        if let Some(t) = self.table.take() {
            self.cur = Line::default();
            self.draw_table(t);
        }
        self.flush();
        while self.out.last().is_some_and(|l| l.text.is_empty()) {
            self.out.pop();
        }
        (self.out, self.blocks)
    }

    /// O documento passou do limite de memória e deve ser cortado.
    pub(super) fn full(&self) -> bool {
        self.used > BUDGET
    }

    fn emit(&mut self, l: Line) {
        self.used += l.text.len() + COST;
        self.out.push(l);
    }

    /// Abre um nível; além de `MAX_NEST`, sem prefixo.
    fn enter(&mut self, n: Nest) {
        self.nest.push(if self.nest.len() < MAX_NEST { n } else { Nest::Item(None, 0) });
    }

    /// Linhas prontas até agora.
    pub(super) fn len(&self) -> usize {
        self.out.len()
    }

    pub(super) fn truncate(&mut self, lines: usize) {
        self.out.truncate(lines);
    }

    fn style(&self) -> Style {
        self.styles.last().copied().unwrap_or_default()
    }

    fn push_style(&mut self, f: impl FnOnce(Style) -> Style) {
        self.styles.push(f(self.style()));
    }

    /// Começa uma linha com os prefixos das citações e listas abertas.
    fn prefix(&mut self) -> Line {
        let mut l = Line::default();
        for n in self.nest.iter_mut().take(MAX_NEST) {
            match n {
                Nest::Quote => l.push("│ ", dim()),
                Nest::Item(marker, w) => match marker.take() {
                    Some(m) => l.push(&m, Style::new().fg(Color::Yellow)),
                    None => l.push(&" ".repeat(*w), Style::default()),
                },
            }
        }
        l.indent = l.text.width();
        l
    }

    fn text(&mut self, s: &str, style: Style) {
        if self.cur.text.is_empty() && self.table.is_none() {
            self.cur = self.prefix();
        }
        self.used += s.len();
        self.cur.push(&sanitize(s), style);
    }

    fn flush(&mut self) {
        if !self.cur.text.is_empty() {
            let l = std::mem::take(&mut self.cur);
            self.emit(l);
        }
    }

    /// Linha em branco entre blocos, sem duplicar.
    fn gap(&mut self) {
        self.flush();
        let pending_marker = self.nest.iter().take(MAX_NEST).any(|n| matches!(n, Nest::Item(Some(_), _)));
        if pending_marker || self.out.last().is_none_or(|l| l.text.trim_matches([' ', '│']).is_empty()) {
            return;
        }
        let l = self.prefix();
        self.emit(if l.text.contains('│') { l } else { Line::default() });
    }

    pub(super) fn event(&mut self, ev: Event) {
        match ev {
            Event::Start(t) => self.start(t),
            Event::End(t) => self.end(t),
            Event::Text(s) => {
                if let Some((_, code)) = &mut self.code {
                    code.push_str(&s);
                } else if self.in_meta {
                    for l in s.lines() {
                        self.emit(Line::styled(sanitize(l), dim()));
                    }
                } else {
                    self.text(&s, self.style());
                }
            }
            Event::Code(s) => self.text(&s, self.style().fg(Color::Green)),
            Event::InlineHtml(s) => {
                if s.trim_start().to_lowercase().starts_with("<br") {
                    self.line_break();
                } else {
                    self.text(&s, dim());
                }
            }
            Event::Html(s) => {
                for l in s.lines().filter(|l| !l.trim().is_empty()) {
                    self.flush();
                    self.text(l, dim());
                }
                self.flush();
            }
            Event::SoftBreak => self.text(" ", self.style()),
            Event::HardBreak => self.line_break(),
            Event::Rule => {
                self.gap();
                let n = self.width.min(60);
                self.text(&"─".repeat(n), dim());
                self.gap();
            }
            Event::TaskListMarker(done) => {
                let (m, c) = if done { ("[x] ", Color::Green) } else { ("[ ] ", Color::Yellow) };
                self.text(m, Style::new().fg(c));
            }
            Event::FootnoteReference(s) => self.text(&format!("[{s}]"), Style::new().fg(Color::Cyan)),
            Event::InlineMath(s) | Event::DisplayMath(s) => self.text(&s, Style::new().fg(Color::Green)),
        }
    }

    fn line_break(&mut self) {
        if self.table.is_some() {
            self.text(" ", self.style());
        } else {
            self.flush();
        }
    }

    fn start(&mut self, t: Tag) {
        match t {
            Tag::Heading { level, .. } => {
                self.gap();
                let base = Style::new().add_modifier(Modifier::BOLD);
                self.styles.push(match level {
                    HeadingLevel::H1 => base.fg(Color::Magenta),
                    HeadingLevel::H2 => base.fg(Color::Cyan),
                    HeadingLevel::H3 => base.fg(Color::Yellow),
                    _ => base,
                });
                if level > HeadingLevel::H2 {
                    self.text(&format!("{} ", "#".repeat(level as usize)), dim());
                }
            }
            Tag::BlockQuote(_) => {
                self.gap();
                self.enter(Nest::Quote);
            }
            Tag::List(n) => {
                self.flush();
                if self.lists.is_empty() {
                    self.gap();
                }
                self.lists.push(n);
            }
            Tag::Item => {
                self.flush();
                let marker = match self.lists.last_mut() {
                    Some(Some(n)) => {
                        *n += 1;
                        format!("{}. ", *n - 1)
                    }
                    _ => "• ".to_string(),
                };
                let w = marker.width();
                self.enter(Nest::Item(Some(marker), w));
            }
            Tag::CodeBlock(kind) => {
                self.gap();
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split([' ', ',', '{']).next().filter(|s| !s.is_empty()).map(str::to_string)
                    }
                    CodeBlockKind::Indented => None,
                };
                self.code = Some((lang, String::new()));
            }
            Tag::Table(align) => {
                self.gap();
                self.table = Some(Table { align, rows: vec![] });
            }
            Tag::TableHead => {
                self.push_style(|s| s.add_modifier(Modifier::BOLD));
                self.table_row();
            }
            Tag::TableRow => self.table_row(),
            Tag::Emphasis => self.push_style(|s| s.add_modifier(Modifier::ITALIC)),
            Tag::Strong => self.push_style(|s| s.add_modifier(Modifier::BOLD)),
            Tag::Strikethrough => self.push_style(|s| s.add_modifier(Modifier::CROSSED_OUT)),
            Tag::Link { dest_url, .. } => {
                self.links.push((dest_url.to_string(), self.cur.text.len()));
                self.push_style(|s| s.fg(Color::Blue).add_modifier(Modifier::UNDERLINED));
            }
            Tag::Image { .. } => {
                self.text(&format!("[{}: ", tr!("image")), dim());
            }
            Tag::FootnoteDefinition(s) => {
                self.gap();
                self.text(&format!("[{s}] "), Style::new().fg(Color::Cyan));
            }
            Tag::MetadataBlock(_) => self.in_meta = true,
            _ => {}
        }
    }

    fn table_row(&mut self) {
        self.used += COST;
        if let Some(t) = &mut self.table {
            t.rows.push(vec![]);
        }
    }

    fn end(&mut self, t: TagEnd) {
        match t {
            TagEnd::Paragraph => {
                self.flush();
                self.gap();
            }
            TagEnd::Heading(level) => {
                self.styles.pop();
                let w = self.cur.text.width();
                self.flush();
                if level == HeadingLevel::H1 {
                    let w = w.min(self.width);
                    self.text(&"─".repeat(w), dim());
                }
                self.gap();
            }
            TagEnd::BlockQuote(_) => {
                self.flush();
                self.nest.pop();
                // Remove a linha "│" sobrando no fim da citação.
                while self.out.last().is_some_and(|l| !l.text.is_empty() && l.text.trim_matches([' ', '│']).is_empty())
                {
                    self.out.pop();
                }
                self.gap();
            }
            TagEnd::List(_) => {
                self.flush();
                self.lists.pop();
                if self.lists.is_empty() {
                    self.gap();
                }
            }
            TagEnd::Item => {
                if matches!(self.nest.last(), Some(Nest::Item(Some(_), _))) {
                    // Item vazio: mostra ao menos o marcador.
                    self.cur = self.prefix();
                }
                self.flush();
                self.nest.pop();
            }
            TagEnd::CodeBlock => self.code_block(),
            TagEnd::TableCell => {
                self.used += COST;
                let cell = std::mem::take(&mut self.cur);
                if let Some(row) = self.table.as_mut().and_then(|t| t.rows.last_mut()).filter(|r| r.len() < MAX_COLS) {
                    row.push(cell);
                }
            }
            TagEnd::TableHead => {
                self.styles.pop();
            }
            TagEnd::Table => {
                if let Some(t) = self.table.take() {
                    self.draw_table(t);
                }
                self.gap();
            }
            TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => {
                self.styles.pop();
            }
            TagEnd::Link => {
                self.styles.pop();
                if let Some((url, at)) = self.links.pop() {
                    let label = self.cur.text.get(at..).unwrap_or("");
                    let same = label.ends_with(&url) || url.strip_prefix("mailto:").is_some_and(|m| label.ends_with(m));
                    if !same && !url.starts_with('#') && self.table.is_none() {
                        self.text(&format!(" ({url})"), dim());
                    }
                }
            }
            TagEnd::Image => self.text("]", dim()),
            TagEnd::MetadataBlock(_) => {
                self.in_meta = false;
                self.gap();
            }
            _ => {}
        }
    }

    fn code_block(&mut self) {
        let Some((lang, code)) = self.code.take() else { return };
        let mut first_line = self.out.len();
        let mut prefix = 0;
        for (i, l) in code.lines().enumerate() {
            if self.full() {
                break;
            }
            let mut line = self.prefix();
            line.push("  ", Style::default());
            if i == 0 {
                first_line = self.out.len();
            }
            prefix = line.text.len();
            let mut clean = String::new();
            crate::doc::sanitize_into(&mut clean, l, &mut 0);
            line.push(&clean, Style::default());
            line.indent = line.indent.max(2);
            self.emit(line);
        }
        // Em citações o prefixo tem estilo próprio; mantém sem realce.
        let quoted = self.nest.iter().take(MAX_NEST).any(|n| matches!(n, Nest::Quote));
        if let (Some(lang), false) = (lang, quoted) {
            // Na primeira linha de um item o marcador pode ter outro tamanho
            // em bytes ("• "), então ela fica fora do realce.
            let first_prefix = self.out.get(first_line).map_or(0, |l| l.text.len() - l.text.trim_start().len());
            if first_prefix >= prefix || code.lines().next().is_none_or(|l| l.trim().is_empty()) {
                self.blocks.push(Block { first_line, prefix, lang: Some(lang), code });
            }
        }
        self.gap();
    }

    fn draw_table(&mut self, t: Table) {
        let cols = t.rows.iter().map(Vec::len).max().unwrap_or(0);
        if cols == 0 {
            return;
        }
        let mut w = vec![1usize; cols];
        for row in &t.rows {
            for (c, cell) in row.iter().enumerate() {
                w[c] = w[c].max(cell.text.width());
            }
        }
        // Encolhe as colunas mais largas até a tabela caber.
        let base = self.prefix();
        let avail = self.width.saturating_sub(base.indent + 3 * (cols - 1)).max(cols * 4);
        let mut excess = w.iter().sum::<usize>().saturating_sub(avail);
        while excess > 0 {
            let max = *w.iter().max().unwrap();
            let next = w.iter().copied().filter(|&x| x < max).max().unwrap_or(0).max(4);
            let n = w.iter().filter(|&&x| x == max).count();
            if max <= next {
                break;
            }
            let cut = (max - next).min(excess.div_ceil(n));
            for x in w.iter_mut().filter(|x| **x == max) {
                let d = cut.min(excess);
                *x -= d;
                excess -= d;
            }
        }
        // As células já gastaram parte do limite; o desenho tem o seu próprio.
        let limit = self.used + BUDGET;
        for (i, row) in t.rows.iter().enumerate() {
            if self.used > limit {
                break;
            }
            let cells: Vec<Vec<(usize, usize)>> = (0..cols)
                .map(|c| {
                    let mut v = vec![];
                    if let Some(cell) = row.get(c) {
                        wrap(&cell.text, w[c], 0, |a, b| v.push((a, b)));
                    }
                    v
                })
                .collect();
            for h in 0..cells.iter().map(Vec::len).max().unwrap_or(1).max(1) {
                if self.used > limit {
                    break;
                }
                let mut line = base.clone();
                for c in 0..cols {
                    if c > 0 {
                        line.push(" │ ", dim());
                    }
                    let mut used = 0;
                    let range = cells[c].get(h).copied();
                    if let Some((a, b)) = range {
                        let b = a + row[c].text[a..b].trim_end().len();
                        used = row[c].text[a..b].width();
                        let pad = w[c].saturating_sub(used);
                        let left = match t.align.get(c) {
                            Some(Alignment::Right) => pad,
                            Some(Alignment::Center) => pad / 2,
                            _ => 0,
                        };
                        line.push(&" ".repeat(left), Style::default());
                        used += left;
                        for (s, e, st) in row[c].slices(a, b) {
                            line.push(&row[c].text[s..e], st);
                        }
                    }
                    if c + 1 < cols {
                        line.push(&" ".repeat(w[c].saturating_sub(used)), Style::default());
                    }
                }
                self.emit(line);
            }
            if i == 0 {
                let mut line = base.clone();
                let sep: Vec<String> = w.iter().map(|&n| "─".repeat(n)).collect();
                line.push(&sep.join("─┼─"), dim());
                self.emit(line);
            }
        }
    }
}
