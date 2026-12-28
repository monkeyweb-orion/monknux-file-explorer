//! Operações que alteram o disco.
//!
//! Regras: nunca sobrescrever um item existente; a origem só é apagada depois
//! de copiada por inteiro; uma cópia interrompida não deixa restos.

use crate::archive;
use crate::doc::sanitize;
use crate::files::local_iso;
use crate::perms;
use std::ffi::{CString, OsStr, OsString};
use std::fs::{self, DirBuilder, File, FileTimes, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt, fchown, symlink};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    /// Copia para dentro da pasta; se o nome existir, cria "nome (cópia)".
    Copy {
        from: PathBuf,
        dir: PathBuf,
    },
    /// Move ou renomeia para o caminho exato.
    Move {
        from: PathBuf,
        to: PathBuf,
    },
    Trash(PathBuf),
    Delete(PathBuf),
    Compress {
        from: PathBuf,
        to: PathBuf,
    },
    Extract {
        from: PathBuf,
        to: PathBuf,
    },
    /// Muda as permissões; com `contents`, também do que há dentro da pasta.
    Chmod {
        path: PathBuf,
        mode: u32,
        contents: bool,
    },
}

impl Op {
    pub fn source(&self) -> &Path {
        match self {
            Op::Copy { from, .. }
            | Op::Move { from, .. }
            | Op::Trash(from)
            | Op::Delete(from)
            | Op::Compress { from, .. }
            | Op::Extract { from, .. }
            | Op::Chmod { path: from, .. } => from,
        }
    }
}

#[derive(Default)]
pub struct Progress {
    total: AtomicU64,
    done: AtomicU64,
    cancel: AtomicBool,
    /// Itens recusados na extração ou que não puderam mudar de permissão.
    refused: AtomicU64,
}

impl Progress {
    pub fn add(&self, n: u64) {
        self.done.fetch_add(n, Relaxed);
    }
    pub fn set_total(&self, n: u64) {
        self.total.store(n, Relaxed);
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Relaxed);
    }
    pub fn refuse(&self, n: usize) {
        self.refused.store(n as u64, Relaxed);
    }
    pub fn check(&self) -> io::Result<()> {
        if self.cancel.load(Relaxed) { Err(io::Error::other(tr!("cancelled"))) } else { Ok(()) }
    }
}

/// Operação em andamento, em uma thread própria.
pub struct Job {
    pub op: Op,
    progress: Arc<Progress>,
    rx: Receiver<io::Result<PathBuf>>,
    shown: u64,
}

impl Job {
    pub fn start(op: Op) -> io::Result<Job> {
        let progress = Arc::new(Progress::default());
        let (tx, rx) = channel();
        let (work, p) = (op.clone(), progress.clone());
        std::thread::Builder::new().name("operacao".into()).spawn(move || {
            let _ = tx.send(run(&work, &p));
        })?;
        Ok(Job { op, progress, rx, shown: u64::MAX })
    }

    pub fn cancel(&self) {
        self.progress.cancel();
    }

    /// Resultado, quando terminar.
    pub fn poll(&self) -> Option<io::Result<PathBuf>> {
        match self.rx.try_recv() {
            Ok(r) => Some(r),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(io::Error::other(tr!("internal failure")))),
        }
    }

    /// `true` quando a porcentagem mudou desde a última chamada.
    pub fn advanced(&mut self) -> bool {
        let now = self.percent();
        std::mem::replace(&mut self.shown, now) != now
    }

    fn percent(&self) -> u64 {
        (self.progress.done.load(Relaxed) * 100).checked_div(self.progress.total.load(Relaxed)).unwrap_or(0).min(100)
    }

    pub fn refused(&self) -> u64 {
        self.progress.refused.load(Relaxed)
    }

    pub fn label(&self) -> String {
        let name = label(self.op.source());
        let doing = match self.op {
            Op::Copy { .. } => tr!("Copying {}...", name),
            Op::Move { .. } => tr!("Moving {}...", name),
            Op::Trash(_) | Op::Delete(_) => tr!("Removing {}...", name),
            Op::Compress { .. } => tr!("Compressing {}...", name),
            Op::Extract { .. } => tr!("Extracting {}...", name),
            Op::Chmod { .. } => tr!("Changing permissions of {}...", name),
        };
        let pct = match self.percent() {
            0 => String::new(),
            n => format!(" {n}%"),
        };
        format!("{doing}{pct}  ({})", tr!("Esc cancels"))
    }
}

