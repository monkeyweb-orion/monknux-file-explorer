//! Realce de sintaxe (gramáticas do Sublime/bat, regex em Rust puro).

use super::{Msg, Sink};
use crate::doc::{Line, Spans, sanitize_into};
use ratatui::style::{Color, Modifier, Style};
use std::path::Path;
use std::time::{Duration, Instant};
use syntect::easy::HighlightLines;
use syntect::highlighting::{FontStyle, Style as SynStyle, Theme};
use syntect::parsing::{SyntaxReference, SyntaxSet};
use two_face::theme::EmbeddedThemeName;

const MAX_LINES: usize = 60_000;
/// Linhas enormes (código minificado) travariam as regex.
const MAX_LINE_BYTES: usize = 2_000;

/// Trecho de código a colorir dentro de um documento já exibido.
pub struct Block {
    pub first_line: usize,
    /// Bytes de prefixo (recuo) antes do código em cada linha do documento.
    pub prefix: usize,
    /// Linguagem declarada; `None` deduz pelo caminho do arquivo.
    pub lang: Option<String>,
    pub code: String,
}

/// Carregado só no primeiro uso, já fora da thread da interface.
#[derive(Default)]
pub struct Highlighter {
    loaded: Option<(SyntaxSet, Theme)>,
}

impl Highlighter {
    pub fn run(&mut self, block: &Block, path: &Path, sink: &Sink) {
        let (set, theme) = self.loaded.get_or_insert_with(|| {
            // Tema ANSI: usa a paleta do próprio terminal, inclusive na tty.
            let theme = two_face::theme::extra().get(EmbeddedThemeName::Ansi).clone();
            (two_face::syntax::extra_newlines(), theme)
        });
        let syntax = match &block.lang {
            Some(l) => set.find_syntax_by_token(l),
            None => detect(set, path, &block.code),
        };
        let Some(syntax) = syntax else { return };
        if syntax.name == "Plain Text" {
            return;
        }
        let mut h = HighlightLines::new(syntax, theme);
        let mut batch: Vec<Spans> = Vec::new();
        let mut first = block.first_line;
        let mut last_send = Instant::now();
        let mut buf = String::new();
        let mut interval = Duration::from_millis(8);
        for line in block.code.lines().take(MAX_LINES) {
            if sink.cancelled() {
                return;
            }
            let mut out = Line::default();
            if line.len() <= MAX_LINE_BYTES && !line.contains('\x1b') {
                buf.clear();
                buf.push_str(line);
                buf.push('\n');
                if let Ok(parts) = h.highlight_line(&buf, set) {
                    let mut col = 0;
                    if block.prefix > 0 {
                        out.push(&" ".repeat(block.prefix), Style::default());
                    }
                    for (style, s) in parts {
                        let mut clean = String::new();
                        sanitize_into(&mut clean, s, &mut col);
                        out.push(&clean, convert(style));
                    }
                }
            }
            batch.push(out.spans);
            // As primeiras linhas saem logo; depois, em lotes maiores.
            if last_send.elapsed() >= interval {
                let n = batch.len();
                sink.send(Msg::Style(first, std::mem::take(&mut batch)));
                first += n;
                last_send = Instant::now();
                interval = Duration::from_millis(60);
            }
        }
        sink.send(Msg::Style(first, batch));
    }
}

fn detect<'a>(set: &'a SyntaxSet, path: &Path, code: &str) -> Option<&'a SyntaxReference> {
    let name = path.file_name()?.to_str()?;
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    // Variações comuns que as gramáticas não registram.
    let alias = match (name, ext.to_lowercase().as_str()) {
        ("Containerfile", _) => "Dockerfile",
        (_, "jsonl" | "ndjson" | "geojson" | "jsonc" | "json5" | "webmanifest") => "json",
        (_, "mjs" | "cjs") => "js",
        (_, "mts" | "cts") => "ts",
        (_, "service" | "timer" | "socket" | "mount" | "target" | "desktop" | "conf" | "cfg") => "ini",
        _ => "",
    };
    set.find_syntax_by_extension(name)
        .or_else(|| set.find_syntax_by_extension(ext))
        .or_else(|| set.find_syntax_by_extension(&ext.to_lowercase()))
        .or_else(|| set.find_syntax_by_extension(alias))
        .or_else(|| set.find_syntax_by_first_line(code.lines().next().unwrap_or("")))
}

/// Rótulo imediato para o título, sem carregar as gramáticas.
pub fn quick_name(path: &Path) -> String {
    match path.extension().and_then(|e| e.to_str()) {
        Some(e) if e.len() <= 12 => crate::doc::sanitize(e).to_lowercase(),
        _ => tr!("text").into(),
    }
}

/// O tema ANSI codifica a cor no canal vermelho: alfa 0 é índice da paleta,
/// alfa 1 é a cor padrão do terminal.
fn convert(s: SynStyle) -> Style {
    let mut st = Style::default();
    if s.foreground.a == 0 {
        st = st.fg(match s.foreground.r {
            // Preto some em fundo escuro; usa a cor padrão.
            0 => Color::Reset,
            n => Color::Indexed(n),
        });
    }
    for (f, m) in [
        (FontStyle::BOLD, Modifier::BOLD),
        (FontStyle::ITALIC, Modifier::ITALIC),
        (FontStyle::UNDERLINE, Modifier::UNDERLINED),
    ] {
        if s.font_style.contains(f) {
            st = st.add_modifier(m);
        }
    }
    st
}
