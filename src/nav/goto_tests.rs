use super::*;
use crate::panel::{base, wait_idle, Side};
use ratatui::crossterm::event::Event;
use crate::settings::Spacing;
use ratatui::backend::TestBackend;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

const DSA_H: &str = "int dsa_port_change_master(struct dsa_port *dp,\n\t\t\t   int x);\nint twice(int);\nstruct dsa_port {\n\tint index;\n};\n";
const PORT_C: &str = "int\ndsa_port_change_master(struct dsa_port *dp,\n\t\t       int x)\n{\n\treturn x;\n}\n";
const A_C: &str = "int twice(int v)\n{\n\treturn 2 * v;\n}\n";
const B_C: &str = "int twice(int v)\n{\n\treturn v + v;\n}\n";
const USER_C: &str = "#include \"dsa.h\"\nint user(void)\n{\n\t/* 中文 */\tdsa_port_change_master(0, twice(1));\n\treturn dsa_port_change_master(1, 2);\n}\nstruct dsa_port *last;\n";
/// A definition whose name sits far right on its line.
const FAR_C: &str = "static unsigned long long a_type_name_long_enough_to_push_the_name_far_right far_away(void) { return 0; }\n";
/// 0-based line of the call in user.c.
const CALL: usize = 3;

fn app(tag: &str) -> (App, PathBuf) {
    let d = std::env::temp_dir().join(format!("termcode-navui-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    for (p, t) in [("inc/dsa.h", DSA_H), ("net/port.c", PORT_C), ("net/a.c", A_C), ("net/b.c", B_C), ("net/user.c", USER_C), ("net/far.c", FAR_C), ("net/far_use.c", "int f(void)\n{\n\treturn far_away();\n}\n")] {
        let f = d.join(p);
        fs::create_dir_all(f.parent().unwrap()).unwrap();
        fs::write(f, t).unwrap();
    }
    assert!(Command::new("git").args(["init", "-q"]).arg(&d).status().unwrap().success());
    let root = d.canonicalize().unwrap();
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "net/user.c", false);
    app.focus = Focus::Editor;
    (app, root)
}

fn term(w: u16, h: u16) -> Terminal<TestBackend> {
    Terminal::new(TestBackend::new(w, h)).unwrap()
}

fn draw(app: &mut App, t: &mut Terminal<TestBackend>) {
    t.draw(|f| crate::ui::draw(app, f)).unwrap();
}

/// The symbols of one screen row inside `r`.
fn text(t: &Terminal<TestBackend>, y: u16, r: Rect) -> String {
    (r.x..r.right()).map(|x| t.backend().buffer()[(x, y)].symbol()).collect()
}

fn press(app: &mut App, code: KeyCode, m: KeyModifiers) {
    on_key(app, KeyEvent::new(code, m));
}

fn mouse(app: &mut App, kind: MouseEventKind, p: Position, modifiers: KeyModifiers) {
    on_mouse(app, MouseEvent { kind, column: p.x, row: p.y, modifiers });
}

fn click(app: &mut App, p: Position, m: KeyModifiers) {
    mouse(app, MouseEventKind::Down(MouseButton::Left), p, m);
    mouse(app, MouseEventKind::Up(MouseButton::Left), p, m);
}

