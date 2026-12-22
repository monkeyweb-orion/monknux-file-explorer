//! Permissões de arquivos e pastas: escolha na janela e aplicação no disco.
//!
//! Links simbólicos nunca são seguidos. Ao incluir o conteúdo de uma pasta, cada
//! item é aberto a partir da pasta que o contém e alterado pelo descritor, então
//! trocar um nome por um link no meio do caminho não desvia a operação.

use crate::ops::{Progress, explain};
use crate::props::id_name;
use std::fs::{self, File, OpenOptions, Permissions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// Mostre com `i18n::tr`.
pub const PRESETS: [&str; 4] = [
    n_!("only the owner reads and changes"),
    n_!("the owner changes, everyone reads"),
    n_!("owner and group change, others have no access"),
    n_!("read-only: nobody can change it"),
];

/// Linha dos botões, abaixo da grade.
pub const BUTTONS: u32 = 3;

/// Escolha em andamento na janela de permissões.
pub struct Perms {
    pub path: PathBuf,
    pub is_dir: bool,
    pub owner: String,
    pub group: String,
    /// Só os nove bits de acesso; os especiais são mantidos ao aplicar.
    pub mode: u32,
    original: u32,
    sticky: bool,
    /// Aplicar também a tudo que está dentro da pasta.
    pub contents: bool,
    /// Linha (dono, grupo, outros) e coluna (ler, alterar, executar).
    /// A linha `BUTTONS` tem os botões: cancelar e aplicar.
    pub row: u32,
    pub col: u32,
}

impl Perms {
    pub fn open(path: &Path) -> Result<Perms, String> {
        let m = fs::symlink_metadata(path).map_err(|e| tr!("Could not do it: {}", explain(&e)))?;
        if m.is_symlink() {
            return Err(tr!("Links have no permissions of their own: select the original item").into());
        }
        if !m.is_dir() && !m.is_file() {
            return Err(tr!("Permissions of special files are not changed here").into());
        }
        let owner = id_name("/etc/passwd", m.uid());
        // SAFETY: `geteuid` não tem pré-condições e nunca falha.
        let me = unsafe { libc::geteuid() };
        if me != 0 && me != m.uid() {
            return Err(tr!("Only the owner, {}, or root can change these permissions", owner));
        }
        let mode = m.mode() & 0o777;
        Ok(Perms {
            path: path.into(),
            is_dir: m.is_dir(),
            owner,
            group: id_name("/etc/group", m.gid()),
            mode,
            original: mode,
            sticky: m.mode() & 0o1000 != 0,
            contents: false,
            row: 0,
            col: 0,
        })
    }

    pub fn bit(row: u32, col: u32) -> u32 {
        0o400 >> (row * 3 + col)
    }

    /// Anda na grade e nos botões, que são só dois.
    pub fn go(&mut self, row: u32, col: u32) {
        self.row = row.min(BUTTONS);
        self.col = col.min(if self.row == BUTTONS { 1 } else { 2 });
    }

    /// Há algo a fazer?
    pub fn pending(&self) -> bool {
        self.contents || self.mode != self.original
    }

    pub fn toggle(&mut self) {
        let bit = Self::bit(self.row, self.col);
        self.mode ^= bit;
        // Ler ou alterar uma pasta só funciona com permissão para entrar nela.
        if self.is_dir && self.mode & bit != 0 {
            self.mode |= Self::bit(self.row, 2);
        }
    }

    /// Modo do atalho `n` (a partir de 0), mantendo executável o que já era.
    pub fn preset(&self, n: usize) -> u32 {
        let rw = match n {
            0 => 0o600,
            1 => 0o644,
            2 => 0o660,
            _ => return self.mode & !0o222,
        };
        with_exec(rw, self.is_dir || self.mode & 0o111 != 0)
    }

    /// Liga ou desliga a execução para todos que podem ler.
    pub fn toggle_exec(&mut self) {
        self.mode = with_exec(self.mode & 0o666, self.mode & 0o111 == 0);
    }

    pub fn toggle_contents(&mut self) -> Result<(), String> {
        if !self.contents && is_system(&self.path) {
            return Err(tr!("System folder: changing all of its contents could stop the computer from working").into());
        }
        self.contents = !self.contents;
        Ok(())
    }

    /// Melhoria provável para este item: motivo e modo.
    pub fn suggestion(&self) -> Option<(&'static str, u32)> {
        let public = self.path.extension().is_some_and(|e| e == "pub");
        if !public && self.path.ancestors().any(is_secret) {
            return (self.mode & 0o077 != 0).then(|| (tr!("looks secret, keep it for the owner only"), self.preset(0)));
        }
        let ext = self.path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_lowercase();
        let program = ["sh", "bash", "run", "appimage"].contains(&ext.as_str());
        (program && !self.is_dir && self.mode & 0o111 == 0)
            .then(|| (tr!("looks like a program, allow running it"), with_exec(self.mode, true)))
    }

    pub fn warning(&self) -> Option<&'static str> {
        let need = if self.is_dir { 0o500 } else { 0o400 };
        if self.mode & need != need {
            Some(tr!("not even the owner will be able to open it"))
        } else if self.mode & 0o002 != 0 && (!self.sticky || self.contents) {
            Some(tr!("any user on this computer could change it"))
        } else {
            None
        }
    }
}

