//! Desenho da tela. Usa só caracteres presentes na fonte padrão da tty.

use crate::app::{App, Focus, Mode};
use crate::doc::{find_ci, fold, sanitize, wrap};
use crate::files::{self, Entry, human_size};
use crate::ops;
use crate::preview::dim;
use crate::search::Hit;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line as TLine, Span};
use ratatui::widgets::{Block, Clear, Paragraph};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// Abaixo disso só um painel é mostrado por vez.
const NARROW: u16 = 70;
/// Tamanho de cada item na visão de ícones.
pub const CELL_W: usize = 16;
pub const CELL_H: usize = 6;

fn list_width(total: u16) -> u16 {
    (u32::from(total) * 35 / 100).clamp(28, 50) as u16
}

/// Colunas úteis do preview em um terminal com `total` colunas.
pub fn preview_width(total: u16) -> usize {
    let panel = if total < NARROW { total } else { total - list_width(total) };
    panel.saturating_sub(2).into()
}

pub fn draw(f: &mut Frame, app: &mut App) {
    let [top, body, status, hints] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(1), Constraint::Length(1), Constraint::Length(1)])
            .areas(f.area());
    draw_breadcrumb(f, app, top);
    if body.width < NARROW {
        // Mantém o preview na largura certa mesmo fora da tela.
        app.layout(body.width.saturating_sub(2).into(), body.height.saturating_sub(2).into());
        match app.focus {
            Focus::Side => draw_side(f, app, body),
            Focus::Main => draw_main(f, app, body),
        }
    } else {
        let [l, r] = Layout::horizontal([Constraint::Length(list_width(body.width)), Constraint::Min(1)]).areas(body);
        draw_side(f, app, l);
        draw_main(f, app, r);
    }
    draw_status(f, app, status);
    draw_hints(f, app, hints);
    match app.mode {
        Mode::Help => draw_help(f, app),
        Mode::Props => draw_props(f, app),
        Mode::Confirm => draw_confirm(f, app),
        _ => {}
    }
}

fn draw_side(f: &mut Frame, app: &mut App, area: Rect) {
    if app.tree.is_some() { draw_tree(f, app, area) } else { draw_list(f, app, area) }
}

fn draw_main(f: &mut Frame, app: &mut App, area: Rect) {
    if app.has_open() {
        return draw_preview(f, app, area);
    }
    let (w, h) = (area.width.saturating_sub(2) as usize, area.height.saturating_sub(2) as usize);
    app.layout(w, h);
    if app.finder.is_some() {
        return draw_results(f, app, area);
    }
    if app.prefs.icons { draw_icons(f, app, area) } else { draw_details(f, app, area) }
}

/// Caminho atual por níveis; o começo some quando não cabe.
fn draw_breadcrumb(f: &mut Frame, app: &App, area: Rect) {
    const SEP: &str = " > ";
    let parts: Vec<String> =
        app.dir.ancestors().map(|a| a.file_name().map_or("/".into(), |n| sanitize(&n.to_string_lossy()))).collect();
    let mut room = (area.width as usize).saturating_sub(2);
    let mut spans = vec![];
    for (i, part) in parts.iter().enumerate() {
        let part = clip(part, if i == 0 { room } else { usize::MAX });
        let need = part.width() + if i > 0 { SEP.len() } else { 0 };
        // Reserva espaço para indicar que há níveis omitidos.
        let reserve = if i + 1 < parts.len() { SEP.len() + 1 } else { 0 };
        if i > 0 && need + reserve > room {
            spans.push(Span::styled(format!("~{SEP}"), dim()));
            break;
        }
        room = room.saturating_sub(need);
        if i > 0 {
            spans.push(Span::styled(SEP, dim()));
        }
        let st = if i == 0 { Style::new().fg(Color::Cyan).bold() } else { Style::new() };
        spans.push(Span::styled(part, st));
    }
    spans.push(Span::raw(" "));
    spans.reverse();
    f.render_widget(Paragraph::new(TLine::from(spans)), area);
}

/// Corta pela direita para caber em `w` colunas, marcando com `~`.
fn clip(s: &str, w: usize) -> String {
    if s.width() <= w {
        return s.to_string();
    }
    let mut out = String::new();
    let mut used = 0;
    for g in s.graphemes(true) {
        if used + g.width() + 1 > w {
            break;
        }
        used += g.width();
        out.push_str(g);
    }
    if w > 0 {
        out.push('~');
    }
    out
}

/// Corta pela esquerda: em caminhos, o fim é o que importa.
fn clip_left(s: &str, w: usize) -> String {
    if s.width() <= w {
        return s.to_string();
    }
    let mut parts = vec![];
    let mut used = 1;
    for g in s.graphemes(true).rev() {
        used += g.width();
        if used > w {
            break;
        }
        parts.push(g);
    }
    parts.push("~");
    parts.into_iter().rev().collect()
}