/// Let the lookup finish (the panel's drain polls every 100 ms).
fn finish(app: &mut App) {
    let t = Instant::now();
    while app.nav.req.is_some() && t.elapsed() < Duration::from_secs(5) {
        poll(app);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(app.nav.req.is_none(), "lookup did not finish");
}

fn file(app: &App) -> String {
    here(app).unwrap().0
}

fn cursor(app: &App) -> (usize, usize) {
    let m = here(app).unwrap();
    (m.1, m.2)
}

/// Put the cursor on `word` in line `line` (0-based) of the active editor.
fn put(app: &mut App, line: usize, word: &str) {
    let (b, tab) = app.editor().unwrap();
    tab.view.cursor = Pos::new(line, b.lines[line].find(word).unwrap());
}

/// The screen cell of byte `byte` of line `line` in the active editor (after a draw).
/// From the drawn layout: the text rect's origin and the editor's row mapping.
fn cell(app: &App, line: usize, byte: usize) -> Position {
    let (_, b, v) = active(app).unwrap();
    let gh = &app.ui.groups[app.ag];
    let x = gh.text.x as usize + editor::display_col(&b.lines[line], byte) - v.hscroll;
    assert!(x < gh.text.right() as usize, "byte {byte} of line {line} is off screen ({:?})", gh.text);
    Position::new(x as u16, app.line_y(app.ag, line).expect("line on screen"))
}

/// A terminal wide enough to show the whole call line, measured on the drawn layout
/// (gutter, minimap and scrollbar widths are the editor's business).
fn fitting_term(app: &mut App) -> Terminal<TestBackend> {
    let need = editor::display_col(USER_C.lines().nth(CALL).unwrap(), usize::MAX) as u16 + 1;
    let mut w = 100;
    loop {
        let mut t = term(w, 30);
        draw(app, &mut t);
        let have = app.ui.groups[app.ag].text.width;
        if have >= need {
            return t;
        }
        w += need - have; // a wider editor may also widen the minimap: measure again
        assert!(w < 400, "the call line never fits");
    }
}

fn screen(t: &Terminal<TestBackend>) -> String {
    let b = t.backend().buffer();
    (0..b.area.height).map(|y| (0..b.area.width).map(|x| b[(x, y)].symbol()).collect::<String>()).collect::<Vec<_>>().join("\n")
}

/// A key through `App::step`, the event loop's own turn: the key as the first input,
/// then none, until the loop would go idle (wait for input up to 5 s). Returns the
/// screen it leaves then: whatever the key started must be drawn without more input.
fn turn(app: &mut App, t: &mut Terminal<TestBackend>, code: KeyCode, m: KeyModifiers) -> String {
    let mut key = Some(Event::Key(KeyEvent::new(code, m)));
    let (start, mut dirty) = (Instant::now(), true);
    loop {
        let first = key.is_some();
        let wait = app
            .step(t, &mut dirty, |w| {
                if key.is_none() {
                    std::thread::sleep(w.min(Duration::from_millis(20)));
                }
                Ok(key.take())
            })
            .unwrap();
        // Idle with no input: the real loop now sleeps up to 5 s, so nothing may be
        // left undrawn (a lookup's peek once waited out that timeout this way).
        if !first && wait >= Duration::from_secs(1) {
            assert!(!dirty, "the loop waits for input with a change not on screen yet");
            return screen(t);
        }
        assert!(start.elapsed() < Duration::from_secs(10), "the loop never went idle");
    }
}

#[test]
fn e2e_live_sequence_peeks_after_jumps() {
    let (mut app, root) = app("e2e");
    let mut t = term(120, 40);
    draw(&mut app, &mut t);
    let none = KeyModifiers::NONE;
    put(&mut app, CALL, "dsa_port");
    let s = turn(&mut app, &mut t, KeyCode::F(12), none);
    assert!(s.lines().next().unwrap().contains("port.c —"), "F12 jumps:\n{s}");
    turn(&mut app, &mut t, KeyCode::Left, KeyModifiers::ALT);
    turn(&mut app, &mut t, KeyCode::Right, KeyModifiers::ALT);
    turn(&mut app, &mut t, KeyCode::Char('7'), KeyModifiers::CONTROL | KeyModifiers::ALT);
    turn(&mut app, &mut t, KeyCode::Char('7'), KeyModifiers::CONTROL);
    app.open_file(0, "net/user.c", false);
    put(&mut app, CALL + 1, "dsa_port");
    let s = turn(&mut app, &mut t, KeyCode::F(12), KeyModifiers::ALT);
    assert!(s.contains("1 definition"), "Alt+F12 peeks:\n{s}");
    turn(&mut app, &mut t, KeyCode::Esc, none);
    put(&mut app, CALL, "twice");
    let s = turn(&mut app, &mut t, KeyCode::F(12), none);
    assert!(s.contains("2 definitions") && s.contains("b.c:1"), "F12 peeks two:\n{s}");
    turn(&mut app, &mut t, KeyCode::Esc, none);
    let s = turn(&mut app, &mut t, KeyCode::F(12), KeyModifiers::SHIFT);
    assert!(s.contains("4 references"), "Shift+F12:\n{s}");
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_subfolder_root_finds_definitions_in_the_rest_of_its_repo() {
    let (_, repo) = app("sub");
    let mut app = App::new(repo.join("net"), None);
    app.open_file(0, "user.c", false);
    app.focus = Focus::Editor;
    let last = USER_C.lines().count() - 1;
    put(&mut app, last, "dsa_port");
    press(&mut app, KeyCode::F(12), KeyModifiers::NONE);
    finish(&mut app);
    // inc/dsa.h is outside the root: it opens by its absolute path.
    assert_eq!((file(&app), cursor(&app).0), (repo.join("inc/dsa.h").to_string_lossy().into_owned(), 4));
    // Under the root, definitions there win: no repo-wide search.
    put(&mut app, 0, "dsa");
    app.open_file(0, "user.c", false);
    put(&mut app, CALL, "dsa_port");
    press(&mut app, KeyCode::F(12), KeyModifiers::NONE);
    finish(&mut app);
    assert_eq!((file(&app).as_str(), cursor(&app).0), ("port.c", 2));
    wait_idle(&mut app);
    fs::remove_dir_all(&repo).unwrap();
}

#[test]
fn a_result_after_focus_left_the_editor_is_dropped_and_typing_reaches_the_input() {
    let (mut app, root) = app("focus");
    let mut t = term(120, 40);
    draw(&mut app, &mut t);
    put(&mut app, CALL, "twice");
    press(&mut app, KeyCode::F(12), KeyModifiers::NONE);
    app.show_side(Side::SEARCH, true);
    finish(&mut app);
    assert!(app.nav.peek.is_none(), "no peek over the Search box");
    assert_eq!(file(&app), "net/user.c");
    // An open peek does not take what is typed into the Search box.
    app.focus = Focus::Editor;
    press(&mut app, KeyCode::F(12), KeyModifiers::ALT);
    finish(&mut app);
    assert!(app.nav.peek.is_some());
    app.show_side(Side::SEARCH, true);
    press(&mut app, KeyCode::Char('x'), KeyModifiers::NONE);
    assert_eq!(app.query, "x");
    // A peek too small to draw closes instead of taking keys unseen.
    app.focus = Focus::Editor;
    let mut tiny = term(40, 7);
    draw(&mut app, &mut tiny);
    assert!(app.nav.peek.is_none());
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn an_undrawn_peek_never_keeps_the_loop_awake() {
    let (mut app, root) = app("undrawn");
    fs::write(root.join("net/big.c"), "int x;\n".repeat(3000)).unwrap();
    let far = Location { path: "net/big.c".into(), line: 2900, col: 5, preview: String::new(), kind: Kind::Value, score: 0 };
    open_peek(&mut app, "x", "1 definition".into(), vec![far]);
    crate::editor::set_frame_budget(Some(Duration::ZERO));
    let mut t = term(120, 30);
    draw(&mut app, &mut t);
    assert!(app.hl_pending(), "the preview's far line is still catching up");
    let mut tiny = term(25, 4); // below 30x5: nothing is drawn
    draw(&mut app, &mut tiny);
    assert!(!app.hl_pending(), "a peek not drawn cannot catch up: no 2 ms wakeups");
    crate::editor::set_frame_budget(Some(crate::editor::FRAME_BUDGET));
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn ctrl_click_maps_cells_to_symbols_with_cjk_and_tabs() {
    let (mut app, root) = app("click");
    let _t = fitting_term(&mut app);
    let line = USER_C.lines().nth(CALL).unwrap();
    let at = |w: &str| line.find(w).unwrap();
    let name = |app: &App, p: Position| symbol_under(app, p).map(|s| s.3);
    let d = at("dsa_port");
    let last = d + "dsa_port_change_master".len() - 1;
    assert_eq!(name(&app, cell(&app, CALL, d)).as_deref(), Some("dsa_port_change_master"));
    assert_eq!(name(&app, cell(&app, CALL, last)).as_deref(), Some("dsa_port_change_master"));
    assert_eq!(name(&app, cell(&app, CALL, last + 1)), None, "the `(` after the name");
    let cjk = cell(&app, CALL, at("中"));
    assert_eq!(name(&app, cjk), None);
    assert_eq!(name(&app, Position::new(cjk.x + 1, cjk.y)), None, "right half of a wide char");
    // The tab between `*/` and the name spans several cells, none of them a symbol.
    let (tab, dcell) = (cell(&app, CALL, at("*/") + 2), cell(&app, CALL, d));
    assert!(dcell.x > tab.x + 1, "the tab is wider than one cell");
    for x in tab.x..dcell.x {
        assert_eq!(name(&app, Position::new(x, tab.y)), None, "tab cell {x}");
    }
    assert_eq!(name(&app, cell(&app, CALL, at("twice"))).as_deref(), Some("twice"));
    // Rows past the end of the file are no line (line_at would clamp them to the last one).
    let below = Position::new(dcell.x, app.line_y(0, USER_C.lines().count() - 1).unwrap() + 1);
    assert_eq!(name(&app, below), None);
    // An open quick-diff zone under line 1 pushes the call down; its own rows are no line.
    let zy = cell(&app, 1, 0).y + 1;
    app.ui.groups[0].zone = Some((zy, 2));
    assert_eq!(cell(&app, CALL, d).y, dcell.y + 2);
    assert_eq!(name(&app, cell(&app, CALL, d)).as_deref(), Some("dsa_port_change_master"));
    assert_eq!(name(&app, Position::new(dcell.x, zy)), None, "inside the zone");
    app.ui.groups[0].zone = None;
    // A plain click only moves the cursor; Ctrl+click goes to the definition.
    let tw = cell(&app, CALL, at("twice"));
    click(&mut app, tw, KeyModifiers::NONE);
    assert!(app.nav.req.is_none());
    click(&mut app, dcell, KeyModifiers::CONTROL);
    assert_eq!(app.msg, "Searching definitions…");
    finish(&mut app);
    assert_eq!((file(&app).as_str(), cursor(&app)), ("net/port.c", (2, 1)), "the definition, not the prototype");
    assert!(app.nav.flash.is_some() && app.nav.peek.is_none());
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

fn finish_doc_hover(app: &mut App) {
    app.nav.hover.due = Some(Instant::now());
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        poll(app);
        if app.nav.hover.pending.is_none() && app.nav.hover.due.is_none() { break; }
        assert!(Instant::now() < deadline, "documentation lookup never completed");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn function_hover_reads_unsaved_comments_and_closes_on_tab_switch() {
    let (mut app, root) = app("hover-unsaved");
    app.open_file(0, "net/port.c", false);
    let mut t = fitting_term(&mut app);
    wait_idle(&mut app);
    let (b, tab) = app.editor().unwrap();
    b.insert(&mut tab.view, "/* Unsaved function documentation. */\n");
    app.open_file(0, "net/user.c", false);
    draw(&mut app, &mut t);
    let p = cell(&app, CALL, USER_C.lines().nth(CALL).unwrap().find("dsa_port_change_master").unwrap());
    mouse(&mut app, MouseEventKind::Moved, p, KeyModifiers::NONE);
    finish_doc_hover(&mut app);
    draw(&mut app, &mut t);
    let screen = (0..t.backend().buffer().area.height).map(|y| text(&t, y, t.backend().buffer().area)).collect::<Vec<_>>().join("\n");
    assert!(screen.contains("Unsaved function documentation."), "{screen}");
    assert_eq!(fs::read_to_string(root.join("net/port.c")).unwrap(), PORT_C);
    assert!(matches!(app.docs.get("file:net/port.c"), Some(Doc::Text(b)) if b.dirty()));
    app.open_file(0, "net/a.c", false);
    draw(&mut app, &mut t);
    assert!(app.nav.hover.card.is_none(), "a tooltip cannot outlive its source tab");
    wait_idle(&mut app);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn function_hover_finds_header_docs_outside_a_subfolder_workspace() {
    let (original, root) = app("hover-repo");
    drop(original);
    fs::write(root.join("inc/dsa.h"), format!("/** Header function documentation. */\n{DSA_H}")).unwrap();
    let mut app = App::new(root.join("net"), None);
    app.open_file(0, "user.c", false);
    let mut t = fitting_term(&mut app);
    wait_idle(&mut app);
    app.msg = "Keep this status".into();
    let p = cell(&app, CALL, USER_C.lines().nth(CALL).unwrap().find("dsa_port_change_master").unwrap());
    mouse(&mut app, MouseEventKind::Moved, p, KeyModifiers::NONE);
    finish_doc_hover(&mut app);
    draw(&mut app, &mut t);
    let screen = (0..t.backend().buffer().area.height).map(|y| text(&t, y, t.backend().buffer().area)).collect::<Vec<_>>().join("\n");
    assert!(screen.contains("Header function documentation."), "{screen}");
    assert_eq!(app.msg, "Keep this status");
    assert_eq!(file(&app), "user.c");
    wait_idle(&mut app);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn resting_on_a_function_previews_its_comment_without_moving_the_cursor() {
    let (mut app, root) = app("function-comment-hover");
    fs::write(root.join("net/port.c"), format!("/**\n * Change the uplink master.\n * @dp: 中文 port description\n */\n{PORT_C}")).unwrap();
    let mut t = fitting_term(&mut app);
    wait_idle(&mut app);
    let original = (file(&app), cursor(&app));
    let pos = cell(&app, CALL, USER_C.lines().nth(CALL).unwrap().find("dsa_port_change_master").unwrap());
    mouse(&mut app, MouseEventKind::Moved, pos, KeyModifiers::NONE);
    draw(&mut app, &mut t);
    let contents = |t: &Terminal<TestBackend>| (0..t.backend().buffer().area.height).map(|y| text(t, y, t.backend().buffer().area)).collect::<Vec<_>>().join("\n");
    assert!(!contents(&t).contains("Change the uplink master."), "wait for the pointer to rest");
    let wait = app.step(&mut t, &mut false, |_| Ok(None)).unwrap();
    assert!(wait <= Duration::from_millis(500), "hover timer must wake an idle panel: {wait:?}");
    std::thread::sleep(Duration::from_millis(510));
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        app.drain();
        draw(&mut app, &mut t);
        if contents(&t).contains("Change the uplink master.") { break; }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(contents(&t).contains("Change the uplink master."), "resting on a call shows the definition's comment");
    assert!(contents(&t).contains("port description") && contents(&t).contains("中") && contents(&t).contains("文"));
    assert_eq!((file(&app), cursor(&app)), original);
    assert!(!active(&app).unwrap().1.dirty());
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    draw(&mut app, &mut t);
    assert!(!contents(&t).contains("Change the uplink master."));
    wait_idle(&mut app);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn ctrl_click_and_hover_follow_the_horizontal_scroll() {
    let (mut app, root) = app("hscroll");
    let mut t = term(90, 30); // narrower than the call line: the view scrolls sideways
    draw(&mut app, &mut t);
    let line = USER_C.lines().nth(CALL).unwrap();
    put(&mut app, CALL, "));");
    app.reveal();
    draw(&mut app, &mut t);
    let hs = active(&app).unwrap().2.hscroll;
    assert!(hs > 0, "the cursor at the end scrolls the view");
    let b = line.find("twice").unwrap();
    let p = cell(&app, CALL, b + 1);
    assert_eq!(symbol_under(&app, p).map(|s| s.3).as_deref(), Some("twice"));
    // The first text cell shows the char at display column `hs`, not the line's first.
    let first = Position::new(app.ui.groups[0].text.x, p.y);
    let shown = byte_under(line, hs);
    let want = nav::symbol_at(line, shown).filter(|_| line.as_bytes()[shown].is_ascii_alphanumeric()).map(|s| s.0);
    assert_eq!(symbol_under(&app, first).map(|s| s.3), want);
    mouse(&mut app, MouseEventKind::Moved, p, KeyModifiers::CONTROL);
    draw(&mut app, &mut t);
    let c = t.backend().buffer()[(cell(&app, CALL, b).x, p.y)].clone();
    assert!(c.modifier.contains(Modifier::UNDERLINED) && c.symbol() == "t", "{c:?}");
    click(&mut app, p, KeyModifiers::CONTROL);
    finish(&mut app);
    assert_eq!(app.nav.peek.as_ref().map(|p| p.title.as_str()), Some("2 definitions"));
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn the_preview_scrolls_sideways_to_a_far_right_match() {
    let (mut app, root) = app("far");
    let mut t = term(100, 30);
    app.open_file(0, "net/far_use.c", false);
    draw(&mut app, &mut t);
    put(&mut app, 2, "far_away");
    press(&mut app, KeyCode::F(12), KeyModifiers::ALT);
    finish(&mut app);
    draw(&mut app, &mut t);
    let h = app.nav.hits;
    assert!(h.list.width >= 24, "a readable list: {h:?}");
    let rows: Vec<String> = (h.preview.y..h.preview.bottom()).map(|y| text(&t, y, h.preview)).collect();
    assert!(rows.iter().any(|r| r.contains("far_away(void)")), "match not in view: {rows:?}");
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

/// What is drawn is what is hit: at several h-scroll offsets (including one that splits
/// the CJK pair at the left edge), every cell of a drawn word maps to it, and Ctrl+hover
/// underlines exactly those cells.
#[test]
fn ctrl_click_and_hover_map_what_is_drawn_at_every_hscroll() {
    let (mut app, root) = app("hsprobe");
    let mut t = term(160, 30);
    draw(&mut app, &mut t);
    for hs in [0usize, 4, 8, 9, 20] {
        app.groups[0].tabs[0].view.hscroll = hs;
        draw(&mut app, &mut t);
        let gh = app.ui.groups[0].clone();
        for (line, word) in [(1usize, "user"), (CALL, "twice")].into_iter().filter(|&(l, _)| l == CALL || hs <= 4) {
            let y = app.line_y(0, line).unwrap();
            let cells: Vec<String> = (gh.text.x..gh.text.right()).map(|x| t.backend().buffer()[(x, y)].symbol().to_string()).collect();
            let w: Vec<String> = word.chars().map(|c| c.to_string()).collect();
            let i = (0..cells.len() - w.len()).find(|&i| cells[i..i + w.len()] == w[..]).unwrap_or_else(|| panic!("hs {hs}: {word} not drawn: {cells:?}"));
            for k in 0..w.len() {
                let p = Position::new(gh.text.x + (i + k) as u16, y);
                assert_eq!(symbol_under(&app, p).map(|s| s.3).as_deref(), Some(word), "hs {hs} line {line} cell {k}");
            }
            let p = Position::new(gh.text.x + i as u16, y);
            mouse(&mut app, MouseEventKind::Moved, p, KeyModifiers::CONTROL);
            draw(&mut app, &mut t);
            for k in 0..w.len() {
                let c = &t.backend().buffer()[(gh.text.x + (i + k) as u16, y)];
                assert!(c.modifier.contains(Modifier::UNDERLINED), "hs {hs} {word} cell {k} not underlined");
            }
            mouse(&mut app, MouseEventKind::Moved, p, KeyModifiers::NONE);
        }
    }
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn ctrl_hover_underlines_the_symbol_as_a_link() {
    let (mut app, root) = app("hover");
    let mut t = fitting_term(&mut app);
    let line = USER_C.lines().nth(CALL).unwrap();
    let p = cell(&app, CALL, line.find("twice").unwrap() + 2);
    mouse(&mut app, MouseEventKind::Moved, p, KeyModifiers::CONTROL);
    let b = line.find("twice").unwrap();
    assert_eq!(app.nav.link, Some((0, CALL, b..b + 5)));
    draw(&mut app, &mut t);
    let c = t.backend().buffer()[(cell(&app, CALL, b).x, p.y)].clone();
    assert!(c.modifier.contains(Modifier::UNDERLINED) && c.symbol() == "t", "{c:?}");
    mouse(&mut app, MouseEventKind::Moved, p, KeyModifiers::NONE);
    assert_eq!(app.nav.link, None, "Ctrl released");
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn goto_location_modes_single_peek_and_references() {
    for mode in [GotoMode::Peek, GotoMode::GotoAndPeek, GotoMode::Goto] {
        let (mut app, root) = app(&format!("mode{mode:?}"));
        app.settings.goto_multiple = mode;
        put(&mut app, CALL, "twice");
        press(&mut app, KeyCode::F(12), KeyModifiers::NONE);
        finish(&mut app);
        let peek = app.nav.peek.as_ref().map(|p| (p.title.clone(), p.items.iter().map(|l| l.path.clone()).collect::<Vec<_>>()));
        let both = Some(("2 definitions".to_string(), vec!["net/a.c".to_string(), "net/b.c".to_string()]));
        let want = match mode {
            GotoMode::Peek => ("net/user.c", both),
            GotoMode::GotoAndPeek => ("net/a.c", both),
            GotoMode::Goto => ("net/a.c", None),
        };
        assert_eq!((file(&app).as_str(), peek), want, "{mode:?}");
        fs::remove_dir_all(&root).unwrap();
    }
    assert_eq!(goto_mode(Some(&"gotoAndPeek".into())), GotoMode::GotoAndPeek);
    assert_eq!(goto_mode(Some(&"bogus".into())), GotoMode::Peek);

    let (mut app, root) = app("single");
    // Alt+F12: a peek even for one definition.
    put(&mut app, CALL, "dsa_port");
    press(&mut app, KeyCode::F(12), KeyModifiers::ALT);
    finish(&mut app);
    assert_eq!(app.nav.peek.as_ref().map(|p| (p.title.as_str(), p.items.len())), Some(("1 definition", 1)));
    assert_eq!(file(&app), "net/user.c");
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.nav.peek.is_none());
    // Shift+F12: every whole-word use.
    put(&mut app, CALL, "twice");
    press(&mut app, KeyCode::F(12), KeyModifiers::SHIFT);
    assert_eq!(app.msg, "Searching references…");
    finish(&mut app);
    assert_eq!(app.nav.peek.as_ref().map(|p| p.title.as_str()), Some("4 references"));
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    // Esc cancels a running lookup.
    press(&mut app, KeyCode::F(12), KeyModifiers::NONE);
    assert!(app.nav.req.is_some());
    press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.nav.req.is_none());
    assert_eq!(file(&app), "net/user.c");
    // No identifier at the cursor: a message, no lookup.
    put(&mut app, CALL, " twice");
    press(&mut app, KeyCode::F(12), KeyModifiers::NONE);
    assert!(app.nav.req.is_none());
    assert_eq!(app.msg, "No symbol at the cursor");
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn back_and_forward_follow_every_jump() {
    let (mut app, root) = app("hist");
    app.settings.goto_multiple = GotoMode::Goto;
    put(&mut app, CALL, "dsa_port");
    let start = cursor(&app);
    press(&mut app, KeyCode::F(12), KeyModifiers::NONE);
    finish(&mut app);
    assert_eq!(file(&app), "net/port.c");
    press(&mut app, KeyCode::Left, KeyModifiers::ALT);
    assert_eq!((file(&app), cursor(&app)), ("net/user.c".to_string(), start));
    press(&mut app, KeyCode::Right, KeyModifiers::ALT);
    assert_eq!(file(&app), "net/port.c");
    // VS Code Linux's Ctrl+Alt+- / Ctrl+Shift+-, as legacy terminals send them (0x1f = Ctrl+7).
    press(&mut app, KeyCode::Char('7'), KeyModifiers::CONTROL | KeyModifiers::ALT);
    assert_eq!(file(&app), "net/user.c");
    press(&mut app, KeyCode::Char('7'), KeyModifiers::CONTROL);
    assert_eq!(file(&app), "net/port.c");
    // The F1 palette.
    press(&mut app, KeyCode::F(1), KeyModifiers::NONE);
    for c in "Go Back".chars() {
        press(&mut app, KeyCode::Char(c), KeyModifiers::NONE);
    }
    press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(file(&app), "net/user.c");
    // A new jump drops Forward.
    put(&mut app, CALL, "twice");
    press(&mut app, KeyCode::F(12), KeyModifiers::NONE);
    finish(&mut app);
    assert_eq!(file(&app), "net/a.c");
    press(&mut app, KeyCode::Right, KeyModifiers::ALT);
    assert_eq!(file(&app), "net/a.c", "Forward is empty after a new jump");
    press(&mut app, KeyCode::Left, KeyModifiers::ALT);
    assert_eq!(file(&app), "net/user.c");
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn peek_popup_draws_what_it_hit_tests() {
    for (compact, w, h) in [(false, 100, 30), (true, 100, 30), (false, 60, 16), (true, 44, 12)] {
        let (mut app, root) = app(&format!("peek{w}{compact}"));
        app.settings.compact = compact;
        app.settings.spacing = if compact { Spacing::COMPACT } else { Spacing::COMFORTABLE };
        let mut t = term(w, h);
        draw(&mut app, &mut t);
        put(&mut app, CALL, "twice");
        press(&mut app, KeyCode::F(12), KeyModifiers::NONE);
        finish(&mut app);
        draw(&mut app, &mut t);
        let hits = app.nav.hits;
        let items = app.nav.peek.as_ref().unwrap().items.clone();
        assert!(!hits.list.is_empty() && !hits.preview.is_empty(), "{w}x{h}: {hits:?}");
        assert!(text(&t, hits.pop.y + u16::from(!compact), hits.pop).contains("2 definitions"), "{w}x{h} title");
        // Every list row hit-tests as the item it shows.
        let mut seen = 0;
        for y in hits.list.y..hits.list.bottom() {
            let Some(i) = list_item(&app, Position::new(hits.list.x + 1, y)) else { continue };
            let row = text(&t, y, hits.list);
            assert!(row.contains(&format!("{}:{}", base(&items[i].path), items[i].line)), "{w}x{h} row {y}: {row:?} is item {i}");
            seen += 1;
        }
        assert_eq!(seen, items.len().min(hits.list.height as usize));
        // The preview shows the target with the symbol highlighted.
        if w == 100 {
            let y = (hits.preview.y..hits.preview.bottom()).find(|&y| text(&t, y, hits.preview).contains("int twice(int v)")).unwrap();
            let x = hits.preview.x + text(&t, y, hits.preview).find("twice").unwrap() as u16;
            assert_ne!(t.backend().buffer()[(x, y)].bg, t.backend().buffer()[(x - 2, y)].bg, "symbol highlighted");
        }
        // Wheel: the list moves the selection, the preview scrolls.
        let lp = Position::new(hits.list.x + 1, hits.list.y);
        mouse(&mut app, MouseEventKind::ScrollDown, lp, KeyModifiers::NONE);
        assert_eq!(app.nav.peek.as_ref().unwrap().sel, 1);
        mouse(&mut app, MouseEventKind::ScrollUp, lp, KeyModifiers::NONE);
        assert_eq!(app.nav.peek.as_ref().unwrap().sel, 0);
        mouse(&mut app, MouseEventKind::ScrollDown, Position::new(hits.preview.x + 1, hits.preview.y), KeyModifiers::NONE);
        assert!(app.nav.peek.as_ref().unwrap().top.is_some());
        // A click on a row opens that item and closes the peek.
        draw(&mut app, &mut t);
        let y = (app.nav.hits.list.y..app.nav.hits.list.bottom()).find(|&y| list_item(&app, Position::new(app.nav.hits.list.x, y)) == Some(1)).unwrap();
        let row = Position::new(app.nav.hits.list.x + 1, y);
        click(&mut app, row, KeyModifiers::NONE);
        assert!(app.nav.peek.is_none());
        assert_eq!((file(&app), cursor(&app).0), (items[1].path.clone(), items[1].line));
        // A click outside closes it.
        press(&mut app, KeyCode::Left, KeyModifiers::ALT);
        put(&mut app, CALL, "twice");
        press(&mut app, KeyCode::F(12), KeyModifiers::ALT);
        finish(&mut app);
        draw(&mut app, &mut t);
        click(&mut app, Position::new(0, 0), KeyModifiers::NONE);
        assert!(app.nav.peek.is_none());
        fs::remove_dir_all(&root).unwrap();
    }
}
