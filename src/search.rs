//! Busca recursiva por nome ou por conteúdo, em várias threads.

use crate::archive;
use crate::doc::{find_ci, fold, sanitize};
use crate::preview;
use crate::tree::relocate;
use memchr::{memchr, memchr_iter, memchr2_iter, memrchr};
use std::fs::{self, OpenOptions};
use std::io::{Read, Seek};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

pub const MAX_HITS: usize = 10_000;
const CHUNK: usize = 1 << 20;
const UTF16_CAP: u64 = 64 << 20;
/// Uma linha maior que isso interrompe a leitura do arquivo.
const LINE_CAP: usize = 256 << 20;
/// Valor de `Shared::state` enquanto a busca vale; qualquer outro cancela.
const RUNNING: u64 = 1;

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub path: PathBuf,
    /// Caminho relativo à pasta da busca, seguro para exibir.
    pub rel: String,
    pub is_dir: bool,
    /// Linha do documento (a partir de 0) e trecho, na busca por conteúdo.
    pub line: usize,
    pub text: String,
}

struct Shared {
    root: PathBuf,
    hidden: bool,
    matcher: Matcher,
    state: AtomicU64,
    found: AtomicUsize,
    limited: AtomicBool,
    scanned: AtomicUsize,
    denied: AtomicUsize,
    queue: Mutex<Queue>,
    wake: Condvar,
}

#[derive(Default)]
struct Queue {
    tasks: Vec<Task>,
    active: usize,
}

enum Task {
    Dir(PathBuf),
    Files(Vec<PathBuf>),
}

pub struct Finder {
    pub query: String,
    pub content: bool,
    pub hits: Vec<Hit>,
    pub sel: usize,
    pub offset: usize,
    pub done: bool,
    shared: Arc<Shared>,
    rx: Receiver<Vec<Hit>>,
    last_draw: Instant,
}

impl Drop for Finder {
    fn drop(&mut self) {
        self.shared.state.store(0, Relaxed);
    }
}

impl Finder {
    pub fn start(root: &Path, query: &str, content: bool, hidden: bool) -> Finder {
        let shared = Arc::new(Shared {
            root: root.into(),
            hidden,
            matcher: if content { Matcher::content(query) } else { Matcher::name(query) },
            state: AtomicU64::new(RUNNING),
            found: AtomicUsize::new(0),
            limited: AtomicBool::new(false),
            scanned: AtomicUsize::new(0),
            denied: AtomicUsize::new(0),
            queue: Mutex::new(Queue { tasks: vec![Task::Dir(root.into())], active: 0 }),
            wake: Condvar::new(),
        });
        let (tx, rx) = channel();
        let n = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(2, 8);
        for _ in 0..n {
            let (s, tx) = (shared.clone(), tx.clone());
            // Se alguma thread não puder ser criada, as outras dão conta.
            let _ = std::thread::Builder::new().name("busca".into()).spawn(move || s.worker(&tx));
        }
        Finder {
            query: query.into(),
            content,
            hits: vec![],
            sel: 0,
            offset: 0,
            done: false,
            shared,
            rx,
            last_draw: Instant::now(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.shared.root
    }
    pub fn scanned(&self) -> usize {
        self.shared.scanned.load(Relaxed)
    }
    pub fn denied(&self) -> usize {
        self.shared.denied.load(Relaxed)
    }
    pub fn limited(&self) -> bool {
        self.shared.limited.load(Relaxed)
    }
    pub fn current(&self) -> Option<&Hit> {
        self.hits.get(self.sel)
    }

    /// Recebe resultados; `true` se é preciso redesenhar.
    pub fn poll(&mut self) -> bool {
        if self.done {
            return false;
        }
        let before = self.hits.len();
        loop {
            match self.rx.try_recv() {
                Ok(v) => self.hits.extend(v),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.done = true;
                    self.sort();
                    return true;
                }
            }
        }
        let changed = self.hits.len() != before || self.last_draw.elapsed() > Duration::from_millis(150);
        if changed {
            self.last_draw = Instant::now();
        }
        changed
    }

    /// Ordem final estável, mantendo o item que o usuário já selecionou.
    fn sort(&mut self) {
        let keep = if self.sel > 0 { self.current().cloned() } else { None };
        if self.content {
            self.hits.sort_by(|a, b| (&a.path, a.line).cmp(&(&b.path, b.line)));
        } else {
            let m = &self.shared.matcher;
            self.hits.sort_by_cached_key(|h| {
                let name = h.path.file_name().unwrap_or_default().to_string_lossy();
                (m.rank(&name), h.rel.matches('/').count(), h.rel.to_lowercase())
            });
        }
        if let Some(k) = keep {
            self.sel = self.hits.iter().position(|h| *h == k).unwrap_or(0);
        }
    }

    /// Tira dos resultados um item removido.
    pub fn forget(&mut self, path: &Path) {
        self.hits.retain(|h| !h.path.starts_with(path));
        self.sel = self.sel.min(self.hits.len().saturating_sub(1));
    }

    pub fn moved(&mut self, old: &Path, new: &Path) {
        for h in &mut self.hits {
            if let Some(p) = relocate(&h.path, old, new) {
                h.rel = relative(&p, &self.shared.root);
                h.path = p;
            }
        }
    }
}

fn relative(p: &Path, root: &Path) -> String {
    sanitize(&p.strip_prefix(root).unwrap_or(p).to_string_lossy())
}

// --------------------------------------------------------------- varredura

impl Shared {
    fn cancelled(&self) -> bool {
        self.state.load(Relaxed) != RUNNING
    }