fn frame(title: String, focused: bool) -> Block<'static> {
    let st = if focused { Style::new().fg(Color::Cyan) } else { dim() };
    Block::bordered()
        .border_style(st)
        .title(Span::styled(title, if focused { st.add_modifier(Modifier::BOLD) } else { Style::new() }))
}

/// Primeira posição visível que mantém `sel` na tela com uma linha de folga.
fn scroll_to(offset: usize, sel: usize, height: usize, len: usize) -> usize {
    let margin = usize::from(height > 4);
    let mut o = offset.min(sel.saturating_sub(margin));
    if sel + margin + 1 > o + height {
        o = sel + margin + 1 - height;
    }
    o.min(len.saturating_sub(height))
}

/// Cor, sufixo e tamanho legível de um item.
fn look(e: &mut Entry, dir: &Path) -> (Style, &'static str, String) {
    let (is_dir, is_link) = (e.is_dir, e.is_link);
    let (size, exec, broken) = match e.meta(dir) {
        Some(m) if !is_dir => (human_size(m.len()), m.is_file() && m.mode() & 0o111 != 0, false),
        Some(_) => (String::new(), false, false),
        None => ("?".into(), false, true),
    };
    let (st, mark) = if is_dir {
        (Style::new().fg(Color::Blue).add_modifier(Modifier::BOLD), "/")
    } else if broken {
        (Style::new().fg(Color::Red), if is_link { "@" } else { "" })
    } else if is_link {
        (Style::new().fg(Color::Cyan), "@")
    } else if exec {
        (Style::new().fg(Color::Green), "*")
    } else {
        (Style::new(), "")
    };
    (st, mark, size)
}

fn selected(st: Style, focused: bool) -> Style {
    st.add_modifier(if focused { Modifier::REVERSED } else { Modifier::UNDERLINED | Modifier::BOLD })
}

fn is_cut(app: &App, dir: &Path, e: &Entry) -> bool {
    app.clipboard
        .as_ref()
        .is_some_and(|c| c.cut && c.path.file_name() == Some(e.name.as_os_str()) && c.path.parent() == Some(dir))
}

fn empty_text(app: &App) -> TLine<'static> {
    let t = if app.filter.is_empty() { " (pasta vazia)" } else { " (nada corresponde ao filtro)" };
    TLine::styled(t, dim())
}

fn inner(area: Rect) -> (usize, usize) {
    (area.width.saturating_sub(2) as usize, area.height.saturating_sub(2) as usize)
}

fn draw_tree(f: &mut Frame, app: &mut App, area: Rect) {
    let (w, h) = inner(area);
    app.list_height = h;
    let focused = app.focus == Focus::Side;
    let Some(mut t) = app.tree.take() else { return };
    t.offset = scroll_to(t.offset, t.sel, h, t.nodes.len());
    let mut lines = Vec::with_capacity(h);
    for i in t.offset..(t.offset + h).min(t.nodes.len()) {
        let n = &mut t.nodes[i];
        let parent = n.parent.clone();
        let (mut st, mark, _) = look(&mut n.entry, &parent);
        if is_cut(app, &parent, &n.entry) {
            st = st.patch(dim());
        }
        let guide = "│ ".repeat(n.depth);
        let arrow = match (n.entry.is_dir, n.open) {
            (true, true) => "▼ ",
            (true, false) => "► ",
            _ if app.is_open(&parent, &n.entry.name) => "> ",
            _ => "  ",
        };
        // A pasta mostrada no painel principal fica em destaque.
        if n.entry.is_dir && n.open && n.path() == app.dir {
            st = st.fg(Color::Cyan);
        }
        if i == t.sel {
            st = selected(st, focused);
        }
        let room = w.saturating_sub(guide.width() + 2 + mark.len());
        lines.push(TLine::from(vec![
            Span::styled(guide, dim()),
            Span::styled(arrow, dim()),
            Span::styled(clip(&n.entry.label, room) + mark, st),
        ]));
    }
    app.tree = Some(t);
    f.render_widget(Paragraph::new(lines).block(frame(" Árvore ".into(), focused)), area);
}

fn draw_list(f: &mut Frame, app: &mut App, area: Rect) {
    let (w, h) = inner(area);
    app.list_height = h;
    app.offset = scroll_to(app.offset, app.sel, h, app.view.len());
    let focused = app.focus == Focus::Side;
    let mut lines = rows(app, app.offset, h, w, focused, false);
    if lines.is_empty() {
        lines.push(empty_text(app));
    }
    f.render_widget(Paragraph::new(lines).block(frame(" Arquivos ".into(), focused)), area);
}

