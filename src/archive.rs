//! Arquivos compactados: descompressão, lista do conteúdo, compactar e extrair.

use crate::doc::sanitize;
use crate::ops::{Progress, label};
use flate2::write::GzEncoder;
use std::ffi::OsStr;
use std::fs::{self, File, FileTimes, OpenOptions, Permissions};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use zip::result::ZipError;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Codec {
    Gz,
    Bz2,
    Xz,
    Zst,
}

const SUFFIXES: &[&str] = &[
    ".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst", ".tgz", ".tbz2", ".txz", ".zip", ".tar", ".gz", ".bz2", ".xz", ".zst",
];

/// Nome sem a extensão de compactação; `None` se não for um compactado.
pub fn stem(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_string_lossy().into_owned();
    let lower = name.to_ascii_lowercase();
    let ext = SUFFIXES.iter().find(|e| lower.ends_with(**e) && lower.len() > e.len())?;
    Some(name[..name.len() - ext.len()].to_string())
}

pub fn codec(head: &[u8]) -> Option<Codec> {
    match head {
        [0x1f, 0x8b, 8, ..] => Some(Codec::Gz),
        [b'B', b'Z', b'h', b'1'..=b'9', 0x31, 0x41, ..] => Some(Codec::Bz2),
        [0xfd, b'7', b'z', b'X', b'Z', 0, ..] => Some(Codec::Xz),
        [0x28, 0xb5, 0x2f, 0xfd, ..] => Some(Codec::Zst),
        _ => None,
    }
}

pub fn is_zip(head: &[u8]) -> bool {
    head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06")
}

pub fn is_tar(head: &[u8]) -> bool {
    head.get(257..262) == Some(b"ustar")
}

pub fn decoder(codec: Codec, f: impl Read + Send + 'static) -> Box<dyn Read + Send> {
    let f = BufReader::with_capacity(256 * 1024, f);
    match codec {
        Codec::Gz => Box::new(flate2::bufread::MultiGzDecoder::new(f)),
        Codec::Bz2 => Box::new(bzip2::bufread::MultiBzDecoder::new(f)),
        Codec::Xz => Box::new(lzma_rust2::XzReader::new_mem_limit(f, true, 512 * 1024)),
        Codec::Zst => Box::new(Zst { source: Some(f), frame: None }),
    }
}

type Source = BufReader<Box<dyn Read + Send>>;

/// Junta os quadros de um `.zst`, que o decodificador lê um por vez.
struct Zst<R: Read> {
    source: Option<R>,
    frame: Option<Box<ruzstd::decoding::StreamingDecoder<R, ruzstd::decoding::FrameDecoder>>>,
}

impl<R: io::BufRead> Read for Zst<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            if let Some(f) = &mut self.frame {
                let n = f.read(buf)?;
                if n > 0 {
                    return Ok(n);
                }
                self.source = self.frame.take().map(|f| f.into_inner());
            }
            let Some(mut s) = self.source.take() else { return Ok(0) };
            if s.fill_buf()?.is_empty() {
                return Ok(0);
            }
            let d = ruzstd::decoding::StreamingDecoder::new(s).map_err(io::Error::other)?;
            self.frame = Some(Box::new(d));
        }
    }
}

/// Abre um `.tar`, compactado ou não, contando o progresso pelo que foi lido.
fn open_tar(path: &Path, p: Option<std::sync::Arc<Progress>>) -> io::Result<Option<tar::Archive<Source>>> {
    let mut f = File::open(path)?;
    let head = head(&mut f, 16)?;
    let f = Counted { inner: f, progress: p };
    let reader: Box<dyn Read + Send> = match codec(&head) {
        Some(c) => decoder(c, f),
        None => Box::new(f),
    };
    let mut reader = BufReader::with_capacity(64 * 1024, reader);
    let is = is_tar(io::BufRead::fill_buf(&mut reader)?);
    Ok(is.then(|| tar::Archive::new(reader)))
}

struct Counted {
    inner: File,
    progress: Option<std::sync::Arc<Progress>>,
}

impl Read for Counted {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        if let Some(p) = &self.progress {
            p.check()?;
            p.add(n as u64);
        }
        Ok(n)
    }
}

