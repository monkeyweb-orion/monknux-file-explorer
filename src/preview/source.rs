//! Acesso aleatório ao texto de arquivos grandes ou compactados.
//!
//! Só uma janela do arquivo fica na memória. Um compactado é descompactado aos
//! poucos, conforme a leitura avança, para um arquivo temporário sem nome.

use crate::archive::{self, Codec};
use crate::doc::{find_ci, fold};
use crate::files::{Stamp, stamp};
use crate::search::find_ascii;
use memchr::memchr_iter;
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

/// Bytes carregados por vez em arquivos grandes.
pub const WINDOW: u64 = 2 << 20;
const STEP: u64 = 1 << 20;
/// Limite do arquivo temporário de um compactado.
const SPOOL_CAP: u64 = 4 << 30;

/// Ponto do arquivo que se quer ver.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum At {
    #[default]
    Start,
    End,
    Offset(u64),
    Line(u64),
    Find {
        needle: String,
        from: u64,
        forward: bool,
    },
}

pub struct Source {
    pub path: PathBuf,
    stamp: Stamp,
    file: File,
    decoder: Option<Box<dyn Read + Send>>,
    pub codec: Option<Codec>,
    pub len: u64,
    /// Quanto o arquivo temporário pode crescer.
    cap: u64,
    /// `len` já é o tamanho total.
    pub complete: bool,
    /// A descompressão parou antes do fim, por erro ou falta de espaço.
    pub damaged: bool,
}

impl Source {
    pub fn open(path: &Path) -> io::Result<Source> {
        let version = stamp(path);
        // O_NONBLOCK: alguns arquivos de /proc e /sys bloqueariam a leitura.
        let file = OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(path)?;
        let mut head = [0; 8];
        let n = file.read_at(&mut head, 0)?;
        let codec = archive::codec(&head[..n]);
        let mut s = Source {
            path: path.into(),
            stamp: version,
            len: file.metadata()?.len(),
            file,
            decoder: None,
            codec,
            cap: 0,
            complete: true,
            damaged: false,
        };
        if let Some(c) = codec {
            let raw = std::mem::replace(&mut s.file, temp()?);
            s.cap = SPOOL_CAP.min(free_space(&s.file) / 2);
            s.decoder = Some(archive::decoder(c, raw));
            s.len = 0;
            s.complete = false;
        }
        Ok(s)
    }

    /// Ainda serve para `path`? Só compactados valem a pena reaproveitar.
    pub fn reusable(&self, path: &Path) -> bool {
        self.codec.is_some() && self.path == path && self.stamp.is_some() && self.stamp == stamp(path)
    }

    /// Descompacta até haver `until` bytes. Pode ser interrompido e retomado.
    pub fn pump(&mut self, until: u64, stop: &dyn Fn() -> bool) {
        let Some(d) = &mut self.decoder else { return };
        let mut buf = vec![0; 256 * 1024];
        while !self.complete && self.len < until && !stop() {
            let r = match d.read(&mut buf) {
                Ok(0) => {
                    self.complete = true;
                    break;
                }
                Ok(n) if self.len + n as u64 <= self.cap => {
                    self.file.write_all_at(&buf[..n], self.len).map(|()| self.len += n as u64)
                }
                Ok(_) => Err(io::Error::other("limite")),
                Err(e) => Err(e),
            };
            if r.is_err() {
                self.complete = true;
                self.damaged = true;
            }
        }
        if self.complete {
            self.decoder = None;
        }
    }

    pub fn read(&self, at: u64, n: u64) -> io::Result<Vec<u8>> {
        let mut v = vec![0; n as usize];
        let mut got = 0;
        while got < v.len() {
            match self.file.read_at(&mut v[got..], at + got as u64) {
                Ok(0) => break,
                Ok(k) => got += k,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(_) if got > 0 => break,
                Err(e) => return Err(e),
            }
        }
        v.truncate(got);
        Ok(v)
    }

    /// Quebras de linha em `from..to`; `None` se foi interrompido.
    pub fn count_lines(&self, from: u64, to: u64, stop: &dyn Fn() -> bool) -> Option<u64> {
        let (mut pos, mut n) = (from, 0);
        while pos < to {
            if stop() {
                return None;
            }
            let b = self.read(pos, STEP.min(to - pos)).ok()?;
            if b.is_empty() {
                break;
            }
            n += memchr_iter(b'\n', &b).count() as u64;
            pos += b.len() as u64;
        }
        Some(n)
    }

    /// Posição onde começa a linha `n` (a partir de 0), ou a última.
    pub fn line_offset(&mut self, n: u64, stop: &dyn Fn() -> bool) -> Option<u64> {
        let (mut pos, mut seen, mut last) = (0, 0, 0);
        while seen < n {
            if stop() {
                return None;
            }
            self.pump(pos + STEP, stop);
            let b = self.read(pos, STEP).ok()?;
            if b.is_empty() {
                return Some(last);
            }
            for i in memchr_iter(b'\n', &b) {
                seen += 1;
                last = pos + i as u64 + 1;
                if seen == n {
                    break;
                }
            }
            pos += b.len() as u64;
        }
        Some(last)
    }