    fn worker(&self, tx: &Sender<Vec<Hit>>) {
        let mut buf = Vec::new();
        loop {
            let task = {
                let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
                loop {
                    if self.cancelled() {
                        self.wake.notify_all();
                        return;
                    }
                    if let Some(t) = q.tasks.pop() {
                        q.active += 1;
                        break t;
                    }
                    if q.active == 0 {
                        self.wake.notify_all();
                        return;
                    }
                    q = self.wake.wait(q).unwrap_or_else(|e| e.into_inner());
                }
            };
            // Um arquivo problemático não pode travar a busca inteira.
            let more = catch_unwind(AssertUnwindSafe(|| match task {
                Task::Dir(d) => self.dir(&d, tx),
                Task::Files(files) => {
                    for f in &files {
                        if self.cancelled() {
                            break;
                        }
                        self.file(f, &mut buf, tx);
                        self.scanned.fetch_add(1, Relaxed);
                    }
                    vec![]
                }
            }))
            .unwrap_or_default();
            let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
            q.active -= 1;
            q.tasks.extend(more);
            self.wake.notify_all();
        }
    }

    fn emit(&self, mut hits: Vec<Hit>, tx: &Sender<Vec<Hit>>) {
        if hits.is_empty() {
            return;
        }
        let before = self.found.fetch_add(hits.len(), Relaxed);
        if before + hits.len() > MAX_HITS {
            hits.truncate(MAX_HITS.saturating_sub(before));
            self.limited.store(true, Relaxed);
            self.state.store(0, Relaxed);
        }
        let _ = tx.send(hits);
    }

    fn hit(&self, path: &Path) -> Hit {
        let rel = relative(path, &self.root);
        Hit { path: path.into(), rel, is_dir: false, line: 0, text: String::new() }
    }

    fn dir(&self, dir: &Path, tx: &Sender<Vec<Hit>>) -> Vec<Task> {
        let Ok(entries) = fs::read_dir(dir) else {
            self.denied.fetch_add(1, Relaxed);
            return vec![];
        };
        let by_content = matches!(self.matcher, Matcher::Content { .. });
        let (mut dirs, mut tasks, mut batch, mut hits) = (vec![], vec![], vec![], vec![]);
        for e in entries.flatten() {
            if self.cancelled() {
                return vec![];
            }
            let name = e.file_name();
            if !self.hidden && name.as_bytes().starts_with(b".") {
                continue;
            }
            // Links não são seguidos: evita laços e resultados repetidos.
            let Ok(ft) = e.file_type() else { continue };
            let path = e.path();
            if ft.is_dir() && !virtual_fs(&path, &self.root) {
                dirs.push(Task::Dir(path.clone()));
            }
            if !by_content {
                self.scanned.fetch_add(1, Relaxed);
                if self.matcher.matches_name(&name.to_string_lossy()) {
                    hits.push(Hit { is_dir: ft.is_dir(), ..self.hit(&path) });
                }
            } else if ft.is_file() {
                let pdf = path.extension().is_some_and(|x| x.eq_ignore_ascii_case("pdf"));
                if pdf || preview::is_office(&path) {
                    // Extrair documentos é lento: cada um vira uma tarefa própria.
                    tasks.push(Task::Files(vec![path]));
                } else {
                    batch.push(path);
                    if batch.len() == 32 {
                        tasks.push(Task::Files(std::mem::take(&mut batch)));
                    }
                }
            }
        }
        self.emit(hits, tx);
        if !batch.is_empty() {
            tasks.push(Task::Files(batch));
        }
        // Arquivos por último na pilha, para saírem antes de novas pastas.
        dirs.extend(tasks);
        dirs
    }

