//! Documento pronto para exibição: linhas de texto com estilos e quebra de linha.

use ratatui::style::Style;
use std::path::PathBuf;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// Trechos de estilo: (byte final exclusivo, estilo), em ordem crescente.
pub type Spans = Vec<(usize, Style)>;

#[derive(Debug, Clone, Default)]
pub struct Line {
    pub text: String,
    pub spans: Spans,
    /// Recuo das linhas de continuação quando há quebra (listas, citações).
    pub indent: usize,
}

impl Line {
    pub fn plain(text: impl Into<String>) -> Self {
        Line { text: text.into(), ..Default::default() }
    }

    pub fn styled(text: impl Into<String>, style: Style) -> Self {
        let mut l = Line::default();
        l.push(&text.into(), style);
        l
    }

    pub fn push(&mut self, s: &str, style: Style) {
        if s.is_empty() {
            return;
        }
        self.text.push_str(s);
        let end = self.text.len();
        match self.spans.last_mut() {
            Some(last) if last.1 == style => last.0 = end,
            _ => self.spans.push((end, style)),
        }
    }

    /// Fatias (início, fim, estilo) que cobrem `start..end`.
    pub fn slices(&self, start: usize, end: usize) -> Vec<(usize, usize, Style)> {
        let mut out = Vec::new();
        let mut pos = start;
        let first = self.spans.partition_point(|s| s.0 <= start);
        for &(span_end, style) in &self.spans[first..] {
            if pos >= end {
                break;
            }
            let e = span_end.min(end);
            out.push((pos, e, style));
            pos = e;
        }
        if pos < end {
            out.push((pos, end, Style::default()));
        }
        out
    }
}

#[derive(Debug, Clone, Default)]
pub struct Doc {
    pub path: PathBuf,
    /// Descrição curta do tipo, mostrada no título ("Rust", "PDF", ...).
    pub kind: String,
    pub lines: Vec<Line>,
    pub numbers: bool,
    /// O conteúdo foi gerado para uma largura (tabelas em Markdown).
    pub width: Option<usize>,
    /// Grade larga: rola para os lados em vez de quebrar.
    pub nowrap: bool,
    /// Presente quando só um trecho do arquivo está carregado.
    pub window: Option<Window>,
    /// Posição (linha, byte) que motivou o carregamento deste trecho.
    pub target: Option<(usize, usize)>,
    pub done: bool,
}

/// Trecho de um arquivo grande; posições em bytes do arquivo.
#[derive(Debug, Clone, Default)]
pub struct Window {
    pub start: u64,
    pub end: u64,
    /// Desconhecido enquanto um compactado não é lido até o fim.
    pub size: Option<u64>,
    /// Onde começa cada linha do documento.
    pub offsets: Vec<u64>,
    /// Número da primeira linha, depois de contadas as anteriores.
    pub first_line: Option<u64>,
    /// Estimativa de dígitos para a coluna de números.
    pub digits: usize,
}

impl Window {
    /// Linha do documento que contém a posição.
    pub fn line_at(&self, offset: u64) -> usize {
        self.offsets.partition_point(|&o| o <= offset).saturating_sub(1)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Row {
    pub line: usize,
    pub start: usize,
    pub end: usize,
}

/// Quebra `text` em faixas de bytes que cabem em `width` colunas,
/// preferindo quebrar após espaços.
pub fn wrap(text: &str, width: usize, indent: usize, mut out: impl FnMut(usize, usize)) {
    let width = width.max(2);
    // Nenhum caractere ocupa mais colunas do que bytes.
    if text.len() <= width {
        return out(0, text.len());
    }
    let indent = if indent < width / 2 { indent } else { 0 };
    let ascii = text.is_ascii();
    let mut start = 0;
    while start < text.len() {
        let avail = if start == 0 { width } else { width - indent };
        let rest = &text[start..];
        let (mut fit, mut brk) = (0, 0);
        if ascii {
            fit = rest.len().min(avail);
            if fit < rest.len() {
                brk = rest.as_bytes()[..fit].iter().rposition(|&b| b == b' ').map_or(0, |i| i + 1);
            }
        } else {
            let mut col = 0;
            for (i, g) in rest.grapheme_indices(true) {
                col += g.width();
                if col > avail {
                    break;
                }
                fit = i + g.len();
                if g == " " {
                    brk = fit;
                }
            }
            if fit == 0 {
                // Grafema mais largo que a área: avança mesmo assim.
                fit = rest.graphemes(true).next().map_or(rest.len(), str::len);
            }
        }
        // Quebrar dentro do recuo inicial só geraria uma linha vazia.
        let only_blank = rest[..brk].trim().is_empty();
        let len = if fit == rest.len() || only_blank { fit } else { brk };
        out(start, start + len);
        start += len;
    }
}

/// Controles de direção do texto, que fariam `fotogpj.sh` parecer `fotohs.jpg`.
fn is_bidi(c: char) -> bool {
    matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// Remove sequências de escape e caracteres de controle (um arquivo não pode
/// comandar o terminal) e expande tabs. `col` mantém a coluna entre chamadas.
pub fn sanitize_into(out: &mut String, s: &str, col: &mut usize) {
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\t' => {
                let n = 4 - *col % 4;
                out.extend(std::iter::repeat_n(' ', n));
                *col += n;
            }
            '\x1b' => {
                if it.peek() == Some(&'[') {
                    it.next();
                    while let Some(&n) = it.peek() {
                        if !(' '..='~').contains(&n) {
                            break;
                        }
                        it.next();
                        if ('@'..='~').contains(&n) {
                            break;
                        }
                    }
                }
            }
            c if c.is_control() || c == '\u{feff}' || is_bidi(c) => {}
            c => {
                out.push(c);
                *col += 1;
            }
        }
    }
}

