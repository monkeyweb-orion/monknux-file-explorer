//! Listagem de diretórios e metadados.

use crate::doc::sanitize;
use std::cmp::Ordering;
use std::ffi::OsString;
use std::fs::{self, Metadata};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::Path;
use std::time::SystemTime;

/// Identifica a versão de um arquivo: tamanho e data de modificação.
pub type Stamp = Option<(u64, SystemTime)>;

pub fn stamp(p: &Path) -> Stamp {
    let m = fs::metadata(p).ok()?;
    Some((m.len(), m.modified().ok()?))
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: OsString,
    /// Nome seguro para exibir (sem caracteres de controle).
    pub label: String,
    pub is_dir: bool,
    pub is_link: bool,
    /// Carregado sob demanda: só as linhas visíveis pagam um `stat`.
    pub meta: Option<Option<Metadata>>,
    key: String,
}

impl Entry {
    /// Item que representa a própria pasta, para o topo da árvore.
    pub fn root(path: &Path) -> Entry {
        let name = path.file_name().unwrap_or_default().to_owned();
        let label = if name.is_empty() { "/".into() } else { sanitize(&name.to_string_lossy()) };
        Entry { name, key: label.to_lowercase(), label, is_dir: true, is_link: false, meta: None }
    }

    pub fn meta(&mut self, dir: &Path) -> Option<&Metadata> {
        let name = &self.name;
        self.meta.get_or_insert_with(|| fs::metadata(dir.join(name)).ok()).as_ref()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Sort {
    Name,
    Size,
    Date,
}

impl Sort {
    pub fn next(self) -> Self {
        match self {
            Sort::Name => Sort::Size,
            Sort::Size => Sort::Date,
            Sort::Date => Sort::Name,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Sort::Name => tr!("name"),
            Sort::Size => tr!("size"),
            Sort::Date => tr!("date"),
        }
    }
}

pub fn list(dir: &Path, hidden: bool, sort: Sort) -> io::Result<Vec<Entry>> {
    let mut v = Vec::new();
    for e in fs::read_dir(dir)?.flatten() {
        let name = e.file_name();
        if !hidden && name.as_bytes().starts_with(b".") {
            continue;
        }
        let Ok(ft) = e.file_type() else { continue };
        let is_link = ft.is_symlink();
        let is_dir = ft.is_dir() || (is_link && e.path().is_dir());
        let label = sanitize(&name.to_string_lossy());
        let key = label.to_lowercase();
        v.push(Entry { name, label, is_dir, is_link, meta: None, key });
    }
    if sort != Sort::Name {
        for e in &mut v {
            e.meta(dir);
        }
    }
    let stat = |e: &Entry| {
        e.meta.as_ref().and_then(|m| m.as_ref()).map_or((0, 0, 0), |m| (m.len(), m.mtime(), m.mtime_nsec()))
    };
    v.sort_unstable_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| match sort {
                Sort::Name => Ordering::Equal,
                Sort::Size if a.is_dir => Ordering::Equal,
                Sort::Size => stat(b).0.cmp(&stat(a).0),
                Sort::Date => (stat(b).1, stat(b).2).cmp(&(stat(a).1, stat(a).2)),
            })
            .then_with(|| natural(&a.key, &b.key))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(v)
}

/// Ordem natural: "cap2" vem antes de "cap10".
fn natural(a: &str, b: &str) -> Ordering {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i].is_ascii_digit() && b[j].is_ascii_digit() {
            let run = |s: &[u8], mut p: usize| {
                while p < s.len() && s[p] == b'0' {
                    p += 1;
                }
                let start = p;
                while p < s.len() && s[p].is_ascii_digit() {
                    p += 1;
                }
                (start, p)
            };
            let ((s1, e1), (s2, e2)) = (run(a, i), run(b, j));
            let o = (e1 - s1).cmp(&(e2 - s2)).then_with(|| a[s1..e1].cmp(&b[s2..e2]));
            if o != Ordering::Equal {
                return o;
            }
            (i, j) = (e1, e2);
        } else {
            if a[i] != b[j] {
                return a[i].cmp(&b[j]);
            }
            i += 1;
            j += 1;
        }
    }
    (a.len() - i).cmp(&(b.len() - j))
}

