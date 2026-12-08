//! Go to Definition (F12, Ctrl+click), Peek Definition (Alt+F12), Find All References
//! (Shift+F12) and Go Back / Forward, VS Code style, on top of `nav`. The event loop
//! routes every key and mouse event through `on_key` / `on_mouse`, `App::drain` calls
//! `poll`, and `ui::draw` calls `draw` after the editors.

use crate::editor::{self, Buffer, Pos};
use crate::nav::{self, Kind, Location, Mark, NavHistory, Pending, Query};
use crate::panel::{App, Doc, Focus};
use crate::theme::{self, Rgba, P};
use crate::ui;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::prelude::*;
use ratatui::widgets::Clear;
use serde_json::{Map, Value};
use std::ops::Range;
use std::sync::mpsc::TryRecvError;
use std::time::{Duration, Instant};

/// `editor.gotoLocation.multipleDefinitions`.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum GotoMode {
    #[default]
    Peek,
    GotoAndPeek,
    Goto,
}

pub fn goto_mode(v: Option<&Value>) -> GotoMode {
    match v.and_then(Value::as_str) {
        Some("gotoAndPeek") => GotoMode::GotoAndPeek,
        Some("goto") => GotoMode::Goto,
        _ => GotoMode::Peek,
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Act {
    Definition,
    Peek,
    References,
    Back,
    Forward,
}

struct Req {
    act: Act,
    sym: String,
    pending: Pending,
    /// A root below its repo (`termcode drivers/net`): the same lookup over the whole
    /// repo, run when the root has no definition, in repo-relative paths.
    repo: Option<Query>,
    /// Results in repo-relative paths (the repo-wide run), and the root's declarations
    /// kept for when the repo has no definition either.
    in_repo: bool,
    decls: Vec<Location>,
}

pub struct Peek {
    /// "2 definitions", "4 references".
    pub title: String,
    pub sym: String,
    pub items: Vec<Location>,
    pub sel: usize,
    pub off: usize,
    /// First preview line (0-based); None keeps the selected target in view.
    pub top: Option<usize>,
    /// The first preview line last drawn.
    shown_top: usize,
    /// Files not open in an editor, loaded for the preview.
    files: Vec<(String, Buffer)>,
}

/// Peek areas from the last draw, for hit-testing.
#[derive(Default, Clone, Copy, Debug)]
pub struct PeekHits {
    pub pop: Rect,
    pub list: Rect,
    pub preview: Rect,
}

#[derive(Default)]
pub struct Nav {
    req: Option<Req>,
    pub hover: super::hover::State,
    pub history: NavHistory,
    pub peek: Option<Peek>,
    /// Doc key and 0-based line highlighted for a moment after a jump.
    pub flash: Option<(String, usize, Instant)>,
    /// Ctrl+hover: group, 0-based line and byte range drawn as a link.
    pub link: Option<(usize, usize, Range<usize>)>,
    pub hits: PeekHits,
}

impl Nav {
    pub fn req_running(&self) -> bool { self.req.is_some() }

    /// The event loop wakes often while a lookup runs or a flash fades.
    pub fn busy(&self) -> bool {
        self.req.is_some() || self.flash.is_some() || self.hover.pending.is_some()
    }
}

/// The active group's text document: key, buffer, view.
fn active(app: &App) -> Option<(&str, &Buffer, &editor::View)> {
    let g = app.groups.get(app.ag)?;
    let t = g.tabs.get(g.active)?;
    match app.docs.get(&t.key)? {
        Doc::Text(b) => Some((t.key.as_str(), b, &t.view)),
        Doc::Diff(_) => None,
    }
}

/// The cursor as a history mark (`Location` convention: 1-based line, byte column).
fn here(app: &App) -> Option<Mark> {
    let (key, b, v) = active(app)?;
    let c = b.clamp(v.cursor);
    Some((key.strip_prefix("file:")?.to_string(), c.line + 1, c.col + 1))
}

/// Show the place a jump lands on for a moment, like VS Code's range highlight.
const FLASH: Duration = Duration::from_millis(800);
/// Preview buffers kept for files not open in an editor.
const MAX_PREVIEW_FILES: usize = 8;

/// Dark registry defaults of VS Code 1.106 for the keys drawn here (the theme wins via
/// `theme::lookup`); a value naming a key falls back to that key, as in VS Code.
const DEFAULTS: &[(&str, &str)] = &[
    ("peekView.border", "editorInfo.foreground"),
    ("editorInfo.foreground", "#59a4f9"),
    ("peekViewTitle.background", "#252526"),
    ("peekViewTitleLabel.foreground", "#FFFFFF"),
    ("peekViewTitleDescription.foreground", "#ccccccb3"),
    ("peekViewResult.background", "#252526"),
    ("peekViewResult.fileForeground", "#FFFFFF"),
    ("peekViewResult.selectionBackground", "#3399ff33"),
    ("peekViewResult.selectionForeground", "#FFFFFF"),
    ("peekViewEditor.background", "#001F33"),
    ("peekViewEditorGutter.background", "peekViewEditor.background"),
    ("peekViewEditor.matchHighlightBackground", "#ff8f0099"),
    ("editor.rangeHighlightBackground", "#ffffff0b"),
    ("editorLink.activeForeground", "#4E94CE"),
];

fn color(theme: &Map<String, Value>, key: &str, depth: u8) -> Option<Rgba> {
    theme::lookup(theme, key).or_else(|| match DEFAULTS.iter().find(|d| d.0 == key)?.1 {
        d if d.starts_with('#') => Rgba::parse(d),
        d if depth < 4 => color(theme, d, depth + 1),
        _ => None,
    })
}

/// The colours of one draw.
struct GotoColors {
    border: Color,
    title_bg: Color,
    title_fg: Color,
    dim: Rgba,
    result_bg: Color,
    file_fg: Color,
    sel_bg: Color,
    sel_fg: Color,
    peek_bg: Color,
    gutter_bg: Color,
    target: Color,
    matched: Color,
    range: Rgba,
    link: Color,
}

impl GotoColors {
    fn new(app: &App) -> GotoColors {
        let empty = Map::new();
        let t = app.settings.theme.json.get("colors").and_then(Value::as_object).unwrap_or(&empty);
        let c = |k: &str| color(t, k, 0).unwrap_or(Rgba(255, 0, 255, 255));
        let ed = P.editor_bg;
        let (title_bg, result_bg, peek_bg) = (c("peekViewTitle.background").over(ed), c("peekViewResult.background").over(ed), c("peekViewEditor.background").over(ed));
        let sel_bg = c("peekViewResult.selectionBackground").over(result_bg);
        let range = c("editor.rangeHighlightBackground");
        GotoColors {
            border: c("peekView.border").over(ed),
            title_bg,
            title_fg: c("peekViewTitleLabel.foreground").over(title_bg),
            dim: c("peekViewTitleDescription.foreground"),
            result_bg,
            file_fg: c("peekViewResult.fileForeground").over(result_bg),
            sel_bg,
            sel_fg: c("peekViewResult.selectionForeground").over(sel_bg),
            peek_bg,
            gutter_bg: c("peekViewEditorGutter.background").over(ed),
            target: range.over(peek_bg),
            matched: c("peekViewEditor.matchHighlightBackground").over(peek_bg),
            range,
            link: c("editorLink.activeForeground").over(ed),
        }
    }
}

/// Start a lookup for the identifier at the cursor; a running one is cancelled.
fn request(app: &mut App, act: Act) {
    app.nav.req = None; // dropping a Pending cancels it
    let Some((key, b, v)) = active(app) else { return };
    let Some(path) = key.strip_prefix("file:").map(String::from) else { return };
    let c = b.clamp(v.cursor);
    let Some((sym, _)) = nav::symbol_at(&b.lines[c.line], c.col) else {
        app.msg = "No symbol at the cursor".into();
        return;
    };
    let defs = |from_file: String| Query::Definitions { from_file, from_line: c.line + 1, buffer: b.lines.join("\n") };
    let (query, repo) = match act {
        Act::References => (Query::References, None),
        _ => {
            let below = app.git_root.as_ref().is_some_and(|g| *g != app.root);
            (defs(path.clone()), below.then(|| app.repo_path(&path)).flatten().map(defs))
        }
    };
    let pending = nav::spawn(app.root.clone(), sym.clone(), nav::lang_for(&path), query, app.live_rg.clone());
    app.msg = if act == Act::References { "Searching references…" } else { "Searching definitions…" }.into();
    app.nav.req = Some(Req { act, sym, pending, repo, in_repo: false, decls: Vec::new() });
}

/// Take a finished lookup and expire the flash; true when the screen changed.
pub fn poll(app: &mut App) -> bool {
    let mut changed = super::hover::poll(app);
    if app.nav.flash.as_ref().is_some_and(|f| f.2.elapsed() >= FLASH) {
        app.nav.flash = None;
        changed = true;
    }
    let res = match app.nav.req.as_ref().map(|r| r.pending.rx.try_recv()) {
        None | Some(Err(TryRecvError::Empty)) => return changed,
        Some(Ok(res)) => res,
        Some(Err(TryRecvError::Disconnected)) => Err("lookup failed".into()),
    };
    if let Some(r) = app.nav.req.take() {
        finish(app, r, res);
    }
    true
}

fn finish(app: &mut App, r: Req, res: Result<Vec<Location>, String>) {
    let Req { act, sym, repo, in_repo, decls, .. } = r;
    let mut v = match res {
        Ok(v) => v,
        Err(e) => {
            app.msg = e;
            return;
        }
    };
    app.msg.clear();
    // Focus moved on (Find, Search, the commit box, a dialog): no jump or peek over it.
    if app.focus != Focus::Editor || app.prompt.is_some() || app.quick.is_some() {
        return;
    }
    if in_repo {
        for l in &mut v {
            l.path = app.doc_path(&l.path);
        }
    }
    let defined = |v: &[Location]| v.iter().any(|l| l.kind != Kind::Decl);
    // Nothing defined under a subfolder root: look in the whole repo, the way include/
    // headers resolve for a driver directory. Same cap, same cancel.
    if let (false, Some(q)) = (defined(&v), repo) {
        let lang = nav::lang_for(&sym_path(&q));
        let root = app.git_root.clone().unwrap_or_else(|| app.root.clone());
        let pending = nav::spawn(root, sym.clone(), lang, q, app.live_rg.clone());
        app.msg = "Searching definitions in the repo…".into();
        app.nav.req = Some(Req { act, sym, pending, repo: None, in_repo: true, decls: v });
        return;
    }
    if !defined(&v) && v.is_empty() {
        v = decls;
    }
    // Like cpptools, Go to Definition skips the declarations when there is a definition.
    if act != Act::References && defined(&v) {
        v.retain(|l| l.kind != Kind::Decl);
    }
    let (n, what) = (v.len(), if act == Act::References { "reference" } else { "definition" });
    if n == 0 {
        app.msg = format!("No {what}s found for '{sym}'");
        return;
    }
    let title = format!("{n} {what}{}", if n == 1 { "" } else { "s" });
    match (act, app.settings.goto_multiple) {
        (Act::Definition, _) if n == 1 => jump(app, &v[0]),
        (Act::Definition, GotoMode::Goto) => jump(app, &v[0]),
        (Act::Definition, GotoMode::GotoAndPeek) => {
            jump(app, &v[0]);
            open_peek(app, &sym, title, v);
        }
        _ => open_peek(app, &sym, title, v),
    }
}

/// The file a definitions query was asked from (its language picks the rg types).
fn sym_path(q: &Query) -> String {
    match q {
        Query::Definitions { from_file, .. } => from_file.clone(),
        Query::References => String::new(),
    }
}

/// Go to `l` in the active group; the place left is recorded for Go Back.
pub(crate) fn jump(app: &mut App, l: &Location) {
    if let Some(m) = here(app) {
        app.nav.history.push(m);
    }
    open_at(app, &l.path, l.line, l.col, true);
}

fn open_at(app: &mut App, path: &str, line: usize, col: usize, flash: bool) {
    app.open_file(app.ag, path, false);
    app.focus = Focus::Editor;
    let rows = app.ui.groups.get(app.ag).map_or(20, |g| g.text.height.max(1) as usize);
    let mut at = None;
    if let Some((b, tab)) = app.editor() {
        let p = b.clamp(Pos::new(line.saturating_sub(1), col.saturating_sub(1)));
        let v = &mut tab.view;
        (v.cursor, v.anchor, v.want_x) = (p, None, None);
        // VS Code's revealRangeInCenterIfOutsideViewport.
        if p.line < v.scroll || p.line >= v.scroll + rows {
            v.scroll = p.line.saturating_sub(rows / 2);
        }
        at = Some(p.line);
    }
    app.reveal();
    if let (true, Some(line)) = (flash, at) {
        app.nav.flash = Some((format!("file:{path}"), line, Instant::now()));
    }
}

fn step_history(app: &mut App, back: bool) {
    let Some(cur) = here(app) else { return };
    let h = &mut app.nav.history;
    if let Some((path, line, col)) = if back { h.back(cur) } else { h.forward(cur) } {
        open_at(app, &path, line, col, false);
    }
}

/// F1 palette entries and their keys.
pub fn command(app: &mut App, a: Act) {
    super::hover::dismiss(app);
    match a {
        Act::Back | Act::Forward => {
            app.nav.peek = None;
            step_history(app, a == Act::Back);
        }
        _ => request(app, a),
    }
}

/// The peek's preview buffer is still catching up on its first highlighting (only while
/// the peek is drawn: one too small to draw closes).
pub fn hl_pending(app: &App) -> bool {
    // Not drawn this frame (no room): nothing would catch up, so nothing to wait for.
    if app.nav.hits.pop.is_empty() {
        return false;
    }
    let Some(l) = app.nav.peek.as_ref().and_then(|pk| pk.items.get(pk.sel)) else { return false };
    match app.docs.get(&format!("file:{}", l.path)) {
        Some(Doc::Text(b)) => b.hl_pending(),
        _ => app.nav.peek.as_ref().is_some_and(|pk| pk.files.iter().any(|(p, b)| *p == l.path && b.hl_pending())),
    }
}

pub fn open_peek(app: &mut App, sym: &str, title: String, items: Vec<Location>) {
    app.nav.peek = Some(Peek { title, sym: sym.into(), items, sel: 0, off: 0, top: None, shown_top: 0, files: Vec::new() });
}

fn open_item(app: &mut App, i: usize) {
    if let Some(l) = app.nav.peek.take().and_then(|mut pk| (i < pk.items.len()).then(|| pk.items.swap_remove(i))) {
        jump(app, &l);
    }
}

/// Every key goes through here: the nav keys, then the open peek, then the panel.
pub fn on_key(app: &mut App, k: KeyEvent) {
    if app.settings_dlg.is_some() { return app.on_key(k); }
    if super::hover::dismiss(app) && k.code == KeyCode::Esc { return; }
    // Modal UI (prompt, quick pick, the commit dialog, a git picker) takes every key.
    let modal = app.prompt.is_some() || app.quick.is_some() || app.gitui.dlg.is_some() || app.gitui.cmds.picker.is_some();
    if modal || app.focus == Focus::Term || !nav_key(app, k) {
        app.on_key(k);
    }
}

fn nav_key(app: &mut App, k: KeyEvent) -> bool {
    let m = k.modifiers;
    let (ctrl, alt, shift) = (m.contains(KeyModifiers::CONTROL), m.contains(KeyModifiers::ALT), m.contains(KeyModifiers::SHIFT));
    app.nav.link = None; // no key releases in a terminal: any key ends a Ctrl+hover
    let act = match k.code {
        KeyCode::F(12) if !ctrl && !alt => Some(if shift { Act::References } else { Act::Definition }),
        KeyCode::F(12) if alt && !ctrl && !shift => Some(Act::Peek),
        KeyCode::Left if alt && !ctrl && !shift => Some(Act::Back),
        KeyCode::Right if alt && !ctrl && !shift => Some(Act::Forward),
        // VS Code on Linux: Ctrl+Alt+- back, Ctrl+Shift+- forward. Legacy terminals send
        // Ctrl+- and Ctrl+_ as 0x1f, which crossterm reads as Ctrl+7.
        KeyCode::Char('-' | '7') if ctrl && alt => Some(Act::Back),
        KeyCode::Char('-' | '_') if ctrl && shift => Some(Act::Forward),
        KeyCode::Char('_' | '7') if ctrl => Some(Act::Forward),
        _ => None,
    };
    let typing = matches!(app.focus, Focus::Find | Focus::SearchInput);
    match act {
        Some(a @ (Act::Back | Act::Forward)) if !typing => return command_true(app, a),
        Some(a) if app.focus == Focus::Editor => return command_true(app, a),
        _ => {}
    }
    // The peek has the keyboard only while the editor does (a click into Search or the
    // commit box types there).
    if app.nav.peek.is_some() && app.focus == Focus::Editor {
        return peek_key(app, k, ctrl || alt);
    }
    if k.code == KeyCode::Esc && app.nav.req.take().is_some() {
        app.msg.clear();
        return true;
    }
    false
}

fn command_true(app: &mut App, a: Act) -> bool {
    command(app, a);
    true
}

/// The open peek has the keyboard; shortcuts with Ctrl or Alt still reach the panel.
fn peek_key(app: &mut App, k: KeyEvent, modded: bool) -> bool {
    let rows = app.nav.hits.list.height.max(1) as usize;
    let Some(pk) = app.nav.peek.as_mut() else { return false };
    let last = pk.items.len().saturating_sub(1);
    match k.code {
        KeyCode::Esc => app.nav.peek = None,
        KeyCode::Enter => {
            let i = pk.sel;
            open_item(app, i);
        }
        KeyCode::Up => pk.sel = pk.sel.saturating_sub(1),
        KeyCode::Down => pk.sel = (pk.sel + 1).min(last),
        KeyCode::PageUp => pk.sel = pk.sel.saturating_sub(rows),
        KeyCode::PageDown => pk.sel = (pk.sel + rows).min(last),
        KeyCode::Home => pk.sel = 0,
        KeyCode::End => pk.sel = last,
        _ => return !modded,
    }
    if let Some(pk) = app.nav.peek.as_mut() {
        pk.top = None;
    }
    true
}

/// Every mouse event goes through here: Ctrl+hover, the peek, Ctrl+click, then the panel.
pub fn on_mouse(app: &mut App, m: MouseEvent) -> bool {
    if app.settings_dlg.is_some() { return app.on_mouse(m); }
    let visible = app.nav.hover.card.is_some();
    if let Some(redraw) = super::hover::on_mouse(app, m) { return redraw; }
    let hover_redraw = visible && app.nav.hover.card.is_none();
    if app.prompt.is_some() || app.quick.is_some() || app.gitui.dlg.is_some() || app.gitui.cmds.picker.is_some() {
        return app.on_mouse(m) || hover_redraw;
    }
    let p = Position::new(m.column, m.row);
    let ctrl = m.modifiers.contains(KeyModifiers::CONTROL);
    let link = (ctrl && m.kind == MouseEventKind::Moved).then(|| symbol_under(app, p)).flatten().map(|(g, pos, r, _)| (g, pos.line, r));
    let relink = link != app.nav.link || hover_redraw;
    app.nav.link = link;
    if let Some(redraw) = peek_mouse(app, m, p) {
        return redraw || relink;
    }
    if ctrl && m.kind == MouseEventKind::Down(MouseButton::Left) {
        if let Some((g, pos, ..)) = symbol_under(app, p) {
            (app.ag, app.focus) = (g, Focus::Editor);
            if let Some((_, tab)) = app.editor() {
                (tab.view.cursor, tab.view.anchor) = (pos, None);
            }
            request(app, Act::Definition);
            return true;
        }
    }
    app.on_mouse(m) || relink
}

/// None: not the peek's event (a click outside closes it and goes on to what is under it).
fn peek_mouse(app: &mut App, m: MouseEvent, p: Position) -> Option<bool> {
    let h = app.nav.hits;
    let item = list_item(app, p);
    let pk = app.nav.peek.as_mut()?;
    match m.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            if let Some(i) = item.or_else(|| h.preview.contains(p).then_some(pk.sel)) {
                open_item(app, i);
            } else if !h.pop.contains(p) {
                app.nav.peek = None;
                return None;
            }
            Some(true)
        }
        MouseEventKind::ScrollUp | MouseEventKind::ScrollDown if h.pop.contains(p) => {
            let d: isize = if m.kind == MouseEventKind::ScrollUp { -3 } else { 3 };
            let old = (pk.sel, pk.top);
            if h.list.contains(p) {
                pk.sel = (pk.sel as isize + d).clamp(0, pk.items.len() as isize - 1) as usize;
                pk.top = if pk.sel == old.0 { old.1 } else { None };
            } else {
                pk.top = Some((pk.shown_top as isize + d).max(0) as usize);
            }
            Some((pk.sel, pk.top) != old)
        }
        MouseEventKind::Down(_) | MouseEventKind::Up(_) | MouseEventKind::Drag(_) if h.pop.contains(p) => Some(false),
        _ => None,
    }
}

