//! Planilhas (xlsx, xls, ods) como uma grade de texto.
//!
//! Como nos PDFs, a leitura é feita em um processo separado e com memória
//! limitada, já que a biblioteca carrega a planilha inteira.

use super::pdf::{child_output, feed, run_child};
use super::{Msg, Sink, dim, notice};
use crate::doc::{Doc, Line, sanitize};
use calamine::{Data, Reader, open_workbook_auto};
use ratatui::style::{Color, Style};
use std::io::{BufWriter, Write};
use std::path::Path;
use std::process::{Command, ExitCode};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub const CHILD_FLAG: &str = "--extract-sheet-child";
const MAX_ROWS: usize = 5000;
const MAX_COLS: usize = 100;
const MAX_WIDTH: usize = 40;
const OUTPUT_CAP: usize = 64 << 20;

pub fn preview(path: &Path, sink: &Sink) {
    let mut data = vec![];
    let ok = std::env::current_exe().is_ok_and(|exe| {
        let mut own = Command::new(exe);
        own.arg(CHILD_FLAG).arg(path);
        feed(own, sink, OUTPUT_CAP, |b| data.extend_from_slice(b))
    });
    if sink.cancelled() {
        return;
    }
    let lines = grid(&String::from_utf8_lossy(&data));
    sink.send(Msg::Start(if lines.is_empty() {
        let text = if ok {
            tr!("Spreadsheet without data.")
        } else {
            tr!("Spreadsheet damaged, password protected or too large.")
        };
        notice(path, tr!("spreadsheet"), text)
    } else {
        Doc { path: path.into(), kind: tr!("spreadsheet").into(), lines, nowrap: true, ..Default::default() }
    }));
}

/// Monta as tabelas a partir da saída do processo filho: `\x1d` abre uma
/// planilha, `\x1f` separa células e `\x1e` marca as numéricas.
fn grid(data: &str) -> Vec<Line> {
    let mut out: Vec<Line> = vec![];
    for sheet in data.split('\x1d').skip(1) {
        let mut rows = sheet.split('\n');
        let mut head = rows.next().unwrap_or("").split('\x1f');
        let name = sanitize(head.next().unwrap_or(""));
        let size = |s: Option<&str>| s.and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
        let (height, width) = (size(head.next()), size(head.next()));
        if !out.is_empty() {
            out.push(Line::default());
        }
        let mut title = Line::styled(name, Style::new().fg(Color::Cyan).bold());
        let row_count = trn!(height, "{} row", "{} rows");
        let cols = trn!(width, "{} column", "{} columns");
        title.push(&format!("  {row_count} x {cols}"), dim());
        out.push(title);
        out.push(Line::default());

        let rows: Vec<Vec<(String, bool)>> = rows
            .filter(|r| !r.is_empty())
            .map(|r| {
                r.split('\x1f')
                    .map(|c| match c.strip_prefix('\x1e') {
                        Some(n) => (sanitize(n), true),
                        None => (clip(&sanitize(c)), false),
                    })
                    .collect()
            })
            .collect();
        let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
        let mut w = vec![1; cols];
        for r in &rows {
            for (c, (t, _)) in r.iter().enumerate() {
                w[c] = w[c].max(t.width());
            }
        }
        for (i, r) in rows.iter().enumerate() {
            let mut l = Line::default();
            let st = if i == 0 { Style::new().bold() } else { Style::default() };
            for (c, &col) in w.iter().enumerate() {
                if c > 0 {
                    l.push(" │ ", dim());
                }
                let (t, numeric) = r.get(c).map_or(("", false), |x| (&x.0, x.1));
                let pad = " ".repeat(col.saturating_sub(t.width()));
                let (before, after) = if numeric { (pad.as_str(), "") } else { ("", pad.as_str()) };
                l.push(before, Style::default());
                l.push(t, st);
                l.push(after, Style::default());
            }
            out.push(l);
            if i == 0 {
                let sep: Vec<String> = w.iter().map(|&n| "─".repeat(n)).collect();
                out.push(Line::styled(sep.join("─┼─"), dim()));
            }
        }
        if height > MAX_ROWS || width > MAX_COLS {
            let t = format!("[{}]", tr!("preview limited to {} rows and {} columns", MAX_ROWS, MAX_COLS));
            out.push(Line::styled(t, Style::new().fg(Color::Yellow)));
        }
    }
    out
}