/// Linhas de itens da pasta; `details` acrescenta data e permissões.
fn rows(app: &mut App, offset: usize, h: usize, w: usize, focused: bool, details: bool) -> Vec<TLine<'static>> {
    let (date, perms) = (details && w >= 48, details && w >= 62);
    let mut lines = Vec::with_capacity(h);
    for pos in offset..(offset + h).min(app.view.len()) {
        let i = app.view[pos];
        let open = app.is_open(&app.dir, &app.entries[i].name);
        let cut = is_cut(app, &app.dir, &app.entries[i]);
        let e = &mut app.entries[i];
        let (mut st, mark, size) = look(e, &app.dir);
        let mut extra = format!("{size:>7} ");
        if let Some(m) = e.meta(&app.dir) {
            if date {
                extra.push_str(&format!(" {} ", files::local_time(m.mtime())));
            }
            if perms {
                extra.push_str(&format!(" {} ", files::mode_string(m)));
            }
        }
        if cut {
            st = st.patch(dim());
        }
        let mut extra_st = dim();
        let on = pos == app.sel;
        if on {
            st = selected(st, focused);
            if focused {
                extra_st = st;
            }
        }
        let columns = 8 + if date { 18 } else { 0 } + if perms { 12 } else { 0 };
        let name_w = w.saturating_sub(columns + 2);
        let name = clip(&e.label, name_w.saturating_sub(mark.len())) + mark;
        let pad = w.saturating_sub(name.width() + 1 + columns);
        lines.push(TLine::from(vec![
            Span::styled(format!("{}{name}", if open { ">" } else { " " }), st),
            Span::styled(" ".repeat(pad), if on && focused { st } else { Style::new() }),
            Span::styled(format!("{extra:<columns$}"), extra_st),
        ]));
    }
    lines
}

fn draw_results(f: &mut Frame, app: &mut App, area: Rect) {
    let (w, h) = inner(area);
    let focused = app.focus == Focus::Main;
    let Some(r) = &mut app.finder else { return };
    // Na busca por conteúdo cada arquivo tem uma linha de cabeçalho.
    let header = |hits: &[Hit], i: usize, top: usize| i == top || hits[i].path != hits[i - 1].path;
    r.offset = r.offset.min(r.sel).max((r.sel + 1).saturating_sub(h));
    if r.content {
        let height = |top: usize| (top..=r.sel).map(|i| 1 + usize::from(header(&r.hits, i, top))).sum::<usize>();
        while r.offset < r.sel && height(r.offset) > h {
            r.offset += 1;
        }
    }
    let needle = fold(&r.query);
    let mut lines: Vec<TLine> = vec![];
    for (i, hit) in r.hits.iter().enumerate().skip(r.offset) {
        if lines.len() >= h {
            break;
        }
        let on = i == r.sel;
        if r.content {
            if header(&r.hits, i, r.offset) {
                lines.push(TLine::styled(
                    format!(" {}", clip_left(&hit.rel, w.saturating_sub(2))),
                    Style::new().fg(Color::Cyan),
                ));
            }
            let base = if on { selected(Style::new(), focused) } else { Style::new() };
            let number = format!("{:>6}  ", hit.line + 1);
            let text = clip(&hit.text, w.saturating_sub(number.len()));
            let mut spans = vec![Span::styled(number, if on && focused { base } else { dim() })];
            let (a, b) = find_ci(&text, &needle, 0).unwrap_or((0, 0));
            spans.push(Span::styled(text[..a].to_string(), base));
            spans.push(Span::styled(text[a..b].to_string(), base.fg(Color::Yellow).bold()));
            spans.push(Span::styled(text[b..].to_string(), base));
            lines.push(TLine::from(spans));
        } else {
            let (dir, name) = hit.rel.rsplit_once('/').unwrap_or(("", &hit.rel));
            let mut st = Style::new();
            let mut name = name.to_string();
            if hit.is_dir {
                st = st.fg(Color::Blue).bold();
                name.push('/');
            }
            let name = clip(&name, w.saturating_sub(1));
            let room = w.saturating_sub(name.width() + 4);
            let dir = if room > 3 { clip_left(dir, room) } else { String::new() };
            lines.push(TLine::from(vec![
                Span::styled(format!(" {name}"), if on { selected(st, focused) } else { st }),
                Span::styled(format!("   {dir}"), dim()),
            ]));
        }
    }
    if r.hits.is_empty() && r.done {
        lines.push(TLine::styled(" Nada encontrado.", dim()));
    }
    let n = r.hits.len();
    let count =
        format!("{n}{} {}", if r.limited() { "+" } else { "" }, if n == 1 { "resultado" } else { "resultados" });
    let kind = if r.content { "Conteúdo" } else { "Arquivos" };
    let state = if r.done { "" } else { " · buscando..." };
    let room = w.saturating_sub(count.width() + state.width() + kind.width() + 9);
    let title = format!(" {kind}: \"{}\" · {count}{state} ", clip(&sanitize(&r.query), room));
    let mut foot = format!(" {} verificados ", r.scanned());
    if r.denied() > 0 {
        foot.push_str(&format!("· {} sem acesso ", r.denied()));
    }
    let block = frame(title, focused).title_bottom(TLine::from(foot).right_aligned());
    f.render_widget(Paragraph::new(lines).block(block), area);
}

