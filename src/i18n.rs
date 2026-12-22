//! Tradução da interface.
//!
//! O texto-fonte fica em inglês, no próprio código, dentro de `tr!`, `trn!`
//! ou `n_!`. As traduções ficam em `po/*.po` (formato gettext, editável no
//! Poedit ou no Weblate) e são embutidas no binário. Um teste garante que
//! todo texto tem tradução em todos os idiomas.
//!
//! Marcadores `{}` recebem os argumentos em ordem; `{0}`, `{1}` permitem que
//! a tradução mude a ordem.

use std::collections::HashMap;
use std::fmt::{Display, Write};
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    En,
    PtBr,
    Es,
    Fr,
}

/// Idiomas oferecidos, com o código aceito em `--lang` e `MONKNUX_LANG`.
pub const LANGS: &[(Lang, &str, &str)] = &[
    (Lang::En, "en", "English"),
    (Lang::PtBr, "pt-BR", "Português (Brasil)"),
    (Lang::Es, "es", "Español"),
    (Lang::Fr, "fr", "Français"),
];

/// Variável que fixa o idioma; também chega aos processos auxiliares.
pub const ENV: &str = "MONKNUX_LANG";

const CATALOGS: &[(Lang, &str)] = &[
    (Lang::PtBr, include_str!("../po/pt_BR.po")),
    (Lang::Es, include_str!("../po/es.po")),
    (Lang::Fr, include_str!("../po/fr.po")),
];

impl Lang {
    /// Reconhece `pt_BR.UTF-8`, `pt-BR`, `es_ES`, `fr`, `C`...
    pub fn parse(s: &str) -> Option<Lang> {
        let code = s.split(['.', '@']).next()?.to_ascii_lowercase().replace('-', "_");
        match code.split('_').next()? {
            "en" | "c" | "posix" => Some(Lang::En),
            "pt" => Some(Lang::PtBr),
            "es" => Some(Lang::Es),
            "fr" => Some(Lang::Fr),
            _ => None,
        }
    }

    pub fn code(self) -> &'static str {
        LANGS.iter().find(|l| l.0 == self).map_or("en", |l| l.1)
    }

    /// Português e francês tratam o zero como singular.
    fn singular(self, n: u64) -> bool {
        match self {
            Lang::PtBr | Lang::Fr => n <= 1,
            Lang::En | Lang::Es => n == 1,
        }
    }
}

/// Ordem do gettext: `MONKNUX_LANG`, `LANGUAGE`, `LC_ALL`, `LC_MESSAGES`, `LANG`.
/// O primeiro idioma suportado vence; sem nenhum, inglês.
pub fn detect(get: impl Fn(&str) -> Option<String>) -> Lang {
    let set = |v: &str| get(v).filter(|s| !s.is_empty());
    if let Some(l) = set(ENV).and_then(|s| Lang::parse(&s)) {
        return l;
    }
    // LANGUAGE só vale quando há um locale definido, como no gettext.
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|v| set(v));
    if let Some(list) = set("LANGUAGE").filter(|_| locale.as_deref().is_some_and(|l| l != "C" && l != "POSIX"))
        && let Some(l) = list.split(':').find_map(Lang::parse)
    {
        return l;
    }
    locale.and_then(|l| Lang::parse(&l)).unwrap_or(Lang::En)
}

#[cfg(test)]
thread_local! {
    /// Nos testes a interface fica em português, que é o que eles conferem.
    pub static TEST_LANG: std::cell::Cell<Lang> = const { std::cell::Cell::new(Lang::PtBr) };
}

#[cfg(test)]
pub fn lang() -> Lang {
    TEST_LANG.with(|l| l.get())
}

#[cfg(not(test))]
pub fn lang() -> Lang {
    static LANG: OnceLock<Lang> = OnceLock::new();
    *LANG.get_or_init(|| detect(|v| std::env::var(v).ok()))
}

enum Msg {
    One(String),
    Plural(String, String),
}

