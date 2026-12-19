//! Ações sobre arquivos: criar, renomear, mover, remover, copiar e colar.

use super::{App, Focus, Mode};
use crate::archive;
use crate::ops::{self, Job, Op, explain, label};
use crate::search::Finder;
use crate::tree::relocate;
use crossterm::event::{KeyCode, KeyEvent};
use std::fs;
use std::path::{Path, PathBuf};

/// Campo de texto de uma linha.
#[derive(Default)]
pub struct Input {
    pub text: String,
    /// Posição do cursor, em bytes.
    pub cursor: usize,
}

impl Input {
    fn new(text: String, cursor: usize) -> Self {
        Input { text, cursor }
    }

    fn at_end(text: String) -> Self {
        let cursor = text.len();
        Input { text, cursor }
    }

    fn left(&self) -> usize {
        self.text[..self.cursor].char_indices().next_back().map_or(0, |(i, _)| i)
    }

    fn right(&self) -> usize {
        self.cursor + self.text[self.cursor..].chars().next().map_or(0, char::len_utf8)
    }

    fn key(&mut self, k: KeyEvent, ctrl: bool) {
        match k.code {
            KeyCode::Left => self.cursor = self.left(),
            KeyCode::Right => self.cursor = self.right(),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.text.len(),
            KeyCode::Backspace => {
                let from = self.left();
                self.text.drain(from..self.cursor);
                self.cursor = from;
            }
            KeyCode::Delete => {
                let to = self.right();
                self.text.drain(self.cursor..to);
            }
            KeyCode::Char('u') if ctrl => {
                self.text.drain(..self.cursor);
                self.cursor = 0;
            }
            KeyCode::Char(c) if !ctrl && !c.is_control() => {
                self.text.insert(self.cursor, c);
                self.cursor += c.len_utf8();
            }
            _ => {}
        }
    }
}

pub enum Ask {
    NewDir(PathBuf),
    NewFile(PathBuf),
    Rename(PathBuf),
    Move(PathBuf),
    GoTo,
    Compress(PathBuf),
    Extract(PathBuf),
    /// Buscar na pasta, por nome ou conteúdo.
    Find(PathBuf, bool),
}

pub struct Prompt {
    pub ask: Ask,
    pub label: String,
    pub input: Input,
}

pub struct Clip {
    pub path: PathBuf,
    pub cut: bool,
}

impl App {
    /// Pasta que recebe itens novos: a do cursor na árvore ou a atual.
    fn destination(&self) -> PathBuf {
        match &self.tree {
            Some(t) if self.focus == Focus::Side => {
                let n = t.current();
                if n.entry.is_dir { n.path() } else { n.parent.to_path_buf() }
            }
            _ => self.dir.clone(),
        }
    }

    fn prompt(&mut self, ask: Ask, label: String, input: Input) {
        self.prompt = Some(Prompt { ask, label, input });
        self.mode = Mode::Prompt;
    }

    /// Ações com Ctrl, válidas em qualquer painel.
    pub(super) fn key_clipboard(&mut self, k: KeyEvent) -> bool {
        match k.code {
            KeyCode::Char('c') => self.clip(false),
            KeyCode::Char('x') => self.clip(true),
            KeyCode::Char('v') => self.paste(),
            KeyCode::Char('l') => self.ask_go(),
            KeyCode::Char('f') => self.ask_find(self.destination(), false),
            KeyCode::Char('g') => self.ask_find(self.destination(), true),
            KeyCode::Char('q') => self.try_quit(),
            _ => return false,
        }
        true
    }