fn main_title(app: &App, view: &str) -> String {
    let n = app.entries.len();
    format!(" {} [{view}] {n} {} ", clip(&ops::label(&app.dir), 30), if n == 1 { "item" } else { "itens" })
}

fn draw_details(f: &mut Frame, app: &mut App, area: Rect) {
    let (w, h) = inner(area);
    let focused = app.focus == Focus::Main;
    app.main_offset = scroll_to(app.main_offset, app.sel, h, app.view.len());
    // Em tela estreita `list_height` vem daqui, para a paginação.
    app.list_height = h;
    let mut lines = rows(app, app.main_offset, h, w, focused, true);
    if lines.is_empty() {
        lines.push(empty_text(app));
    }
    f.render_widget(Paragraph::new(lines).block(frame(main_title(app, "lista"), focused)), area);
}

fn draw_icons(f: &mut Frame, app: &mut App, area: Rect) {
    let (w, h) = inner(area);
    let focused = app.focus == Focus::Main;
    let cols = (w / CELL_W).max(1);
    let visible = (h / CELL_H).max(1);
    app.cols = cols;
    // Na visão de ícones a rolagem é por linha da grade.
    let total = app.view.len().div_ceil(cols);
    let row = app.sel / cols;
    app.main_offset = app.main_offset.clamp((row + 1).saturating_sub(visible), row).min(total.saturating_sub(visible));

    let mut lines: Vec<TLine> = vec![];
    for r in app.main_offset..(app.main_offset + visible + 1).min(total) {
        let mut cells: [Vec<Span>; CELL_H] = Default::default();
        for pos in r * cols..((r + 1) * cols).min(app.view.len()) {
            let i = app.view[pos];
            let cut = is_cut(app, &app.dir, &app.entries[i]);
            let e = &mut app.entries[i];
            let (mut st, mark, _) = look(e, &app.dir);
            if cut {
                st = st.patch(dim());
            }
            let art = if e.is_dir {
                ["┌──┐   ".to_string(), "│  └──┐".into(), "└─────┘".into()]
            } else {
                let ext = Path::new(&e.label).extension().map_or(String::new(), |x| x.to_string_lossy().to_uppercase());
                let ext = if ext.width() <= 5 { ext } else { String::new() };
                ["┌─────┐".to_string(), center(&ext, 5, "│", "│"), "└─────┘".into()]
            };
            for (line, a) in art.iter().enumerate() {
                cells[line].push(Span::styled(center(a, CELL_W, "", ""), st));
            }
            // Nome em até duas linhas.
            let name = format!("{}{mark}", e.label);
            let mut parts = vec![];
            wrap(&name, CELL_W - 2, 0, |a, b| parts.push((a, b)));
            let first = name[parts[0].0..parts[0].1].trim_end().to_string();
            let second = parts.get(1).map_or(String::new(), |p| clip(&name[p.0..], CELL_W - 2));
            let name_st = if pos == app.sel { selected(st, focused) } else { st };
            for (line, text) in [(3, first), (4, second)] {
                let left = (CELL_W - text.width().min(CELL_W)) / 2;
                let right = CELL_W.saturating_sub(left + text.width());
                cells[line].push(Span::raw(" ".repeat(left)));
                cells[line].push(Span::styled(text, name_st));
                cells[line].push(Span::raw(" ".repeat(right)));
            }
        }
        lines.extend(cells.into_iter().map(TLine::from));
    }
    if app.view.is_empty() {
        lines.push(empty_text(app));
    }
    f.render_widget(Paragraph::new(lines).block(frame(main_title(app, "ícones"), focused)), area);
}

/// Centraliza `s` em `w` colunas entre duas bordas.
fn center(s: &str, w: usize, l: &str, r: &str) -> String {
    let pad = w.saturating_sub(s.width());
    format!("{l}{}{s}{}{r}", " ".repeat(pad / 2), " ".repeat(pad - pad / 2))
}