fn catalog(lang: Lang) -> Option<&'static HashMap<String, Msg>> {
    static TABLES: [OnceLock<HashMap<String, Msg>>; 3] = [OnceLock::new(), OnceLock::new(), OnceLock::new()];
    let i = CATALOGS.iter().position(|c| c.0 == lang)?;
    Some(TABLES[i].get_or_init(|| parse_po(CATALOGS[i].1).into_iter().filter_map(|e| e.into_msg()).collect()))
}

/// Tradução de um texto marcado com `n_!` ou `tr!`.
pub fn tr(msgid: &'static str) -> &'static str {
    match catalog(lang()).and_then(|c| c.get(msgid)) {
        Some(Msg::One(s)) => s,
        _ => msgid,
    }
}

/// Forma singular ou plural para `n`.
pub fn trn(n: u64, one: &'static str, many: &'static str) -> &'static str {
    let lang = lang();
    let single = lang.singular(n);
    match catalog(lang).and_then(|c| c.get(one)) {
        Some(Msg::Plural(a, b)) => {
            if single {
                a
            } else {
                b
            }
        }
        _ if single => one,
        _ => many,
    }
}

/// Troca `{}` pelos argumentos em ordem e `{N}` pelo argumento N.
pub fn fill(template: &str, args: &[&dyn Display]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut next = 0;
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            out.push_str(&rest[open..]);
            return out;
        };
        let inside = &after[..close];
        let index = if inside.is_empty() {
            next += 1;
            Some(next - 1)
        } else {
            inside.parse::<usize>().ok()
        };
        match index.and_then(|i| args.get(i)) {
            Some(a) => {
                let _ = write!(out, "{a}");
            }
            None => out.push_str(&rest[open..open + close + 2]),
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    out
}

/// Data numérica no formato do idioma: 2026-12-22 em inglês, 22/12/2026 nos demais.
pub fn date(y: impl Display, m: impl Display, d: impl Display) -> String {
    match lang() {
        Lang::En => format!("{y}-{m}-{d}"),
        _ => format!("{d}/{m}/{y}"),
    }
}

/// Separador de milhares: 1,234 em inglês, 1.234 em português e espanhol, 1 234 em francês.
pub fn thousands_separator() -> char {
    match lang() {
        Lang::En => ',',
        Lang::PtBr | Lang::Es => '.',
        Lang::Fr => ' ',
    }
}

/// Texto traduzido, com argumentos opcionais no lugar de `{}`.
#[macro_export]
macro_rules! tr {
    ($s:literal) => {
        $crate::i18n::tr($s)
    };
    ($s:literal, $($a:expr),+ $(,)?) => {
        $crate::i18n::fill($crate::i18n::tr($s), &[$(&$a as &dyn std::fmt::Display),+])
    };
}

/// Singular ou plural conforme `n`; `n` é o primeiro argumento do texto.
#[macro_export]
macro_rules! trn {
    // `trn!(n => mostrado, ...)`: escolhe a forma por `n`, mas exibe outro valor.
    ($n:expr => $shown:expr, $one:literal, $many:literal $(,)?) => {
        $crate::i18n::fill($crate::i18n::trn($n as u64, $one, $many), &[&$shown as &dyn std::fmt::Display])
    };
    ($n:expr, $one:literal, $many:literal $(, $a:expr)* $(,)?) => {{
        let n = $n;
        $crate::i18n::fill($crate::i18n::trn(n as u64, $one, $many), &[&n as &dyn std::fmt::Display $(, &$a as &dyn std::fmt::Display)*])
    }};
}

/// Marca um texto para tradução sem traduzir agora (tabelas `const`).
/// Na hora de mostrar, passe por `i18n::tr`.
#[macro_export]
macro_rules! n_ {
    ($s:literal) => {
        $s
    };
}

/// Entrada de um arquivo `.po`.
#[derive(Default, Debug)]
pub struct PoEntry {
    pub id: String,
    pub plural: Option<String>,
    pub strs: Vec<String>,
    pub fuzzy: bool,
}