    /// Ações dos painéis de navegação (não durante a leitura).
    pub(super) fn key_action(&mut self, k: KeyEvent) -> bool {
        let target = self.target();
        match (k.code, target) {
            (KeyCode::Char('n'), _) => {
                let d = self.destination();
                let l = format!("Novo documento em {}/", label(&d).trim_end_matches('/'));
                self.prompt(Ask::NewFile(d), l, Input::default());
            }
            (KeyCode::Char('N') | KeyCode::F(7), _) => {
                let d = self.destination();
                let l = format!("Nova pasta em {}/", label(&d).trim_end_matches('/'));
                self.prompt(Ask::NewDir(d), l, Input::default());
            }
            (KeyCode::F(2) | KeyCode::Char('R'), Some(p)) => {
                let Some(name) = p.file_name().map(|n| n.to_string_lossy().into_owned()) else { return true };
                // Cursor antes da extensão, que raramente muda.
                let at = if p.is_dir() { None } else { name.rfind('.').filter(|&i| i > 0) };
                let at = at.unwrap_or(name.len());
                self.prompt(Ask::Rename(p), "Renomear".into(), Input::new(name, at));
            }
            (KeyCode::F(6) | KeyCode::Char('m'), Some(p)) => {
                let mut d = p.parent().unwrap_or(&p).to_string_lossy().into_owned();
                if !d.ends_with('/') {
                    d.push('/');
                }
                let l = format!("Mover {} para", label(&p));
                self.prompt(Ask::Move(p), l, Input::at_end(d));
            }
            (KeyCode::Delete, Some(p)) => {
                self.confirm = Some(p);
                self.mode = Mode::Confirm;
            }
            (KeyCode::Char('C'), Some(p)) => {
                let Some(name) = p.file_name().map(|n| n.to_string_lossy().into_owned()) else { return true };
                let at = name.len();
                let l = format!("Compactar {} em", label(&p));
                self.prompt(Ask::Compress(p), l, Input::new(format!("{name}.zip"), at));
            }
            (KeyCode::Char('X'), Some(p)) => self.ask_extract(p),
            (KeyCode::Char('c'), _) => self.clip(false),
            (KeyCode::Char('x'), _) => self.clip(true),
            (KeyCode::Char('p'), _) => self.paste(),
            (KeyCode::Char('L'), _) => self.ask_go(),
            (KeyCode::Char('f'), _) => self.ask_find(self.destination(), false),
            (KeyCode::Char('F'), _) => self.ask_find(self.destination(), true),
            _ => return false,
        }
        true
    }

    pub(super) fn ask_find(&mut self, root: PathBuf, content: bool) {
        let what = if content { "Buscar no conteúdo de" } else { "Buscar arquivos em" };
        let l = format!("{what} {}/", label(&root).trim_end_matches('/'));
        self.prompt(Ask::Find(root, content), l, Input::default());
    }

    pub(super) fn ask_extract(&mut self, p: PathBuf) {
        if !archive::recognized(&p) {
            self.message = Some("Selecione um arquivo zip, tar, gz, xz, bz2 ou zst para extrair".into());
            return;
        }
        let to = archive::suggest(&p).to_string_lossy().into_owned();
        let l = format!("Extrair {} para", label(&p));
        self.prompt(Ask::Extract(p), l, Input::at_end(to));
    }

    fn ask_go(&mut self) {
        let mut d = self.dir.to_string_lossy().into_owned();
        if !d.ends_with('/') {
            d.push('/');
        }
        self.prompt(Ask::GoTo, "Ir para".into(), Input::at_end(d));
    }

    pub(super) fn key_prompt(&mut self, k: KeyEvent, ctrl: bool) {
        let dir = self.dir.clone();
        let Some(p) = &mut self.prompt else { return };
        match k.code {
            KeyCode::Esc => {
                self.prompt = None;
                self.mode = Mode::Normal;
            }
            KeyCode::Tab => {
                if matches!(p.ask, Ask::Move(_) | Ask::GoTo | Ask::Extract(_))
                    && let Some(t) = ops::complete(&p.input.text, &dir)
                {
                    p.input = Input::at_end(t);
                }
            }
            KeyCode::Enter => {
                self.mode = Mode::Normal;
                if let Some(p) = self.prompt.take()
                    && let Err(e) = self.submit(&p)
                {
                    // Mantém o texto digitado para o usuário corrigir.
                    self.message = Some(e);
                    self.prompt = Some(p);
                    self.mode = Mode::Prompt;
                }
            }
            _ => p.input.key(k, ctrl),
        }
    }