pub fn label(p: &Path) -> String {
    sanitize(&p.file_name().unwrap_or(p.as_os_str()).to_string_lossy())
}

fn run(op: &Op, p: &Arc<Progress>) -> io::Result<PathBuf> {
    match op {
        Op::Chmod { path, mode, contents } => perms::apply(path, *mode, *contents, p).map(|()| path.clone()),
        Op::Copy { from, dir } => copy_into(from, dir, p),
        Op::Move { from, to } => move_to(from, to, p).map(|()| to.clone()),
        Op::Trash(path) => {
            let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|d| d.is_absolute());
            let data = data.or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".local/share")));
            let data = data.ok_or_else(|| io::Error::other(tr!("home folder not set")))?;
            trash(path, &data.join("Trash"))
        }
        Op::Delete(path) => {
            p.check()?;
            remove(path).map(|()| path.clone())
        }
        Op::Compress { from, to } => {
            p.set_total(size(from, p)?);
            let mut created = false;
            let r = archive::compress(from, to, p, &mut created);
            clean(r, to, created).map(|()| to.clone())
        }
        Op::Extract { from, to } => {
            let mut created = false;
            let r = archive::extract(from, to, p, &mut created);
            clean(r, to, created).map(|()| to.clone())
        }
    }
}

// ------------------------------------------------------------------ criação

/// Valida um nome digitado pelo usuário.
pub fn valid_name(name: &str) -> Result<&str, String> {
    match name {
        "" => Err(tr!("Type a name").into()),
        "." | ".." => Err(tr!("Invalid name").into()),
        n if n.contains(['/', '\0']) => Err(tr!("The name cannot contain /").into()),
        n if n.len() > 255 => Err(tr!("Name too long").into()),
        n => Ok(n),
    }
}

pub fn create_file(path: &Path) -> io::Result<()> {
    OpenOptions::new().write(true).create_new(true).open(path).map(|_| ())
}

pub fn explain(e: &io::Error) -> String {
    match e.kind() {
        ErrorKind::AlreadyExists => tr!("an item with that name already exists").into(),
        ErrorKind::PermissionDenied => tr!("permission denied").into(),
        ErrorKind::NotFound => tr!("the item no longer exists").into(),
        ErrorKind::StorageFull => tr!("no space left on disk").into(),
        ErrorKind::ReadOnlyFilesystem => tr!("the disk is read-only").into(),
        _ => e.to_string(),
    }
}

// --------------------------------------------------------- mover e renomear

fn exists(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

/// Impede copiar ou mover uma pasta para dentro dela mesma.
fn check_not_inside(from: &Path, to: &Path) -> io::Result<()> {
    if fs::symlink_metadata(from)?.is_dir() {
        let parent = to.parent().unwrap_or(Path::new("/")).canonicalize()?;
        if parent.starts_with(from.canonicalize()?) {
            return Err(io::Error::other(tr!("a folder cannot go inside itself")));
        }
    }
    Ok(())
}

/// Renomeia falhando se o destino existir, de forma atômica quando possível.
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    let c = |p: &Path| CString::new(p.as_os_str().as_bytes()).map_err(io::Error::other);
    let (a, b) = (c(from)?, c(to)?);
    const RENAME_NOREPLACE: libc::c_uint = 1;
    // SAFETY: ponteiros válidos e terminados em nulo durante a chamada.
    let r = unsafe {
        libc::syscall(libc::SYS_renameat2, libc::AT_FDCWD, a.as_ptr(), libc::AT_FDCWD, b.as_ptr(), RENAME_NOREPLACE)
    };
    if r == 0 {
        return Ok(());
    }
    let e = io::Error::last_os_error();
    // Kernel (antes do 3.15) ou sistema de arquivos sem suporte à opção.
    if matches!(e.raw_os_error(), Some(libc::ENOSYS | libc::EINVAL)) {
        if exists(to) {
            return Err(ErrorKind::AlreadyExists.into());
        }
        return fs::rename(from, to);
    }
    Err(e)
}

