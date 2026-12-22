//! Estado do explorador e tratamento do teclado.

mod actions;

use crate::doc::{Doc, Line, Row, find_ci, fold, wrap};
use crate::files::{self, Entry, Sort, Stamp, stamp};
use crate::ops::Job;
use crate::perms::Perms;
use crate::prefs::Prefs;
use crate::preview::{At, Msg, Previewer, WINDOW};
use crate::props::Props;
use crate::search::Finder;
use crate::tree::{Lister, Tree};
use actions::{Clip, Prompt};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

const CACHE_DOCS: usize = 12;
const CACHE_LINES: usize = 20_000;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Focus {
    /// Barra lateral: árvore ou lista.
    Side,
    /// Painel principal: conteúdo da pasta ou documento aberto.
    Main,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mode {
    Normal,
    Filter,
    /// Ir a um nome na árvore.
    Jump,
    Search,
    Help,
    Props,
    Prompt,
    Confirm,
    Perms,
}

/// Onde posicionar o próximo documento que chegar.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Place {
    /// No mesmo ponto em que o usuário está.
    Keep,
    Top,
    End,
}

struct Cached {
    stamp: Stamp,
    raw: bool,
    doc: Doc,
}

pub struct App {
    pub dir: PathBuf,
    pub entries: Vec<Entry>,
    /// Índices de `entries` que passam pelo filtro.
    pub view: Vec<usize>,
    pub sel: usize,
    pub offset: usize,
    pub hidden: bool,
    pub sort: Sort,
    pub filter: String,
    pub search: String,
    pub focus: Focus,
    pub mode: Mode,
    pub message: Option<String>,
    pub quit: bool,
    pub edit: Option<PathBuf>,
    pub props: Option<Props>,
    pub prompt: Option<Prompt>,
    pub confirm: Option<PathBuf>,
    pub perms: Option<Perms>,
    pub clipboard: Option<Clip>,
    pub job: Option<Job>,
    /// Resultados de busca, mostrados no painel principal.
    pub finder: Option<Finder>,
    /// Linha a mostrar assim que o documento aberto chegar até ela.
    goto: Option<usize>,
    /// Pasta atual quando a operação começou.
    job_dir: PathBuf,

    /// Presente quando a barra lateral está em modo árvore.
    pub tree: Option<Tree>,
    pub prefs: Prefs,
    pub jump: String,
    pub help_scroll: usize,
    /// Rolagem e colunas do painel principal ao mostrar a pasta.
    pub main_offset: usize,
    pub cols: usize,
    /// O documento foi aberto a partir do painel principal.
    from_main: bool,

    pub doc: Doc,
    pub loading: bool,
    pub rows: Vec<Row>,
    rows_lines: usize,
    layout: (usize, bool),
    pub scroll: usize,
    pub hscroll: usize,
    /// Foi pedido o fim do documento antes de ele terminar de carregar.
    follow_end: bool,
    /// Acompanha o crescimento do arquivo, como `tail -f`.
    pub follow: bool,
    place: Place,
    /// Posição do arquivo a deixar no topo depois de trocar de trecho.
    restore: Option<u64>,
    /// O pedido atual ainda não respondeu com um documento.
    awaiting: bool,
    pub wrap: bool,
    raw: bool,
    /// Posição (linha, byte) da ocorrência atual da busca.
    pub hit: Option<(usize, usize)>,

    /// Preenchidos a cada desenho.
    pub list_height: usize,
    pub view_height: usize,
    pub view_width: usize,

    previewer: Previewer,
    request: u64,
    /// Arquivo aberto pelo usuário; vazio se não há nenhum.
    requested: PathBuf,
    doc_stamp: Stamp,
    dir_stamp: Stamp,
    cache: VecDeque<Cached>,
    remembered: HashMap<PathBuf, OsString>,
}

impl App {
    /// `view_width` é a largura inicial do preview, para já gerá-lo no tamanho certo.
    pub fn new(dir: PathBuf, select: Option<OsString>, view_width: usize, prefs: Prefs) -> Self {
        let mut app = App {
            dir: dir.clone(),
            entries: vec![],
            view: vec![],
            sel: 0,
            offset: 0,
            hidden: false,
            sort: Sort::Name,
            filter: String::new(),
            search: String::new(),
            focus: Focus::Side,
            mode: Mode::Normal,
            message: None,
            quit: false,
            edit: None,
            props: None,
            prompt: None,
            confirm: None,
            perms: None,
            clipboard: None,
            job: None,
            finder: None,
            goto: None,
            job_dir: PathBuf::new(),
            tree: None,
            prefs,
            jump: String::new(),
            help_scroll: 0,
            main_offset: 0,
            cols: 1,
            from_main: false,
            doc: Doc::default(),
            loading: false,
            rows: vec![],
            rows_lines: 0,
            layout: (0, true),
            scroll: 0,
            hscroll: 0,
            follow_end: false,
            follow: false,
            place: Place::Top,
            restore: None,
            awaiting: false,
            wrap: true,
            raw: false,
            hit: None,
            list_height: 20,
            view_height: 20,
            view_width,
            previewer: Previewer::new(),
            request: 0,
            requested: PathBuf::new(),
            doc_stamp: None,
            dir_stamp: None,
            cache: VecDeque::new(),
            remembered: HashMap::new(),
        };
        if let Some(name) = select {
            app.hidden = name.to_string_lossy().starts_with('.');
            app.remembered.insert(dir.clone(), name);
        }
        let file_given = !app.remembered.is_empty();
        app.open_dir(dir);
        if app.prefs.tree {
            app.show_tree();
        }
        if file_given
            && app.message.is_none()
            && let Some(path) = app.current_path()
        {
            app.with_tree(|t, _| {
                t.select(&path);
            });
            app.focus = Focus::Main;
            app.load(path, false);
        }
        app
    }

    // ---------------------------------------------------------- navegação

