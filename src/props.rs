//! Propriedades de um arquivo ou pasta.
//!
//! Os metadados aparecem na hora; o que exige ler o conteúdo (linhas, páginas,
//! tamanho total de pastas) chega depois, de uma thread cancelável.

use crate::doc::sanitize;
use crate::files::{human_size, local_time, mode_string};
use crate::preview::{self, READ_CAP};
use std::fs;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, UNIX_EPOCH};

type Field = (String, String);

pub struct Props {
    pub fields: Vec<Field>,
    pub loading: bool,
    rx: Receiver<Vec<Field>>,
    cancel: Arc<AtomicBool>,
}

impl Drop for Props {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Props {
    pub fn open(path: PathBuf) -> Self {
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();
        let fields = basic(&path);
        let flag = cancel.clone();
        let spawned = std::thread::Builder::new().name("propriedades".into()).spawn(move || {
            let _ = tx.send(details(&path, &flag));
        });
        Props { fields, loading: spawned.is_ok(), rx, cancel }
    }

    pub fn poll(&mut self) -> bool {
        if !self.loading {
            return false;
        }
        match self.rx.try_recv() {
            Ok(more) => self.fields.extend(more),
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => {}
        }
        self.loading = false;
        true
    }
}

fn field(k: &str, v: impl Into<String>) -> Field {
    (k.into(), v.into())
}

fn basic(path: &Path) -> Vec<Field> {
    let name = path.file_name().unwrap_or(path.as_os_str());
    let mut f = vec![field(tr!("Name"), sanitize(&name.to_string_lossy()))];
    if let Some(dir) = path.parent() {
        f.push(field(tr!("Folder"), sanitize(&dir.to_string_lossy())));
    }
    let link = fs::read_link(path).ok();
    if let Some(t) = &link {
        f.push(field(tr!("Link to"), sanitize(&t.to_string_lossy())));
    }
    let meta = match fs::metadata(path) {
        Ok(m) => m,
        Err(_) if link.is_some() => {
            f.push(field(tr!("Type"), tr!("Broken link")));
            return f;
        }
        Err(e) => {
            f.push(field(tr!("Error"), e.to_string()));
            return f;
        }
    };
    f.push(field(tr!("Type"), kind(path, &meta)));
    if meta.is_file() {
        f.push(field(tr!("Size"), exact_size(meta.len())));
    }
    f.push(field(tr!("Permissions"), format!("{} ({:04o})", mode_string(&meta), meta.mode() & 0o7777)));
    f.push(field(tr!("Owner"), id_name("/etc/passwd", meta.uid())));
    f.push(field(tr!("Group"), id_name("/etc/group", meta.gid())));
    let created = meta.created().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok());
    if let Some(d) = created {
        f.push(field(tr!("Created"), local_time(d.as_secs() as i64)));
    }
    f.push(field(tr!("Modified"), local_time(meta.mtime())));
    f.push(field(tr!("Accessed"), local_time(meta.atime())));
    f
}

fn exact_size(n: u64) -> String {
    if n < 1024 { trn!(n, "{} byte", "{} bytes") } else { tr!("{} ({} bytes)", human_size(n), thousands(n)) }
}

fn thousands(n: u64) -> String {
    let s = n.to_string();
    let sep = crate::i18n::thousands_separator();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(sep);
        }
        out.push(c);
    }
    out
}

/// Nome do usuário/grupo; sem correspondência local, mostra o número.
pub fn id_name(db: &str, id: u32) -> String {
    let id = id.to_string();
    fs::read(db)
        .ok()
        .and_then(|b| {
            String::from_utf8_lossy(&b).lines().find_map(|l| {
                let mut p = l.split(':');
                let name = p.next()?;
                (p.nth(1)? == id).then(|| format!("{} ({id})", sanitize(name)))
            })
        })
        .unwrap_or(id)
}

fn kind(path: &Path, meta: &fs::Metadata) -> String {
    if meta.is_dir() {
        return tr!("Folder").into();
    }
    if !meta.is_file() {
        return tr!("Special file").into();
    }
    let ext = path.extension().map(|e| sanitize(&e.to_string_lossy()).to_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "" => tr!("File").into(),
        "pdf" => tr!("PDF document").into(),
        "md" | "markdown" => tr!("Markdown document").into(),
        "txt" => tr!("Text document").into(),
        "json" => tr!("JSON data").into(),
        "yaml" | "yml" => tr!("YAML data").into(),
        e => tr!(".{} file", e),
    }
}