fn head(f: &mut File, n: u64) -> io::Result<Vec<u8>> {
    let mut v = vec![];
    f.take(n).read_to_end(&mut v)?;
    f.seek(SeekFrom::Start(0))?;
    Ok(v)
}

fn zip_error(e: ZipError) -> io::Error {
    match e {
        ZipError::Io(e) => e,
        ZipError::UnsupportedArchive(m) if m == ZipError::PASSWORD_REQUIRED => {
            io::Error::other(tr!("the archive is password protected"))
        }
        ZipError::UnsupportedArchive(_) => io::Error::other(tr!("unsupported compression method")),
        e => io::Error::other(tr!("invalid archive ({})", e)),
    }
}

// ------------------------------------------------------------------- lista

pub struct Item {
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
    /// Data já formatada; vazia se desconhecida.
    pub date: String,
}

/// Percorre os itens até `each` devolver `false`.
pub fn list_zip(path: &Path, each: &mut dyn FnMut(Item) -> bool) -> io::Result<()> {
    let mut z = ZipArchive::new(BufReader::new(File::open(path)?)).map_err(zip_error)?;
    for i in 0..z.len() {
        let e = z.by_index_raw(i).map_err(zip_error)?;
        let date = e.last_modified().map_or(String::new(), |d| {
            format!("{:02}/{:02}/{} {:02}:{:02}", d.day(), d.month(), d.year(), d.hour(), d.minute())
        });
        let name = sanitize(&e.name().map_err(zip_error)?);
        if !each(Item { name, size: e.size(), is_dir: e.is_dir(), date }) {
            break;
        }
    }
    Ok(())
}

pub fn list_tar(path: &Path, each: &mut dyn FnMut(Item) -> bool) -> io::Result<()> {
    let Some(mut t) = open_tar(path, None)? else { return Err(io::Error::other(tr!("not a tar archive"))) };
    for e in t.entries()? {
        let e = e?;
        let h = e.header();
        let item = Item {
            name: sanitize(&e.path()?.to_string_lossy()),
            size: e.size(),
            is_dir: h.entry_type().is_dir(),
            date: h.mtime().map_or(String::new(), |t| crate::files::local_time(t as i64)),
        };
        if !each(item) {
            break;
        }
    }
    Ok(())
}

/// É um compactado que sabemos extrair? Olha o conteúdo, não o nome.
pub fn recognized(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let h = File::open(path).and_then(|mut f| head(&mut f, 512)).unwrap_or_default();
    is_zip(&h) || is_tar(&h) || codec(&h).is_some()
}

fn base(path: &Path) -> String {
    stem(path).unwrap_or_else(|| path.file_stem().unwrap_or_default().to_string_lossy().into_owned())
}

/// Destino sugerido para extrair: ao lado do arquivo, com nome ainda livre.
pub fn suggest(path: &Path) -> PathBuf {
    let name = base(path);
    let free = |p: &PathBuf| fs::symlink_metadata(p).is_err();
    let first = path.with_file_name(&name);
    if free(&first) {
        return first;
    }
    (2..1000).map(|n| path.with_file_name(format!("{name} ({n})"))).find(free).unwrap_or(first)
}

/// Interpreta o destino digitado. Uma pasta existente recebe uma nova dentro.
pub fn extract_target(from: &Path, text: &str, cwd: &Path) -> Result<PathBuf, String> {
    if text.trim().is_empty() {
        return Err(tr!("Type the destination").into());
    }
    let mut to = crate::ops::expand(text, cwd);
    if to.is_dir() {
        to.push(base(from));
    }
    if fs::symlink_metadata(&to).is_ok() {
        return Err(tr!("{} already exists", label(&to)));
    }
    match to.parent() {
        Some(p) if p.is_dir() => Ok(to),
        _ => Err(tr!("The destination folder does not exist").into()),
    }
}

// -------------------------------------------------------------- compactar

#[derive(Debug, Clone, Copy, PartialEq)]
enum Pack {
    Zip,
    Tar,
    TarGz,
    Gz,
}