pub fn sanitize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    sanitize_into(&mut out, s, &mut 0);
    out
}

/// Busca sem diferenciar maiúsculas; `needle` já deve estar em minúsculas.
pub fn find_ci(hay: &str, needle: &[char], from: usize) -> Option<(usize, usize)> {
    let lower = |c: char| c.to_lowercase().next().unwrap_or(c);
    let first = *needle.first()?;
    let tail = hay.get(from..)?;
    for (i, c) in tail.char_indices() {
        if lower(c) != first {
            continue;
        }
        let mut it = tail[i..].char_indices();
        if needle.iter().all(|&n| it.next().is_some_and(|(_, c)| lower(c) == n)) {
            let end = it.next().map_or(tail.len(), |(j, _)| i + j);
            return Some((from + i, from + end));
        }
    }
    None
}

pub fn fold(s: &str) -> Vec<char> {
    s.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(t: &str, w: usize, ind: usize) -> Vec<&str> {
        let mut v = vec![];
        wrap(t, w, ind, |a, b| v.push(&t[a..b]));
        v
    }

    #[test]
    fn wrap_words_long_and_wide() {
        assert_eq!(rows("", 10, 0), [""]);
        assert_eq!(rows("ola mundo cruel", 10, 0), ["ola mundo ", "cruel"]);
        assert_eq!(rows("abcdefghij", 4, 0), ["abcd", "efgh", "ij"]);
        assert_eq!(rows("日本語日本", 4, 0), ["日本", "語日", "本"]);
        assert_eq!(rows("ação ação ação", 10, 0), ["ação ação ", "ação"]);
        assert_eq!(rows("    abcdefgh", 8, 0), ["    abcd", "efgh"]);
        assert_eq!(rows("- aa bb cc dd", 8, 2), ["- aa bb ", "cc dd"]);
    }

    #[test]
    fn sanitize_blocks_escapes() {
        assert_eq!(sanitize("a\tb\x1b[31mred\x1b[0m\r\x07"), "a   bred");
        assert_eq!(sanitize("foto\u{202e}gpj.sh\u{2066}\u{200f}"), "fotogpj.sh");
        assert!(!sanitize("\x1b]0;titulo\x07").contains('\x1b'));
    }

    #[test]
    fn search_is_case_insensitive() {
        assert_eq!(find_ci("Olá AÇÃO", &fold("ação"), 0), Some((5, 11)));
        assert_eq!(find_ci("aXbx", &fold("x"), 2), Some((3, 4)));
        assert_eq!(find_ci("abc", &fold("abcd"), 0), None);
    }

    #[test]
    fn slices_cover_range() {
        let mut l = Line::default();
        l.push("abc", Style::new().bold());
        l.push("def", Style::new().italic());
        l.text.push_str("gh");
        let s: Vec<_> = l.slices(1, 8).iter().map(|s| (s.0, s.1)).collect();
        assert_eq!(s, [(1, 3), (3, 6), (6, 8)]);
    }
}