fn draw_preview(f: &mut Frame, app: &mut App, area: Rect) {
    let w = area.width.saturating_sub(2) as usize;
    let h = area.height.saturating_sub(2) as usize;
    app.layout(w, h);
    let gutter = app.gutter();
    let text_w = w.saturating_sub(gutter);
    let needle = fold(&app.search);
    let hit_st = Style::new().fg(Color::Black).bg(Color::Yellow);

    let scroll = app.scroll.min(app.max_scroll());
    let mut lines = Vec::with_capacity(h);
    for row in app.rows.iter().skip(scroll).take(h) {
        let line = &app.doc.lines[row.line];
        let mut spans = vec![];
        if gutter > 0 {
            let n = if row.start == 0 { app.line_number(row.line) } else { None };
            let n = n.map_or(String::new(), |n| n.to_string());
            spans.push(Span::styled(format!("{n:>w$} ", w = gutter - 1), dim()));
        }
        if row.start > 0 && line.indent > 0 && line.indent < text_w / 2 {
            spans.push(Span::raw(" ".repeat(line.indent)));
        }
        let (start, end) = if app.wrapped() { (row.start, row.end) } else { window(&line.text, app.hscroll, text_w) };
        let part = &line.text[start..end];
        // Ocorrências da busca visíveis nesta linha.
        let mut hits = vec![];
        let mut from = 0;
        while let Some((a, b)) = find_ci(part, &needle, from) {
            hits.push((start + a, start + b));
            from = b;
        }
        for (a, b, st) in line.slices(start, end) {
            let mut pos = a;
            for &(ha, hb) in hits.iter().filter(|x| x.0 < b && x.1 > a) {
                let (ha2, hb2) = (ha.max(a), hb.min(b));
                if ha2 > pos {
                    spans.push(Span::styled(&line.text[pos..ha2], st));
                }
                let current = app.hit == Some((row.line, ha));
                let s = if current { hit_st.add_modifier(Modifier::BOLD | Modifier::UNDERLINED) } else { hit_st };
                spans.push(Span::styled(&line.text[ha2..hb2], s));
                pos = hb2;
            }
            if pos < b {
                spans.push(Span::styled(&line.text[pos..b], st));
            }
        }
        lines.push(TLine::from(spans));
    }
    if app.doc.lines.is_empty() && app.loading {
        lines.push(TLine::styled("Carregando...", dim()));
    }

    let name = app.doc.path.file_name().map_or(String::new(), |n| sanitize(&n.to_string_lossy()));
    let title = if name.is_empty() {
        String::new()
    } else {
        let following = if app.follow { " · acompanhando" } else { "" };
        let kind = format!(" [{}{following}] ", app.doc.kind);
        format!(" {}{kind}", clip(&name, w.saturating_sub(kind.width() + 1)))
    };
    let mut block = frame(title, app.focus == Focus::Main);
    if let Some(win) = &app.doc.window {
        let top = app.rows.get(scroll).map_or(0, |r| r.line);
        let line = app.line_number(top).map_or("...".into(), |n| n.to_string());
        let last = scroll + h >= app.rows.len() && win.size == Some(win.end);
        let place = win.size.map_or(String::new(), |size| {
            let at = win.offsets.get(top).copied().unwrap_or(0);
            let pct = if last { 100 } else { at.saturating_mul(100) / size.max(1) };
            format!(" · {pct}% de {}", files::human_size(size))
        });
        block = block.title_bottom(TLine::from(format!(" linha {line}{place} ")).right_aligned());
    } else if app.rows.len() > h {
        let pct = (scroll * 100).checked_div(app.max_scroll()).unwrap_or(100);
        let (line, total) = (app.rows.get(scroll).map_or(1, |r| r.line + 1), app.doc.lines.len());
        block = block.title_bottom(TLine::from(format!(" {line}/{total} · {pct}% ")).right_aligned());
    }
    f.render_widget(Paragraph::new(lines).block(block), area);
}

/// Faixa de bytes visível a partir da coluna `col`, sem quebra de linha.
fn window(text: &str, col: usize, width: usize) -> (usize, usize) {
    let (mut c, mut start) = (0, text.len());
    for (i, g) in text.grapheme_indices(true) {
        if c >= col && start == text.len() {
            start = i;
        }
        c += g.width();
        if c > col + width {
            return (start.min(i), i);
        }
    }
    (start, text.len())
}

