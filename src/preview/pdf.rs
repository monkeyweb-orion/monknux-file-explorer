//! Texto de PDFs, sempre em um processo separado.
//!
//! PDFs malformados podem causar panic, laço infinito ou consumo de memória no
//! extrator; isolado, ele é encerrado sem afetar o explorador. Usa `pdftotext`
//! quando instalado (mais rápido, preserva colunas) e, se não houver ou falhar,
//! o extrator embutido, executando o próprio binário com uma opção interna.

use super::{Msg, READ_CAP, Sink, dim, notice};
use crate::doc::{Doc, Line, sanitize};
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

pub const CHILD_FLAG: &str = "--extract-pdf-child";
pub const INFO_FLAG: &str = "--pdf-info-child";

pub fn preview(path: &Path, sink: &Sink) {
    sink.send(Msg::Start(Doc { path: path.into(), kind: "PDF".into(), ..Default::default() }));

    let mut tool = Command::new("pdftotext");
    tool.args(["-q", "-layout", "-enc", "UTF-8"]).arg(path).arg("-");
    if run(tool, sink) {
        return;
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut own = Command::new(exe);
        own.arg(CHILD_FLAG).arg(path);
        if run(own, sink) {
            return;
        }
    }
    sink.send(Msg::Start(notice(
        path,
        "PDF",
        tr!("No text extracted from this PDF.\nIt may be scanned (images only), password protected or damaged."),
    )));
}