fn pack(name: &OsStr) -> Option<Pack> {
    let n = name.to_string_lossy().to_ascii_lowercase();
    [(".tar.gz", Pack::TarGz), (".tgz", Pack::TarGz), (".zip", Pack::Zip), (".tar", Pack::Tar), (".gz", Pack::Gz)]
        .into_iter()
        .find(|(e, _)| n.ends_with(e) && n.len() > e.len())
        .map(|x| x.1)
}

/// Confere se o nome escolhido indica um formato que sabemos criar.
pub fn check_target(from: &Path, to: &Path) -> Result<(), String> {
    match pack(to.file_name().unwrap_or_default()) {
        None => Err(tr!("End the name with .zip, .tar.gz, .tar or .gz").into()),
        Some(Pack::Gz) if from.is_dir() => Err(tr!("A folder needs .zip or .tar.gz").into()),
        Some(_) => Ok(()),
    }
}

/// `created` avisa quem chama que `to` é nosso e pode ser limpo em caso de erro.
pub fn compress(from: &Path, to: &Path, p: &Progress, created: &mut bool) -> io::Result<()> {
    let name = from.file_name().ok_or_else(|| io::Error::other(tr!("this item cannot be compressed")))?;
    let format = pack(to.file_name().unwrap_or_default()).ok_or_else(|| io::Error::other(tr!("unknown format")))?;
    // Um original privado não pode virar um compactado que todos leem.
    let mode = fs::metadata(from).or_else(|_| fs::symlink_metadata(from))?.mode();
    let mode = mode & 0o666 | 0o600;
    let out = OpenOptions::new().write(true).read(true).create_new(true).mode(mode).open(to)?;
    *created = true;
    let mut out = BufWriter::with_capacity(256 * 1024, out);
    let level = flate2::Compression::default();
    match format {
        Pack::Gz => {
            let mut gz = GzEncoder::new(out, level);
            copy(&mut File::open(from)?, &mut gz, p)?;
            out = gz.finish()?;
        }
        Pack::Tar => out = write_tar(out, from, name, p)?,
        Pack::TarGz => out = write_tar(GzEncoder::new(out, level), from, name, p)?.finish()?,
        Pack::Zip => {
            let mut z = ZipWriter::new(out);
            add_zip(&mut z, from, &name.to_string_lossy(), p)?;
            out = z.finish().map_err(zip_error)?;
        }
    }
    out.flush()
}

fn write_tar<W: Write>(out: W, from: &Path, name: &OsStr, p: &Progress) -> io::Result<W> {
    let mut t = tar::Builder::new(out);
    t.follow_symlinks(false);
    add_tar(&mut t, from, Path::new(name), p)?;
    t.into_inner()
}

fn named(path: &Path, e: io::Error) -> io::Error {
    io::Error::other(format!("{}: {}", label(path), crate::ops::explain(&e)))
}

fn children(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut v = vec![];
    for e in fs::read_dir(dir).map_err(|e| named(dir, e))? {
        v.push(e?.path());
    }
    v.sort();
    Ok(v)
}

fn special(path: &Path) -> io::Error {
    io::Error::other(tr!("{}: special files cannot be compressed", label(path)))
}

fn add_tar<W: Write>(t: &mut tar::Builder<W>, path: &Path, rel: &Path, p: &Progress) -> io::Result<()> {
    p.check()?;
    let m = fs::symlink_metadata(path)?;
    let ft = m.file_type();
    let mut h = tar::Header::new_gnu();
    h.set_metadata(&m);
    if ft.is_dir() {
        h.set_size(0);
        t.append_data(&mut h, rel, io::empty())?;
        for c in children(path)? {
            add_tar(t, &c, &rel.join(c.file_name().unwrap_or_default()), p)?;
        }
    } else if ft.is_symlink() {
        h.set_size(0);
        t.append_link(&mut h, rel, fs::read_link(path)?)?;
    } else if ft.is_file() {
        let f = File::open(path).map_err(|e| named(path, e))?;
        // O tamanho já está no cabeçalho: um arquivo que cresce é cortado nele
        // e um que encolhe invalida a operação.
        let mut r = Exact { inner: f.take(m.len()), left: m.len(), progress: p };
        t.append_data(&mut h, rel, &mut r).map_err(|e| named(path, e))?;
    } else {
        return Err(special(path));
    }
    Ok(())
}

