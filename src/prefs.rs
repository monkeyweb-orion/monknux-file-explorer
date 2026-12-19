//! Preferências de exibição, lembradas entre execuções.

use std::path::PathBuf;

pub struct Prefs {
    pub tree: bool,
    pub icons: bool,
    /// `None` não grava nada (testes).
    pub file: Option<PathBuf>,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs { tree: true, icons: false, file: None }
    }
}

impl Prefs {
    pub fn load() -> Self {
        let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
        let base = base.or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
        let mut p = Prefs { file: base.map(|b| b.join("monknux/config")), ..Default::default() };
        let text = p.file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
        for line in text.lines() {
            match line.trim() {
                "sidebar=lista" => p.tree = false,
                "visao=icones" => p.icons = true,
                _ => {}
            }
        }
        p
    }

    /// Falhas são ignoradas: é só conveniência.
    pub fn save(&self) {
        let Some(f) = &self.file else { return };
        let side = if self.tree { "arvore" } else { "lista" };
        let view = if self.icons { "icones" } else { "lista" };
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(f, format!("sidebar={side}\nvisao={view}\n"));
    }
}
