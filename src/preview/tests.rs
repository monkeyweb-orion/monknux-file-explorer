use super::*;

fn texts(lines: &[Line]) -> Vec<&str> {
    lines.iter().map(|l| l.text.as_str()).collect()
}

/// Gera um preview completo, aplicando as mensagens como a interface faz.
fn preview(path: &Path) -> Doc {
    let latest = AtomicU64::new(1);
    let (tx, rx) = channel();
    let sink = Sink { id: 1, latest: &latest, tx: &tx };
    let req = Request { id: 1, path: path.into(), raw: false, width: 60, at: At::Start };
    generate(&req, &sink, &mut Worker::default());
    let mut doc = Doc::default();
    for (_, m) in rx.try_iter() {
        match m {
            Msg::Start(d) => doc = d,
            Msg::Append(l) => doc.lines.extend(l),
            Msg::Style(at, spans) => {
                for (l, s) in doc.lines[at..].iter_mut().zip(spans) {
                    l.spans = s;
                }
            }
            _ => {}
        }
    }
    for l in &doc.lines {
        for (end, _) in &l.spans {
            assert!(l.text.is_char_boundary(*end), "estilo fora do texto: {l:?}");
        }
    }
    doc
}

fn file(name: &str, data: &[u8]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("monknux-test-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let p = dir.join(name);
    fs::write(&p, data).unwrap();
    p
}

#[test]
fn highlights_requested_formats() {
    for (name, src) in [
        ("a.rs", "fn main() { let x = \"olá\"; }\n"),
        ("a.py", "def f():\n\treturn 1 # ação\n"),
        ("a.ts", "const a: number = 1;\n"),
        ("a.go", "package main\n"),
        ("a.c", "int main(void) { return 0; }\n"),
        ("a.java", "class A {}\n"),
        ("a.sh", "echo \"$HOME\"\n"),
        ("a.yaml", "chave: valor\n"),
        ("a.yml", "- 1\n"),
        ("a.json", "{\"a\": 1}\n"),
        ("a.toml", "a = 1\n"),
        ("a.sql", "SELECT 1;\n"),
        ("Dockerfile", "FROM alpine\n"),
        ("Makefile", "all:\n\techo oi\n"),
    ] {
        let doc = preview(&file(name, src.as_bytes()));
        let colored = doc.lines.iter().flat_map(|l| &l.spans).any(|s| s.1.fg.is_some());
        assert!(colored, "{name} sem cores: {:?}", doc.lines);
    }
}

#[test]
fn decodes_latin1_utf16_and_binary() {
    let d = preview(&file("latin.txt", b"a\xe7\xe3o"));
    assert_eq!(texts(&d.lines), ["ação"]);
    let d = preview(&file("w.txt", b"\xff\xfeo\0i\0"));
    assert_eq!(texts(&d.lines), ["oi"]);
    let d = preview(&file("bin", b"\x7fELF\0\x01"));
    assert_eq!(d.kind, "binário");
    let d = preview(&file("vazio.txt", b""));
    assert_eq!(d.kind, "vazio");
}

#[test]
fn large_text_opens_in_windows() {
    let d = preview(&file("grande.log", "2026-12-18 10:00:00 ERROR ação\n".repeat(200_000).as_bytes()));
    let w = d.window.as_ref().unwrap();
    assert_eq!((w.start, w.size), (0, Some(200_000 * 33)));
    assert_eq!(w.offsets.len(), d.lines.len());
    assert!(w.end <= WINDOW && d.lines.iter().all(|l| l.text.ends_with("ERROR ação") && l.spans.len() > 2));
    // O que só se lê desde o começo continua limitado.
    let d = preview(&file("grande.md", "linha ação\n\n".repeat(400_000).as_bytes()));
    assert!(d.kind.contains("truncado") && d.lines.last().unwrap().text.contains("limitado"));
}

#[test]
fn compressed_text_and_archives() {
    let src = file("app.log", b"2026-12-18 10:00:00 WARN disco\n");
    let gz = src.with_file_name("app.log.1.gz");
    let _ = fs::remove_file(&gz);
    archive::compress(&src, &gz, &Default::default(), &mut false).unwrap();
    let d = preview(&gz);
    assert_eq!((d.kind.as_str(), texts(&d.lines)), ("log · gz", vec!["2026-12-18 10:00:00 WARN disco"]));
    for name in ["pacote.zip", "pacote.tar.gz", "pacote.tar"] {
        let z = src.with_file_name(name);
        let _ = fs::remove_file(&z);
        archive::compress(&src, &z, &Default::default(), &mut false).unwrap();
        let d = preview(&z);
        assert!(d.kind.starts_with(&name[7..]), "{}", d.kind);
        assert!(d.lines[0].text.ends_with("app.log") && d.lines[0].text.contains("31"), "{:?}", texts(&d.lines));
        assert!(d.lines.last().unwrap().text.starts_with("1 item,"));
    }
}

#[test]
fn json_pretty_preserves_content() {
    let src = r#"{"a":[1.00,{}],"b":"x,{\"y"}"#;
    let (out, cut) = json::pretty(src, 1000);
    assert!(!cut);
    assert_eq!(out, "{\n  \"a\": [\n    1.00,\n    {}\n  ],\n  \"b\": \"x,{\\\"y\"\n}");
    assert!(json::pretty(&"[".repeat(100_000), 10_000).1);
}

#[test]
fn markdown_structure() {
    let src =
        "# Título\n\ntexto **forte**\n\n- um\n- dois\n  1. sub\n\n> cita\n\n```rust\nfn a() {}\n```\n\n[l](http://x)\n";
    let (lines, blocks, _) = markdown::render(src, 60, &|| false);
    assert_eq!(
        texts(&lines),
        [
            "Título",
            "──────",
            "",
            "texto forte",
            "",
            "• um",
            "• dois",
            "  1. sub",
            "",
            "│ cita",
            "",
            "  fn a() {}",
            "",
            "l (http://x)"
        ]
    );
    assert_eq!((blocks[0].first_line, blocks[0].prefix), (11, 2));
}

#[test]
fn markdown_code_in_list_keeps_alignment() {
    let d = preview(&file(
        "l.md",
        "1. passo\n\n   ```rust\n   let a = \"é\";\n   ```\n\n- ```rust\n  let b = 1;\n  let c = 2;\n  ```\n"
            .as_bytes(),
    ));
    assert!(d.lines.iter().any(|l| l.text == "     let a = \"é\";"), "{:?}", texts(&d.lines));
    for l in d.lines.iter().filter(|l| !l.spans.is_empty()) {
        assert_eq!(l.spans.last().unwrap().0, l.text.len(), "{l:?}");
    }
}

#[test]
fn markdown_table_fits_width() {
    let src = format!("| a | b |\n|---|--:|\n| x | {} |\n| y | 1 |\n", "palavra ".repeat(20));
    let (lines, ..) = markdown::render(&src, 40, &|| false);
    use unicode_width::UnicodeWidthStr;
    assert!(lines.iter().all(|l| l.text.width() <= 40), "{:?}", texts(&lines));
    assert!(lines.len() > 5);
}

#[test]
fn special_files_do_not_block() {
    let p = file("x", b"").with_file_name("fifo");
    let c = std::ffi::CString::new(p.to_str().unwrap()).unwrap();
    unsafe { libc::mkfifo(c.as_ptr(), 0o600) };
    assert!(preview(&p).kind.contains("FIFO"));
    assert_eq!(preview(Path::new("/nao/existe")).kind, "erro");
}

#[test]
fn hostile_markdown_stays_small() {
    // 130 KB que, com o prefixo de cada nível em cada linha, passariam de 4 GB.
    let quotes = format!("{}{}", ">".repeat(40_000), "a\\\n".repeat(30_000));
    let (lines, ..) = markdown::render(&quotes, 80, &|| false);
    assert!(lines.len() >= 30_000);
    assert!(lines.iter().map(|l| l.text.len()).sum::<usize>() < 8 << 20);
    // Uma tabela larga com muitas linhas quase vazias.
    let table = format!("{}|\n{}|\n{}", "|a".repeat(2_000), "|-".repeat(2_000), "|b\n".repeat(20_000));
    let (lines, ..) = markdown::render(&table, 80, &|| false);
    assert!(lines.iter().map(|l| l.text.len()).sum::<usize>() < 256 << 20);
    let (_, _, cut) = markdown::render("a\n\nb", 80, &|| true);
    assert!(cut, "pode ser cancelado");
}