struct Exact<'a> {
    inner: io::Take<File>,
    left: u64,
    progress: &'a Progress,
}

impl Read for Exact<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.progress.check()?;
        let n = self.inner.read(buf)?;
        if n == 0 && self.left > 0 && !buf.is_empty() {
            return Err(io::Error::other(tr!("the file changed while being read")));
        }
        self.left -= n as u64;
        self.progress.add(n as u64);
        Ok(n)
    }
}

fn add_zip<W: Write + Seek>(z: &mut ZipWriter<W>, path: &Path, rel: &str, p: &Progress) -> io::Result<()> {
    p.check()?;
    let m = fs::symlink_metadata(path)?;
    let ft = m.file_type();
    let mut o = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .unix_permissions(m.mode() & 0o777)
        // Acima de 4 GB o formato exige outro tipo de cabeçalho.
        .large_file(m.len() > 0xf000_0000);
    if let Some((y, mo, d, h, mi, s)) = crate::files::local_parts(m.mtime())
        && let Ok(t) = zip::DateTime::from_date_and_time(y, mo, d, h, mi, s)
    {
        o = o.last_modified_time(t);
    }
    if ft.is_dir() {
        z.add_directory(rel, o).map_err(zip_error)?;
        for c in children(path)? {
            let name = c.file_name().unwrap_or_default().to_string_lossy().into_owned();
            add_zip(z, &c, &format!("{rel}/{name}"), p)?;
        }
    } else if ft.is_symlink() {
        z.add_symlink(rel, fs::read_link(path)?.to_string_lossy(), o).map_err(zip_error)?;
    } else if ft.is_file() {
        z.start_file(rel, o).map_err(zip_error)?;
        copy(&mut File::open(path).map_err(|e| named(path, e))?, z, p)?;
    } else {
        return Err(special(path));
    }
    Ok(())
}

fn copy(r: &mut dyn Read, w: &mut dyn Write, p: &Progress) -> io::Result<()> {
    let mut buf = vec![0; 256 * 1024];
    loop {
        p.check()?;
        let n = r.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        w.write_all(&buf[..n])?;
        p.add(n as u64);
    }
}

// ---------------------------------------------------------------- extrair

/// Caminho de um item dentro do destino. Recusa absolutos e "..", que
/// permitiriam a um arquivo malicioso escrever fora da pasta.
fn safe(rel: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for c in rel.components() {
        match c {
            Component::Normal(n) => out.push(n),
            Component::CurDir => {}
            _ => return None,
        }
    }
    Some(out)
}

/// O que só pode ser criado depois de todos os arquivos. Com os links por
/// último, nenhum item é gravado através de um link vindo do próprio arquivo.
#[derive(Default)]
struct Later {
    links: Vec<(PathBuf, PathBuf)>,
    hard: Vec<(PathBuf, PathBuf)>,
    dirs: Vec<(PathBuf, u32, Option<SystemTime>)>,
    refused: usize,
}

/// Quanto ainda pode ser gravado. Um compactado pequeno pode virar terabytes.
struct Room(u64);

impl Room {
    /// Espaço livre no disco de `dir`, menos uma reserva para o sistema:
    /// 5% do disco, no máximo 1 GB.
    fn on(dir: &Path) -> Room {
        use std::os::fd::AsRawFd;
        let Ok(f) = File::open(dir) else { return Room(u64::MAX) };
        // SAFETY: `st` é só saída, e o descritor está aberto durante a chamada.
        let st = unsafe {
            let mut st: libc::statvfs = std::mem::zeroed();
            if libc::fstatvfs(f.as_raw_fd(), &mut st) != 0 {
                return Room(u64::MAX);
            }
            st
        };
        // Alguns sistemas de arquivos de rede não informam o tamanho.
        if st.f_blocks == 0 {
            return Room(u64::MAX);
        }
        #[allow(clippy::unnecessary_cast)]
        let bytes = |blocks| (blocks as u64).saturating_mul(st.f_frsize as u64);
        Room(bytes(st.f_bavail).saturating_sub((bytes(st.f_blocks) / 20).min(1 << 30)))
    }