    fn open_dir(&mut self, dir: PathBuf) {
        match files::list(&dir, self.hidden, self.sort) {
            Ok(entries) => {
                if dir != self.dir {
                    self.remember();
                    self.sel = 0;
                }
                self.finder = None;
                self.dir_stamp = stamp(&dir);
                self.dir = dir;
                self.entries = entries;
                self.filter.clear();
                let name = self.remembered.get(&self.dir).cloned();
                self.apply_filter(name);
                let dir = self.dir.clone();
                self.with_tree(|t, list| t.reveal(&dir, list));
            }
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                self.message = Some(tr!("No permission to open this folder").into());
            }
            Err(e) => self.message = Some(tr!("Could not open the folder: {}", e)),
        }
    }

    /// Executa `f` sobre a árvore, se visível, reaproveitando a pasta já lida.
    fn with_tree(&mut self, f: impl FnOnce(&mut Tree, Lister)) {
        let Some(mut t) = self.tree.take() else { return };
        let list = |p: &Path| {
            if *p == *self.dir && !self.entries.is_empty() {
                Ok(self.entries.clone())
            } else {
                files::list(p, self.hidden, self.sort)
            }
        };
        f(&mut t, &list);
        self.tree = Some(t);
    }

    fn show_tree(&mut self) {
        let dir = self.dir.clone();
        self.tree = Some(Tree { root: dir.clone(), nodes: vec![], sel: 0, offset: 0 });
        self.with_tree(|t, list| *t = Tree::new(&dir, list));
    }

    /// Item sob o cursor do painel em foco e se ele é uma pasta.
    fn cursor(&self) -> Option<(PathBuf, bool)> {
        match &self.tree {
            Some(t) if self.focus == Focus::Side => Some((t.current().path(), t.current().entry.is_dir)),
            _ if self.in_results() => self.finder.as_ref()?.current().map(|h| (h.path.clone(), h.is_dir)),
            _ => self.current().map(|e| (self.dir.join(&e.name), e.is_dir)),
        }
    }

    /// Navegando pelos resultados de uma busca.
    pub fn in_results(&self) -> bool {
        self.focus == Focus::Main && self.finder.is_some() && !self.has_open()
    }

    /// Lendo um documento no painel principal.
    pub fn reading(&self) -> bool {
        self.focus == Focus::Main && self.has_open()
    }

    fn remember(&mut self) {
        if let Some(e) = self.current() {
            let name = e.name.clone();
            self.remembered.insert(self.dir.clone(), name);
        }
    }

    /// Relê pasta e árvore mantendo filtro e seleção.
    fn reload(&mut self, renamed: Option<(&Path, &Path)>) {
        let keep = self.current().map(|e| e.name.clone());
        match files::list(&self.dir, self.hidden, self.sort) {
            Ok(entries) => {
                self.dir_stamp = stamp(&self.dir);
                self.entries = entries;
                self.apply_filter(keep);
                self.with_tree(|t, list| t.refresh(renamed, list));
            }
            Err(_) => {
                // A pasta sumiu: sobe até uma que ainda exista.
                if let Some(p) = self.dir.ancestors().skip(1).find(|p| p.is_dir()) {
                    let p = p.to_path_buf();
                    self.entries.clear();
                    self.view.clear();
                    self.open_dir(p);
                }
            }
        }
    }

    fn apply_filter(&mut self, keep: Option<OsString>) {
        let needle = fold(&self.filter);
        self.view = (0..self.entries.len())
            .filter(|&i| needle.is_empty() || find_ci(&self.entries[i].label, &needle, 0).is_some())
            .collect();
        let old = self.sel;
        self.sel = keep
            .and_then(|k| self.view.iter().position(|&i| self.entries[i].name == k))
            .unwrap_or(if needle.is_empty() { old.min(self.view.len().saturating_sub(1)) } else { 0 });
    }

    pub fn current(&self) -> Option<&Entry> {
        self.view.get(self.sel).map(|&i| &self.entries[i])
    }

    pub fn current_path(&self) -> Option<PathBuf> {
        self.current().map(|e| self.dir.join(&e.name))
    }

    fn select(&mut self, i: usize) {
        // Mover a seleção nunca abre nem lê o arquivo.
        self.sel = i.min(self.view.len().saturating_sub(1));
    }

    fn enter(&mut self) {
        let Some((path, is_dir)) = self.cursor() else { return };
        if !is_dir {
            self.open_file(path);
            self.focus = Focus::Main;
            return;
        }
        if self.focus == Focus::Side
            && path == self.dir
            && let Some(t) = &mut self.tree
            && t.current().open
        {
            // Enter na pasta que já é a atual recolhe o ramo.
            if t.sel > 0 {
                t.collapse(t.sel);
            }
            return;
        }
        self.open_dir(path);
    }

    /// Abre um arquivo no preview, por ação explícita do usuário.
    fn open_file(&mut self, path: PathBuf) {
        self.from_main = self.focus == Focus::Main;
        self.goto = None;
        if path != self.requested {
            self.raw = false;
            self.load(path, false);
        }
    }

    /// Abre o resultado selecionado; na busca por conteúdo, já na linha certa.
    fn open_hit(&mut self) {
        let Some(f) = &self.finder else { return };
        let Some(h) = f.current().cloned() else { return };
        let (content, query) = (f.content, f.query.clone());
        if h.is_dir {
            return self.open_dir(h.path);
        }
        if !content {
            return self.open_file(h.path);
        }
        self.from_main = true;
        self.search = query;
        self.goto = Some(h.line);
        // Na fonte as linhas são as do arquivo; renderizado elas mudam.
        if h.path != self.requested || !self.raw || self.doc.window.is_some() {
            self.raw = true;
            self.load_at(h.path, false, At::Line(h.line as u64), Place::Top);
        }
    }

    pub fn has_open(&self) -> bool {
        !self.requested.as_os_str().is_empty()
    }

    pub fn is_open(&self, dir: &Path, name: &OsString) -> bool {
        self.requested.parent() == Some(dir) && self.requested.file_name() == Some(name)
    }

    fn close_preview(&mut self) {
        self.store();
        self.request = self.previewer.close();
        self.loading = false;
        self.awaiting = false;
        self.follow = false;
        self.requested = PathBuf::new();
        self.set_doc(Doc { done: true, ..Default::default() });
    }

    /// Alvo de editar e propriedades: o documento em leitura ou o item da lista.
    fn target(&self) -> Option<PathBuf> {
        if self.reading() { Some(self.requested.clone()) } else { self.cursor().map(|c| c.0) }
    }

    fn parent(&mut self) {
        let Some(parent) = self.dir.parent().map(Path::to_path_buf) else { return };
        if let Some(name) = self.dir.file_name() {
            self.remembered.insert(parent.clone(), name.to_owned());
        }
        self.open_dir(parent);
    }

    // ------------------------------------------------------------ preview

    /// Relê o documento aberto, mantendo a rolagem.
    fn refresh_preview(&mut self) {
        if self.has_open() {
            let (at, place) = if self.follow {
                (At::End, Place::End)
            } else {
                (self.top_offset().map_or(At::Start, At::Offset), Place::Keep)
            };
            self.load_at(self.requested.clone(), true, at, place);
        }
    }

    /// Posição no arquivo da primeira linha visível, se ele é lido por trechos.
    fn top_offset(&self) -> Option<u64> {
        let w = self.doc.window.as_ref()?;
        // Espera aplicar a posição anterior antes de calcular outra.
        if self.restore.is_some() {
            return self.restore;
        }
        let r = self.rows.get(self.scroll)?;
        w.offsets.get(r.line).map(|o| o + r.start as u64)
    }

    /// Carrega o trecho vizinho quando a leitura chega perto da borda.
    fn slide_window(&mut self) {
        let Some(w) = self.doc.window.as_ref().filter(|_| !self.awaiting && self.restore.is_none()) else { return };
        let margin = self.view_height * 2;
        let up = w.start > 0 && self.scroll < margin;
        let down = w.size.is_none_or(|s| w.end < s) && self.scroll + self.view_height + margin >= self.rows.len();
        // Se o ponto já está no meio do trecho, carregar de novo não muda nada.
        let Some(top) = self.top_offset() else { return };
        let stuck = (up && top - w.start.min(top) > WINDOW / 3) || (down && w.end.saturating_sub(top) > WINDOW / 3);
        if (up || down) && !stuck {
            self.load_at(self.requested.clone(), true, At::Offset(top), Place::Keep);
        }
    }

    /// Pede o preview de `path`. `force` ignora o cache.
    fn load(&mut self, path: PathBuf, force: bool) {
        self.load_at(path, force, At::Start, Place::Keep);
    }

    fn load_at(&mut self, path: PathBuf, force: bool, at: At, place: Place) {
        self.store();
        if path != self.requested {
            self.follow = false;
        }
        self.place = place;
        self.doc_stamp = stamp(&path);
        self.requested = path.clone();
        if !force
            && let Some(i) = self.cache.iter().position(|c| c.doc.path == path && c.raw == self.raw)
            && let Some(c) = self.cache.remove(i)
            && c.stamp == self.doc_stamp
            && c.doc.width.is_none_or(|w| w == self.view_width)
        {
            self.request = self.previewer.cancel();
            self.loading = false;
            self.awaiting = false;
            self.set_doc(c.doc);
            return;
        }
        self.loading = true;
        self.awaiting = true;
        self.request = self.previewer.request(path, self.raw, self.view_width, at);
    }

    /// Guarda o documento completo atual para uma volta instantânea.
    fn store(&mut self) {
        let d = &self.doc;
        if !d.done || d.path != self.requested || d.window.is_some() || d.lines.len() > CACHE_LINES {
            return;
        }
        let doc = self.doc.clone();
        self.cache.retain(|c| c.doc.path != doc.path);
        self.cache.push_front(Cached { stamp: self.doc_stamp, raw: self.raw, doc });
        self.cache.truncate(CACHE_DOCS);
    }

    fn set_doc(&mut self, mut doc: Doc) {
        let hit = std::mem::take(&mut self.hit);
        self.restore = None;
        if doc.path != self.doc.path {
            self.scroll = 0;
            self.hscroll = 0;
            self.follow_end = false;
        } else if let (Some(new), Some(old)) = (&doc.window, &self.doc.window) {
            let r = self.rows.get(self.scroll);
            self.restore = r.and_then(|r| Some(old.offsets.get(r.line)? + r.start as u64));
            // A ocorrência destacada continua marcada no novo trecho.
            self.hit = hit.and_then(|(l, b)| {
                let at = *old.offsets.get(l)?;
                let line = new.line_at(at);
                (new.offsets.get(line) == Some(&at)).then_some((line, b))
            });
            if doc.kind == self.doc.kind {
                // Reaproveita as cores para o texto não piscar.
                for (l, o) in doc.lines.iter_mut().zip(&new.offsets) {
                    if l.spans.is_empty()
                        && let Ok(i) = old.offsets.binary_search(o)
                        && self.doc.lines.get(i).is_some_and(|x| x.text == l.text)
                    {
                        l.spans = std::mem::take(&mut self.doc.lines[i].spans);
                    }
                }
            }
        } else if doc.kind == self.doc.kind {
            for (l, old) in doc.lines.iter_mut().zip(&mut self.doc.lines) {
                if l.spans.is_empty() && l.text == old.text {
                    l.spans = std::mem::take(&mut old.spans);
                }
            }
        }
        match std::mem::replace(&mut self.place, Place::Keep) {
            Place::Keep => {}
            Place::Top => (self.scroll, self.restore) = (0, None),
            Place::End => (self.follow_end, self.restore) = (true, None),
        }
        if doc.target.is_some() {
            self.restore = None;
        }
        self.doc = doc;
        self.rows.clear();
        self.rows_lines = 0;
    }

    pub fn busy(&self) -> bool {
        self.loading || self.props.as_ref().is_some_and(|p| p.loading)
    }

    /// Operação ou busca em andamento.
    pub fn working(&self) -> bool {
        self.job.is_some() || self.finder.as_ref().is_some_and(|f| !f.done)
    }

    /// Recebe resultados das threads; `true` se é preciso redesenhar.
    pub fn poll(&mut self) -> bool {
        let props = self.props.as_mut().is_some_and(Props::poll);
        let found = self.finder.as_mut().is_some_and(Finder::poll);
        self.poll_preview() | props | found | self.poll_job()
    }

    /// Aplica o que chegou da thread de preview; `true` se algo mudou.
    fn poll_preview(&mut self) -> bool {
        let mut changed = false;
        while let Ok((id, msg)) = self.previewer.rx.try_recv() {
            if id != self.request {
                continue;
            }
            changed = true;
            match msg {
                Msg::Start(doc) => {
                    self.awaiting = false;
                    self.set_doc(doc);
                }
                Msg::FirstLine(n) => {
                    if let Some(w) = &mut self.doc.window {
                        w.first_line = Some(n);
                    }
                }
                Msg::NotFound => {
                    self.awaiting = false;
                    self.hit = None;
                    self.message = Some(tr!("\"{}\" not found", self.search));
                }
                Msg::Append(lines) => self.doc.lines.extend(lines),
                Msg::Style(at, spans) => {
                    for (line, s) in self.doc.lines.iter_mut().skip(at).zip(spans) {
                        if !s.is_empty() {
                            line.spans = s;
                        }
                    }
                }
                Msg::Done => {
                    self.doc.done = true;
                    self.loading = false;
                    self.awaiting = false;
                }
            }
        }
        changed
    }

    /// Chamado quando ocioso: acompanha mudanças feitas por outros programas.
    pub fn tick(&mut self) -> bool {
        if stamp(&self.dir) != self.dir_stamp || self.tree.as_ref().is_some_and(Tree::changed) {
            self.reload(None);
            return true;
        }
        if !self.loading && self.has_open() && stamp(&self.requested) != self.doc_stamp {
            let open = self.entries.iter().position(|e| self.is_open(&self.dir, &e.name));
            if let Some(i) = open {
                self.entries[i].meta = None;
            }
            self.refresh_preview();
            return true;
        }
        false
    }

    /// Recalcula a quebra de linhas; só processa linhas novas quando possível.
    pub fn layout(&mut self, width: usize, height: usize) {
        self.view_height = height;
        self.view_width = width;
        if self.doc.width.is_some_and(|w| w != width) && !self.loading {
            self.refresh_preview();
        }
        let width = width.saturating_sub(self.gutter());
        let wrapped = self.wrapped();
        if self.layout != (width, wrapped) {
            // Mantém no topo a mesma linha do documento.
            let top = self.rows.get(self.scroll).map(|r| r.line);
            self.layout = (width, wrapped);
            self.rows.clear();
            self.rows_lines = 0;
            self.extend_rows(width);
            if let Some(l) = top {
                self.scroll = self.rows.partition_point(|r| r.line < l);
            }
        } else {
            self.extend_rows(width);
        }
        if let Some(o) = self.restore.take()
            && let Some(w) = &self.doc.window
        {
            let line = w.line_at(o);
            let start = o.saturating_sub(w.offsets.get(line).copied().unwrap_or(0)) as usize;
            self.scroll = self.rows.partition_point(|r| (r.line, r.start) <= (line, start)).saturating_sub(1);
        }
        self.arrive();
        if self.follow_end {
            self.scroll = self.max_scroll();
            self.follow_end = self.awaiting || !self.doc.done;
        } else if self.doc.done {
            self.scroll = self.scroll.min(self.max_scroll());
        }
        if !self.follow_end {
            self.slide_window();
        }
    }

    /// Quebra de linha em vigor: planilhas sempre rolam para os lados.
    pub fn wrapped(&self) -> bool {
        self.wrap && !self.doc.nowrap
    }

    /// Vai à linha pedida por um resultado de busca, se ela já chegou.
    fn arrive(&mut self) {
        if self.awaiting {
            return;
        }
        let needle = fold(&self.search);
        if let Some((line, at)) = self.doc.target.take() {
            // Trecho de um arquivo grande, já em volta do ponto procurado.
            self.goto = None;
            let Some(l) = self.doc.lines.get(line) else { return };
            let from = (0..=at.min(l.text.len())).rev().find(|&i| l.text.is_char_boundary(i)).unwrap_or(0);
            let at = find_ci(&l.text, &needle, from).map_or(from, |m| m.0);
            self.hit = Some((line, at));
            return self.show(line, at);
        }
        let Some(mut line) = self.goto.filter(|_| self.doc.path == self.requested) else { return };
        if self.doc.done && !needle.is_empty() && !self.doc.numbers {
            // A largura muda as linhas de documentos renderizados: vai à
            // ocorrência mais próxima da indicada pela busca.
            let has = |l: &&(usize, &Line)| find_ci(&l.1.text, &needle, 0).is_some();
            let lines: Vec<_> = self.doc.lines.iter().enumerate().collect();
            line = lines.iter().filter(has).map(|l| l.0).min_by_key(|l| l.abs_diff(line)).unwrap_or(line);
        } else if !self.doc.numbers && !self.doc.done {
            return;
        }
        if let Some(l) = self.doc.lines.get(line) {
            let at = find_ci(&l.text, &needle, 0).map_or(0, |m| m.0);
            self.goto = None;
            self.hit = Some((line, at));
            self.show(line, at);
        } else if self.doc.done {
            self.goto = None;
            self.message = Some(tr!("Line {} is beyond the preview limit (open it in the editor)", line + 1));
        }
    }

    /// Rola até deixar a posição visível.
    fn show(&mut self, l: usize, b: usize) {
        let row = self.rows.partition_point(|r| (r.line, r.start) <= (l, b)).saturating_sub(1);
        if row < self.scroll || row >= self.scroll + self.view_height {
            self.scroll = row.saturating_sub(self.view_height / 3).min(self.max_scroll());
        }
        if !self.wrapped() {
            use unicode_width::UnicodeWidthStr;
            let col = self.doc.lines[l].text[..b].width();
            let len = self.search.width();
            if col < self.hscroll || col + len > self.hscroll + self.layout.0 {
                self.hscroll = col.saturating_sub(self.layout.0 / 3);
            }
        }
    }

    fn extend_rows(&mut self, width: usize) {
        let wrapped = self.wrapped();
        for (i, l) in self.doc.lines.iter().enumerate().skip(self.rows_lines) {
            if wrapped {
                wrap(&l.text, width, l.indent, |start, end| self.rows.push(Row { line: i, start, end }));
            } else {
                self.rows.push(Row { line: i, start: 0, end: l.text.len() });
            }
        }
        self.rows_lines = self.doc.lines.len();
    }

    /// Largura da coluna de números de linha.
    pub fn gutter(&self) -> usize {
        if !self.doc.numbers {
            return 0;
        }
        let digits = |n: u64| n.max(1).ilog10() as usize + 1;
        let lines = self.doc.lines.len() as u64;
        1 + match &self.doc.window {
            Some(w) => digits(w.first_line.unwrap_or(0) + lines).max(w.digits),
            None => digits(lines),
        }
    }

    /// Número no arquivo de uma linha do documento; `None` se ainda não contado.
    pub fn line_number(&self, line: usize) -> Option<u64> {
        let first = self.doc.window.as_ref().map_or(Some(0), |w| w.first_line)?;
        Some(first + line as u64 + 1)
    }

    pub fn max_scroll(&self) -> usize {
        self.rows.len().saturating_sub(self.view_height)
    }

    fn scroll_by(&mut self, d: isize) {
        self.scroll = self.scroll.saturating_add_signed(d).min(self.max_scroll());
        self.follow &= d > 0;
        self.slide_window();
    }

    fn find(&mut self, forward: bool) {
        let needle = fold(&self.search);
        if needle.is_empty() {
            return;
        }
        self.follow = false;
        let partial = self.doc.window.as_ref().is_some_and(|w| w.start > 0 || w.size != Some(w.end));
        let top = self.rows.get(self.scroll).map_or((0, 0), |r| (r.line, r.start));
        let lines: &[Line] = &self.doc.lines;
        let found = if forward {
            let (line, from) = match self.hit {
                Some((l, b)) => (l, b + lines[l].text[b..].chars().next().map_or(0, char::len_utf8)),
                None => top,
            };
            let around = if partial { 0 } else { line + 1 };
            (line..lines.len()).chain(0..around).enumerate().take(lines.len() + 1).find_map(|(n, l)| {
                let from = if n == 0 { from } else { 0 };
                find_ci(&lines.get(l)?.text, &needle, from).map(|m| (l, m.0))
            })
        } else {
            let (line, before) = self.hit.unwrap_or(top);
            let around = if partial { lines.len() } else { line };
            (0..line + 1).rev().chain((around..lines.len()).rev()).enumerate().find_map(|(n, l)| {
                let text = &lines.get(l)?.text;
                let limit = if n == 0 { before } else { usize::MAX };
                let mut last = None;
                let mut from = 0;
                while let Some((s, e)) = find_ci(text, &needle, from).filter(|m| m.0 < limit) {
                    last = Some((l, s));
                    from = e;
                }
                last
            })
        };
        if found.is_none()
            && let Some(w) = self.doc.window.as_ref().filter(|_| partial)
        {
            // Fora do trecho carregado: procura no arquivo inteiro. A sobra
            // cobre um termo dividido na borda.
            let extra = self.search.len() as u64;
            let from = if forward { w.end.saturating_sub(extra) } else { w.start + extra };
            let at = At::Find { needle: self.search.clone(), from, forward };
            self.load_at(self.requested.clone(), true, at, Place::Keep);
            self.message = Some(tr!("Searching the whole file...").into());
            return;
        }
        self.hit = found;
        match found {
            Some((l, b)) => self.show(l, b),
            None => self.message = Some(tr!("\"{}\" not found", self.search)),
        }
    }

    // ------------------------------------------------------------ teclado

    pub fn key(&mut self, k: KeyEvent) {
        self.message = None;
        self.follow_end = false;
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match self.mode {
            Mode::Help => match k.code {
                KeyCode::Down | KeyCode::Char('j') => self.help_scroll += 1,
                KeyCode::Up | KeyCode::Char('k') => self.help_scroll = self.help_scroll.saturating_sub(1),
                KeyCode::PageDown | KeyCode::Char(' ') => self.help_scroll += 10,
                KeyCode::PageUp => self.help_scroll = self.help_scroll.saturating_sub(10),
                _ => self.mode = Mode::Normal,
            },
            Mode::Jump => self.key_jump(k, ctrl),
            Mode::Prompt => self.key_prompt(k, ctrl),
            Mode::Confirm => self.key_confirm(k),
            Mode::Perms if !ctrl => self.key_perms(k),
            Mode::Perms => {}
            Mode::Props => {
                self.mode = Mode::Normal;
                self.props = None;
            }
            Mode::Filter => self.key_filter(k, ctrl),
            Mode::Search => self.key_search(k, ctrl),
            Mode::Normal => {
                if k.code == KeyCode::Esc
                    && let Some(job) = &self.job
                {
                    job.cancel();
                    return;
                }
                let done = if self.in_results() && self.key_results(k, ctrl) {
                    true
                } else if ctrl {
                    self.key_clipboard(k)
                } else {
                    self.key_common(k) || (!self.reading() && (self.key_browse(k) || self.key_action(k)))
                };
                if done {
                    return;
                }
                if self.reading() {
                    self.key_preview(k, ctrl);
                } else if self.focus == Focus::Side && self.tree.is_some() {
                    self.key_tree(k, ctrl);
                } else {
                    self.key_list(k, ctrl);
                }
            }
        }
    }

    /// Teclas comuns à barra lateral e ao conteúdo da pasta.
    fn key_browse(&mut self, k: KeyEvent) -> bool {
        match k.code {
            KeyCode::Char('/') if self.focus == Focus::Side && self.tree.is_some() => {
                self.jump.clear();
                self.mode = Mode::Jump;
            }
            KeyCode::Char('/') => self.mode = Mode::Filter,
            KeyCode::Char('.') => {
                self.hidden = !self.hidden;
                self.reload(None);
            }
            KeyCode::Char('s') => {
                self.sort = self.sort.next();
                self.reload(None);
                self.message = Some(tr!("Sorted by {}", self.sort.label()));
            }
            KeyCode::Char('t') => {
                self.prefs.tree = !self.prefs.tree;
                if self.prefs.tree {
                    self.show_tree();
                } else {
                    self.tree = None;
                }
                self.prefs.save();
            }
            KeyCode::Char('v') => {
                self.prefs.icons = !self.prefs.icons;
                self.prefs.save();
            }
            KeyCode::Char('~') => {
                if let Some(h) = std::env::var_os("HOME") {
                    self.open_dir(h.into());
                }
            }
            _ => return false,
        }
        true
    }

    fn key_results(&mut self, k: KeyEvent, ctrl: bool) -> bool {
        let page = self.view_height.saturating_sub(1).max(1);
        let Some(f) = &mut self.finder else { return false };
        let last = f.hits.len().saturating_sub(1);
        match k.code {
            KeyCode::Char('d') if ctrl => f.sel = (f.sel + page / 2).min(last),
            KeyCode::Char('u') if ctrl => f.sel = f.sel.saturating_sub(page / 2),
            _ if ctrl => return false,
            KeyCode::Down | KeyCode::Char('j') => f.sel = (f.sel + 1).min(last),
            KeyCode::Up | KeyCode::Char('k') => f.sel = f.sel.saturating_sub(1),
            KeyCode::PageDown => f.sel = (f.sel + page).min(last),
            KeyCode::PageUp => f.sel = f.sel.saturating_sub(page),
            KeyCode::Home | KeyCode::Char('g') => f.sel = 0,
            KeyCode::End | KeyCode::Char('G') => f.sel = last,
            KeyCode::Enter | KeyCode::Right | KeyCode::Char('l' | ' ') => self.open_hit(),
            KeyCode::Char('o') => {
                if let Some(h) = f.current() {
                    let path = h.path.clone();
                    self.reveal(&path);
                }
            }
            KeyCode::Char('/') => {
                let (root, content) = (f.root().to_path_buf(), f.content);
                self.ask_find(root, content);
            }
            KeyCode::Esc | KeyCode::Left | KeyCode::Backspace | KeyCode::Char('h') => self.finder = None,
            // Não se aplicam a resultados.
            KeyCode::Char('.' | 's' | 'v') => {}
            _ => return false,
        }
        true
    }

    fn key_tree(&mut self, k: KeyEvent, ctrl: bool) {
        let page = self.list_height.saturating_sub(1).max(1);
        let Some(t) = &mut self.tree else { return };
        let last = t.nodes.len() - 1;
        let (i, is_dir, open) = (t.sel, t.current().entry.is_dir, t.current().open);
        match k.code {
            KeyCode::Char('d') if ctrl => t.sel = (i + page / 2).min(last),
            KeyCode::Char('u') if ctrl => t.sel = i.saturating_sub(page / 2),
            _ if ctrl => {}
            KeyCode::Down | KeyCode::Char('j') => t.sel = (i + 1).min(last),
            KeyCode::Up | KeyCode::Char('k') => t.sel = i.saturating_sub(1),
            KeyCode::PageDown => t.sel = (i + page).min(last),
            KeyCode::PageUp => t.sel = i.saturating_sub(page),
            KeyCode::Home | KeyCode::Char('g') => t.sel = 0,
            KeyCode::End | KeyCode::Char('G') => t.sel = last,
            KeyCode::Right | KeyCode::Char('l') if is_dir && open => t.sel = (i + 1).min(last),
            KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => self.enter(),
            KeyCode::Left | KeyCode::Char('h') | KeyCode::Backspace => {
                if open && i > 0 {
                    t.collapse(i);
                } else if let Some(p) = t.parent_of(i) {
                    t.sel = p;
                } else if let Some(up) = t.root.parent().map(Path::to_path_buf) {
                    // Na raiz: a pasta de cima passa a ser a raiz.
                    let old = t.root.clone();
                    self.open_dir(up);
                    self.with_tree(|t, _| {
                        t.select(&old);
                    });
                }
            }
            KeyCode::Esc if self.has_open() => self.close_preview(),
            _ => {}
        }
    }

    fn key_jump(&mut self, k: KeyEvent, ctrl: bool) {
        let (mut skip, mut forward) = (0, true);
        match k.code {
            KeyCode::Esc => self.mode = Mode::Normal,
            KeyCode::Enter => {
                self.mode = Mode::Normal;
                self.enter();
                return;
            }
            KeyCode::Down | KeyCode::Tab => skip = 1,
            KeyCode::Up => (skip, forward) = (1, false),
            KeyCode::Backspace => {
                if self.jump.pop().is_none() {
                    self.mode = Mode::Normal;
                }
            }
            KeyCode::Char(c) if !ctrl => self.jump.push(c),
            _ => {}
        }
        let needle = fold(&self.jump);
        if let Some(t) = &mut self.tree
            && self.mode == Mode::Jump
            && !needle.is_empty()
        {
            t.jump(&needle, skip, forward);
        }
    }

    fn key_filter(&mut self, k: KeyEvent, ctrl: bool) {
        let keep = self.current().map(|e| e.name.clone());
        match k.code {
            KeyCode::Esc => {
                self.mode = Mode::Normal;
                self.filter.clear();
                self.apply_filter(keep);
            }
            KeyCode::Enter => {
                self.mode = Mode::Normal;
                self.enter();
            }
            KeyCode::Up => self.select(self.sel.saturating_sub(1)),
            KeyCode::Down => self.select(self.sel + 1),
            KeyCode::Backspace => {
                if self.filter.pop().is_none() {
                    self.mode = Mode::Normal;
                }
                self.apply_filter(keep);
            }
            KeyCode::Char('u') if ctrl => {
                self.filter.clear();
                self.apply_filter(keep);
            }
            KeyCode::Char(c) if !ctrl => {
                self.filter.push(c);
                self.apply_filter(None);
            }
            _ => {}
        }
    }

    fn key_search(&mut self, k: KeyEvent, ctrl: bool) {
        match k.code {
            KeyCode::Esc => {
                self.mode = Mode::Normal;
                self.search.clear();
                self.hit = None;
            }
            KeyCode::Enter => {
                self.mode = Mode::Normal;
                self.find(true);
            }
            KeyCode::Backspace => {
                if self.search.pop().is_none() {
                    self.mode = Mode::Normal;
                }
            }
            KeyCode::Char('u') if ctrl => self.search.clear(),
            KeyCode::Char(c) if !ctrl => self.search.push(c),
            _ => {}
        }
    }

    fn key_common(&mut self, k: KeyEvent) -> bool {
        let page = self.view_height.saturating_sub(1).max(1) as isize;
        match k.code {
            KeyCode::Char('q') => self.try_quit(),
            KeyCode::Char('?') | KeyCode::F(1) => {
                self.help_scroll = 0;
                self.mode = Mode::Help;
            }
            KeyCode::Tab => {
                self.focus = match self.focus {
                    Focus::Side => Focus::Main,
                    Focus::Main => Focus::Side,
                }
            }
            KeyCode::Char('J') => self.scroll_by(3),
            KeyCode::Char('K') => self.scroll_by(-3),
            KeyCode::Char(' ') => match self.cursor() {
                Some((_, true)) if !self.reading() => self.enter(),
                Some((path, false)) if !self.reading() && path != self.requested => self.open_file(path),
                _ => self.scroll_by(page),
            },
            KeyCode::Char('i') => {
                if let Some(path) = self.target() {
                    self.props = Some(Props::open(path));
                    self.mode = Mode::Props;
                }
            }
            KeyCode::Char('b') => self.scroll_by(-page),
            KeyCode::Char('w') if self.doc.nowrap && self.has_open() => {
                self.message = Some(tr!("Spreadsheets scroll sideways with the arrows").into());
            }
            KeyCode::Char('w') => {
                self.wrap = !self.wrap;
                self.hscroll = 0;
            }
            KeyCode::Char('e') => match self.target() {
                Some(p) if !p.is_dir() => self.edit = Some(p),
                _ => self.message = Some(tr!("Select a file to edit").into()),
            },
            KeyCode::Char('r') => self.after_external_change(),
            _ => return false,
        }
        true
    }

    /// Relê pasta e arquivo (tecla `r` ou volta do editor).
    pub fn after_external_change(&mut self) {
        self.reload(None);
        self.refresh_preview();
    }

    /// Lista da barra lateral ou conteúdo da pasta no painel principal.
    fn key_list(&mut self, k: KeyEvent, ctrl: bool) {
        let grid = self.focus == Focus::Main && self.prefs.icons;
        let cols = if grid { self.cols.max(1) } else { 1 };
        let rows = if grid { self.view_height / crate::ui::CELL_H } else { self.list_height };
        let page = rows.saturating_sub(1).max(1) * cols;
        let last = self.view.len().saturating_sub(1);
        match k.code {
            KeyCode::Char('d') if ctrl => self.select(self.sel + page / 2),
            KeyCode::Char('u') if ctrl => self.select(self.sel.saturating_sub(page / 2)),
            _ if ctrl => {}
            KeyCode::Right | KeyCode::Char('l') if grid => self.select(self.sel + 1),
            KeyCode::Left | KeyCode::Char('h') if grid => self.select(self.sel.saturating_sub(1)),
            // Na última linha da grade não há para onde descer.
            KeyCode::Down | KeyCode::Char('j') if self.sel / cols < last / cols => self.select(self.sel + cols),
            KeyCode::Up | KeyCode::Char('k') if self.sel >= cols => self.select(self.sel - cols),
            KeyCode::PageDown => self.select(self.sel + page),
            KeyCode::PageUp => self.select(self.sel.saturating_sub(page)),
            KeyCode::Home | KeyCode::Char('g') => self.select(0),
            KeyCode::End | KeyCode::Char('G') => self.select(usize::MAX),
            KeyCode::Right | KeyCode::Enter | KeyCode::Char('l') => self.enter(),
            KeyCode::Left | KeyCode::Backspace | KeyCode::Char('h') => self.parent(),
            KeyCode::Esc if !self.filter.is_empty() => {
                let keep = self.current().map(|e| e.name.clone());
                self.filter.clear();
                self.apply_filter(keep);
            }
            KeyCode::Esc if self.focus == Focus::Main => self.focus = Focus::Side,
            KeyCode::Esc if self.has_open() => self.close_preview(),
            _ => {}
        }
    }

    fn key_preview(&mut self, k: KeyEvent, ctrl: bool) {
        let page = self.view_height.saturating_sub(1).max(1) as isize;
        match k.code {
            KeyCode::Char('d') if ctrl => self.scroll_by(page / 2),
            KeyCode::Char('u') if ctrl => self.scroll_by(-page / 2),
            _ if ctrl => {}
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Enter => self.scroll_by(1),
            KeyCode::Up | KeyCode::Char('k') => self.scroll_by(-1),
            KeyCode::PageDown => self.scroll_by(page),
            KeyCode::PageUp => self.scroll_by(-page),
            KeyCode::Home | KeyCode::Char('g') => {
                self.scroll = 0;
                self.hscroll = 0;
                self.follow = false;
                self.restore = None;
                if self.doc.window.as_ref().is_some_and(|w| w.start > 0) {
                    self.load_at(self.requested.clone(), true, At::Start, Place::Top);
                }
            }
            KeyCode::End | KeyCode::Char('G') => self.go_end(),
            KeyCode::Char('F') => {
                self.follow = !self.follow;
                if self.follow {
                    self.go_end();
                    self.message = Some(tr!("Following the end of the file (F or up arrow stops)").into());
                }
            }
            KeyCode::Char('X') => self.ask_extract(self.requested.clone()),
            KeyCode::Right | KeyCode::Char('l') if !self.wrapped() => self.hscroll += 8,
            KeyCode::Left | KeyCode::Char('h') if self.hscroll > 0 => self.hscroll = self.hscroll.saturating_sub(8),
            KeyCode::Left | KeyCode::Char('h') | KeyCode::Esc | KeyCode::Backspace => {
                // Volta para onde o documento foi aberto.
                if self.from_main {
                    self.close_preview();
                } else {
                    self.focus = Focus::Side;
                }
            }
            KeyCode::Char('/') => {
                self.mode = Mode::Search;
                self.search.clear();
                self.hit = None;
            }
            KeyCode::Char('m') => {
                self.store();
                self.raw = !self.raw;
                self.load_at(self.requested.clone(), true, At::Start, Place::Top);
            }
            KeyCode::Char('n') => self.find(true),
            KeyCode::Char('N') => self.find(false),
            _ => {}
        }
    }

    fn go_end(&mut self) {
        self.scroll = self.max_scroll();
        self.follow_end = self.loading || !self.doc.done;
        if self.doc.window.as_ref().is_some_and(|w| w.size != Some(w.end)) {
            self.load_at(self.requested.clone(), true, At::End, Place::End);
            self.follow_end = true;
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::fs;
    use std::time::{Duration, Instant};

    pub fn flat() -> Prefs {
        Prefs { tree: false, ..Default::default() }
    }

    pub fn press(app: &mut App, keys: &str) {
        for c in keys.chars() {
            let code = match c {
                '\n' => KeyCode::Enter,
                '\x1b' => KeyCode::Esc,
                '\t' => KeyCode::Tab,
                '\x7f' => KeyCode::Delete,
                '\x08' => KeyCode::Backspace,
                c => KeyCode::Char(c),
            };
            app.key(KeyEvent::new(code, KeyModifiers::NONE));
        }
    }

    pub fn wait(app: &mut App) {
        let t = Instant::now();
        while app.loading {
            app.poll_preview();
            assert!(t.elapsed() < Duration::from_secs(30), "preview não terminou");
            std::thread::sleep(Duration::from_millis(1));
        }
        app.layout(app.view_width, app.view_height);
    }

    pub fn fixture(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("monknux-app-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("sub/dentro")).unwrap();
        fs::write(d.join(".oculto"), "x").unwrap();
        fs::write(d.join("a.txt"), "um\ndois alvo\ntres\nALVO fim alvo\n").unwrap();
        fs::write(d.join("b10.txt"), "dez").unwrap();
        fs::write(d.join("b2.txt"), "dois!").unwrap();
        d
    }

    fn name(app: &App) -> String {
        app.current().map_or(String::new(), |e| e.label.clone())
    }

    #[test]
    fn navigate_and_remember_selection() {
        let d = fixture("nav");
        let mut app = App::new(d.clone(), None, 80, flat());
        assert_eq!(name(&app), "sub");
        press(&mut app, "l");
        assert_eq!((app.dir.clone(), name(&app)), (d.join("sub"), "dentro".into()));
        press(&mut app, "l");
        assert_eq!(app.view.len(), 0);
        press(&mut app, "jkG \n"); // pasta vazia não pode quebrar nada
        press(&mut app, "hh");
        assert_eq!((app.dir.clone(), name(&app)), (d, "sub".into()));
        press(&mut app, "jjj");
        assert_eq!(name(&app), "b10.txt");
        press(&mut app, ".");
        assert_eq!((app.view.len(), name(&app)), (5, "b10.txt".into()));
        press(&mut app, "s");
        assert_eq!(app.entries[1].label, "a.txt");
    }

    #[test]
    fn moving_never_opens_a_file() {
        let d = fixture("intent");
        let mut app = App::new(d.clone(), None, 80, flat());
        press(&mut app, "jjkG/a\x1b");
        assert!(!app.has_open() && !app.loading && app.focus == Focus::Side);
        press(&mut app, "gj "); // espaço abre sem sair da lista
        wait(&mut app);
        assert_eq!((app.focus, app.doc.path.clone()), (Focus::Side, d.join("a.txt")));
        press(&mut app, "j"); // o documento aberto continua na tela
        assert_eq!(app.doc.path, d.join("a.txt"));
        press(&mut app, "\te");
        assert_eq!(app.edit, Some(d.join("a.txt")), "na leitura, edita o documento aberto");
        press(&mut app, "\x1b\x1b");
        assert!(!app.has_open() && app.doc.lines.is_empty());
        press(&mut app, "\n");
        wait(&mut app);
        assert_eq!((app.focus, app.doc.path.clone()), (Focus::Main, d.join("b2.txt")));
    }

    #[test]
    fn properties_popup() {
        let mut app = App::new(fixture("props"), None, 80, flat());
        press(&mut app, "ji");
        assert_eq!(app.mode, Mode::Props);
        assert!(app.props.as_ref().unwrap().fields.iter().any(|f| f.1 == "a.txt"));
        press(&mut app, "\x1b");
        assert!(app.props.is_none() && app.mode == Mode::Normal && !app.has_open());
    }

    #[test]
    fn filter_list() {
        let mut app = App::new(fixture("filter"), None, 80, flat());
        press(&mut app, "/B1");
        assert_eq!((app.view.len(), name(&app)), (1, "b10.txt".into()));
        press(&mut app, "zzz");
        assert!(app.current().is_none());
        press(&mut app, "\x1b");
        assert_eq!(app.view.len(), 4);
        press(&mut app, "/b2\n");
        assert_eq!((app.focus, name(&app)), (Focus::Main, "b2.txt".into()));
    }

    #[test]
    fn search_cycles_through_hits() {
        let mut app = App::new(fixture("search"), Some("a.txt".into()), 80, flat());
        wait(&mut app);
        press(&mut app, "/alvo\n");
        assert_eq!(app.hit, Some((1, 5)));
        press(&mut app, "n");
        assert_eq!(app.hit, Some((3, 0)));
        press(&mut app, "n");
        assert_eq!(app.hit, Some((3, 9)));
        press(&mut app, "n");
        assert_eq!(app.hit, Some((1, 5)));
        press(&mut app, "N");
        assert_eq!(app.hit, Some((3, 9)));
        press(&mut app, "N");
        assert_eq!(app.hit, Some((3, 0)));
        press(&mut app, "/nada\n");
        assert_eq!(app.hit, None);
        assert!(app.message.is_some());
    }

    #[test]
    fn end_key_follows_loading_document() {
        let mut app = App::new(fixture("follow"), Some("a.txt".into()), 80, flat());
        wait(&mut app);
        app.doc.done = false;
        app.focus = Focus::Main;
        press(&mut app, "G");
        app.doc.lines.extend((0..100).map(|i| Line::plain(i.to_string())));
        app.layout(80, 10);
        assert_eq!(app.scroll, app.max_scroll());
        press(&mut app, "k"); // rolar cancela o acompanhamento
        let at = app.scroll;
        app.doc.lines.push(Line::plain("novo"));
        app.doc.done = true;
        app.layout(80, 10);
        assert_eq!(app.scroll, at);
    }

    #[test]
    fn follows_external_changes() {
        let d = fixture("watch");
        let mut app = App::new(d.clone(), Some("a.txt".into()), 80, flat());
        wait(&mut app);
        fs::write(d.join("a.txt"), "novo conteúdo").unwrap();
        assert!(app.tick());
        wait(&mut app);
        assert_eq!(app.doc.lines[0].text, "novo conteúdo");
        fs::remove_dir_all(&d).unwrap();
        assert!(app.tick());
        assert!(app.dir.exists());
    }

    fn finish(app: &mut App) {
        let t = Instant::now();
        while app.job.is_some() {
            app.poll();
            assert!(t.elapsed() < Duration::from_secs(30), "operação não terminou");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn ctrl(app: &mut App, c: char) {
        app.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
    }

    fn tree_labels(app: &App) -> Vec<String> {
        let t = app.tree.as_ref().unwrap();
        t.nodes.iter().map(|n| format!("{}{}", "-".repeat(n.depth), n.entry.label)).collect()
    }

    #[test]
    fn tree_navigation() {
        let d = fixture("tree");
        let root = d.file_name().unwrap().to_str().unwrap().to_string();
        let mut app = App::new(d.clone(), None, 80, Prefs::default());
        assert_eq!(tree_labels(&app), [root.as_str(), "-sub", "-a.txt", "-b2.txt", "-b10.txt"]);
        press(&mut app, "jl"); // abre "sub", que vira a pasta atual
        assert_eq!((app.dir.clone(), tree_labels(&app)[2].as_str()), (d.join("sub"), "--dentro"));
        press(&mut app, "\n"); // recolhe
        assert_eq!(app.tree.as_ref().unwrap().nodes.len(), 5);
        press(&mut app, "/b1");
        assert_eq!(app.cursor().unwrap().0, d.join("b10.txt"));
        assert!(!app.has_open());
        press(&mut app, "\n");
        wait(&mut app);
        assert!(app.reading());
        press(&mut app, "\x1b\x1b");
        assert!(!app.has_open() && app.focus == Focus::Side);
        press(&mut app, "hh"); // raiz e depois a pasta de cima
        assert_eq!(app.dir, d.parent().unwrap());
        assert_eq!(app.cursor().unwrap().0, d);
        assert!(tree_labels(&app).contains(&"--a.txt".to_string()), "ramos abertos são mantidos");
        fs::write(d.join("novo.txt"), "").unwrap();
        assert!(app.tick());
        assert!(tree_labels(&app).contains(&"--novo.txt".to_string()));
    }

    #[test]
    fn create_rename_and_errors() {
        for tree in [false, true] {
            let d = fixture(&format!("create{tree}"));
            let mut app = App::new(d.clone(), None, 80, Prefs { tree, ..Default::default() });
            press(&mut app, "Nnova pasta\n");
            assert!(d.join("nova pasta").is_dir());
            assert_eq!(app.cursor().unwrap().0, d.join("nova pasta"));
            press(&mut app, "g");
            press(&mut app, if tree { "" } else { "/a.t\x1b" });
            press(&mut app, "n");
            let dest = if tree { d.clone() } else { app.dir.clone() };
            press(&mut app, "a.txt\n"); // já existe: continua perguntando
            assert!(app.mode == Mode::Prompt && app.message.is_some());
            press(&mut app, "\x08\x08\x08md\n");
            assert_eq!(fs::read(dest.join("a.md")).unwrap(), b"");
            assert_eq!(app.cursor().unwrap().0, d.join("a.md"));
            press(&mut app, "R-x\n"); // cursor antes da extensão
            assert!(d.join("a-x.md").exists() && !d.join("a.md").exists());
            press(&mut app, "R\x08\x08\x08b2\x1b");
            assert!(d.join("a-x.md").exists());
            assert!(!app.has_open(), "criar ou renomear não abre");
        }
    }

    #[test]
    fn rename_folder_keeps_context() {
        let d = fixture("renamedir");
        fs::write(d.join("sub/doc.txt"), "oi").unwrap();
        let mut app = App::new(d.join("sub"), Some("doc.txt".into()), 80, Prefs::default());
        wait(&mut app);
        press(&mut app, "\tghR2\n"); // Tab para a árvore, raiz, sobe e renomeia "sub"
        assert!(d.join("sub2/doc.txt").exists());
        wait(&mut app);
        assert_eq!(app.doc.path, d.join("sub2/doc.txt"));
        assert_eq!(app.doc.lines[0].text, "oi");
    }

    #[test]
    fn copy_cut_paste_and_move() {
        let d = fixture("paste");
        let mut app = App::new(d.clone(), Some("a.txt".into()), 80, flat());
        wait(&mut app);
        press(&mut app, "\x1b\x1b");
        ctrl(&mut app, 'c');
        ctrl(&mut app, 'v');
        finish(&mut app);
        assert_eq!(name(&app), "a (cópia).txt");
        press(&mut app, "xgl"); // recorta e entra em "sub"
        press(&mut app, "p");
        finish(&mut app);
        assert_eq!((app.dir.clone(), name(&app)), (d.join("sub"), "a (cópia).txt".into()));
        assert!(!d.join("a (cópia).txt").exists() && app.clipboard.is_none());
        press(&mut app, "m..\n"); // ".." relativo à pasta atual, após o caminho sugerido
        finish(&mut app);
        assert!(d.join("a (cópia).txt").exists() && !d.join("sub/a (cópia).txt").exists());
        assert_eq!(fs::read_to_string(d.join("a.txt")).unwrap(), "um\ndois alvo\ntres\nALVO fim alvo\n");
    }

    #[test]
    fn change_permissions() {
        use std::os::unix::fs::PermissionsExt;
        for tree in [false, true] {
            let d = fixture(&format!("perms{tree}"));
            let set = |p: &str, m| fs::set_permissions(d.join(p), fs::Permissions::from_mode(m)).unwrap();
            let mode = |p: &str| fs::metadata(d.join(p)).unwrap().permissions().mode() & 0o777;
            for (p, m) in [("sub", 0o755), ("a.txt", 0o644), ("sub/dentro", 0o755)] {
                set(p, m);
            }
            fs::write(d.join("sub/f"), "").unwrap();
            set("sub/f", 0o644);
            let mut app = App::new(d.clone(), None, 80, Prefs { tree, ..Default::default() });
            press(&mut app, if tree { "jjP" } else { "jP" });
            assert_eq!(app.mode, Mode::Perms);
            press(&mut app, "1\x1b");
            assert!(app.job.is_none() && app.mode == Mode::Normal && mode("a.txt") == 0o644, "Esc não altera");
            press(&mut app, "P1\n");
            assert!(app.job.is_none() && app.mode == Mode::Perms, "Enter na grade só leva ao botão");
            press(&mut app, "h\n"); // botão Cancelar
            assert!(app.job.is_none() && app.mode == Mode::Normal && mode("a.txt") == 0o644);
            press(&mut app, "P1jl \t\t\n"); // só o dono, mais "grupo altera"; botão Aplicar
            finish(&mut app);
            assert_eq!(mode("a.txt"), 0o620);
            assert_eq!(app.cursor().unwrap().0, d.join("a.txt"), "a seleção não muda");
            press(&mut app, "kP1c\n\n");
            finish(&mut app);
            assert_eq!((mode("sub"), mode("sub/dentro"), mode("sub/f")), (0o700, 0o700, 0o600));
            press(&mut app, "P\n\n");
            assert!(app.job.is_none(), "sem mudança não há operação");
        }
    }

    #[test]
    fn delete_needs_confirmation() {
        let d = fixture("delete");
        let mut app = App::new(d.clone(), Some("a.txt".into()), 80, flat());
        wait(&mut app);
        press(&mut app, "\x1b\x7f");
        assert_eq!(app.mode, Mode::Confirm);
        press(&mut app, "n");
        assert!(app.job.is_none() && d.join("a.txt").exists());
        press(&mut app, "\x7fD");
        finish(&mut app);
        assert!(!d.join("a.txt").exists() && !app.has_open());
        assert_eq!(app.entries.len(), 3);
    }

    fn found(app: &mut App) {
        crate::search::tests::complete(app.finder.as_mut().expect("sem busca"));
    }

    #[test]
    fn find_files_and_act_on_results() {
        let d = fixture("find");
        fs::write(d.join("sub/dentro/Anotação.txt"), "x").unwrap();
        let mut app = App::new(d.clone(), None, 80, Prefs::default());
        press(&mut app, "fanotacao\n");
        found(&mut app);
        assert!(app.in_results() && !app.has_open(), "buscar não abre nada");
        assert_eq!(app.cursor().unwrap().0, d.join("sub/dentro/Anotação.txt"));
        press(&mut app, "\n");
        wait(&mut app);
        assert!(app.reading());
        press(&mut app, "\x1b");
        assert!(app.in_results(), "volta aos resultados");
        press(&mut app, "R2\n");
        assert_eq!(app.finder.as_ref().unwrap().hits[0].rel, "sub/dentro/Anotação2.txt");
        press(&mut app, "o");
        assert!(app.finder.is_none());
        assert_eq!((app.dir.clone(), name(&app)), (d.join("sub/dentro"), "Anotação2.txt".into()));
        ctrl(&mut app, 'f');
        press(&mut app, "anotacao\n");
        found(&mut app);
        press(&mut app, "\x7fD");
        finish(&mut app);
        assert!(app.finder.as_ref().unwrap().hits.is_empty());
        press(&mut app, "\x1b");
        assert!(app.finder.is_none());
    }

    #[test]
    fn find_in_content_opens_at_line() {
        let d = fixture("grep");
        let body = "# T\n\n".to_string() + &"linha\n\n".repeat(200) + "aqui o Segredo está\n";
        fs::write(d.join("sub/doc.md"), body).unwrap();
        let mut app = App::new(d.clone(), None, 80, flat());
        press(&mut app, "Fsegredo\n");
        found(&mut app);
        assert_eq!(app.finder.as_ref().unwrap().hits[0].line, 402);
        press(&mut app, "\n");
        wait(&mut app);
        assert_eq!(app.hit, Some((402, 7)));
        let shown = app.rows[app.scroll].line..app.rows[app.scroll].line + app.view_height;
        assert!(shown.contains(&402));
        press(&mut app, "\x1bFnao existe\n");
        found(&mut app);
        press(&mut app, "\njG o\x1b"); // sem resultados nada pode quebrar
        assert!(app.finder.is_none() && !app.has_open());
    }

    /// Como a interface: recebe, desenha e repete até nada mais chegar.
    fn settle(app: &mut App) {
        loop {
            wait(app);
            if !app.loading {
                return;
            }
        }
    }

    fn top_text(app: &App) -> &str {
        &app.doc.lines[app.rows[app.scroll].line].text
    }

    fn big(d: &Path, lines: usize) -> PathBuf {
        let mut t = String::new();
        for i in 1..=lines {
            t.push_str(&format!(
                "2026-12-18 10:00:00 INFO linha {i}{}\n",
                if i % 100_000 == 7 { " AGULHA" } else { "" }
            ));
        }
        let p = d.join("grande.log");
        fs::write(&p, t).unwrap();
        p
    }

    #[test]
    fn large_file_is_read_in_windows() {
        let d = fixture("window");
        let p = big(&d, 300_000);
        let gz = d.join("grande.log.gz");
        crate::archive::compress(&p, &gz, &Default::default(), &mut false).unwrap();
        for file in ["grande.log", "grande.log.gz"] {
            let mut app = App::new(d.clone(), Some(file.into()), 80, flat());
            settle(&mut app);
            assert!(app.doc.window.is_some() && top_text(&app).ends_with("linha 1"));
            // Rolar não pula nem repete linhas na troca de trecho.
            let mut expected = 1;
            while expected < 120_000 {
                assert!(top_text(&app).contains(&format!("linha {expected}")), "{} x {expected}", top_text(&app));
                assert_eq!(app.line_number(app.rows[app.scroll].line), Some(expected));
                app.scroll_by(18);
                expected += 18;
                settle(&mut app);
            }
            press(&mut app, "G");
            settle(&mut app);
            let last = app.rows[app.scroll + app.view_height - 1].line;
            assert!(app.doc.lines[last].text.ends_with("linha 300000"));
            assert_eq!(app.line_number(last), Some(300_000));
            press(&mut app, "kkk");
            settle(&mut app);
            assert!(top_text(&app).ends_with(&format!("linha {}", 300_000 - app.view_height + 1 - 3)));
            press(&mut app, "g");
            settle(&mut app);
            assert!(top_text(&app).ends_with("linha 1"));
            let at = |app: &App| app.line_number(app.hit.unwrap().0).unwrap();
            press(&mut app, "/agulha\n");
            settle(&mut app);
            assert_eq!(at(&app), 7);
            for want in [100_007, 200_007, 7] {
                press(&mut app, "n");
                settle(&mut app);
                assert_eq!(at(&app), want, "{file}");
            }
            for want in [200_007, 100_007, 7, 200_007] {
                press(&mut app, "N");
                settle(&mut app);
                assert_eq!(at(&app), want, "{file}");
            }
            assert_eq!(app.doc.lines[app.hit.unwrap().0].text[app.hit.unwrap().1..], *"AGULHA");
            press(&mut app, "/nada disso\n");
            settle(&mut app);
            assert!(app.hit.is_none() && app.message.as_ref().unwrap().contains("não encontrado"));
        }
        // Resultado de busca muito além do antigo limite de 4 MB.
        let mut app = App::new(d.clone(), None, 80, flat());
        press(&mut app, "Flinha 250000\n");
        found(&mut app);
        assert_eq!(app.finder.as_ref().unwrap().hits.len(), 2, "acha também no .gz");
        press(&mut app, "\n");
        settle(&mut app);
        assert_eq!(app.line_number(app.hit.unwrap().0), Some(250_000));
    }

    #[test]
    fn one_huge_line_can_be_read() {
        let d = fixture("hugeline");
        let text: String = (0..900_000).map(|i| format!("{i:07} ")).collect();
        fs::write(d.join("x.txt"), &text).unwrap();
        let mut app = App::new(d, Some("x.txt".into()), 88, flat());
        settle(&mut app);
        for _ in 0..1500 {
            app.scroll_by(400);
            settle(&mut app);
        }
        let last = app.rows.last().unwrap();
        assert!(app.doc.lines[last.line].text.trim_end().ends_with("0899999"));
        press(&mut app, "g");
        settle(&mut app);
        assert!(top_text(&app).starts_with("0000000"));
    }

    #[test]
    fn follow_mode() {
        use std::io::Write;
        let d = fixture("tail");
        for lines in [50, 200_000] {
            let p = big(&d, lines);
            let mut app = App::new(d.clone(), Some("grande.log".into()), 80, flat());
            settle(&mut app);
            press(&mut app, "F");
            settle(&mut app);
            let add = |t: &str| fs::OpenOptions::new().append(true).open(&p).unwrap().write_all(t.as_bytes()).unwrap();
            for n in 0..3 {
                add(&format!("novo {n}\n"));
                assert!(app.tick(), "percebe o arquivo crescer");
                settle(&mut app);
                assert_eq!(app.doc.lines[app.rows[app.scroll + app.view_height - 1].line].text, format!("novo {n}"));
            }
            assert!(app.follow);
            press(&mut app, "k"); // subir para de acompanhar
            let top = top_text(&app).to_string();
            add("depois\n");
            app.tick();
            settle(&mut app);
            assert!(!app.follow && top_text(&app) == top);
        }
    }

    #[test]
    fn compress_and_extract() {
        let d = fixture("zip");
        fs::write(d.join("sub/dentro/x.txt"), "oi").unwrap();
        let mut app = App::new(d.clone(), None, 80, flat());
        press(&mut app, "C\n"); // sub.zip, ao lado
        finish(&mut app);
        assert_eq!(name(&app), "sub.zip");
        press(&mut app, "\n");
        settle(&mut app);
        assert!(app.doc.lines.iter().any(|l| l.text.ends_with("sub/dentro/x.txt")), "{:?}", app.doc.lines);
        press(&mut app, "X\n"); // "sub" existe: sugere "sub (2)"
        finish(&mut app);
        assert_eq!(fs::read_to_string(d.join("sub (2)/sub/dentro/x.txt")).unwrap(), "oi");
        press(&mut app, "\x1b\x1bG");
        app.reveal(&d.join("a.txt"));
        press(&mut app, "X");
        assert!(app.mode == Mode::Normal && app.message.is_some(), "texto comum não é extraído");
        press(&mut app, "C\x15");
        press(&mut app, "\x1bC");
        let p = app.prompt.as_mut().unwrap();
        p.input.text = "sub.zip".into();
        press(&mut app, "\n");
        assert!(app.mode == Mode::Prompt && app.job.is_none(), "não sobrescreve");
    }

    #[test]
    fn office_search_goes_to_the_text() {
        let d = fixture("office");
        let body: String = (0..80).map(|i| format!("<w:p><w:r><w:t>parágrafo {i} com bastante texto para quebrar a linha em painéis estreitos</w:t></w:r></w:p>")).collect();
        let doc = format!("<w:document><w:body>{body}<w:p><w:r><w:t>o segredo</w:t></w:r></w:p></w:body></w:document>");
        let p = crate::preview::office::tests::make("busca.docx", &[("word/document.xml", &doc)]);
        fs::copy(p, d.join("doc.docx")).unwrap();
        let mut app = App::new(d, None, 40, flat());
        press(&mut app, "FSegredo\n");
        found(&mut app);
        press(&mut app, "\n");
        settle(&mut app);
        assert_eq!(app.doc.lines[app.hit.unwrap().0].text, "o segredo");
    }
}