    fn submit(&mut self, p: &Prompt) -> Result<(), String> {
        let text = p.input.text.as_str();
        let fail = |e: std::io::Error| format!("Não foi possível: {}", explain(&e));
        match &p.ask {
            Ask::NewDir(d) => {
                let path = d.join(ops::valid_name(text)?);
                fs::create_dir(&path).map_err(fail)?;
                self.reveal(&path);
                self.message = Some(format!("Pasta criada: {text}"));
            }
            Ask::NewFile(d) => {
                let path = d.join(ops::valid_name(text)?);
                ops::create_file(&path).map_err(fail)?;
                self.reveal(&path);
                self.message = Some(format!("Documento criado: {text}  (e edita)"));
            }
            Ask::Rename(from) => {
                let name = ops::valid_name(text)?;
                if from.file_name().is_some_and(|n| n.to_string_lossy() == name) {
                    return Ok(());
                }
                let to = from.with_file_name(name);
                ops::rename_new(from, &to).map_err(fail)?;
                let in_results = self.in_results();
                self.moved(from, &to);
                if !in_results {
                    self.reveal(&to);
                }
                self.message = Some(format!("Renomeado para {name}"));
            }
            Ask::Move(from) => {
                let to = ops::move_target(from, text, &self.dir)?;
                self.start(Op::Move { from: from.clone(), to });
            }
            Ask::Compress(from) => {
                let to = from.with_file_name(ops::valid_name(text)?);
                archive::check_target(from, &to)?;
                if fs::symlink_metadata(&to).is_ok() {
                    return Err(format!("Já existe um item chamado {text}"));
                }
                self.start(Op::Compress { from: from.clone(), to });
            }
            Ask::Extract(from) => {
                let to = archive::extract_target(from, text, &self.dir)?;
                self.start(Op::Extract { from: from.clone(), to });
            }
            Ask::Find(root, content) => {
                if text.trim().is_empty() {
                    return Err("Digite o que buscar".into());
                }
                if self.has_open() {
                    self.close_preview();
                }
                self.finder = Some(Finder::start(root, text, *content, self.hidden));
                self.focus = Focus::Main;
            }
            Ask::GoTo => {
                let path = ops::expand(text, &self.dir).canonicalize().map_err(fail)?;
                if path.is_dir() {
                    self.open_dir(path);
                } else {
                    self.reveal(&path);
                }
            }
        }
        Ok(())
    }

    pub(super) fn key_confirm(&mut self, k: KeyEvent) {
        self.mode = Mode::Normal;
        let Some(path) = self.confirm.take() else { return };
        match k.code {
            KeyCode::Char('s' | 'S') | KeyCode::Enter => self.start(Op::Trash(path)),
            KeyCode::Char('D') => self.start(Op::Delete(path)),
            _ => {}
        }
    }

    fn clip(&mut self, cut: bool) {
        let Some(path) = self.target() else { return };
        let verb = if cut { "Recortado" } else { "Copiado" };
        self.message = Some(format!("{verb}: {}  (Ctrl+V ou p cola na pasta de destino)", label(&path)));
        self.clipboard = Some(Clip { path, cut });
    }

    fn paste(&mut self) {
        let dir = self.destination();
        let Some(c) = &self.clipboard else {
            self.message = Some("Nada para colar: copie ou recorte um item antes".into());
            return;
        };
        let from = c.path.clone();
        if fs::symlink_metadata(&from).is_err() {
            self.message = Some(format!("{} não existe mais", label(&from)));
            self.clipboard = None;
        } else if !c.cut {
            self.start(Op::Copy { from, dir });
        } else if from.parent() == Some(&dir) {
            self.message = Some("O item já está nesta pasta".into());
        } else if let Some(name) = from.file_name() {
            let to = dir.join(name);
            self.start(Op::Move { from, to });
        }
    }