fn details(path: &Path, cancel: &AtomicBool) -> Vec<Field> {
    let Ok(meta) = fs::metadata(path) else { return vec![] };
    if meta.is_dir() {
        return folder(path, meta.dev(), cancel);
    }
    if !meta.is_file() {
        return vec![];
    }
    let mut data = Vec::new();
    let read = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .and_then(|f| f.take(READ_CAP as u64 + 1).read_to_end(&mut data));
    if read.is_err() {
        return vec![field(tr!("Contents"), tr!("no read access"))];
    }
    if preview::is_pdf(path, &data) {
        return pdf(path, cancel);
    }
    if data.is_empty() || preview::is_binary(&data) {
        return vec![];
    }
    let partial = data.len() > READ_CAP;
    data.truncate(READ_CAP);
    let (text, encoding) = preview::decode(data);
    let mut f = vec![field(tr!("Encoding"), if encoding.is_empty() { "UTF-8" } else { encoding })];
    let more = if partial { format!(" ({})", tr!("in the first 4 MB")) } else { String::new() };
    for (k, n) in [
        (tr!("Lines"), text.lines().count()),
        (tr!("Words"), text.split_whitespace().count()),
        (tr!("Characters"), text.chars().count()),
    ] {
        f.push(field(k, thousands(n as u64) + &more));
    }
    f
}

/// Soma o conteúdo sem seguir links nem entrar em outros sistemas de arquivos.
fn folder(root: &Path, dev: u64, cancel: &AtomicBool) -> Vec<Field> {
    let (mut files, mut dirs, mut bytes, mut denied) = (0u64, 0u64, 0u64, false);
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = fs::read_dir(&d) else {
            denied = true;
            continue;
        };
        for e in entries.flatten() {
            if cancel.load(Ordering::Relaxed) {
                return vec![];
            }
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                dirs += 1;
                if m.dev() == dev {
                    stack.push(e.path());
                }
            } else {
                files += 1;
                bytes += if m.is_file() { m.len() } else { 0 };
            }
        }
    }
    let mut f = vec![
        field(tr!("Contents"), tr!("{} files, {} folders", thousands(files), thousands(dirs))),
        field(tr!("Size"), exact_size(bytes)),
    ];
    if denied {
        f.push(field(tr!("Notice"), tr!("some folders could not be read")));
    }
    f
}

/// Lê os dados do PDF em processo separado, pelo mesmo motivo do preview.
fn pdf(path: &Path, cancel: &AtomicBool) -> Vec<Field> {
    let fail = || vec![field("PDF", tr!("could not be read (protected or damaged)"))];
    let Ok(exe) = std::env::current_exe() else { return fail() };
    let child = Command::new(exe)
        .arg(preview::INFO_FLAG)
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else { return fail() };
    // A saída é pequena (valores limitados), então cabe no pipe sem bloquear.
    let ok = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if !cancel.load(Ordering::Relaxed) => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return vec![];
            }
        }
    };
    let mut out = String::new();
    if let Some(mut s) = child.stdout.take() {
        let _ = s.read_to_string(&mut out);
    }
    if !ok {
        return fail();
    }
    out.lines().filter_map(|l| l.split_once('\t')).map(|(k, v)| field(k, sanitize(v))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_and_folder_details() {
        let d = std::env::temp_dir().join(format!("monknux-props-{}", std::process::id()));
        fs::create_dir_all(d.join("sub")).unwrap();
        fs::write(d.join("a.txt"), "olá mundo\nfim\n").unwrap();
        fs::write(d.join("sub/b"), vec![0; 2000]).unwrap();
        let get = |f: &[Field], k: &str| f.iter().find(|x| x.0 == k).map(|x| x.1.clone()).unwrap_or_default();
        let off = AtomicBool::new(false);
        let t = details(&d.join("a.txt"), &off);
        assert_eq!(
            (get(&t, "Linhas"), get(&t, "Palavras"), get(&t, "Caracteres")),
            ("2".into(), "3".into(), "14".into())
        );
        let t = details(&d, &off);
        assert_eq!(get(&t, "Conteúdo"), "2 arquivos, 1 pastas");
        assert_eq!(get(&t, "Tamanho"), "2.0K (2.015 bytes)");
        let b = basic(&d.join("a.txt"));
        assert_eq!((get(&b, "Nome"), get(&b, "Tamanho")), ("a.txt".into(), "15 bytes".into()));
        assert!(!get(&b, "Dono").is_empty());
        std::os::unix::fs::symlink("nada", d.join("l")).unwrap();
        assert_eq!(get(&basic(&d.join("l")), "Tipo"), "Link quebrado");
        fs::remove_dir_all(&d).unwrap();
    }
}
