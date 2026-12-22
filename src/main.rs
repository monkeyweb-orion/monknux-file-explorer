#[macro_use]
mod i18n;

mod app;
mod archive;
mod doc;
mod files;
mod ops;
mod perms;
mod prefs;
mod preview;
mod props;
mod search;
mod tree;
mod ui;

use app::App;
use crossterm::event::{self, Event, KeyEventKind};
use crossterm::execute;
use crossterm::terminal::{
    Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use std::ffi::OsString;
use std::io::{self, BufWriter, IsTerminal, Stdout};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::Duration;

type Term = Terminal<CrosstermBackend<BufWriter<Stdout>>>;

fn main() -> ExitCode {
    let mut args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if args.len() == 2 && args[0] == preview::CHILD_FLAG {
        return preview::pdf_child(Path::new(&args[1]));
    }
    if args.len() == 2 && args[0] == preview::INFO_FLAG {
        return preview::pdf_info_child(Path::new(&args[1]));
    }
    if args.len() == 2 && args[0] == preview::SHEET_FLAG {
        return preview::sheet_child(Path::new(&args[1]));
    }
    if args.len() == 3 && args[0] == preview::OFFICE_FLAG {
        return preview::office_child(&args[1].to_string_lossy(), Path::new(&args[2]));
    }
    if let Err(e) = choose_language(&mut args) {
        eprintln!("monknux: {e}");
        return ExitCode::FAILURE;
    }
    match args.first().and_then(|a| a.to_str()) {
        Some("-h" | "--help") => {
            print_help();
            return ExitCode::SUCCESS;
        }
        Some("-V" | "--version") => {
            println!("monknux {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        _ => {}
    }
    let (dir, select) = match start(args.first().map(PathBuf::from)) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("monknux: {e}");
            return ExitCode::FAILURE;
        }
    };
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        eprintln!("monknux: {}", tr!("must run in an interactive terminal"));
        return ExitCode::FAILURE;
    }
    // Um panic no preview é tratado na própria thread; só o da interface
    // deve restaurar o terminal e aparecer para o usuário.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if std::thread::current().name() == Some("main") {
            let _ = leave();
            default_hook(info);
        }
    }));
    let result = run(dir, select);
    let _ = leave();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("monknux: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Tira `--lang X` (ou `--lang=X`) dos argumentos e fixa o idioma.
fn choose_language(args: &mut Vec<OsString>) -> Result<(), String> {
    let Some(i) = args.iter().position(|a| a == "--lang" || a.to_string_lossy().starts_with("--lang=")) else {
        return Ok(());
    };
    let arg = args.remove(i).to_string_lossy().into_owned();
    let value = match arg.strip_prefix("--lang=") {
        Some(v) => v.to_string(),
        None if i < args.len() => args.remove(i).to_string_lossy().into_owned(),
        None => String::new(),
    };
    let Some(lang) = i18n::Lang::parse(&value) else {
        let codes: Vec<&str> = i18n::LANGS.iter().map(|l| l.1).collect();
        return Err(tr!("unknown language \"{}\"; use one of: {}", value, codes.join(", ")));
    };
    // SAFETY: ainda não há outras threads; os processos auxiliares herdam o idioma.
    unsafe { std::env::set_var(i18n::ENV, lang.code()) };
    Ok(())
}

fn print_help() {
    use std::fmt::Write as _;
    let codes: Vec<&str> = i18n::LANGS.iter().map(|l| l.1).collect();
    let mut s = String::new();
    let _ =
        writeln!(s, "monknux {}\n{}\n", env!("CARGO_PKG_VERSION"), tr!("File explorer with preview for the terminal."));
    let _ = writeln!(s, "{}\n", tr!("Usage: monknux [OPTIONS] [FOLDER or FILE]"));
    let _ = writeln!(s, "{}", tr!("Options:"));
    let _ = writeln!(s, "  --lang {:<12} {}", tr!("LANGUAGE"), tr!("interface language: {}", codes.join(", ")));
    let _ = writeln!(s, "  {:<19} {}", "-h, --help", tr!("show this help"));
    let _ = writeln!(s, "  {:<19} {}\n", "-V, --version", tr!("show the version"));
    let _ = writeln!(
        s,
        "{}",
        tr!("Without --lang, the language comes from MONKNUX_LANG, LANGUAGE, LC_ALL, LC_MESSAGES or LANG.")
    );
    let _ = writeln!(s, "\n{}", tr!("Keys:"));
    for (k, d) in ui::HELP {
        let d = i18n::tr(d);
        let _ = if k.is_empty() { writeln!(s, "\n {d}") } else { writeln!(s, "  {:<14} {d}", i18n::tr(k)) };
    }
    // Saída cortada (`| head`) não é erro.
    let _ = io::Write::write_all(&mut io::stdout().lock(), s.as_bytes());
}

/// Resolve o argumento em pasta inicial e, se for arquivo, item a abrir.
fn start(arg: Option<PathBuf>) -> io::Result<(PathBuf, Option<OsString>)> {
    let Some(arg) = arg else {
        return Ok((std::env::current_dir()?, None));
    };
    let path = arg.canonicalize().map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", arg.display())))?;
    if path.is_dir() {
        return Ok((path, None));
    }
    let dir = path.parent().unwrap_or(Path::new("/")).to_path_buf();
    Ok((dir, path.file_name().map(Into::into)))
}

fn enter() -> io::Result<Term> {
    enable_raw_mode()?;
    // Não usa `Terminal::clear`: ele consulta a posição do cursor e falha em
    // terminais que não respondem (console serial, conexões lentas).
    execute!(io::stdout(), EnterAlternateScreen, Clear(ClearType::All))?;
    Terminal::new(CrosstermBackend::new(BufWriter::with_capacity(64 * 1024, io::stdout())))
}

fn leave() -> io::Result<()> {
    disable_raw_mode()?;
    execute!(io::stdout(), LeaveAlternateScreen, crossterm::cursor::Show)
}

fn run(dir: PathBuf, select: Option<OsString>) -> io::Result<()> {
    let mut term = enter()?;
    let mut app = App::new(dir, select, ui::preview_width(term.size()?.width), prefs::Prefs::load());
    let mut dirty = true;
    loop {
        dirty |= app.poll();
        if dirty {
            term.draw(|f| ui::draw(f, &mut app))?;
        }
        // Curto só enquanto há preview chegando; ocioso, não gasta CPU.
        let wait = if app.busy() {
            Duration::from_millis(5)
        } else if app.working() {
            Duration::from_millis(30)
        } else if app.follow {
            Duration::from_millis(250)
        } else {
            Duration::from_secs(1)
        };
        dirty = false;
        if event::poll(wait)? {
            // Consome tudo que já chegou antes de redesenhar (tecla segurada).
            loop {
                match event::read()? {
                    Event::Key(k) if k.kind != KeyEventKind::Release => app.key(k),
                    _ => {}
                }
                dirty = true;
                if app.quit || app.edit.is_some() || !event::poll(Duration::ZERO)? {
                    break;
                }
            }
        } else if !app.busy() && !app.working() {
            dirty = app.tick();
        }
        if app.quit {
            return Ok(());
        }
        if let Some(path) = app.edit.take() {
            leave()?;
            let outcome = edit(&path);
            term = enter()?;
            app.after_external_change();
            app.message = outcome.err();
            dirty = true;
        }
    }
}

fn edit(path: &Path) -> Result<(), String> {
    let custom = ["VISUAL", "EDITOR"].iter().find_map(|v| std::env::var(v).ok().filter(|s| !s.trim().is_empty()));
    let options = match custom {
        Some(c) => vec![c],
        None => ["nano", "vim", "vi"].map(String::from).to_vec(),
    };
    for cmd in &options {
        let mut parts = cmd.split_whitespace();
        let program = parts.next().unwrap_or("vi");
        match Command::new(program).args(parts).arg(path).status() {
            Ok(_) => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(tr!("Could not open {}: {}", program, e)),
        }
    }
    Err(tr!("Editor not found: {}", options.join(", ")))
}