fn with_exec(mode: u32, exec: bool) -> u32 {
    if exec { mode | (mode >> 2 & 0o111) } else { mode }
}

/// Modo dos arquivos dentro de uma pasta que recebe `mode`.
pub fn file_mode(mode: u32, executable: bool) -> u32 {
    with_exec(mode & 0o666, executable)
}

/// Nome típico de chave ou senha.
fn is_secret(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if name.ends_with(".pub") {
        return false;
    }
    matches!(&*name, ".ssh" | ".gnupg" | ".env" | ".netrc" | ".pgpass")
        || name.starts_with("id_")
            && ["rsa", "dsa", "ecdsa", "ed25519"].iter().any(|k| name[3..].split(['_', '.', '-']).next() == Some(k))
        || name.ends_with(".pem")
        || name.ends_with(".key")
}

/// Pastas de que o sistema depende, com ou sem um link no caminho.
fn is_system(path: &Path) -> bool {
    const TOP: &[&str] = &[
        "bin", "boot", "dev", "etc", "home", "lib", "lib32", "lib64", "libx32", "proc", "root", "run", "sbin", "sys",
        "usr", "var",
    ];
    let path = path.canonicalize().unwrap_or_else(|_| path.into());
    let parts: Vec<_> = path.iter().skip(1).map(|p| p.to_string_lossy()).collect();
    match parts.as_slice() {
        [] => true,
        [top] => TOP.contains(&&**top),
        [top, ..] if ["proc", "sys", "dev", "boot"].contains(&&**top) => true,
        [top, sub, ..] => top == "usr" && sub != "local",
    }
}

/// Aplica `mode` ao item e, se pedido, ao que há dentro dele.
pub fn apply(path: &Path, mode: u32, contents: bool, p: &Progress) -> io::Result<()> {
    p.check()?;
    let f = open(path)?;
    let m = f.metadata()?;
    if !m.is_dir() && !m.is_file() {
        return Err(io::Error::other(tr!("the item changed and was not modified")));
    }
    if !contents || !m.is_dir() {
        return set(&f, mode | m.mode() & 0o7000);
    }
    let mut w = Walk { mode, dev: m.dev(), p, changed: 0, skipped: 0 };
    let r = w.folder(&f, m.mode(), mode, false);
    p.refuse(w.skipped);
    match r {
        Err(_) if p.check().is_err() => Err(io::Error::other(tr!("cancelled; items already changed: {}", w.changed))),
        r => r,
    }
}

/// Abre só como referência: não exige permissão de leitura nem segue links.
fn open(path: &Path) -> io::Result<File> {
    OpenOptions::new().read(true).custom_flags(libc::O_PATH | libc::O_NOFOLLOW).open(path)
}

fn fd_path(f: &File) -> PathBuf {
    format!("/proc/self/fd/{}", f.as_raw_fd()).into()
}

fn set(f: &File, mode: u32) -> io::Result<()> {
    fs::set_permissions(fd_path(f), Permissions::from_mode(mode))
}

struct Walk<'a> {
    mode: u32,
    dev: u64,
    p: &'a Progress,
    changed: usize,
    skipped: usize,
}