/// The peek list item drawn at `p` (the same rows `draw` used).
pub fn list_item(app: &App, p: Position) -> Option<usize> {
    let (pk, l) = (app.nav.peek.as_ref()?, app.nav.hits.list);
    let i = pk.off + p.y.checked_sub(l.y)? as usize;
    (l.contains(p) && i < pk.items.len()).then_some(i)
}

/// Byte offset of the char drawn over display column `x`: a wide char's or a tab's
/// later cells are that char (`editor::byte_at_display` rounds to the nearer edge).
fn byte_under(line: &str, x: usize) -> usize {
    let mut cx = 0;
    for (i, c) in line.char_indices() {
        cx = editor::advance(cx, c);
        if x < cx {
            return i;
        }
    }
    line.len()
}

/// The identifier drawn at cell `p` of an editor: group, cursor position, byte range, name.
pub fn symbol_under(app: &App, p: Position) -> Option<(usize, Pos, Range<usize>, String)> {
    let (g, Pos { line, col: byte }) = pos_under(app, p)?;
    let grp = app.groups.get(g)?;
    let Some(Doc::Text(b)) = app.docs.get(&grp.tabs.get(grp.active)?.key) else { return None };
    let text = &b.lines[line];
    // The cell itself must be part of the name (the keyboard's symbol_at also takes the end).
    if !text.as_bytes().get(byte).is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_') {
        return None;
    }
    let (name, r) = nav::symbol_at(text, byte)?;
    Some((g, Pos::new(line, byte), r, name))
}