fn move_to(from: &Path, to: &Path, p: &Progress) -> io::Result<()> {
    check_not_inside(from, to)?;
    match rename_new(from, to) {
        Err(e) if e.kind() == ErrorKind::CrossesDevices => {
            copy_all(from, to, true, p)?;
            remove(from)
                .map_err(|e| io::Error::other(tr!("copied, but the source was not fully removed: {}", explain(&e))))
        }
        r => r,
    }
}

// ------------------------------------------------------------------- cópia

fn copy_into(from: &Path, dir: &Path, p: &Progress) -> io::Result<PathBuf> {
    let name = from.file_name().ok_or_else(|| io::Error::other(tr!("this item cannot be copied")))?;
    let is_dir = fs::symlink_metadata(from)?.is_dir();
    let mut n = 0;
    loop {
        let to = dir.join(copy_name(name, is_dir, n));
        n += 1;
        if exists(&to) {
            continue;
        }
        check_not_inside(from, &to)?;
        return copy_all(from, &to, false, p).map(|()| to);
    }
}

/// "nota.txt", "nota (cópia).txt", "nota (cópia 2).txt", ... no idioma da interface.
fn copy_name(name: &OsStr, is_dir: bool, n: usize) -> OsString {
    if n == 0 {
        return name.to_owned();
    }
    let path = Path::new(name);
    let (stem, ext) = if is_dir { (name, None) } else { (path.file_stem().unwrap_or(name), path.extension()) };
    let mut s = stem.to_owned();
    s.push(" ");
    s.push(if n == 1 { tr!("(copy)").into() } else { tr!("(copy {})", n) });
    if let Some(e) = ext {
        s.push(".");
        s.push(e);
    }
    s
}

fn copy_all(from: &Path, to: &Path, keep_owner: bool, p: &Progress) -> io::Result<()> {
    p.total.store(size(from, p)?, Relaxed);
    let mut created = false;
    let r = copy_tree(from, to, keep_owner, p, &mut created);
    clean(r, to, created)
}

/// Depois de uma falha, apaga o resultado parcial, se foi esta operação que o criou.
fn clean(r: io::Result<()>, to: &Path, created: bool) -> io::Result<()> {
    r.map_err(|e| {
        if created && remove(to).is_err() {
            return io::Error::other(tr!("{}; a partial result was left in {}", explain(&e), label(to)));
        }
        e
    })
}

fn size(path: &Path, p: &Progress) -> io::Result<u64> {
    p.check()?;
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() {
        return Ok(m.len());
    }
    let mut n = 0;
    for e in fs::read_dir(path).map_err(|e| at(path, e))? {
        n += size(&e?.path(), p)?;
    }
    Ok(n)
}

fn at(path: &Path, e: io::Error) -> io::Error {
    io::Error::other(format!("{}: {}", label(path), explain(&e)))
}

/// Permissões do item copiado. Setuid e setgid valem para o dono original: em
/// uma cópia feita pelo root, dariam poderes de root ao programa de outra pessoa.
fn copied_mode(mode: u32, same_owner: bool) -> u32 {
    mode & if same_owner { 0o7777 } else { 0o1777 }
}