impl Walk<'_> {
    /// Primeiro o conteúdo e por último a pasta, que pode ficar inacessível.
    fn folder(&mut self, f: &File, old: u32, new: u32, guard: bool) -> io::Result<()> {
        let old = old & 0o7777;
        let opened = old & 0o500 != 0o500 && set(f, old | 0o500).is_ok();
        let r = self.children(f, guard);
        if r.is_err() {
            if opened {
                let _ = set(f, old);
            }
            return r;
        }
        set(f, new | old & 0o7000)?;
        self.changed += 1;
        Ok(())
    }

    /// Só falha se o usuário cancelar; o que não puder ser alterado é contado.
    fn children(&mut self, dir: &File, guard: bool) -> io::Result<()> {
        let base = fd_path(dir);
        let Ok(list) = fs::read_dir(&base) else {
            self.skipped += 1;
            return Ok(());
        };
        let names: Vec<_> = list.flatten().map(|e| e.file_name()).collect();
        for name in names {
            self.p.check()?;
            let guard = guard || is_secret(Path::new(&name));
            let item = open(&base.join(&name)).and_then(|f| f.metadata().map(|m| (f, m)));
            let Ok((f, m)) = item else {
                self.skipped += 1;
                continue;
            };
            if m.is_symlink() {
                continue;
            }
            if m.dev() != self.dev || !(m.is_dir() || m.is_file()) {
                self.skipped += 1;
                continue;
            }
            let old = m.mode();
            let mut new = if m.is_dir() { self.mode } else { file_mode(self.mode, old & 0o111 != 0) };
            if guard {
                // Chaves e senhas nunca ficam mais abertas do que já eram.
                new &= old | 0o700;
            }
            if m.is_dir() {
                let r = self.folder(&f, old, new, guard);
                self.p.check()?;
                self.skipped += usize::from(r.is_err());
            } else if set(&f, new | old & 0o7000).is_ok() {
                self.changed += 1;
            } else {
                self.skipped += 1;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn chmod(p: &Path, mode: u32) {
        fs::set_permissions(p, Permissions::from_mode(mode)).unwrap();
    }

    fn mode(p: &Path) -> u32 {
        fs::symlink_metadata(p).unwrap().mode() & 0o7777
    }

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("monknux-perms-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("p/sub")).unwrap();
        fs::create_dir_all(d.join("p/.ssh")).unwrap();
        for (f, m) in [("fora", 0o640), ("p/a.txt", 0o600), ("p/sub/prog", 0o700), ("p/.ssh/chave", 0o600)] {
            fs::write(d.join(f), "x").unwrap();
            chmod(&d.join(f), m);
        }
        symlink(d.join("fora"), d.join("p/link")).unwrap();
        chmod(&d.join("p"), 0o2700);
        chmod(&d.join("p/sub"), 0o700);
        chmod(&d.join("p/.ssh"), 0o700);
        d
    }

    #[test]
    fn contents_follow_the_folder_intelligently() {
        let d = dir("tree");
        let p = Progress::default();
        apply(&d.join("p"), 0o755, true, &p).unwrap();
        for (f, m) in [
            ("p", 0o2755),
            ("p/sub", 0o755),
            ("p/a.txt", 0o644),
            ("p/sub/prog", 0o755),
            ("p/.ssh", 0o700),
            ("p/.ssh/chave", 0o600),
            ("fora", 0o640),
        ] {
            assert_eq!(mode(&d.join(f)), m, "{f}");
        }
        // Pasta que começa fechada e termina sem acesso de escrita.
        chmod(&d.join("p/sub"), 0);
        apply(&d.join("p"), 0o500, true, &p).unwrap();
        assert_eq!((mode(&d.join("p/sub")), mode(&d.join("p/sub/prog"))), (0o500, 0o500));
        apply(&d.join("p"), 0o700, true, &p).unwrap();
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn single_item_links_and_cancel() {
        let d = dir("one");
        let p = Progress::default();
        apply(&d.join("p"), 0o750, false, &p).unwrap();
        assert_eq!((mode(&d.join("p")), mode(&d.join("p/sub"))), (0o2750, 0o700));
        assert!(apply(&d.join("p/link"), 0o777, false, &p).is_err());
        assert!(Perms::open(&d.join("p/link")).is_err());
        assert_eq!(mode(&d.join("fora")), 0o640);
        p.cancel();
        assert!(apply(&d.join("p"), 0o777, true, &p).is_err());
        assert_eq!(mode(&d.join("p")), 0o2750);
        // Cancelar no meio devolve o acesso de uma pasta aberta só para a visita.
        chmod(&d.join("p/sub"), 0o200);
        let mut w = Walk { mode: 0o777, dev: 0, p: &p, changed: 0, skipped: 0 };
        assert!(w.folder(&open(&d.join("p/sub")).unwrap(), 0o200, 0o777, false).is_err());
        assert_eq!(mode(&d.join("p/sub")), 0o200);
        chmod(&d.join("p/sub"), 0o700);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn presets_suggestions_and_warnings() {
        let d = dir("choice");
        let mut f = Perms::open(&d.join("p/a.txt")).unwrap();
        assert!(!f.pending() && f.suggestion().is_none() && f.warning().is_none());
        assert_eq!([0, 1, 2, 3].map(|n| f.preset(n)), [0o600, 0o644, 0o660, 0o400]);
        f.mode = 0o644;
        f.toggle_exec();
        assert_eq!((f.mode, f.preset(0)), (0o755, 0o700));
        f.toggle_exec();
        assert_eq!(f.mode, 0o644);
        f.mode = 0o646;
        assert!(f.warning().is_some());
        f.path = "/x/inicia.sh".into();
        f.mode = 0o640;
        assert_eq!(f.suggestion().unwrap().1, 0o750);
        for (p, secret) in
            [("/h/.ssh/config", true), ("/h/id_ed25519", true), ("/h/.ssh/id_rsa.pub", false), ("/h/id_", false)]
        {
            f.path = p.into();
            assert_eq!(f.suggestion().is_some_and(|s| s.1 == 0o600), secret, "{p}");
        }
        let mut p = Perms::open(&d.join("p")).unwrap();
        (p.row, p.col) = (2, 0);
        p.toggle();
        assert_eq!(p.mode, 0o705, "ler uma pasta exige entrar nela");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn system_folders_are_protected() {
        for p in ["/", "/etc", "/usr", "/usr/bin", "/proc/self", "/home"] {
            assert!(is_system(Path::new(p)), "{p}");
        }
        for p in ["/home/ana", "/usr/local/nada", "/srv", "/etc/meu-app", "/run/media/ana/usb"] {
            assert!(!is_system(Path::new(p)), "{p}");
        }
    }
}