/// Executa `cmd` e entrega a saída aos pedaços, até `cap` bytes ou o pedido ser
/// cancelado. `false` se o programa não pôde rodar ou terminou com erro.
pub(super) fn feed(mut cmd: Command, sink: &Sink, cap: usize, mut each: impl FnMut(&[u8])) -> bool {
    let Ok(mut child) = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else {
        return false;
    };
    let mut stdout = child.stdout.take().expect("stdout foi redirecionado");
    let (tx, rx) = channel();
    let reader = std::thread::spawn(move || {
        let mut buf = vec![0; 64 * 1024];
        while let Ok(n @ 1..) = stdout.read(&mut buf) {
            if tx.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });

    let mut total = 0;
    let mut stopped = true;
    while !sink.cancelled() && total < cap {
        match rx.recv_timeout(Duration::from_millis(30)) {
            Ok(chunk) => {
                total += chunk.len();
                each(&chunk);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                stopped = false;
                break;
            }
        }
    }
    if stopped {
        let _ = child.kill();
    }
    let status = child.wait();
    drop(rx);
    let _ = reader.join();
    stopped || status.is_ok_and(|s| s.success())
}

/// Envia as páginas conforme chegam. `false` se nada de útil foi extraído.
fn run(cmd: Command, sink: &Sink) -> bool {
    let mut pending = Vec::new();
    let (mut page, mut useful) = (0, false);
    // Páginas vazias iniciais ficam retidas até surgir algum texto.
    let mut held = Vec::new();
    let mut emit = |bytes: &[u8], page: usize| {
        let text = String::from_utf8_lossy(bytes);
        held.push(Line::styled(format!("--- {} ---", tr!("page {}", page)), dim()));
        held.extend(text.trim_matches('\n').lines().map(|l| Line::plain(sanitize(l.trim_end()))));
        held.push(Line::default());
        useful |= !text.trim().is_empty();
        if useful {
            sink.send(Msg::Append(std::mem::take(&mut held)));
        }
    };
    feed(cmd, sink, READ_CAP, |chunk| {
        pending.extend_from_slice(chunk);
        while let Some(i) = pending.iter().position(|&b| b == b'\x0c') {
            page += 1;
            emit(&pending[..i], page);
            pending.drain(..=i);
        }
    });
    if !pending.iter().all(u8::is_ascii_whitespace) {
        emit(&pending, page + 1);
    }
    useful || sink.cancelled()
}

/// Limita recursos do processo filho e devolve a saída reservada aos dados.
pub(super) fn child_output() -> Option<std::fs::File> {
    use std::os::fd::FromRawFd;
    // SAFETY: chamadas libc simples, antes de criar qualquer outra thread.
    unsafe {
        let lim = libc::rlimit { rlim_cur: 2 << 30, rlim_max: 2 << 30 };
        libc::setrlimit(libc::RLIMIT_AS, &lim);
        libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
        // A biblioteca imprime avisos em stdout; desvia para /dev/null.
        let fd = libc::dup(1);
        let null = libc::open(c"/dev/null".as_ptr(), libc::O_WRONLY);
        if fd < 0 || null < 0 || libc::dup2(null, 1) < 0 {
            return None;
        }
        Some(std::fs::File::from_raw_fd(fd))
    }
}

fn load(path: &Path) -> Option<pdf_extract::Document> {
    let mut doc = pdf_extract::Document::load(path).ok()?;
    if doc.is_encrypted() {
        doc.decrypt("").ok()?;
    }
    Some(doc)
}

/// Executa com pilha grande: PDFs podem ter estruturas muito aninhadas.
pub(super) fn run_child(work: impl FnOnce() -> Option<()> + Send + 'static) -> ExitCode {
    let thread = std::thread::Builder::new().stack_size(64 << 20).spawn(work);
    match thread.map(|t| t.join()) {
        Ok(Ok(Some(()))) => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}

/// Lado do processo filho: escreve `campo\tvalor` por linha.
pub fn info_child(path: &Path) -> ExitCode {
    let Some(mut out) = child_output() else { return ExitCode::FAILURE };
    let path = path.to_owned();
    run_child(move || {
        let doc = load(&path)?;
        let pages = doc.get_pages().len();
        if pages == 0 {
            return None;
        }
        let mut text = format!("{}\t{pages}\n{}\t{}\n", tr!("Pages"), tr!("PDF version"), doc.version);
        let info = doc.trailer.get(b"Info").and_then(|o| doc.dereference(o)).and_then(|(_, o)| o.as_dict());
        if let Ok(info) = info {
            for (key, label) in [
                ("Title", tr!("Title")),
                ("Author", tr!("Author")),
                ("Subject", tr!("Subject")),
                ("Keywords", tr!("Keywords")),
                ("Creator", tr!("Created with")),
                ("Producer", tr!("Produced by")),
                ("CreationDate", tr!("PDF date")),
            ] {
                let value = info.get(key.as_bytes()).and_then(|o| doc.dereference(o)).and_then(|(_, o)| o.as_str());
                let Ok(raw) = value else { continue };
                let mut v: String = super::decode(raw.to_vec()).0.chars().take(300).collect();
                if key == "CreationDate" {
                    v = pdf_date(&v);
                }
                let v = v.split_whitespace().collect::<Vec<_>>().join(" ");
                if !v.is_empty() {
                    text.push_str(&format!("{label}\t{v}\n"));
                }
            }
        }
        out.write_all(text.as_bytes()).ok()
    })
}

/// `D:AAAAMMDDHHmm...` para `DD/MM/AAAA HH:mm`.
fn pdf_date(s: &str) -> String {
    let d = s.trim_start_matches("D:");
    match (d.get(0..4), d.get(4..6), d.get(6..8)) {
        (Some(y), Some(m), Some(day)) => {
            let time = d.get(8..12).filter(|t| t.bytes().all(|b| b.is_ascii_digit()));
            let time = time.map_or(String::new(), |t| format!(" {}:{}", &t[..2], &t[2..]));
            format!("{}{time}", crate::i18n::date(y, m, day))
        }
        _ => s.to_string(),
    }
}

/// Lado do processo filho: escreve as páginas em stdout, separadas por \f.
pub fn extract_child(path: &Path) -> ExitCode {
    let Some(mut out) = child_output() else { return ExitCode::FAILURE };
    let path = path.to_owned();
    run_child(move || {
        let doc = load(&path)?;
        for &n in doc.get_pages().keys() {
            let mut text = String::new();
            // Uma página com defeito não impede as demais.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut dev = pdf_extract::PlainTextOutput::new(&mut text);
                let _ = pdf_extract::output_doc_page(&doc, &mut dev, n);
            }));
            text = text.replace('\x0c', "\n");
            text.push('\x0c');
            out.write_all(text.as_bytes()).ok()?;
        }
        Some(())
    })
}
