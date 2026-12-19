//! Árvore de pastas da barra lateral: uma lista achatada dos nós visíveis.

use crate::doc::find_ci;
use crate::files::{Entry, Stamp, stamp};
use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub struct Node {
    pub entry: Entry,
    pub parent: Rc<Path>,
    pub depth: usize,
    pub open: bool,
    /// Versão da pasta quando foi listada (só em nós abertos).
    stamp: Stamp,
}

impl Node {
    pub fn path(&self) -> PathBuf {
        if self.entry.name.is_empty() { self.parent.to_path_buf() } else { self.parent.join(&self.entry.name) }
    }
}

pub struct Tree {
    pub root: PathBuf,
    pub nodes: Vec<Node>,
    pub sel: usize,
    pub offset: usize,
}

pub type Lister<'a> = &'a dyn Fn(&Path) -> io::Result<Vec<Entry>>;

impl Tree {
    pub fn new(root: &Path, list: Lister) -> Tree {
        let mut t = Tree { root: root.into(), nodes: vec![], sel: 0, offset: 0 };
        t.build(&HashSet::new(), list);
        t
    }

    fn build(&mut self, open: &HashSet<PathBuf>, list: Lister) {
        let parent = self.root.parent().unwrap_or(&self.root).into();
        self.nodes = vec![Node { entry: Entry::root(&self.root), parent, depth: 0, open: false, stamp: None }];
        self.expand(0, list);
        let mut i = 1;
        while i < self.nodes.len() {
            if self.nodes[i].entry.is_dir && open.contains(&self.nodes[i].path()) {
                self.expand(i, list);
            }
            i += 1;
        }
    }

    pub fn expand(&mut self, i: usize, list: Lister) {
        if self.nodes[i].open {
            return;
        }
        let path = self.nodes[i].path();
        let version = stamp(&path);
        let Ok(entries) = list(&path) else { return };
        let depth = self.nodes[i].depth + 1;
        let parent: Rc<Path> = path.into();
        self.nodes[i].open = true;
        self.nodes[i].stamp = version;
        let children =
            entries.into_iter().map(|entry| Node { entry, parent: parent.clone(), depth, open: false, stamp: None });
        self.nodes.splice(i + 1..i + 1, children);
        if self.sel > i {
            self.sel = i;
        }
    }

    pub fn collapse(&mut self, i: usize) {
        let depth = self.nodes[i].depth;
        let end = self.nodes[i + 1..].iter().position(|n| n.depth <= depth).map_or(self.nodes.len(), |n| i + 1 + n);
        self.nodes.drain(i + 1..end);
        self.nodes[i].open = false;
        if self.sel > i {
            self.sel = i;
        }
    }

    pub fn parent_of(&self, i: usize) -> Option<usize> {
        (0..i).rev().find(|&j| self.nodes[j].depth < self.nodes[i].depth)
    }

    pub fn current(&self) -> &Node {
        &self.nodes[self.sel]
    }

    fn index(&self, path: &Path) -> Option<usize> {
        if path == self.root {
            return Some(0);
        }
        let (dir, name) = (path.parent()?, path.file_name()?);
        self.nodes.iter().position(|n| n.depth > 0 && n.entry.name == name && *n.parent == *dir)
    }

    pub fn select(&mut self, path: &Path) -> bool {
        let i = self.index(path);
        self.sel = i.unwrap_or(self.sel);
        i.is_some()
    }

    fn opened(&self) -> HashSet<PathBuf> {
        self.nodes.iter().filter(|n| n.open).map(Node::path).collect()
    }

    /// Abre o caminho até `dir` e o seleciona, trocando a raiz se preciso.
    pub fn reveal(&mut self, dir: &Path, list: Lister) {
        if dir.starts_with(&self.root) {
            let mut chain: Vec<&Path> = dir.ancestors().take_while(|a| a.starts_with(&self.root)).collect();
            chain.reverse();
            let mut all = true;
            for p in chain {
                match self.index(p) {
                    Some(i) => self.expand(i, list),
                    // Dentro de uma pasta oculta que não está na lista.
                    None => all = false,
                }
            }
            if all && self.select(dir) {
                return;
            }
        }
        let mut open = self.opened();
        open.extend(self.root.ancestors().map(Path::to_path_buf));
        self.root = dir.into();
        self.offset = 0;
        self.build(&open, list);
        self.sel = 0;
    }

    /// Relê as pastas abertas. `renamed` acompanha uma pasta que mudou de lugar.
    pub fn refresh(&mut self, renamed: Option<(&Path, &Path)>, list: Lister) {
        let map = |p: PathBuf| match renamed {
            Some((old, new)) => relocate(&p, old, new).unwrap_or(p),
            None => p,
        };
        let open = self.opened().into_iter().map(map).collect();
        let sel = map(self.current().path());
        let old = self.sel;
        self.root = map(std::mem::take(&mut self.root));
        self.build(&open, list);
        self.sel = old.min(self.nodes.len() - 1);
        self.select(&sel);
    }

    /// Alguma pasta aberta mudou no disco?
    pub fn changed(&self) -> bool {
        self.nodes.iter().any(|n| n.open && stamp(&n.path()) != n.stamp)
    }

    /// Vai ao próximo nó visível cujo nome contém `needle`.
    pub fn jump(&mut self, needle: &[char], skip: usize, forward: bool) {
        let n = self.nodes.len();
        let hit = (skip..n + skip)
            .map(|d| if forward { (self.sel + d) % n } else { (self.sel + 2 * n - d) % n })
            .find(|&i| find_ci(&self.nodes[i].entry.label, needle, 0).is_some());
        self.sel = hit.unwrap_or(self.sel);
    }
}

/// `path` depois que `old` virou `new`, se `path` estava em `old`.
pub fn relocate(path: &Path, old: &Path, new: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(old).ok()?;
    Some(if rest.as_os_str().is_empty() { new.into() } else { new.join(rest) })
}