    fn take(&mut self, n: u64) -> io::Result<()> {
        self.0 = self.0.checked_sub(n).ok_or_else(|| io::Error::other(tr!("the content would fill the disk")))?;
        Ok(())
    }
}

/// Extrai para `to`, que não pode existir: uma pasta ou, para um arquivo
/// compactado sozinho (`log.gz`), o próprio arquivo.
pub fn extract(from: &Path, to: &Path, p: &std::sync::Arc<Progress>, created: &mut bool) -> io::Result<()> {
    extract_within(from, to, p, created, Room::on(to.parent().unwrap_or(Path::new("/"))))
}

fn extract_within(
    from: &Path,
    to: &Path,
    p: &std::sync::Arc<Progress>,
    created: &mut bool,
    mut room: Room,
) -> io::Result<()> {
    let mut f = File::open(from)?;
    let start = head(&mut f, 512)?;
    let mut later = Later::default();
    if is_zip(&start) {
        let mut z = ZipArchive::new(BufReader::new(f)).map_err(zip_error)?;
        let mut total = 0u64;
        for i in 0..z.len() {
            total = total.saturating_add(z.by_index_raw(i).map_err(zip_error)?.size());
        }
        p.set_total(total);
        fs::create_dir(to)?;
        *created = true;
        for i in 0..z.len() {
            p.check()?;
            let mut e = z.by_index(i).map_err(zip_error)?;
            let name = e.name().map_err(zip_error)?.into_owned();
            let Some(rel) = safe(Path::new(&name)) else {
                later.refused += 1;
                continue;
            };
            if rel.as_os_str().is_empty() {
                continue;
            }
            let (dest, mode) = (to.join(rel), e.unix_mode());
            let time = e
                .last_modified()
                .and_then(|d| crate::files::from_local(d.year(), d.month(), d.day(), d.hour(), d.minute(), d.second()));
            if e.is_dir() {
                fs::create_dir_all(&dest)?;
                later.dirs.push((dest, mode.unwrap_or(0o755), time));
            } else if e.is_symlink() {
                let mut target = vec![];
                e.take(4096).read_to_end(&mut target)?;
                later.links.push((dest, OsStr::from_bytes(&target).into()));
            } else {
                write_file(&dest, &mut e, mode.unwrap_or(0o644), time, p, true, &mut room)?;
            }
        }
    } else if let Some(mut t) = open_tar(from, Some(p.clone()))? {
        p.set_total(fs::metadata(from)?.len());
        fs::create_dir(to)?;
        *created = true;
        for e in t.entries()? {
            p.check()?;
            let mut e = e?;
            let path = e.path()?.into_owned();
            let Some(rel) = safe(&path) else {
                later.refused += 1;
                continue;
            };
            let dest = to.join(&rel);
            let mode = e.header().mode().unwrap_or(0o644);
            let time = e.header().mtime().ok().and_then(|t| UNIX_EPOCH.checked_add(Duration::from_secs(t)));
            let kind = e.header().entry_type();
            if kind.is_dir() {
                fs::create_dir_all(&dest)?;
                if !rel.as_os_str().is_empty() {
                    later.dirs.push((dest, mode, time));
                }
            } else if rel.as_os_str().is_empty() {
                later.refused += 1;
            } else if kind.is_symlink() {
                if let Some(t) = e.link_name()? {
                    later.links.push((dest, t.into_owned()));
                }
            } else if kind.is_hard_link() {
                match e.link_name()?.and_then(|t| safe(&t)) {
                    Some(t) => later.hard.push((dest, to.join(t))),
                    None => later.refused += 1,
                }
            } else if kind.is_file() || kind.is_contiguous() || kind.is_gnu_sparse() {
                write_file(&dest, &mut e, mode, time, p, false, &mut room)?;
            } else {
                // Dispositivos e pipes não são recriados.
                later.refused += 1;
            }
        }
    } else if let Some(c) = codec(&start) {
        p.set_total(f.metadata()?.len());
        let m = f.metadata()?;
        let mut r = decoder(c, Counted { inner: f, progress: Some(p.clone()) });
        let mut out = OpenOptions::new().write(true).create_new(true).mode(m.mode() & 0o777).open(to)?;
        *created = true;
        // O progresso já é contado na leitura.
        copy_checked(&mut r, &mut out, p, &Progress::default(), &mut room)?;
        let _ = out.set_times(FileTimes::new().set_modified(m.modified()?));
        return Ok(());
    } else {
        return Err(io::Error::other(tr!("not a recognized archive")));
    }
    p.refuse(later.refused);
    finish(later, &mut room)?;
    unwrap_single(to)
}