pub fn human_size(n: u64) -> String {
    if n < 1024 {
        return format!("{n}B");
    }
    let mut v = n as f64;
    let mut unit = 0;
    while v >= 1023.95 && unit < 6 {
        v /= 1024.0;
        unit += 1;
    }
    format!("{v:.1}{}", ['B', 'K', 'M', 'G', 'T', 'P', 'E'][unit])
}

pub fn mode_string(m: &Metadata) -> String {
    let ft = m.file_type();
    let kind = if ft.is_dir() {
        'd'
    } else if ft.is_fifo() {
        'p'
    } else if ft.is_socket() {
        's'
    } else if ft.is_block_device() {
        'b'
    } else if ft.is_char_device() {
        'c'
    } else {
        '-'
    };
    format!("{kind}{}", rwx(m.mode()))
}

pub fn rwx(mode: u32) -> String {
    "rwxrwxrwx".chars().enumerate().map(|(i, c)| if mode & (0o400 >> i) != 0 { c } else { '-' }).collect()
}

fn local(secs: i64) -> Option<libc::tm> {
    let t = secs as _;
    // SAFETY: `tm` é um struct C simples e ambos os ponteiros são válidos.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() { None } else { Some(tm) }
    }
}

/// Data e hora atuais em ISO 8601, como pede o formato da lixeira.
pub fn local_iso() -> String {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    local(now as i64).map_or(String::new(), |t| {
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            i64::from(t.tm_year) + 1900,
            t.tm_mon + 1,
            t.tm_mday,
            t.tm_hour,
            t.tm_min,
            t.tm_sec
        )
    })
}

/// Data local em partes: ano, mês, dia, hora, minuto e segundo.
pub fn local_parts(secs: i64) -> Option<(u16, u8, u8, u8, u8, u8)> {
    let t = local(secs)?;
    let year = u16::try_from(t.tm_year + 1900).ok()?;
    Some((year, t.tm_mon as u8 + 1, t.tm_mday as u8, t.tm_hour as u8, t.tm_min as u8, t.tm_sec.min(59) as u8))
}

pub fn from_local(y: u16, mo: u8, d: u8, h: u8, mi: u8, s: u8) -> Option<SystemTime> {
    // SAFETY: `tm` é um struct C simples, válido quando zerado.
    let secs = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        tm.tm_year = i32::from(y) - 1900;
        tm.tm_mon = i32::from(mo) - 1;
        (tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec) = (d.into(), h.into(), mi.into(), s.into());
        tm.tm_isdst = -1;
        libc::mktime(&mut tm)
    };
    SystemTime::UNIX_EPOCH.checked_add(std::time::Duration::from_secs(u64::try_from(secs).ok()?))
}

pub fn local_time(secs: i64) -> String {
    let Some(tm) = local(secs) else { return String::from("?") };
    let date =
        crate::i18n::date(i64::from(tm.tm_year) + 1900, format!("{:02}", tm.tm_mon + 1), format!("{:02}", tm.tm_mday));
    format!("{date} {:02}:{:02}", tm.tm_hour, tm.tm_min)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order() {
        let mut v = vec!["cap10", "cap2", "cap02b", "a", "cap"];
        v.sort_by(|a, b| natural(a, b));
        assert_eq!(v, ["a", "cap", "cap2", "cap02b", "cap10"]);
    }

    #[test]
    fn sizes() {
        assert_eq!(human_size(1023), "1023B");
        assert_eq!(human_size(1536), "1.5K");
        assert_eq!(human_size(1024 * 1024 - 1), "1.0M");
    }
}