impl PoEntry {
    fn into_msg(self) -> Option<(String, Msg)> {
        if self.id.is_empty() || self.fuzzy || self.strs.iter().any(String::is_empty) {
            return None;
        }
        let mut s = self.strs.into_iter();
        let msg = match self.plural {
            None => Msg::One(s.next()?),
            Some(_) => Msg::Plural(s.next()?, s.next()?),
        };
        Some((self.id, msg))
    }
}

/// Leitor do subconjunto de gettext usado aqui: msgid, msgid_plural,
/// msgstr, msgstr[N], textos em várias linhas e a marca `fuzzy`.
pub fn parse_po(text: &str) -> Vec<PoEntry> {
    #[derive(Clone, Copy)]
    enum Field {
        None,
        Id,
        Plural,
        Str(usize),
    }
    let mut out = vec![];
    let mut cur = PoEntry::default();
    let mut field = Field::None;
    let mut started = false;
    let mut fuzzy = false;
    let finish = |cur: &mut PoEntry, out: &mut Vec<PoEntry>, started: &mut bool| {
        if *started {
            out.push(std::mem::take(cur));
        }
        *started = false;
    };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(flags) = line.strip_prefix("#,") {
            fuzzy |= flags.split(',').any(|f| f.trim() == "fuzzy");
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        let (key, value) = match line.find(' ') {
            Some(i) if !line.starts_with('"') => (&line[..i], line[i + 1..].trim()),
            _ => ("", line),
        };
        let value = unquote(value);
        match key {
            "msgid" => {
                finish(&mut cur, &mut out, &mut started);
                started = true;
                cur.fuzzy = std::mem::take(&mut fuzzy);
                cur.id = value;
                field = Field::Id;
            }
            "msgid_plural" => {
                cur.plural = Some(value);
                field = Field::Plural;
            }
            "msgctxt" => field = Field::None,
            _ if key.starts_with("msgstr") => {
                let n = key.strip_prefix("msgstr[").and_then(|k| k.strip_suffix(']')).and_then(|k| k.parse().ok());
                let n = n.unwrap_or(0);
                if cur.strs.len() <= n {
                    cur.strs.resize(n + 1, String::new());
                }
                cur.strs[n] = value;
                field = Field::Str(n);
            }
            "" => match field {
                Field::Id => cur.id.push_str(&value),
                Field::Plural => cur.plural.get_or_insert_default().push_str(&value),
                Field::Str(n) => cur.strs[n].push_str(&value),
                Field::None => {}
            },
            _ => {}
        }
    }
    finish(&mut cur, &mut out, &mut started);
    out
}