fn write_file(
    dest: &Path,
    r: &mut dyn Read,
    mode: u32,
    time: Option<SystemTime>,
    p: &Progress,
    count: bool,
    room: &mut Room,
) -> io::Result<()> {
    if let Some(d) = dest.parent() {
        fs::create_dir_all(d)?;
    }
    // Um item repetido substitui o anterior; tudo aqui foi criado por nós.
    if fs::symlink_metadata(dest).is_ok_and(|m| m.is_file()) {
        fs::remove_file(dest)?;
    }
    // Sem setuid, setgid e sticky: vêm de uma origem não confiável. Definidas na
    // criação, as permissões também respeitam o umask do usuário.
    let mut f = OpenOptions::new().write(true).create_new(true).mode(mode & 0o777).open(dest)?;
    let silent = Progress::default();
    copy_checked(r, &mut f, p, if count { p } else { &silent }, room)?;
    if let Some(t) = time {
        let _ = f.set_times(FileTimes::new().set_modified(t));
    }
    Ok(())
}

fn copy_checked(
    r: &mut dyn Read,
    w: &mut File,
    cancel: &Progress,
    count: &Progress,
    room: &mut Room,
) -> io::Result<()> {
    let mut buf = vec![0; 256 * 1024];
    loop {
        cancel.check()?;
        let n = r.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        room.take(n as u64)?;
        w.write_all(&buf[..n])?;
        count.add(n as u64);
    }
}

