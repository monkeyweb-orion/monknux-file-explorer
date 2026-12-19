//! Cores para logs: data e gravidade, linha a linha e sem regex.

use crate::doc::{Line, Spans};
use ratatui::style::{Color, Style};
use std::path::Path;

/// Decide pelo nome, pela pasta ou pelas primeiras linhas.
pub fn is_log(path: &Path, text: &str) -> bool {
    let name = path.file_name().map_or(String::new(), |n| n.to_string_lossy().to_lowercase());
    if name.ends_with(".log") || name.contains(".log.") || name.contains(".log-") || path.starts_with("/var/log") {
        return true;
    }
    let plain = matches!(path.extension().and_then(|e| e.to_str()), None | Some("txt" | "out" | "1" | "2" | "3"));
    plain && {
        let first: Vec<&str> = text.lines().filter(|l| !l.is_empty()).take(5).collect();
        first.len() >= 2 && first.iter().all(|l| date_len(l) > 0)
    }
}

pub fn paint(line: &mut Line) {
    let spans = spans(&line.text);
    line.spans = spans;
}

fn spans(text: &str) -> Spans {
    let mut out: Spans = vec![];
    let mut put = |start: usize, end: usize, st: Style| {
        let from = out.last().map_or(0, |s| s.0);
        if start > from {
            out.push((start, Style::default()));
        }
        if end > start {
            out.push((end, st));
        }
    };
    let b = text.as_bytes();
    let date = date_len(text);
    if date > 0 {
        put(0, date, Style::new().fg(Color::Cyan));
    }
    let mut i = date;
    // A gravidade aparece cedo; linhas enormes não precisam ser varridas.
    let stop = b.len().min(4096);
    while i < stop {
        if !b[i].is_ascii_alphabetic() {
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
            i += 1;
        }
        if let Some(st) = severity(&b[start..i]) {
            put(start, i, st);
        }
    }
    if out.last().is_some_and(|s| s.0 < text.len()) {
        out.push((text.len(), Style::default()));
    }
    out
}

fn severity(word: &[u8]) -> Option<Style> {
    let is = |list: &[&str]| list.iter().any(|w| word.eq_ignore_ascii_case(w.as_bytes()));
    if word.len() > 9 {
        None
    } else if is(&[
        "error", "err", "errors", "fatal", "critical", "crit", "panic", "emerg", "alert", "failed", "failure",
    ]) {
        Some(Style::new().fg(Color::Red).bold())
    } else if is(&["warn", "warning"]) {
        Some(Style::new().fg(Color::Yellow).bold())
    } else if word.iter().all(u8::is_ascii_uppercase) && is(&["info", "notice"]) || word == b"info" || word == b"notice"
    {
        Some(Style::new().fg(Color::Green))
    } else if is(&["debug", "trace"]) {
        Some(Style::new().fg(Color::DarkGray))
    } else {
        None
    }
}

/// Bytes ocupados pela data no começo da linha; 0 se não houver.
fn date_len(s: &str) -> usize {
    let b = s.as_bytes();
    let open = usize::from(b.first() == Some(&b'['));
    let t = &b[open..];
    let digit = |i: usize| t.get(i).is_some_and(u8::is_ascii_digit);
    // 2026-12-18T10:00:00.123Z, 2026-12-18 10:00:00 ou 2026/12/18 10:00:00
    if (0..4).all(digit) && matches!(t.get(4), Some(b'-' | b'/')) && digit(5) && digit(6) {
        let mut i = 7;
        while let Some(&c) = t.get(i) {
            let next_digit = digit(i + 1);
            let part = c.is_ascii_digit()
                || (matches!(c, b'-' | b'/' | b':' | b'.' | b',' | b'+' | b'T') && next_digit)
                || (c == b' ' && i == 10 && next_digit);
            if !part {
                break;
            }
            i += 1;
        }
        i += usize::from(t.get(i) == Some(&b'Z'));
        return if i >= 10 { open + i } else { 0 };
    }
    // Dec 18 10:00:00, do syslog
    const MONTHS: &[u8] = b"JanFebMarAprMayJunJulAugSepOctNovDec";
    let month = t.len() >= 15 && MONTHS.chunks(3).any(|m| t.starts_with(m));
    if month && t[3] == b' ' && digit(5) && t[6] == b' ' && t[9] == b':' && t[12] == b':' && digit(14) {
        return open + 15;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_levels() {
        for (l, n) in [
            ("2026-12-18T10:00:00.123Z INFO x", 24),
            ("2026-12-18 10:00:00,5 x", 21),
            ("[2026/12/18 10:00:00] x", 20),
            ("Dec  8 10:00:00 host sshd[1]: Failed password", 15),
            ("2026 foi bom", 0),
            ("Decisão é difícil", 0),
            ("é", 0),
        ] {
            assert_eq!(date_len(l), n, "{l}");
        }
        let mut l = Line::plain("Dec 18 10:00:00 ação ERROR fim");
        paint(&mut l);
        let red = l.slices(0, l.text.len()).into_iter().find(|s| s.2.fg == Some(Color::Red)).unwrap();
        assert_eq!(&l.text[red.0..red.1], "ERROR");
        assert!(spans("uma terrorista errante").is_empty());
        assert!(is_log(Path::new("/x/auth.log.2"), "") && is_log(Path::new("/var/log/syslog"), ""));
        assert!(!is_log(Path::new("/x/notas.txt"), "oi\ntchau\n"));
    }
}