/// The editor group and text position under `p` (a byte past the line's end there).
pub fn pos_under(app: &App, p: Position) -> Option<(usize, Pos)> {
    let g = app.ui.groups.iter().position(|g| g.text.contains(p))?;
    let gh = &app.ui.groups[g];
    let grp = app.groups.get(g)?;
    let tab = grp.tabs.get(grp.active)?;
    let Some(Doc::Text(b)) = app.docs.get(&tab.key) else { return None };
    // The editor's own row mapping (it skips an open quick-diff zone); a row past the end
    // of the file maps to no line here.
    let line = app.line_at(g, p.y).filter(|&l| app.line_y(g, l) == Some(p.y))?;
    let text = b.lines.get(line)?;
    Some((g, Pos::new(line, byte_under(text, tab.view.hscroll + (p.x - gh.text.x) as usize))))
}

fn split(path: &str) -> (String, String) {
    match path.rsplit_once('/') {
        Some((d, n)) => (n.to_string(), d.to_string()),
        None => (path.to_string(), String::new()),
    }
}

/// After the editors: the jump flash, the Ctrl+hover link, the peek.
pub fn draw(app: &mut App, f: &mut Frame) {
    app.nav.hits = PeekHits::default();
    if app.nav.flash.is_none() && app.nav.link.is_none() && app.nav.peek.is_none() && app.nav.hover.card.is_none() {
        return;
    }
    let c = GotoColors::new(app);
    let area = f.area();
    // The flash: a range highlight over whatever the line already shows.
    if let Some((key, line, _)) = &app.nav.flash {
        for (g, gh) in app.ui.groups.iter().enumerate() {
            let Some(t) = app.groups.get(g).and_then(|grp| grp.tabs.get(grp.active)) else { continue };
            let Some(y) = app.line_y(g, *line).filter(|_| t.key == *key) else { continue };
            let r = Rect::new(gh.text.x, y, gh.text.width, 1).intersection(area);
            for x in r.left()..r.right() {
                let cell = &mut f.buffer_mut()[(x, r.y)];
                let bg = c.range.over(cell.bg);
                cell.set_bg(bg);
            }
        }
    }
    if let Some((g, line, r)) = &app.nav.link {
        link(app, f, *g, *line, r.clone(), c.link);
    }
    peek(app, f, &c);
    super::hover::draw(app, f);
}