fn finish(later: Later, room: &mut Room) -> io::Result<()> {
    for (dest, source) in &later.hard {
        // A origem precisa ser um arquivo comum já extraído.
        if let Ok(m) = fs::symlink_metadata(source)
            && m.is_file()
        {
            if let Some(d) = dest.parent() {
                fs::create_dir_all(d)?;
            }
            if fs::hard_link(source, dest).is_err() {
                // Sem suporte a links (FAT, por exemplo), cada um vira uma cópia.
                room.take(m.len())?;
                fs::copy(source, dest)?;
            }
        }
    }
    // Todas as pastas existem de verdade antes do primeiro link simbólico.
    for (dest, _) in &later.links {
        if let Some(d) = dest.parent() {
            fs::create_dir_all(d)?;
        }
    }
    for (dir, mode, time) in later.dirs.iter().rev() {
        let d = File::open(dir)?;
        if let Some(t) = time {
            let _ = d.set_times(FileTimes::new().set_modified(*t));
        }
        // O dono sempre mantém acesso, para poder usar e apagar a pasta.
        // Criada com o máximo que o umask permite, a pasta só pode ficar mais restrita.
        let allowed = d.metadata()?.mode();
        d.set_permissions(Permissions::from_mode(mode & allowed & 0o777 | 0o700))?;
    }
    for (dest, target) in &later.links {
        match symlink(target, dest) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

/// `projeto.zip` costuma trazer só a pasta `projeto`: evita `projeto/projeto`.
fn unwrap_single(to: &Path) -> io::Result<()> {
    let items = children(to)?;
    let [only] = items.as_slice() else { return Ok(()) };
    if only.file_name() != to.file_name() || !fs::symlink_metadata(only)?.is_dir() {
        return Ok(());
    }
    let mut tmp = to.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let tmp = PathBuf::from(tmp);
    crate::ops::rename_new(only, &tmp)?;
    fs::remove_dir(to)?;
    crate::ops::rename_new(&tmp, to)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("monknux-archive-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("proj/sub")).unwrap();
        fs::write(d.join("proj/ação.txt"), "conteúdo").unwrap();
        fs::write(d.join("proj/sub/run.sh"), "echo\n".repeat(50_000)).unwrap();
        fs::set_permissions(d.join("proj/sub/run.sh"), Permissions::from_mode(0o750)).unwrap();
        symlink("sub/run.sh", d.join("proj/link")).unwrap();
        d
    }

    fn unpack(from: &Path, to: &Path) -> io::Result<()> {
        extract(from, to, &Arc::new(Progress::default()), &mut false)
    }

    #[test]
    fn round_trip_every_format() {
        let d = dir("round");
        for ext in ["zip", "tar", "tar.gz"] {
            let a = d.join(format!("a.{ext}"));
            compress(&d.join("proj"), &a, &Progress::default(), &mut false).unwrap();
            let mut names = vec![];
            let mut each = |i: Item| {
                names.push(i.name.trim_end_matches('/').to_string());
                true
            };
            if ext == "zip" { list_zip(&a, &mut each) } else { list_tar(&a, &mut each) }.unwrap();
            assert_eq!(names, ["proj", "proj/ação.txt", "proj/link", "proj/sub", "proj/sub/run.sh"], "{ext}");
            let out = d.join("out").join(ext);
            fs::create_dir_all(d.join("out")).unwrap();
            unpack(&a, &out).unwrap();
            let sh = out.join("proj/sub/run.sh");
            assert_eq!(fs::read(&sh).unwrap(), fs::read(d.join("proj/sub/run.sh")).unwrap());
            assert_eq!(fs::metadata(&sh).unwrap().mode() & 0o777, 0o750);
            assert_eq!(fs::read_link(out.join("proj/link")).unwrap(), Path::new("sub/run.sh"));
            let (a, b) = (fs::metadata(&sh).unwrap().mtime(), fs::metadata(d.join("proj/sub/run.sh")).unwrap().mtime());
            assert!((a - b).abs() <= 2, "{ext}: data {a} x {b}");
        }
        // Pasta única com o mesmo nome não fica duplicada.
        fs::create_dir(d.join("x")).unwrap();
        unpack(&d.join("a.zip"), &d.join("x/proj")).unwrap();
        assert!(d.join("x/proj/ação.txt").exists());
    }

    #[test]
    fn extraction_never_fills_the_disk() {
        let d = dir("cheio");
        let src = d.join("proj/sub/run.sh");
        let size = fs::metadata(&src).unwrap().len();
        for ext in ["zip", "tar", "tar.gz", "gz"] {
            let a = d.join(format!("run.sh.{ext}"));
            compress(&src, &a, &Progress::default(), &mut false).unwrap();
            let go = |name: &str, room| {
                extract_within(&a, &d.join(format!("{name}-{ext}")), &Arc::default(), &mut false, Room(room))
            };
            go("cabe", size).unwrap();
            assert!(go("excede", size - 1).is_err(), "{ext}");
        }
        assert!(Room::on(&d).0 > 0);
    }

    #[test]
    fn single_file() {
        let d = dir("single");
        let src = d.join("proj/sub/run.sh");
        compress(&src, &d.join("run.sh.gz"), &Progress::default(), &mut false).unwrap();
        unpack(&d.join("run.sh.gz"), &d.join("volta")).unwrap();
        assert_eq!(fs::read(d.join("volta")).unwrap(), fs::read(&src).unwrap());
        assert!(check_target(&d, &d.join("a.gz")).is_err());
        assert!(check_target(&d, &d.join("a.rar")).is_err());
        assert_eq!(stem(Path::new("/x/Proj.TAR.GZ")).as_deref(), Some("Proj"));
        assert_eq!(stem(Path::new("a.txt")), None);
    }

    #[test]
    fn permissions_stay_private_and_respect_umask() {
        let d = dir("modos");
        let mode = |p: &Path| fs::metadata(p).unwrap().mode() & 0o777;
        // O umask vale para o processo todo: descobre o atual sem alterá-lo.
        fs::create_dir(d.join("ref")).unwrap();
        let allowed = mode(&d.join("ref"));
        let secret = d.join("segredo");
        fs::write(&secret, "x").unwrap();
        fs::set_permissions(&secret, Permissions::from_mode(0o600)).unwrap();
        for ext in ["gz", "zip", "tar", "tar.gz"] {
            let a = d.join(format!("segredo.{ext}"));
            compress(&secret, &a, &Progress::default(), &mut false).unwrap();
            assert_eq!(mode(&a), 0o600, "{ext}");
        }
        unpack(&d.join("segredo.gz"), &d.join("volta")).unwrap();
        assert_eq!(mode(&d.join("volta")), 0o600);

        let mut t = tar::Builder::new(File::create(d.join("m.tar")).unwrap());
        for (name, kind, m) in [
            ("p/", tar::EntryType::Directory, 0o777),
            ("p/a", tar::EntryType::Regular, 0o666),
            ("p/b", tar::EntryType::Regular, 0o444),
        ] {
            let mut h = tar::Header::new_gnu();
            h.set_entry_type(kind);
            h.set_size(0);
            h.set_mode(m);
            t.append_data(&mut h, name, io::empty()).unwrap();
        }
        t.finish().unwrap();
        unpack(&d.join("m.tar"), &d.join("sai")).unwrap();
        assert_eq!(mode(&d.join("sai/p")), allowed);
        assert_eq!(mode(&d.join("sai/p/a")), 0o666 & allowed);
        assert_eq!(mode(&d.join("sai/p/b")), 0o444 & allowed);
    }

    /// Cabeçalho escrito à mão: a biblioteca se recusa a gerar nomes maliciosos.
    fn evil(entries: &[(&str, u8, &str, &str)]) -> Vec<u8> {
        let mut out = vec![];
        for (name, kind, link, body) in entries {
            let mut h = tar::Header::new_gnu();
            h.as_mut_bytes()[..name.len()].copy_from_slice(name.as_bytes());
            h.as_mut_bytes()[157..157 + link.len()].copy_from_slice(link.as_bytes());
            h.as_mut_bytes()[156] = *kind;
            h.set_size(body.len() as u64);
            h.set_mode(0o4755);
            h.set_mtime(0);
            h.set_cksum();
            out.extend_from_slice(h.as_bytes());
            out.extend_from_slice(body.as_bytes());
            out.resize(out.len().next_multiple_of(512), 0);
        }
        out.resize(out.len() + 1024, 0);
        out
    }

    #[test]
    fn hostile_archives_stay_inside() {
        let d = dir("evil");
        let outside = d.join("fora");
        fs::create_dir(&outside).unwrap();
        let abs = outside.to_str().unwrap();
        let tar = evil(&[
            ("../fora/a", b'0', "", "x"),
            (&format!("{abs}/b"), b'0', "", "x"),
            ("l", b'2', abs, ""),
            ("l/c", b'0', "", "x"),
            ("m", b'2', abs, ""),
            ("m/n", b'2', "/etc/passwd", ""),
            ("h", b'1', "../../proj/ação.txt", ""),
            ("ok", b'0', "", "bom"),
        ]);
        fs::write(d.join("e.tar"), tar).unwrap();
        unpack(&d.join("e.tar"), &d.join("sai")).unwrap();
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0, "nada pode ser criado fora");
        assert_eq!(fs::read_to_string(d.join("sai/ok")).unwrap(), "bom");
        assert_eq!(fs::metadata(d.join("sai/ok")).unwrap().mode() & 0o7000, 0, "sem setuid");
        assert!(!d.join("sai/h").exists());
    }

    #[test]
    fn reads_system_tools_output() {
        let d = dir("tools");
        for (tool, ext) in [("gzip", "gz"), ("bzip2", "bz2"), ("xz", "xz"), ("zstd", "zst")] {
            let src = d.join("proj/sub/run.sh");
            let Ok(o) = std::process::Command::new(tool).arg("-c").arg(&src).output() else { continue };
            // Dois fluxos em sequência, como em logs concatenados.
            let twice = [o.stdout.clone(), o.stdout].concat();
            let f = d.join(format!("run.{ext}"));
            fs::write(&f, &twice).unwrap();
            let c = codec(&twice).unwrap_or_else(|| panic!("{ext} não reconhecido"));
            let mut text = vec![];
            decoder(c, File::open(&f).unwrap()).read_to_end(&mut text).unwrap();
            assert_eq!(text.len(), 2 * fs::metadata(&src).unwrap().len() as usize, "{ext}");
        }
    }
}