fn copy_tree(from: &Path, to: &Path, keep_owner: bool, p: &Progress, created: &mut bool) -> io::Result<()> {
    p.check()?;
    let m = fs::symlink_metadata(from)?;
    let ft = m.file_type();
    let finish = |f: &File| -> io::Result<()> {
        // Só root consegue trocar o dono; para os demais não é um erro.
        let same_owner = keep_owner && fchown(f, Some(m.uid()), Some(m.gid())).is_ok();
        f.set_permissions(fs::Permissions::from_mode(copied_mode(m.mode(), same_owner)))?;
        if let Ok(t) = m.modified() {
            let _ = f.set_times(FileTimes::new().set_modified(t));
        }
        Ok(())
    };
    if ft.is_symlink() {
        symlink(fs::read_link(from)?, to)?;
        *created = true;
    } else if ft.is_dir() {
        DirBuilder::new().mode(0o700).create(to)?;
        *created = true;
        for e in fs::read_dir(from).map_err(|e| at(from, e))? {
            let e = e?;
            copy_tree(&e.path(), &to.join(e.file_name()), keep_owner, p, created)?;
        }
        finish(&File::open(to)?)?;
    } else if ft.is_file() {
        let src = File::open(from).map_err(|e| at(from, e))?;
        let mut dst = OpenOptions::new().write(true).create_new(true).mode(0o600).open(to)?;
        *created = true;
        // Em blocos, para mostrar progresso e poder cancelar.
        loop {
            p.check()?;
            let n = io::copy(&mut (&src).take(8 << 20), &mut dst).map_err(|e| at(from, e))?;
            if n == 0 {
                break;
            }
            p.done.fetch_add(n, Relaxed);
        }
        finish(&dst)?;
    } else {
        return Err(io::Error::other(tr!("{}: special files cannot be copied", label(from))));
    }
    Ok(())
}

// ----------------------------------------------------------------- remoção

/// Apaga sem seguir links simbólicos.
fn remove(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path)?.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) }
}

/// Envia à lixeira padrão (freedesktop), a mesma dos ambientes gráficos.
fn trash(path: &Path, bin: &Path) -> io::Result<PathBuf> {
    let name = path.file_name().ok_or_else(|| io::Error::other(tr!("this item cannot be removed")))?;
    let (files, infos) = (bin.join("files"), bin.join("info"));
    for d in [&files, &infos] {
        DirBuilder::new().recursive(true).mode(0o700).create(d)?;
    }
    check_not_inside(path, &files.join(name))?;
    let mut n = 1;
    let (target, info, mut f) = loop {
        let mut unique = name.to_owned();
        if n > 1 {
            unique.push(format!(".{n}"));
        }
        n += 1;
        let target = files.join(&unique);
        unique.push(".trashinfo");
        let info = infos.join(unique);
        if exists(&target) {
            continue;
        }
        match OpenOptions::new().write(true).create_new(true).mode(0o600).open(&info) {
            Ok(f) => break (target, info, f),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    };
    let text = format!("[Trash Info]\nPath={}\nDeletionDate={}\n", percent(path), local_iso());
    let r = f.write_all(text.as_bytes()).and_then(|()| rename_new(path, &target));
    if let Err(e) = r {
        let _ = fs::remove_file(&info);
        if e.kind() == ErrorKind::CrossesDevices {
            return Err(io::Error::other(tr!(
                "it is on another disk and cannot go to the trash; use D to delete it permanently"
            )));
        }
        return Err(e);
    }
    Ok(target)
}

fn percent(path: &Path) -> String {
    let mut s = String::new();
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            s.push(b as char);
        } else {
            s.push_str(&format!("%{b:02X}"));
        }
    }
    s
}

// ---------------------------------------------------------------- caminhos

/// Interpreta um caminho digitado: aceita `~` e caminhos relativos a `base`.
pub fn expand(text: &str, base: &Path) -> PathBuf {
    if let Some(rest) = text.strip_prefix('~')
        && (rest.is_empty() || rest.starts_with('/'))
        && let Some(home) = std::env::var_os("HOME")
    {
        return Path::new(&home).join(rest.trim_start_matches('/'));
    }
    base.join(text)
}

/// Destino final de "mover": uma pasta existente ou um novo nome.
pub fn move_target(from: &Path, text: &str, base: &Path) -> Result<PathBuf, String> {
    let name = from.file_name().ok_or(tr!("This item cannot be moved"))?;
    if text.trim().is_empty() {
        return Err(tr!("Type the destination").into());
    }
    let dest = expand(text, base);
    let dest = if dest.is_dir() { dest.join(name) } else { dest };
    let missing = || tr!("The destination folder does not exist").to_string();
    if text.ends_with('/') && !expand(text, base).is_dir() {
        return Err(missing());
    }
    let last = dest.file_name().ok_or(tr!("Invalid destination"))?;
    let parent = dest.parent().and_then(|p| p.canonicalize().ok()).filter(|p| p.is_dir()).ok_or_else(missing)?;
    let to = parent.join(last);
    if exists(&to) {
        return Err(if to == from {
            tr!("The item is already there")
        } else {
            tr!("An item with that name already exists at the destination")
        }
        .into());
    }
    Ok(to)
}