    fn file(&self, path: &Path, buf: &mut Vec<u8>, tx: &Sender<Vec<Hit>>) {
        let Matcher::Content { chars, ascii, probe } = &self.matcher else { return };
        let Ok(mut f) = OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(path) else {
            self.denied.fetch_add(1, Relaxed);
            return;
        };
        buf.clear();
        if !fill(&mut f, buf, CHUNK) && buf.is_empty() {
            return;
        }
        let document = preview::is_pdf(path, buf) || preview::is_office(path);
        if document && let Some(lines) = preview::text_lines(path, buf, &self.state, RUNNING) {
            let hits = lines.iter().enumerate().filter_map(|(i, l)| self.line_hit(path, i, l, chars)).collect();
            return self.emit(hits, tx);
        }
        let mut f: Box<dyn Read> = match archive::codec(buf) {
            Some(c) => {
                // Logs antigos e outros textos compactados.
                let Ok(()) = f.rewind() else { return };
                buf.clear();
                let mut d = archive::decoder(c, f);
                fill(&mut d, buf, CHUNK);
                d
            }
            None => Box::new(f),
        };
        if preview::is_binary(buf) {
            return;
        }
        if buf.starts_with(&[0xff, 0xfe]) || buf.starts_with(&[0xfe, 0xff]) {
            let _ = f.take(UTF16_CAP).read_to_end(buf);
            let text = preview::decode(std::mem::take(buf)).0;
            let hits = text.lines().enumerate().filter_map(|(i, l)| self.line_hit(path, i, l, chars)).collect();
            return self.emit(hits, tx);
        }
        // Em blocos que terminam em fim de linha: qualquer tamanho de arquivo.
        let mut line = 0;
        let mut more = buf.len() >= CHUNK;
        loop {
            if self.cancelled() {
                return;
            }
            let end = match memrchr(b'\n', buf) {
                Some(i) if more => i + 1,
                None if more => {
                    // Linha maior que o bloco: continua lendo até ela acabar.
                    if buf.len() > LINE_CAP {
                        return;
                    }
                    let want = buf.len() + CHUNK;
                    more = fill(&mut f, buf, want);
                    continue;
                }
                _ => buf.len(),
            };
            let block = &buf[..end];
            let mut hits = vec![];
            if *ascii {
                let (mut pos, mut counted) = (0, 0);
                while let Some(at) = find_ascii(block, probe, pos) {
                    line += memchr_iter(b'\n', &block[counted..at]).count();
                    let start = memrchr(b'\n', &block[..at]).map_or(0, |i| i + 1);
                    let stop = memchr(b'\n', &block[at..]).map_or(end, |i| at + i);
                    hits.push(Hit { line, text: snippet(&block[start..stop], at - start), ..self.hit(path) });
                    if hits.len() > MAX_HITS {
                        break;
                    }
                    counted = at;
                    pos = stop;
                }
                line += memchr_iter(b'\n', &block[counted..]).count();
            } else {
                // `probe` é um pedaço ASCII do termo: descarta rápido o bloco.
                if probe.is_empty() || find_ascii(block, probe, 0).is_some() {
                    let text = preview::decode(block.to_vec()).0;
                    hits.extend(text.lines().enumerate().filter_map(|(i, l)| self.line_hit(path, line + i, l, chars)));
                }
                line += memchr_iter(b'\n', block).count();
            }
            self.emit(hits, tx);
            if !more {
                return;
            }
            buf.drain(..end);
            let want = buf.len().max(CHUNK / 2) + CHUNK / 2;
            more = fill(&mut f, buf, want);
        }
    }