fn link(app: &App, f: &mut Frame, g: usize, line: usize, r: Range<usize>, fg: Color) -> Option<()> {
    let (gh, grp) = (app.ui.groups.get(g)?, app.groups.get(g)?);
    let t = grp.tabs.get(grp.active)?;
    let Some(Doc::Text(b)) = app.docs.get(&t.key) else { return None };
    let (text, y) = (b.lines.get(line)?, app.line_y(g, line)?);
    let area = gh.text.intersection(f.area());
    let st = Style::new().fg(fg).add_modifier(Modifier::UNDERLINED);
    for col in editor::display_col(text, r.start).max(t.view.hscroll)..editor::display_col(text, r.end) {
        let x = gh.text.x as usize + col - t.view.hscroll;
        if x >= area.right() as usize || y >= area.bottom() {
            break;
        }
        f.buffer_mut()[(x as u16, y)].set_style(st);
    }
    Some(())
}

/// VS Code's inline peek: under the cursor line (else at the editor's bottom), a title
/// row, the preview on the left and the result list on the right.
fn peek(app: &mut App, f: &mut Frame, c: &GotoColors) {
    let Some(gh) = app.ui.groups.get(app.ag).cloned() else { return };
    let (comfy, sp) = (!app.settings.compact, app.settings.spacing);
    // Under the cursor's row as the editor drew it (a quick-diff zone may sit above).
    let cur = active(app).and_then(|(_, b, v)| app.line_y(app.ag, b.clamp(v.cursor).line));
    let text = gh.text;
    let want = (text.height * 6 / 10).clamp(8, 20).min(text.height);
    let y = match cur.map(|r| r.saturating_add(1)) {
        Some(y) if y.saturating_add(want) <= text.bottom() => y,
        _ => text.bottom() - want,
    };
    let pop = Rect::new(gh.area.x, y, gh.area.width, want).intersection(f.area());
    let Some(pk) = app.nav.peek.as_mut() else { return };
    let Some(sel) = pk.items.get(pk.sel).cloned() else { return };
    if pop.height < 3 + 2 * u16::from(comfy) || pop.width < 12 {
        // Too small to show: close it rather than keep an invisible peek that takes keys.
        app.nav.peek = None;
        app.msg = "The editor is too small for the peek".into();
        return;
    }
    f.render_widget(Clear, pop);
    let mut inner = pop;
    if comfy {
        // VS Code draws the zone's top and bottom edges in peekView.border.
        for ry in [pop.y, pop.bottom() - 1] {
            ui::row(f, Rect::new(pop.x, ry, pop.width, 1), P.editor_bg, vec![Span::styled("─".repeat(pop.width as usize), Style::new().fg(c.border))]);
        }
        inner = Rect::new(pop.x, pop.y + 1, pop.width, pop.height - 2);
    }
    let pad = sp.sidebar_padding;
    let title = Rect::new(inner.x, inner.y, inner.width, 1);
    let (name, dir) = split(&sel.path);
    let dim = |bg: Color| Style::new().fg(c.dim.over(bg));
    ui::row(f, title, c.title_bg, vec![Span::styled(format!("{}{name}", ui::spaces(pad)), Style::new().fg(c.title_fg)), Span::styled(format!("  {dir}"), dim(c.title_bg))]);
    ui::right(f, title, vec![Span::styled(format!("  {}{}", pk.title, ui::spaces(pad)), dim(c.title_bg).bg(c.title_bg))]);
    let body = Rect::new(inner.x, inner.y + 1, inner.width, inner.height - 1);
    // The preview about 2/3, the list about 1/3 and kept readable.
    let lw = (body.width / 3).clamp(24.min(body.width / 2), 60);
    let list = Rect::new(body.right() - lw, body.y, lw, body.height);
    let preview = Rect::new(body.x, body.y, body.width - lw - 1, body.height);
    // The result list.
    ui::fill(f, list, c.result_bg);
    let rows = list.height as usize;
    if pk.sel < pk.off {
        pk.off = pk.sel;
    } else if pk.sel >= pk.off + rows {
        pk.off = pk.sel + 1 - rows;
    }
    for (k, l) in pk.items.iter().enumerate().skip(pk.off).take(rows) {
        let r = Rect::new(list.x, list.y + (k - pk.off) as u16, list.width, 1);
        let (bg, fg) = if k == pk.sel { (c.sel_bg, c.sel_fg) } else { (c.result_bg, c.file_fg) };
        let (name, dir) = split(&l.path);
        ui::row(f, r, bg, vec![Span::styled(format!("{}{name}:{}", ui::spaces(pad), l.line), Style::new().fg(fg)), Span::styled(format!("  {dir}"), dim(bg))]);
    }
    for yy in body.top()..body.bottom() {
        f.buffer_mut()[(list.x - 1, yy)].set_symbol("│").set_fg(c.border).set_bg(c.result_bg);
    }
    // The preview: the open buffer (unsaved edits included), else the file from disk.
    let key = format!("file:{}", sel.path);
    let b: &mut Buffer = match app.docs.get_mut(&key) {
        Some(Doc::Text(b)) => b,
        _ => {
            let i = match pk.files.iter().position(|(p, _)| *p == sel.path) {
                Some(i) => i,
                None => {
                    if pk.files.len() >= MAX_PREVIEW_FILES {
                        pk.files.remove(0);
                    }
                    pk.files.push((sel.path.clone(), Buffer::open(&app.root.join(&sel.path))));
                    pk.files.len() - 1
                }
            };
            &mut pk.files[i].1
        }
    };
    let (target, rows) = (sel.line.saturating_sub(1), preview.height as usize);
    let top = pk.top.unwrap_or(target.saturating_sub(rows / 3)).min(b.lines.len().saturating_sub(1));
    pk.top = pk.top.map(|_| top);
    pk.shown_top = top;
    b.highlight_view(top, top + rows);
    // As the editor's gutter: [editorPadding][number, 2+ digits] then one cell.
    let gw = sp.editor_padding + b.lines.len().max(1).to_string().len().max(2) as u16;
    let gutter = (gw + 1).min(preview.width);
    let code = Rect::new(preview.x + gutter, preview.y, preview.width - gutter, preview.height);
    ui::fill(f, preview, c.peek_bg);
    ui::fill(f, Rect::new(preview.x, preview.y, gutter, preview.height), c.gutter_bg);
    // Scroll the whole preview sideways when the match would end past its right edge.
    let s = sel.col.saturating_sub(1);
    let hs = b.lines.get(target).map_or(0, |l| {
        let (x0, x1, w) = (editor::display_col(l, s), editor::display_col(l, s + pk.sym.len()), code.width as usize);
        if x1 < w { 0 } else { x0.saturating_sub(w / 4) }
    });
    for (k, li) in (top..b.lines.len()).take(rows).enumerate() {
        let y = preview.y + k as u16;
        let nr = if li == target { P.line_nr_active } else { P.line_nr };
        f.render_widget(Span::styled(format!("{:>w$}", li + 1, w = gw as usize), Style::new().fg(nr).bg(c.gutter_bg)), Rect::new(preview.x, y, gutter, 1));
        let r = Rect::new(code.x, y, code.width, 1);
        let mut base = Style::new().fg(P.editor_fg).bg(c.peek_bg);
        let mut ov = Vec::new();
        if li == target {
            ui::fill(f, r, c.target);
            base = base.bg(c.target);
            ov.push((s, s + pk.sym.len(), c.matched));
        }
        f.render_widget(ui::render_line(&b.lines[li], b.segs(li), &ov, None, hs, code.width as usize, base), r);
    }
    app.nav.hits = PeekHits { pop, list, preview };
}

#[cfg(test)]
#[path = "goto_tests.rs"]
mod tests;