    /// Próxima ocorrência a partir de `from`, dando a volta no arquivo.
    pub fn find(&mut self, needle: &str, from: u64, forward: bool, stop: &dyn Fn() -> bool) -> Option<u64> {
        let overlap = needle.len() as u64 * 4;
        if forward {
            let mut pos = from;
            let mut wrapped = false;
            while !stop() {
                self.pump(pos + STEP + overlap, stop);
                if pos >= self.len || (wrapped && pos >= from) {
                    if wrapped || from == 0 {
                        return None;
                    }
                    (wrapped, pos) = (true, 0);
                    continue;
                }
                let b = self.read(pos, STEP + overlap).ok()?;
                if let Some(i) = first_in(&b, needle) {
                    return Some(pos + i as u64);
                }
                pos += STEP;
            }
            return None;
        }
        self.pump(u64::MAX, stop);
        for (low, high) in [(0, from.min(self.len)), (from.min(self.len), self.len)] {
            let mut end = high;
            while end > low {
                if stop() {
                    return None;
                }
                let start = end.saturating_sub(STEP).max(low);
                // A sobra só completa termos que começam antes de `end`.
                let b = self.read(start, (end - start + overlap).min(high - start)).ok()?;
                let mut last = None;
                let mut at = 0;
                while let Some(i) = b.get(at..).and_then(|t| first_in(t, needle)) {
                    if (at + i) as u64 >= end - start {
                        break;
                    }
                    last = Some(at + i);
                    at += i + 1;
                }
                if let Some(i) = last {
                    return Some(start + i as u64);
                }
                end = start;
            }
        }
        None
    }
}

/// Primeira ocorrência, sem diferenciar maiúsculas, em bytes do arquivo.
fn first_in(b: &[u8], needle: &str) -> Option<usize> {
    if needle.is_ascii() {
        return find_ascii(b, needle.to_ascii_lowercase().as_bytes(), 0);
    }
    // O bloco pode começar no meio de um caractere.
    let skip = b.iter().take(3).take_while(|&&c| c & 0xc0 == 0x80).count();
    let (text, encoding) = super::decode(b[skip..].to_vec());
    let at = find_ci(&text, &fold(needle), 0)?.0;
    // Em Latin-1 cada caractere é um byte do arquivo.
    Some(skip + if encoding.is_empty() { at } else { text[..at].chars().count() })
}

fn free_space(f: &File) -> u64 {
    use std::os::fd::AsRawFd;
    // SAFETY: descritor válido e struct C que aceita zeros.
    unsafe {
        let mut st: libc::statvfs = std::mem::zeroed();
        if libc::fstatvfs(f.as_raw_fd(), &mut st) != 0 {
            return u64::MAX;
        }
        #[allow(clippy::unnecessary_cast)]
        (st.f_bavail as u64).saturating_mul(st.f_frsize as u64)
    }
}

/// Arquivo temporário que some sozinho, mesmo se o programa for encerrado.
fn temp() -> io::Result<File> {
    // /var/tmp fica em disco; /tmp costuma ocupar memória.
    let custom = std::env::var_os("TMPDIR").map(PathBuf::from);
    let dirs = custom.into_iter().chain(["/var/tmp".into(), "/tmp".into()]);
    let mut last = io::Error::other(tr!("no temporary folder"));
    for d in dirs {
        match temp_in(&d) {
            Ok(f) => return Ok(f),
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn temp_in(dir: &Path) -> io::Result<File> {
    let mut o = OpenOptions::new();
    o.read(true).write(true).mode(0o600);
    if let Ok(f) = o.clone().custom_flags(libc::O_TMPFILE).open(dir) {
        return Ok(f);
    }
    for n in 0..100 {
        let p = dir.join(format!(".monknux-{}-{n}", std::process::id()));
        match o.clone().create_new(true).open(&p) {
            Ok(f) => {
                std::fs::remove_file(&p)?;
                return Ok(f);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other(tr!("no temporary file")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seek_and_find_in_plain_and_compressed() {
        let d = std::env::temp_dir().join(format!("monknux-source-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let mut text = String::new();
        for i in 0..200_000 {
            text.push_str(&format!("linha {i} {}\n", if i % 70_000 == 5 { "AGULHA ação" } else { "palha" }));
        }
        let plain = d.join("a.log");
        std::fs::write(&plain, &text).unwrap();
        let gz = d.join("a.log.gz");
        archive::compress(&plain, &gz, &Default::default(), &mut false).unwrap();
        let go = || false;
        let hits: Vec<u64> = text.match_indices("AGULHA").map(|m| m.0 as u64).collect();
        assert_eq!(hits.len(), 3);
        for path in [&plain, &gz] {
            let mut s = Source::open(path).unwrap();
            assert_eq!(s.find("agulha", 0, true, &go), Some(hits[0]));
            assert!(path == &plain || s.len < text.len() as u64, "só descompacta o necessário");
            assert_eq!(s.find("agulha", hits[0] + 1, true, &go), Some(hits[1]));
            assert_eq!(s.find("AÇÃO", hits[1], true, &go), Some(hits[1] + 7));
            assert_eq!(s.find("agulha", hits[2] + 1, true, &go), Some(hits[0]), "dá a volta");
            assert_eq!(s.find("agulha", hits[1], false, &go), Some(hits[0]));
            assert_eq!(s.find("agulha", hits[0], false, &go), Some(hits[2]), "dá a volta para trás");
            assert_eq!(s.find("inexistente", 10, true, &go), None);
            assert_eq!(s.find("inexistente", 10, false, &go), None);
            assert_eq!(s.len, text.len() as u64);
            let at = s.line_offset(150_000, &go).unwrap();
            assert!(text[at as usize..].starts_with("linha 150000 "));
            assert_eq!(s.count_lines(0, at, &go), Some(150_000));
        }
        // Compactado cortado ao meio mostra o que deu para ler.
        let cut = std::fs::read(&gz).unwrap();
        std::fs::write(&gz, &cut[..cut.len() / 2]).unwrap();
        let mut s = Source::open(&gz).unwrap();
        s.pump(u64::MAX, &go);
        assert!(s.damaged && s.len > 0);
    }
}