fn draw_status(f: &mut Frame, app: &mut App, area: Rect) {
    let mut right = String::new();
    if let Some(c) = &app.clipboard {
        let verb = if c.cut { "recortado" } else { "copiado" };
        right = format!("[{verb}: {}]  ", clip(&ops::label(&c.path), 20));
    }
    let (i, n) = match &app.tree {
        Some(t) if app.focus == Focus::Side => (t.sel + 1, t.nodes.len()),
        _ if app.in_results() => app.finder.as_ref().map_or((0, 0), |r| ((r.sel + 1).min(r.hits.len()), r.hits.len())),
        _ => ((app.sel + 1).min(app.view.len()), app.view.len()),
    };
    right.push_str(&format!("{i}/{n} "));

    let yellow = Style::new().fg(Color::Yellow);
    let (text, st) = if let Some(m) = &app.message {
        (format!(" {}", sanitize(m)), yellow)
    } else if let Some(j) = &app.job {
        (format!(" {}", j.label()), yellow)
    } else {
        let dir = app.dir.clone();
        let found =
            if app.in_results() { app.finder.as_ref().map(|r| r.current().map(|h| h.path.clone())) } else { None };
        let text = match &mut app.tree {
            _ if found.is_some() => {
                let path = found.flatten().map_or(String::new(), |p| sanitize(&p.to_string_lossy()));
                format!(" {}", clip_left(&path, (area.width as usize).saturating_sub(right.width() + 2)))
            }
            Some(t) if app.focus == Focus::Side => {
                let n = &mut t.nodes[t.sel];
                let parent = n.parent.clone();
                describe(&mut n.entry, &parent)
            }
            _ => app.view.get(app.sel).map_or(String::new(), |&i| describe(&mut app.entries[i], &dir)),
        };
        (text, Style::new())
    };
    let room = (area.width as usize).saturating_sub(right.width());
    let left = clip(&text, room);
    let pad = room.saturating_sub(left.width());
    let line = vec![Span::styled(left, st), Span::raw(" ".repeat(pad)), Span::styled(right, dim())];
    f.render_widget(Paragraph::new(TLine::from(line)), area);
}

fn describe(e: &mut Entry, dir: &Path) -> String {
    let link = if e.is_link {
        std::fs::read_link(dir.join(&e.name))
            .map(|t| format!("  -> {}", sanitize(&t.to_string_lossy())))
            .unwrap_or_default()
    } else {
        String::new()
    };
    match e.meta(dir) {
        Some(m) => format!(
            " {}  {}  {}{link}",
            files::mode_string(m),
            if m.is_dir() { "-".into() } else { human_size(m.len()) },
            files::local_time(m.mtime())
        ),
        None => format!(" inacessível{link}"),
    }
}

fn draw_hints(f: &mut Frame, app: &App, area: Rect) {
    let width = area.width as usize;
    let prompt = |label: &str, text: &str, cursor: usize, help: &str| {
        // O cursor fica sempre visível: corta o começo de textos longos.
        let label = clip(label, width / 2);
        let room = width.saturating_sub(label.width() + 4);
        let before = clip_left(&sanitize(&text[..cursor]), room);
        let mut rest = text[cursor..].chars();
        let at = rest.next().map_or(" ".into(), |c| sanitize(&c.to_string()));
        TLine::from(vec![
            Span::styled(format!(" {label}: "), Style::new().fg(Color::Yellow).bold()),
            Span::raw(before),
            Span::styled(at, Style::new().reversed()),
            Span::raw(sanitize(rest.as_str())),
            Span::styled(format!("   {help}"), dim()),
        ])
    };
    const OK: &str = "Enter confirma · Esc cancela";
    let line = match app.mode {
        Mode::Filter => prompt("Filtrar", &app.filter, app.filter.len(), OK),
        Mode::Search => prompt("Buscar", &app.search, app.search.len(), OK),
        Mode::Jump => prompt("Localizar", &app.jump, app.jump.len(), "Enter abre · Tab próximo · Esc sai"),
        Mode::Prompt => match &app.prompt {
            Some(p) => prompt(&p.label, &p.input.text, p.input.cursor, OK),
            None => TLine::default(),
        },
        _ => {
            let keys: &[(&str, &str)] = if app.reading() {
                &[
                    ("?", "ajuda"),
                    ("Setas", "rolar"),
                    ("Esc", "voltar"),
                    ("/", "buscar"),
                    ("n/N", "próx./ant."),
                    ("i", "propriedades"),
                    ("e", "editar"),
                    ("q", "sair"),
                ]
            } else if app.in_results() {
                &[
                    ("?", "ajuda"),
                    ("Setas", "mover"),
                    ("Enter", "abrir"),
                    ("o", "mostrar na pasta"),
                    ("/", "nova busca"),
                    ("Esc", "fechar busca"),
                ]
            } else {
                &[
                    ("?", "ajuda"),
                    ("Setas", "navegar"),
                    ("Enter", "abrir"),
                    ("f", "buscar"),
                    ("F", "no conteúdo"),
                    ("n/N", "criar"),
                    ("F2", "renomear"),
                    ("Del", "remover"),
                    ("q", "sair"),
                ]
            };
            let mut v = vec![Span::raw(" ")];
            if !app.filter.is_empty() {
                let t = format!("filtro: {}  ", sanitize(&app.filter));
                v.push(Span::styled(t, Style::new().fg(Color::Yellow)));
            }
            for (k, d) in keys {
                v.push(Span::styled(*k, Style::new().bold()));
                v.push(Span::styled(format!(" {d}  "), dim()));
            }
            TLine::from(v)
        }
    };
    f.render_widget(Paragraph::new(line), area);
}