    fn line_hit(&self, path: &Path, line: usize, text: &str, needle: &[char]) -> Option<Hit> {
        let (at, _) = find_ci(text, needle, 0)?;
        Some(Hit { line, text: snippet(text.as_bytes(), at), ..self.hit(path) })
    }
}

/// Completa `buf` até `total` bytes; `false` quando o arquivo acabou.
fn fill(f: &mut dyn Read, buf: &mut Vec<u8>, total: usize) -> bool {
    let left = total.saturating_sub(buf.len());
    let _ = f.take(left as u64).read_to_end(buf);
    buf.len() >= total
}

/// Sistemas de arquivos do kernel: não têm documentos e alguns não acabam.
fn virtual_fs(p: &Path, root: &Path) -> bool {
    ["/proc", "/sys", "/dev", "/run"].iter().any(|v| p == Path::new(v) && !root.starts_with(v))
}

/// Trecho da linha ao redor da ocorrência.
fn snippet(line: &[u8], at: usize) -> String {
    let lead = line.iter().take_while(|b| b.is_ascii_whitespace()).count();
    let mut from = if at > 60 { (at - 40).max(lead) } else { lead.min(at) };
    let mut to = line.len().min(at + 260);
    // Não corta caracteres UTF-8 ao meio.
    while from > 0 && from < line.len() && line[from] & 0xc0 == 0x80 {
        from -= 1;
    }
    while to < line.len() && line[to] & 0xc0 == 0x80 {
        to += 1;
    }
    let text = sanitize(&preview::decode(line[from..to].to_vec()).0);
    if from > lead { format!("...{text}") } else { text }
}

// -------------------------------------------------------------- comparação

enum Matcher {
    /// Todas as palavras precisam aparecer no nome.
    Words(Vec<Vec<char>>),
    Glob(Vec<char>),
    Content {
        chars: Vec<char>,
        ascii: bool,
        /// O termo em minúsculas ou, se tiver acentos, seu maior trecho ASCII.
        probe: Vec<u8>,
    },
}

impl Matcher {
    fn name(q: &str) -> Matcher {
        if q.contains(['*', '?']) {
            Matcher::Glob(plain(q.trim()))
        } else {
            Matcher::Words(q.split_whitespace().map(plain).collect())
        }
    }

    fn content(q: &str) -> Matcher {
        let probe = q.split(|c: char| !c.is_ascii()).max_by_key(|s| s.len()).unwrap_or("");
        Matcher::Content { chars: fold(q), ascii: q.is_ascii(), probe: probe.to_ascii_lowercase().into() }
    }

    fn matches_name(&self, name: &str) -> bool {
        let n = plain(name);
        match self {
            Matcher::Words(w) => w.iter().all(|w| contains(&n, w)),
            Matcher::Glob(g) => glob(g, &n),
            Matcher::Content { .. } => false,
        }
    }

