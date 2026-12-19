//! O processo separado que lê documentos, com o executável de verdade.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output};

fn docx(name: &str, body: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("monknux-isolation-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let p = d.join(name);
    let mut z = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
    z.start_file("word/document.xml", zip::write::SimpleFileOptions::default()).unwrap();
    z.write_all(body.as_bytes()).unwrap();
    z.finish().unwrap();
    p
}

fn read(p: &PathBuf) -> Output {
    Command::new(env!("CARGO_BIN_EXE_monknux")).args(["--extract-office-child", "80"]).arg(p).output().unwrap()
}

#[test]
fn office_child_reads_and_contains_bombs() {
    let o = read(&docx("ok.docx", "<w:document><w:p><w:r><w:t>conteúdo</w:t></w:r></w:p></w:document>"));
    assert!(o.status.success());
    assert!(String::from_utf8_lossy(&o.stdout).contains("conteúdo"));
    assert_eq!(o.stdout.last(), Some(&b'E'), "documento completo");

    // Cerca de 60 MB de XML em 260 KB; sem limites, virava mais de 4 GB.
    let cells = r#"<w:tc><w:gridSpan w:val="50"/></w:tc>"#.repeat(1_600_000);
    let p = docx("bomba.docx", &format!("<w:document><w:tbl><w:tr>{cells}"));
    let o = read(&p);
    assert!(o.status.success());
    assert_eq!(o.stdout.last(), Some(&b'C'), "documento cortado");

    std::fs::write(&p, b"PK\x03\x04 lixo").unwrap();
    assert!(!read(&p).status.success());
    std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
}