/// Tecla vazia marca um título de seção.
pub const HELP: &[(&str, &str)] = &[
    ("", "Navegar"),
    ("Setas, hjkl", "mover; direita abre, esquerda volta"),
    ("Enter", "abrir pasta ou arquivo"),
    ("Espaço", "abrir sem sair da lista; depois, rolar"),
    ("Tab", "alternar entre barra lateral e painel"),
    ("Esc", "voltar / fechar o documento"),
    ("/", "filtrar, localizar na árvore ou buscar no texto"),
    ("L, Ctrl+L", "digitar um caminho (Tab completa)"),
    ("~", "ir para a pasta pessoal"),
    ("", "Buscar nesta pasta e subpastas"),
    ("f, Ctrl+F", "arquivos e pastas pelo nome (aceita * e ?)"),
    ("F, Ctrl+G", "texto dentro de arquivos, PDF, Office e .gz"),
    ("o", "nos resultados: mostrar na pasta"),
    ("", "Exibir"),
    ("t", "barra lateral em árvore ou lista"),
    ("v", "painel em ícones ou lista"),
    (".", "mostrar arquivos ocultos"),
    ("s", "ordenar por nome, tamanho ou data"),
    ("i", "propriedades"),
    ("r", "recarregar"),
    ("", "Arquivos e pastas"),
    ("n", "criar documento em branco"),
    ("N, F7", "criar pasta"),
    ("R, F2", "renomear"),
    ("m, F6", "mover para outro lugar"),
    ("Del", "remover (pede confirmação)"),
    ("c, Ctrl+C", "copiar"),
    ("x, Ctrl+X", "recortar"),
    ("p, Ctrl+V", "colar"),
    ("C", "compactar em .zip, .tar.gz, .tar ou .gz"),
    ("X", "extrair arquivo compactado"),
    ("e", "abrir no $EDITOR"),
    ("", "Ler documento"),
    ("g / G", "início / fim"),
    ("F", "acompanhar o fim do arquivo (logs)"),
    ("b", "página anterior"),
    ("J / K", "rolar 3 linhas"),
    ("n / N", "próxima / anterior ocorrência"),
    ("w", "ligar/desligar quebra de linha"),
    ("m", "renderizado / código-fonte"),
    ("", ""),
    ("q, Ctrl+Q", "sair"),
];

fn popup(f: &mut Frame, title: &str, lines: Vec<TLine>, width: u16) {
    let a = f.area();
    let w = width.min(a.width);
    let h = (lines.len() as u16 + 2).min(a.height);
    let r = Rect { x: (a.width - w) / 2, y: (a.height - h) / 2, width: w, height: h };
    f.render_widget(Clear, r);
    f.render_widget(Paragraph::new(lines).block(frame(title.into(), true)), r);
}

fn draw_help(f: &mut Frame, app: &mut App) {
    let yellow = Style::new().fg(Color::Yellow);
    let room = (f.area().height as usize).saturating_sub(2);
    app.help_scroll = app.help_scroll.min(HELP.len().saturating_sub(room));
    let lines = HELP
        .iter()
        .skip(app.help_scroll)
        .take(room)
        .map(|(k, d)| match *k {
            "" => TLine::styled(format!(" {d}"), Style::new().fg(Color::Cyan).bold()),
            _ => TLine::from(vec![Span::styled(format!("   {k:<13}"), yellow), Span::raw(*d)]),
        })
        .collect();
    popup(f, " Ajuda (setas rolam, outra tecla fecha) ", lines, 68);
}

fn draw_confirm(f: &mut Frame, app: &App) {
    let Some(p) = &app.confirm else { return };
    let what = if p.is_dir() && !p.is_symlink() { "a pasta e todo o seu conteúdo" } else { "o item" };
    let key = |k: &'static str, d: &'static str| {
        TLine::from(vec![Span::styled(format!("  {k:<9}"), Style::new().fg(Color::Yellow).bold()), Span::raw(d)])
    };
    let lines = vec![
        TLine::raw(format!(" Remover {what}:")),
        TLine::styled(format!(" {}", clip(&ops::label(p), 56)), Style::new().bold()),
        TLine::default(),
        key("Enter, s", "enviar para a lixeira"),
        key("D", "apagar de vez (não dá para desfazer)"),
        key("Esc", "cancelar"),
    ];
    popup(f, " Remover ", lines, 60);
}