fn clip(s: &str) -> String {
    if s.width() <= MAX_WIDTH {
        return s.into();
    }
    let (mut out, mut w) = (String::new(), 0);
    for g in s.graphemes(true) {
        w += g.width();
        if w > MAX_WIDTH - 1 {
            break;
        }
        out.push_str(g);
    }
    out + "~"
}

/// Lado do processo filho.
pub fn child(path: &Path) -> ExitCode {
    let Some(out) = child_output() else { return ExitCode::FAILURE };
    let path = path.to_owned();
    run_child(move || {
        let mut out = BufWriter::new(out);
        let mut book = open_workbook_auto(&path).ok()?;
        for name in book.sheet_names() {
            let Ok(range) = book.worksheet_range(&name) else { continue };
            let (h, w) = range.get_size();
            if h == 0 {
                continue;
            }
            writeln!(out, "\x1d{}\x1f{h}\x1f{w}", clean(&name)).ok()?;
            for row in range.rows().take(MAX_ROWS) {
                let cells: Vec<String> = row.iter().take(MAX_COLS).map(cell).collect();
                // Uma linha vazia precisa ser diferente do fim da planilha.
                let line = cells.join("\x1f");
                out.write_all(if line.is_empty() { b" " } else { line.as_bytes() }).ok()?;
                out.write_all(b"\n").ok()?;
            }
        }
        out.flush().ok()
    })
}

fn clean(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

fn cell(d: &Data) -> String {
    match d {
        Data::Empty => String::new(),
        Data::String(s) => clean(s),
        Data::Int(n) => format!("\x1e{n}"),
        Data::Float(f) => format!("\x1e{}", float(*f)),
        Data::Bool(b) => if *b { tr!("TRUE") } else { tr!("FALSE") }.into(),
        Data::DateTime(t) if t.is_duration() => {
            let s = (t.as_f64() * 86400.0).round() as i64;
            format!("\x1e{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
        }
        Data::DateTime(t) => {
            let (y, mo, d, h, mi, _, _) = t.to_ymd_hms_milli();
            let time = format!("{h:02}:{mi:02}");
            match (t.as_f64() < 1.0, time.as_str()) {
                (true, _) => time,
                (_, "00:00") => crate::i18n::date(y, format!("{mo:02}"), format!("{d:02}")),
                _ => format!("{} {time}", crate::i18n::date(y, format!("{mo:02}"), format!("{d:02}"))),
            }
        }
        Data::DateTimeIso(s) => iso(s),
        Data::DurationIso(s) => clean(s),
        Data::Error(e) => clean(&e.to_string()),
    }
}

/// `2026-12-18T10:30:00` para `18/12/2026 10:30`.
fn iso(s: &str) -> String {
    let b = s.as_bytes();
    if !s.is_ascii() || b.len() < 10 || b[4] != b'-' || b[7] != b'-' {
        return clean(s);
    }
    let time = s.get(11..16).filter(|t| *t != "00:00").map_or(String::new(), |t| format!(" {t}"));
    format!("{}{time}", crate::i18n::date(&s[..4], &s[5..7], &s[8..10]))
}

/// Sem o ruído do ponto flutuante: 0.1 + 0.2 aparece como 0.3.
fn float(f: f64) -> String {
    if f.abs() >= 1e15 || (f != 0.0 && f.abs() < 1e-6) {
        return format!("{f:e}");
    }
    let s = format!("{f:.9}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_and_grid() {
        assert_eq!([float(0.1 + 0.2), float(10.0), float(-0.0), float(1.5)], ["0.3", "10", "0", "1.5"]);
        assert_eq!([iso("2026-12-18T10:30:00"), iso("2026-12-18"), iso("é")], ["18/12/2026 10:30", "18/12/2026", "é"]);
        let long = "palavra ".repeat(10);
        let g = grid(&format!(
            "\x1dVendas\x1f3\x1f2\nMês\x1fTotal\nJan\x1f\x1e10\n{long}\x1f\x1e2.5\n\x1dB\x1f1\x1f1\nx\n"
        ));
        let t: Vec<&str> = g.iter().map(|l| l.text.trim_end()).collect();
        assert_eq!(t[0], "Vendas  3 linhas x 2 colunas");
        assert_eq!(t[2].split('│').map(str::trim).collect::<Vec<_>>(), ["Mês", "Total"]);
        assert!(t[4].ends_with("│    10") && t[5].ends_with("~ │   2.5"), "{t:?}");
        assert_eq!(t[6..8], ["", "B  1 linha x 1 coluna"]);
        assert!(grid("").is_empty());
    }
}