    fn start(&mut self, op: Op) {
        if self.job.is_some() {
            self.message = Some("Aguarde terminar a operação em andamento (Esc cancela)".into());
            return;
        }
        match Job::start(op) {
            Ok(j) => {
                self.job = Some(j);
                self.job_dir = self.dir.clone();
            }
            Err(e) => self.message = Some(explain(&e)),
        }
    }

    pub(super) fn poll_job(&mut self) -> bool {
        let Some(job) = &mut self.job else { return false };
        let Some(result) = job.poll() else { return job.advanced() };
        let (op, refused) = (job.op.clone(), job.refused());
        self.job = None;
        let name = label(op.source());
        match result {
            Err(e) => {
                self.reload(None);
                self.message = Some(format!("{name}: {}", explain(&e)));
            }
            Ok(dest) => {
                // Só leva a seleção ao item novo se o usuário ficou no lugar.
                let idle = self.mode == Mode::Normal && self.filter.is_empty() && self.dir == self.job_dir;
                self.message = Some(match &op {
                    Op::Copy { .. } => {
                        if idle {
                            self.reveal(&dest);
                        } else {
                            self.reload(None);
                        }
                        format!("Copiado: {}", label(&dest))
                    }
                    Op::Compress { .. } | Op::Extract { .. } => {
                        if idle {
                            self.reveal(&dest);
                        } else {
                            self.reload(None);
                        }
                        let what = if matches!(op, Op::Compress { .. }) { "Compactado em" } else { "Extraído em" };
                        let note = if refused > 0 {
                            format!(" ({refused} itens ignorados por segurança)")
                        } else {
                            String::new()
                        };
                        format!("{what} {}{note}", label(&dest))
                    }
                    Op::Move { from, to } => {
                        let pasted = self.clipboard.as_ref().is_some_and(|c| c.cut && c.path == *from);
                        if pasted {
                            self.clipboard = None;
                        }
                        self.moved(from, to);
                        if pasted && idle {
                            self.reveal(to);
                        }
                        let place = to.parent().map_or(String::new(), |p| p.to_string_lossy().into_owned());
                        format!("Movido: {name} para {place}")
                    }
                    Op::Trash(p) | Op::Delete(p) => {
                        if self.requested.starts_with(p) && self.has_open() {
                            self.close_preview();
                        }
                        if let Some(f) = &mut self.finder {
                            f.forget(p);
                        }
                        self.reload(None);
                        let how = if matches!(op, Op::Trash(_)) { "Enviado para a lixeira" } else { "Apagado" };
                        format!("{how}: {name}")
                    }
                });
            }
        }
        true
    }

    /// Atualiza tudo que apontava para um item que mudou de caminho.
    fn moved(&mut self, old: &Path, new: &Path) {
        if let Some(f) = &mut self.finder {
            f.moved(old, new);
        }
        if let Some(d) = relocate(&self.dir, old, new) {
            self.dir = d;
        }
        if let Some(c) = &mut self.clipboard
            && let Some(p) = relocate(&c.path, old, new)
        {
            c.path = p;
        }
        if self.has_open()
            && let Some(p) = relocate(&self.requested, old, new)
        {
            self.load(p, true);
        }
        self.reload(Some((old, new)));
    }

    /// Mostra e seleciona um item, sem abri-lo.
    pub(super) fn reveal(&mut self, path: &Path) {
        let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else { return };
        self.hidden |= name.to_string_lossy().starts_with('.');
        self.remembered.insert(dir.into(), name.into());
        self.open_dir(dir.into());
        self.with_tree(|t, list| {
            t.refresh(None, list);
            t.select(path);
        });
    }

    pub(super) fn try_quit(&mut self) {
        if self.job.is_some() {
            self.message = Some("Há uma operação em andamento: aguarde ou cancele com Esc".into());
        } else {
            self.quit = true;
        }
    }
}