fn draw_props(f: &mut Frame, app: &App) {
    const LABEL: usize = 16;
    let Some(p) = &app.props else { return };
    let a = f.area();
    let w = 76.min(a.width);
    let value_w = (w as usize).saturating_sub(LABEL + 3).max(2);
    let mut lines = vec![];
    for (k, v) in &p.fields {
        // Valores longos (caminhos) continuam na linha seguinte.
        wrap(v, value_w, 0, |s, e| {
            let label = if s == 0 { k.as_str() } else { "" };
            lines.push(TLine::from(vec![
                Span::styled(format!(" {label:<LABEL$}"), Style::new().fg(Color::Yellow)),
                Span::raw(v[s..e].to_string()),
            ]));
        });
    }
    if p.loading {
        lines.push(TLine::styled(" Lendo conteúdo...", dim()));
    }
    popup(f, " Propriedades (qualquer tecla fecha) ", lines, w);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{fixture, flat, press, wait};
    use crate::prefs::Prefs;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn screen(app: &mut App, w: u16, h: u16) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| draw(f, app)).unwrap();
        t.backend().to_string()
    }

    #[test]
    fn renders_at_any_size() {
        for (tree, icons) in [(false, false), (true, false), (true, true), (false, true)] {
            let prefs = Prefs { tree, icons, ..Default::default() };
            let mut app = App::new(fixture(&format!("sizes{tree}{icons}")), Some("a.txt".into()), 80, prefs);
            for (w, h) in [(1, 1), (2, 3), (10, 4), (30, 10), (69, 5), (70, 24), (200, 60)] {
                for keys in [
                    "",
                    "\t",
                    "w",
                    "l",
                    "j",
                    "/alvo\n",
                    "n",
                    "\x1b",
                    "?",
                    "k",
                    "q",
                    "i",
                    "q",
                    "\x1b\x1b\x1b",
                    "w",
                    "\t",
                    "j",
                    "l",
                    "\x1b",
                    "\x7f",
                    "\x1b",
                    "Nção",
                    "\x1b",
                    "R",
                    "\x1b",
                    "L",
                    "\x1b",
                    "c",
                    "\t",
                    "x",
                    "fa\n",
                    "j",
                    "\x1b",
                    "Falvo\n",
                    "jj",
                    "\n",
                    "\x1b",
                    "\x1b",
                ] {
                    press(&mut app, keys);
                    wait(&mut app);
                    screen(&mut app, w, h);
                }
            }
        }
    }

    #[test]
    fn icons_and_breadcrumb() {
        let prefs = Prefs { icons: true, ..Default::default() };
        let d = fixture("icons");
        let mut app = App::new(d.join("sub"), None, 80, prefs);
        press(&mut app, "h\t"); // sobe e vai ao painel
        let s = screen(&mut app, 100, 30);
        for t in ["monknux-app-", " > ", "└──┐", "TXT", "sub/", "b10.txt", "[ícones] 4 itens", "▼", "►"] {
            assert!(s.contains(t), "faltou {t:?} em\n{s}");
        }
        // Estreito o bastante para cortar o caminho em qualquer pasta temporária.
        let narrow = screen(&mut app, 30, 12);
        assert!(narrow.lines().next().unwrap().contains("~ > "), "{narrow}");
        press(&mut app, "gl");
        screen(&mut app, 100, 30);
        assert_eq!(app.current().unwrap().label, "a.txt", "direita anda na grade");
    }

    #[test]
    fn shows_list_and_preview() {
        let mut app = App::new(fixture("show"), Some("a.txt".into()), 80, flat());
        screen(&mut app, 100, 20);
        wait(&mut app);
        let s = screen(&mut app, 100, 20);
        for t in ["sub/", "a.txt", "b2.txt", "2 dois alvo", "2/4"] {
            assert!(s.contains(t), "faltou {t:?} em\n{s}");
        }
    }

    #[test]
    fn initial_width_matches_layout() {
        for w in [20, 69, 70, 110, 250] {
            let mut app = App::new(fixture("width"), Some("a.txt".into()), preview_width(w), flat());
            let expected = app.view_width;
            screen(&mut app, w, 20);
            assert_eq!(app.view_width, expected, "terminal de {w} colunas");
        }
    }

    #[test]
    fn horizontal_window() {
        assert_eq!(window("abcdef", 2, 3), (2, 5));
        assert_eq!(window("abc", 10, 3), (3, 3));
        assert_eq!(window("日本語", 1, 4), (3, 6));
    }
}