    /// Menor é melhor: nome igual, começo do nome, o resto.
    fn rank(&self, name: &str) -> u8 {
        let Matcher::Words(w) = self else { return 0 };
        let (Some(first), n) = (w.first(), plain(name)) else { return 0 };
        let stem = n.iter().rposition(|&c| c == '.').filter(|&i| i > 0).unwrap_or(n.len());
        if w.len() == 1 && (n == *first || n[..stem] == **first) {
            0
        } else if n.starts_with(first) {
            1
        } else {
            2
        }
    }
}

fn contains(hay: &[char], needle: &[char]) -> bool {
    needle.is_empty() || hay.windows(needle.len()).any(|w| w == needle)
}

/// Minúsculas e sem acentos: "relatorio" encontra "Relatório".
fn plain(s: &str) -> Vec<char> {
    s.chars()
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .map(|c| match c.to_lowercase().next().unwrap_or(c) {
            'á' | 'à' | 'â' | 'ã' | 'ä' | 'å' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            c => c,
        })
        .collect()
}

fn glob(p: &[char], s: &[char]) -> bool {
    let (mut i, mut j) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while j < s.len() {
        if i < p.len() && p[i] == '*' {
            star = Some((i, j));
            i += 1;
        } else if i < p.len() && (p[i] == '?' || p[i] == s[j]) {
            i += 1;
            j += 1;
        } else if let Some((si, sj)) = star {
            i = si + 1;
            j = sj + 1;
            star = Some((si, sj + 1));
        } else {
            return false;
        }
    }
    p[i..].iter().all(|&c| c == '*')
}

/// Busca sem diferenciar maiúsculas; `needle` em minúsculas e não vazio.
/// Varre pelo byte mais raro do termo, o que pula quase todo o texto.
pub fn find_ascii(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    const COMMON: &[u8] = b" eatoinsrldcumphgfbvy0x1w2kq_jz";
    let rarity = |b: u8| COMMON.iter().position(|&c| c == b).unwrap_or(COMMON.len());
    let r = (0..needle.len()).max_by_key(|&i| rarity(needle[i]))?;
    let base = from + r;
    let tail = hay.get(base..)?;
    memchr2_iter(needle[r], needle[r].to_ascii_uppercase(), tail)
        .map(|i| from + i)
        .find(|&s| hay.get(s..s + needle.len()).is_some_and(|w| w.eq_ignore_ascii_case(needle)))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn complete(f: &mut Finder) {
        let t = Instant::now();
        while !f.done {
            f.poll();
            assert!(t.elapsed() < Duration::from_secs(30), "busca não terminou");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn run(root: &Path, q: &str, content: bool, hidden: bool) -> Vec<(String, usize)> {
        let mut f = Finder::start(root, q, content, hidden);
        complete(&mut f);
        f.hits.iter().map(|h| (h.rel.clone(), h.line + usize::from(content))).collect()
    }

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("monknux-search-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("x/y/.git")).unwrap();
        d
    }

    #[test]
    fn by_name() {
        let d = dir("name");
        for f in ["Relatório Anual.pdf", "x/relatorio.txt", "x/y/meu-relatorio.md", "x/y/.git/relatorio", "outro.txt"]
        {
            fs::write(d.join(f), "").unwrap();
        }
        std::os::unix::fs::symlink(&d, d.join("x/laco")).unwrap();
        let names = |q, h| run(&d, q, false, h).into_iter().map(|x| x.0).collect::<Vec<_>>();
        assert_eq!(names("relatorio", false), ["x/relatorio.txt", "Relatório Anual.pdf", "x/y/meu-relatorio.md"]);
        assert_eq!(names("anual RELATÓRIO", false), ["Relatório Anual.pdf"]);
        assert_eq!(names("*.TXT", false), ["outro.txt", "x/relatorio.txt"]);
        assert_eq!(names("y", false), ["x/y"]);
        assert_eq!(names("relatorio", true).len(), 4);
        assert!(names("nada", false).is_empty());
    }

    #[test]
    fn by_content() {
        let d = dir("content");
        fs::write(d.join("a.txt"), "um\r\nDois Alvo alvo\n\n  ALVO").unwrap();
        fs::write(d.join("x/latin.txt"), b"linha\na\xe7\xe3o alvo\n").unwrap();
        fs::write(d.join("x/utf8.txt"), "nada\nAÇÃO\n").unwrap();
        fs::write(d.join("x/y/w.txt"), b"\xff\xfea\0l\0v\0o\0").unwrap();
        fs::write(d.join("bin"), b"\0alvo").unwrap();
        fs::write(d.join("x/y/.git/c"), "alvo").unwrap();
        let s = |v: &[(&str, usize)]| v.iter().map(|x| (x.0.to_string(), x.1)).collect::<Vec<_>>();
        assert_eq!(
            run(&d, "alvo", true, false),
            s(&[("a.txt", 2), ("a.txt", 4), ("x/latin.txt", 2), ("x/y/w.txt", 1)])
        );
        assert_eq!(run(&d, "ação", true, false), s(&[("x/latin.txt", 2), ("x/utf8.txt", 2)]));
        assert_eq!(run(&d, "dois alvo", true, false), s(&[("a.txt", 2)]));
    }

    #[test]
    fn large_files_keep_line_numbers() {
        let d = dir("large");
        let mut text = String::new();
        for i in 1..=200_000 {
            text.push_str(if i % 50_000 == 0 { "AGULHA aqui é\n" } else { "palha comum é\n" });
        }
        text.push_str(&"z".repeat(3 * CHUNK));
        text.push_str("agulha\nfim agulha");
        fs::write(d.join("g.log"), &text).unwrap();
        let expected = [50_000, 100_000, 150_000, 200_000, 200_001, 200_002];
        for q in ["agulha", "Agulha aqui É"] {
            let lines: Vec<_> = run(&d, q, true, false).into_iter().map(|x| x.1).collect();
            assert_eq!(lines, expected[..if q.is_ascii() { 6 } else { 4 }], "{q}");
        }
        let mut f = Finder::start(&d, "palha", true, false);
        complete(&mut f);
        assert!(f.limited() && f.hits.len() == MAX_HITS);
    }

    #[test]
    fn matching_helpers() {
        for (p, s, ok) in [("*.rs", "a.rs", true), ("a?c*", "abcd", true), ("*a*b", "xaxb", true), ("a*", "ba", false)]
        {
            assert_eq!(glob(&plain(p), &plain(s)), ok, "{p} {s}");
        }
        assert_eq!(find_ascii(b"xx Foo_Bar", b"foo_bar", 0), Some(3));
        assert_eq!(find_ascii(b"foo foo", b"foo", 1), Some(4));
        assert_eq!(find_ascii(b"fo", b"foo", 0), None);
        let long = format!("{}ação ALVO {}", "é".repeat(500), "ü".repeat(500));
        let s = snippet(long.as_bytes(), long.find("ALVO").unwrap());
        assert!(s.starts_with("...é") && s.contains("ação ALVO") && s.len() < 400);
    }
}