/// Completa nomes de pastas (Tab). `None` se não há o que acrescentar.
pub fn complete(text: &str, base: &Path) -> Option<String> {
    if text == "~" {
        return Some("~/".into());
    }
    let cut = text.rfind('/').map_or(0, |i| i + 1);
    let (head, prefix) = text.split_at(cut);
    let names: Vec<Vec<u8>> = fs::read_dir(expand(head, base))
        .ok()?
        .flatten()
        .filter(|e| e.file_name().as_bytes().starts_with(prefix.as_bytes()))
        .filter(|e| !prefix.is_empty() || !e.file_name().as_bytes().starts_with(b"."))
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().into_vec())
        .collect();
    let first = names.first()?;
    let mut n = first.len();
    for s in &names {
        n = n.min(first.iter().zip(s).take_while(|(a, b)| a == b).count());
    }
    while n > 0 && std::str::from_utf8(&first[..n]).is_err() {
        n -= 1;
    }
    let mut out = format!("{head}{}", std::str::from_utf8(&first[..n]).ok()?);
    if names.len() == 1 && n == first.len() {
        out.push('/');
    }
    (out.len() > text.len()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("monknux-ops-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("a/sub")).unwrap();
        fs::create_dir_all(d.join("b")).unwrap();
        fs::write(d.join("a/sub/x.txt"), "conteudo").unwrap();
        fs::set_permissions(d.join("a/sub/x.txt"), fs::Permissions::from_mode(0o750)).unwrap();
        symlink("sub/x.txt", d.join("a/link")).unwrap();
        fs::write(d.join("n.txt"), "nota").unwrap();
        d.canonicalize().unwrap()
    }

    fn go(op: Op) -> io::Result<PathBuf> {
        run(&op, &Arc::default())
    }

    #[test]
    fn copy_preserves_and_never_overwrites() {
        let d = dir("copy");
        go(Op::Copy { from: d.join("a"), dir: d.join("b") }).unwrap();
        assert_eq!(fs::read_to_string(d.join("b/a/sub/x.txt")).unwrap(), "conteudo");
        let (m1, m2) = (fs::metadata(d.join("a/sub/x.txt")).unwrap(), fs::metadata(d.join("b/a/sub/x.txt")).unwrap());
        assert_eq!((m1.mode(), m1.modified().unwrap()), (m2.mode(), m2.modified().unwrap()));
        assert_eq!(fs::read_link(d.join("b/a/link")).unwrap(), Path::new("sub/x.txt"));
        for expected in ["n (cópia).txt", "n (cópia 2).txt"] {
            assert_eq!(go(Op::Copy { from: d.join("n.txt"), dir: d.clone() }).unwrap(), d.join(expected));
        }
        assert!(go(Op::Copy { from: d.join("a"), dir: d.join("a/sub") }).is_err());
        assert!(!d.join("a/sub/a").exists());
    }

    #[test]
    fn copy_drops_setuid_and_setgid() {
        let d = dir("setuid");
        let mode = |p: &str| fs::symlink_metadata(d.join(p)).unwrap().mode() & 0o7777;
        let set = |p: &str, m| fs::set_permissions(d.join(p), fs::Permissions::from_mode(m)).unwrap();
        set("a/sub/x.txt", 0o6755);
        set("a/sub", 0o3755);
        go(Op::Copy { from: d.join("a"), dir: d.join("b") }).unwrap();
        assert_eq!((mode("b/a/sub/x.txt"), mode("b/a/sub")), (0o755, 0o1755));
        assert_eq!(mode("a/sub/x.txt"), 0o6755, "a origem não muda");
        // Mover entre discos mantém o dono e, por isso, as permissões.
        copy_all(&d.join("a"), &d.join("b/movido"), true, &Progress::default()).unwrap();
        assert_eq!(mode("b/movido/sub/x.txt"), 0o6755);
        // Se o dono não pôde ser mantido, vale a regra da cópia.
        assert_eq!(copied_mode(0o106755, false), 0o755);
    }

    #[test]
    fn move_never_overwrites() {
        let d = dir("move");
        fs::write(d.join("b/n.txt"), "outro").unwrap();
        assert!(go(Op::Move { from: d.join("n.txt"), to: d.join("b/n.txt") }).is_err());
        assert_eq!(fs::read_to_string(d.join("b/n.txt")).unwrap(), "outro");
        assert_eq!(fs::read_to_string(d.join("n.txt")).unwrap(), "nota");
        assert!(go(Op::Move { from: d.join("a"), to: d.join("a/sub/a") }).is_err());
        go(Op::Move { from: d.join("a"), to: d.join("b/novo") }).unwrap();
        assert!(d.join("b/novo/sub/x.txt").exists() && !d.join("a").exists());
    }

    #[test]
    fn failed_copy_leaves_nothing_behind() {
        let d = dir("fail");
        let c = CString::new(d.join("a/sub/zz-fifo").to_str().unwrap()).unwrap();
        unsafe { libc::mkfifo(c.as_ptr(), 0o600) };
        assert!(go(Op::Copy { from: d.join("a"), dir: d.join("b") }).is_err());
        assert!(!d.join("b/a").exists() && d.join("a/sub/x.txt").exists());
        let p = Arc::new(Progress::default());
        p.cancel.store(true, Relaxed);
        assert!(run(&Op::Copy { from: d.join("n.txt"), dir: d.join("b") }, &p).is_err());
        assert!(!d.join("b/n.txt").exists());
        // Destino que surgiu no meio do caminho não pode ser apagado.
        fs::write(d.join("b/n.txt"), "alheio").unwrap();
        assert!(copy_all(&d.join("n.txt"), &d.join("b/n.txt"), false, &Progress::default()).is_err());
        assert_eq!(fs::read_to_string(d.join("b/n.txt")).unwrap(), "alheio");
    }

    #[test]
    fn trash_keeps_everything() {
        let d = dir("trash");
        let bin = d.join("Trash");
        trash(&d.join("n.txt"), &bin).unwrap();
        fs::write(d.join("n.txt"), "segunda").unwrap();
        trash(&d.join("n.txt"), &bin).unwrap();
        assert_eq!(fs::read_to_string(bin.join("files/n.txt")).unwrap(), "nota");
        assert_eq!(fs::read_to_string(bin.join("files/n.txt.2")).unwrap(), "segunda");
        let info = fs::read_to_string(bin.join("info/n.txt.trashinfo")).unwrap();
        assert!(info.starts_with("[Trash Info]\nPath=/") && info.contains("\nDeletionDate=2"));
        assert!(trash(&d, &bin).is_err());
        assert!(d.exists());
    }

    #[test]
    fn delete_does_not_follow_links() {
        let d = dir("del");
        symlink(d.join("a"), d.join("atalho")).unwrap();
        go(Op::Delete(d.join("atalho"))).unwrap();
        assert!(d.join("a/sub/x.txt").exists());
    }

    #[test]
    fn typed_paths() {
        let d = dir("paths");
        let n = d.join("n.txt");
        assert_eq!(move_target(&n, "b", &d).unwrap(), d.join("b/n.txt"));
        assert_eq!(move_target(&n, "b/z.txt", &d).unwrap(), d.join("b/z.txt"));
        for bad in ["", "nada/", "nada/x", ".", "n.txt"] {
            assert!(move_target(&n, bad, &d).is_err(), "{bad:?}");
        }
        assert_eq!(complete("a/s", &d).as_deref(), Some("a/sub/"));
        assert_eq!(complete("n", &d), None);
        for bad in ["", "..", "a/b"] {
            assert!(valid_name(bad).is_err());
        }
    }
}