fn unquote(s: &str) -> String {
    let s = s.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(s);
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(c) => out.push(c),
            None => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn detects_language() {
        let env = |pairs: &'static [(&str, &str)]| move |k: &str| pairs.iter().find(|p| p.0 == k).map(|p| p.1.into());
        assert_eq!(detect(env(&[])), Lang::En);
        assert_eq!(detect(env(&[("LANG", "pt_BR.UTF-8")])), Lang::PtBr);
        assert_eq!(detect(env(&[("LANG", "pt_PT.UTF-8")])), Lang::PtBr);
        assert_eq!(detect(env(&[("LANG", "de_DE.UTF-8")])), Lang::En);
        assert_eq!(detect(env(&[("LANG", "es_MX.UTF-8"), ("LC_ALL", "fr_CA.UTF-8")])), Lang::Fr);
        assert_eq!(detect(env(&[("LANG", "fr_FR.UTF-8"), ("LC_MESSAGES", "C")])), Lang::En);
        assert_eq!(detect(env(&[("LANG", "en_US.UTF-8"), ("LANGUAGE", "de:es:en")])), Lang::Es);
        assert_eq!(detect(env(&[("LANG", "C"), ("LANGUAGE", "es")])), Lang::En, "como no gettext");
        assert_eq!(detect(env(&[("LANG", "pt_BR.UTF-8"), ("MONKNUX_LANG", "fr")])), Lang::Fr);
        assert_eq!(detect(env(&[("LANG", "pt_BR.UTF-8"), ("MONKNUX_LANG", "xx")])), Lang::PtBr);
        assert_eq!(Lang::parse("es-419"), Some(Lang::Es));
    }

    #[test]
    fn fills_placeholders() {
        assert_eq!(fill("{} de {}", &[&1, &"b"]), "1 de b");
        assert_eq!(fill("{1} antes de {0}", &[&"a", &"b"]), "b antes de a");
        assert_eq!(fill("sem {} e {}", &[&"um"]), "sem um e {}");
        assert_eq!(fill("aberto {", &[]), "aberto {");
        assert_eq!(trn!(1, "{} item", "{} items"), "1 item");
        assert_eq!(trn!(0, "{} item", "{} items"), "0 item", "zero é singular em português");
        assert_eq!(trn!(3, "{} item", "{} items"), "3 itens");
    }

    #[test]
    fn reads_po() {
        let po = "# c\nmsgid \"\"\nmsgstr \"Header\\n\"\n\n#, fuzzy\nmsgid \"a\"\nmsgstr \"x\"\n\n\
                  msgid \"\"\n\"b \\\"q\\\"\\n\"\nmsgstr \"c\"\n\"d\"\n\nmsgid \"{} f\"\nmsgid_plural \"{} fs\"\n\
                  msgstr[0] \"{} g\"\nmsgstr[1] \"{} gs\"\n";
        let e = parse_po(po);
        assert_eq!(e.len(), 4);
        assert!(e[1].fuzzy && !e[2].fuzzy);
        assert_eq!((e[2].id.as_str(), e[2].strs[0].as_str()), ("b \"q\"\n", "cd"));
        assert_eq!((e[3].plural.as_deref(), e[3].strs[1].as_str()), (Some("{} fs"), "{} gs"));
    }

    /// Texto marcado no código: (msgid, plural, arquivo).
    fn source_messages() -> Vec<(String, Option<String>, String)> {
        fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    out.push(p);
                }
            }
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = vec![];
        walk(&root.join("src"), &mut files);
        files.sort();
        let mut out: Vec<(String, Option<String>, String)> = vec![];
        for f in files {
            let src = std::fs::read_to_string(&f).unwrap();
            // Este arquivo traz exemplos que não são texto da interface.
            if f.ends_with("i18n.rs") {
                continue;
            }
            let rel = f.strip_prefix(root).unwrap().display().to_string();
            for (mac, n) in [("tr!(", 1), ("n_!(", 1), ("trn!(", 2)] {
                let mut rest = src.as_str();
                while let Some(i) = rest.find(mac) {
                    rest = &rest[i + mac.len()..];
                    // trn!: o primeiro argumento é o número.
                    let mut s = rest;
                    if n == 2 {
                        let Some(q) = s.find('"') else { break };
                        s = &s[q..];
                    }
                    let mut lits = vec![];
                    for _ in 0..n {
                        s = s.trim_start().trim_start_matches(',').trim_start();
                        let (lit, after) = rust_literal(s).unwrap_or_else(|| panic!("{rel}: {mac} sem texto literal"));
                        lits.push(lit);
                        s = after;
                    }
                    let id = lits.remove(0);
                    let plural = lits.pop();
                    if !out.iter().any(|m| m.0 == id) {
                        out.push((id, plural, rel.clone()));
                    }
                }
            }
        }
        out
    }

    /// Lê um literal `"..."` do começo de `s`.
    fn rust_literal(s: &str) -> Option<(String, &str)> {
        let body = s.strip_prefix('"')?;
        let mut out = String::new();
        let mut chars = body.char_indices();
        while let Some((i, c)) = chars.next() {
            match c {
                '"' => return Some((out, &body[i + 1..])),
                '\\' => match chars.next()?.1 {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    '\n' => {
                        // Continuação de linha: pula o espaço inicial.
                        while chars.clone().next().is_some_and(|(_, c)| c.is_whitespace()) {
                            chars.next();
                        }
                    }
                    c => out.push(c),
                },
                c => out.push(c),
            }
        }
        None
    }

    fn placeholders(s: &str) -> Vec<String> {
        let mut v: Vec<String> =
            s.match_indices('{').filter_map(|(i, _)| s[i..].find('}').map(|j| s[i..i + j + 1].to_string())).collect();
        // `{}` e `{N}` contam como o mesmo argumento; a ordem pode mudar.
        let mut n = 0;
        for p in &mut v {
            if p == "{}" {
                *p = format!("{{{n}}}");
                n += 1;
            }
        }
        v.sort();
        v
    }

    fn quote(s: &str) -> String {
        let s = s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\t', "\\t");
        format!("\"{s}\"")
    }

    /// Modelo para tradutores. `MONKNUX_UPDATE_POT=1 cargo test` o regrava.
    fn pot(msgs: &[(String, Option<String>, String)]) -> String {
        let mut s = String::from(
            "# Interface text of monknux. Generated by `MONKNUX_UPDATE_POT=1 cargo test`; do not edit.\n\
             msgid \"\"\nmsgstr \"\"\n\"Content-Type: text/plain; charset=UTF-8\\n\"\n",
        );
        for (id, plural, file) in msgs {
            s.push_str(&format!("\n#: {file}\nmsgid {}\n", quote(id)));
            match plural {
                Some(p) => s.push_str(&format!("msgid_plural {}\nmsgstr[0] \"\"\nmsgstr[1] \"\"\n", quote(p))),
                None => s.push_str("msgstr \"\"\n"),
            }
        }
        s
    }

    #[test]
    fn every_message_is_translated() {
        let msgs = source_messages();
        assert!(msgs.len() > 100, "a busca por textos falhou");
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let template = pot(&msgs);
        let pot_path = root.join("po/monknux.pot");
        if std::env::var_os("MONKNUX_UPDATE_POT").is_some() {
            std::fs::write(&pot_path, &template).unwrap();
        }
        assert!(
            std::fs::read_to_string(&pot_path).is_ok_and(|t| t == template),
            "po/monknux.pot está desatualizado: rode MONKNUX_UPDATE_POT=1 cargo test"
        );
        let mut problems = vec![];
        for (lang, text) in CATALOGS {
            let entries = parse_po(text);
            for (id, plural, file) in &msgs {
                match entries.iter().find(|e| &e.id == id) {
                    None => problems.push(format!("{lang:?}: falta {id:?} ({file})")),
                    Some(e) if e.fuzzy || e.strs.is_empty() || e.strs.iter().any(String::is_empty) => {
                        problems.push(format!("{lang:?}: sem tradução para {id:?}"))
                    }
                    Some(e) if e.plural.is_some() != plural.is_some() || (plural.is_some() && e.strs.len() != 2) => {
                        problems.push(format!("{lang:?}: formas de plural erradas em {id:?}"))
                    }
                    Some(_) if placeholders(id).iter().any(|p| p[1..p.len() - 1].parse::<usize>().is_err()) => {
                        problems.push(format!("só {{}} e {{N}} são aceitos em {id:?}"))
                    }
                    Some(e) => {
                        let want = placeholders(id);
                        for s in &e.strs {
                            if placeholders(s) != want {
                                problems.push(format!("{lang:?}: marcadores {{}} diferentes em {id:?} -> {s:?}"));
                            }
                        }
                    }
                }
            }
            for e in entries.iter().filter(|e| !e.id.is_empty()) {
                if !msgs.iter().any(|m| m.0 == e.id) {
                    problems.push(format!("{lang:?}: texto que não existe mais no código: {:?}", e.id));
                }
            }
        }
        assert!(problems.is_empty(), "{} problemas:\n{}", problems.len(), problems.join("\n"));
    }
}
