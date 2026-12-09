use super::*;

#[test]
fn a_diff_minimap_still_highlighting_keeps_the_loop_drawing() {
    let d = repo("dmini");
    let mut app = App::new(d.clone(), None);
    open_big_diff(&mut app);
    let mut t = Terminal::new(TestBackend::new(200, 40)).unwrap();
    crate::editor::set_frame_budget(Some(Duration::ZERO)); // one line per frame
    t.draw(|f| crate::ui::draw(&mut app, f)).unwrap();
    assert!(!app.ui.minimaps.is_empty() && app.hl_pending(), "the minimap's buffer is catching up");
    let (mut dirty, mut steps) = (false, 0);
    loop {
        let wait = app.step(&mut t, &mut dirty, |_| Ok(None)).unwrap();
        if !app.hl_pending() {
            break;
        }
        assert!(dirty && wait <= Duration::from_millis(2), "step {steps}: pending, yet dirty {dirty} wait {wait:?}");
        steps += 1;
        assert!(steps < 1000, "never settles");
    }
    crate::editor::set_frame_budget(Some(crate::editor::FRAME_BUDGET));
    cleanup(&mut app, &[&d]);
}

#[test]
fn diff_syntax_colours_match_both_original_code_views() {
    let root = repo("diff-syntax");
    let old = "/* original\n * note\n */\nstatic int value(void) {\n    return 1;\n}\n";
    let new = "static int value(void) {\n    /* inserted\n     * note\n     */\n    return 2;\n}\n";
    let mut app = App::new(root.clone(), None);
    app.settings.render_whitespace = editor::Whitespace::None; // dots are not syntax colours
    // ponytail: the diff editor does not colour bracket pairs yet.
    app.settings.bracket_colors = false;
    app.toggles.minimap = false;
    app.toggles.guides = false;
    app.focus = Focus::Editor;
    let mut t = Terminal::new(TestBackend::new(160, 30)).unwrap();
    let mut colours = Vec::new();
    for (path, source) in [("original.c", old), ("modified.c", new)] {
        fs::write(root.join(path), source).unwrap();
        app.open_file(0, path, false);
        wait_idle(&mut app);
        screen(&mut app, &mut t);
        let text = app.ui.groups[0].text;
        colours.push(source.lines().enumerate().map(|(n, line)| {
            (0..line.len()).map(|col| t.backend().buffer()[(text.x + col as u16, text.y + n as u16)].fg).collect::<Vec<_>>()
        }).collect::<Vec<_>>());
    }
    assert_ne!(colours[0][3][0], crate::theme::P.editor_fg, "the regular editor colours C keywords");
    let rows = diff::align(old, new);
    let key = "cdiff:abc:syntax.c".to_string();
    let file = ScmFile { section: Section::Changes, path: "syntax.c".into(), orig: None, letter: 'M' };
    app.docs.insert(key.clone(), Doc::Diff(DiffDoc { title: "syntax.c".into(), rows: rows.clone(), note: None, file, id: Default::default(), patch: None }));
    app.show_tab(0, key, false);
    crate::editor::set_frame_budget(Some(Duration::ZERO));
    t.draw(|f| crate::ui::draw(&mut app, f)).unwrap();
    assert!(app.hl_pending(), "diff text keeps the event loop awake while colours catch up");
    screen(&mut app, &mut t);
    assert!(!app.hl_pending(), "the completed diff stops requesting frames");
    crate::editor::set_frame_budget(Some(crate::editor::FRAME_BUDGET));
    let texts = app.ui.groups[0].diff_text.unwrap();
    for (i, row) in rows.iter().enumerate() {
        for (side, cell) in [&row.left, &row.right].into_iter().enumerate() {
            if let Some((n, line)) = cell {
                for (col, want) in colours[side][*n].iter().enumerate().take(line.len()) {
                    assert_eq!(t.backend().buffer()[(texts[side].x + col as u16, texts[side].y + i as u16)].fg, *want, "side {side}, line {n}, column {col}");
                }
            }
        }
    }
    assert!(app.ui.minimaps.is_empty(), "syntax colours do not depend on the minimap");
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn diff_word_emphasis_is_stable_and_keeps_unchanged_prefix_muted() {
    let root = repo("diff-word-stable");
    let mut app = App::new(root.clone(), None);
    open_big_diff(&mut app);
    wait_idle(&mut app);
    app.groups[0].tabs[0].view.scroll = 20;
    let mut t = Terminal::new(TestBackend::new(140, 30)).unwrap();
    screen(&mut app, &mut t);
    let (x, y) = cell_of(&t, "line 020 changed", 0);
    assert_eq!(t.backend().buffer()[(x, y)].bg, crate::theme::P.diff_ins_line);
    assert_eq!(t.backend().buffer()[(x + 9, y)].bg, crate::theme::P.diff_ins_text.over(crate::theme::P.diff_ins_line));
    let before = t.backend().buffer().clone();
    for _ in 0..4 {
        screen(&mut app, &mut t);
        assert_eq!(t.backend().buffer(), &before, "unchanged viewport retains word emphasis");
    }
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn diff_horizontal_scrollbar_drags_both_sides_to_the_longest_line_end() {
    let root = repo("horizontal-diff");
    let mut app = App::new(root.clone(), None);
    open_big_diff(&mut app);
    app.groups[0].tabs[0].view.scroll = 98;
    let mut t = Terminal::new(TestBackend::new(140, 30)).unwrap();
    screen(&mut app, &mut t);
    let texts = app.ui.groups[0].diff_text.unwrap();
    let sb = *app.ui.scrollbars.iter().find(|s| s.track.width > 1).expect("diff horizontal scrollbar");
    assert_eq!(sb.track.y, app.ui.groups[0].area.bottom(), "diff slider shares the bottom frame row");
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), sb.track.x + sb.slider.0, sb.track.y);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), sb.track.right() + 20, sb.track.y);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), sb.track.right() + 20, sb.track.y);
    screen(&mut app, &mut t);
    assert_eq!(app.groups[0].tabs[0].view.hscroll, sb.max_off);
    for r in texts {
        assert!(line_of(&t, r.y + 2).chars().skip(r.x as usize).take(r.width as usize).collect::<String>().contains("xxxxxxxx"));
    }
    assert_eq!(app.groups[0].tabs[0].view.scroll, 98);
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn diff_tabs_scroll_like_the_editor() {
    let d = std::env::temp_dir().join(format!("termcode-dscroll-{}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    let mut app = App::new(d.canonicalize().unwrap(), None);
    let rows = open_big_diff(&mut app);
    let n = rows.len();
    // Wide enough that the modified side keeps minEditorWidth beside its minimap.
    let mut t = Terminal::new(TestBackend::new(200, 40)).unwrap();
    screen(&mut app, &mut t);
    let view = |app: &App| app.groups[0].tabs[0].view.clone();
    // One scrollbar for both sides, at the right edge, the editor's geometry.
    let sb = *app.ui.scrollbars.iter().find(|s| s.target == ScrollTarget::Editor(0)).unwrap();
    let (th, text) = (sb.track.height, app.ui.groups[0].text);
    assert_eq!(sb.track.right(), text.right(), "the right edge");
    let geo = decor::ScrollGeo { total: n + th as usize - 1, view: th as usize, off: 0, max_off: n - 1 };
    assert_eq!((sb.slider, sb.max_off, sb.page), (decor::slider(th, geo), n - 1, th as usize));
    // The overview ruler: removed in the left half, inserted in the right, both split;
    // each where the slider is when its row shows (scrolled to the top here).
    let row_of = |i: usize| sb.track.y + decor::mark_row(th, geo, i);
    let buf = t.backend().buffer();
    let ic = crate::theme::icons();
    let first = |k: diff::Kind| rows.iter().position(|r| r.kind == k).unwrap();
    let (chg, ins, del) = (first(diff::Kind::Change), first(diff::Kind::Ins), first(diff::Kind::Del));
    let c = &buf[(sb.track.x, row_of(ins))];
    assert_eq!((c.symbol(), c.fg), (ic.lane_right, crate::theme::P.diff_ruler_ins.over(c.bg)), "inserted");
    let c = &buf[(sb.track.x, row_of(del))];
    assert_eq!((c.symbol(), c.fg), (ic.lane_left, crate::theme::P.diff_ruler_del.over(c.bg)), "removed");
    let c = &buf[(sb.track.x, row_of(chg))];
    assert!(c.symbol() == ic.lane_left && c.bg != crate::theme::P.editor_bg, "replaced: both halves");
    assert_eq!(buf[(sb.track.x, row_of(220))].symbol(), " ", "unchanged rows: no mark");
    // The minimap sits on the modified side, between its text and the scrollbar.
    let mm = app.ui.minimaps.iter().find(|m| m.group == 0).copied().expect("a minimap");
    assert!(mm.area.x > text.x + text.width / 2 && mm.area.right() < sb.track.x, "{:?} {text:?}", mm.area);
    assert!((mm.area.y..mm.area.bottom()).any(|y| buf[(mm.area.x, y)].symbol() != " "), "its git lane marks the change");
    // The wheel scrolls both sides together.
    let (cx, cy) = (text.x + 10, text.y + 5);
    mouse(&mut app, MouseEventKind::ScrollDown, cx, cy);
    screen(&mut app, &mut t);
    assert_eq!(view(&app).scroll, 3);
    assert_eq!(line_of(&t, text.y).matches("line 003").count(), 2, "{}", line_of(&t, text.y));
    // Shift+wheel and the horizontal wheel scroll both sides sideways, no further than needed.
    app.on_mouse(MouseEvent { kind: MouseEventKind::ScrollDown, column: cx, row: cy, modifiers: KeyModifiers::SHIFT });
    screen(&mut app, &mut t);
    assert_eq!(view(&app).hscroll, 6, "the range includes long lines outside the viewport");
    app.groups[0].tabs[0].view.hscroll = 0;
    app.groups[0].tabs[0].view.scroll = 98;
    app.on_mouse(MouseEvent { kind: MouseEventKind::ScrollDown, column: cx, row: cy, modifiers: KeyModifiers::SHIFT });
    mouse(&mut app, MouseEventKind::ScrollRight, cx, cy);
    screen(&mut app, &mut t);
    assert_eq!((view(&app).scroll, view(&app).hscroll), (98, 12));
    let long = line_of(&t, text.y + 2);
    assert!(!long.contains("line 100") && long.matches("xxxxxxxx").count() >= 2, "both sides moved: {long}");
    mouse(&mut app, MouseEventKind::ScrollLeft, cx, cy);
    assert_eq!(view(&app).hscroll, 6);
    // Keys: Home / End sideways, Ctrl+Home / Ctrl+End, Up / Down, PgUp / PgDn.
    key(&mut app, KeyCode::End, KeyModifiers::NONE);
    screen(&mut app, &mut t);
    // End: the 309-column line's end in view on the narrower side, not past it.
    let (hs, side) = (view(&app).hscroll, text.width as usize / 2);
    assert!(hs < 309 && hs + side > 309, "End: hscroll {hs}, side {side}");
    assert!(line_of(&t, text.y + 2).contains("xxx"));
    key(&mut app, KeyCode::Home, KeyModifiers::NONE);
    assert_eq!(view(&app).hscroll, 0);
    key(&mut app, KeyCode::End, KeyModifiers::CONTROL);
    assert_eq!(view(&app).scroll, n - text.height as usize);
    key(&mut app, KeyCode::Down, KeyModifiers::NONE);
    key(&mut app, KeyCode::Home, KeyModifiers::CONTROL);
    assert_eq!(view(&app).scroll, 0);
    key(&mut app, KeyCode::PageDown, KeyModifiers::NONE);
    key(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(view(&app).scroll, text.height as usize + 1);
    key(&mut app, KeyCode::PageUp, KeyModifiers::NONE);
    key(&mut app, KeyCode::Up, KeyModifiers::NONE);
    assert_eq!(view(&app).scroll, 0);
    // F7: the next change, revealed centred, marked as the cursor on the ruler.
    key(&mut app, KeyCode::F(7), KeyModifiers::NONE);
    key(&mut app, KeyCode::F(7), KeyModifiers::NONE);
    assert_eq!(view(&app).scroll, ins - text.height as usize / 2);
    screen(&mut app, &mut t);
    assert_eq!(t.backend().buffer()[(sb.track.x, row_of(ins))].symbol(), ic.lane_cursor);
    // A track click pages; the slider drags.
    app.groups[0].tabs[0].view.scroll = 0;
    screen(&mut app, &mut t);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), sb.track.x, sb.track.bottom() - 1);
    assert_eq!(view(&app).scroll, sb.page);
    screen(&mut app, &mut t);
    let sb = *app.ui.scrollbars.iter().find(|s| s.target == ScrollTarget::Editor(0)).unwrap();
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), sb.track.x, sb.track.y + sb.slider.0);
    assert!(matches!(app.drag, Drag::Scroll(..)));
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), sb.track.x, sb.track.bottom() + 5);
    assert_eq!(view(&app).scroll, n - 1, "dragged to the end");
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), sb.track.x, sb.track.bottom());
    // A minimap click scrolls too.
    app.groups[0].tabs[0].view.scroll = 0;
    screen(&mut app, &mut t);
    let mm = app.ui.minimaps[0];
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), mm.area.x + 2, mm.area.bottom() - 1);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), mm.area.x + 2, mm.area.bottom() - 1);
    assert!(view(&app).scroll > 0);
    wait_idle(&mut app);
    fs::remove_dir_all(&d).unwrap();
}

/// The frame as truecolor ANSI, for `scratchpad/ans2png.py`.
fn ansi(t: &Terminal<TestBackend>) -> String {
    let b = t.backend().buffer();
    let rgb = |c: Color, fallback: (u8, u8, u8)| match c {
        Color::Rgb(r, g, b) => (r, g, b),
        _ => fallback,
    };
    (0..b.area.height)
        .map(|y| {
            let mut row = String::new();
            for x in 0..b.area.width {
                let c = &b[(x, y)];
                let ((fr, fg, fb), (br, bg, bb)) = (rgb(c.fg, (204, 204, 204)), rgb(c.bg, (30, 30, 30)));
                let bold = if c.modifier.contains(Modifier::BOLD) { "1" } else { "22" };
                row.push_str(&format!("\x1b[{bold};38;2;{fr};{fg};{fb};48;2;{br};{bg};{bb}m{}", c.symbol()));
            }
            row + "\x1b[0m"
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Selecting in a diff, as in VS Code's diff editor: on one side only, copying that
/// side's text without line numbers, signs or filler rows.
#[test]
fn a_reloaded_diff_with_new_rows_drops_the_selection() {
    let d = std::env::temp_dir().join(format!("termcode-dreload-{}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    let mut app = App::new(d.canonicalize().unwrap(), None);
    let rows = open_big_diff(&mut app);
    let key = "cdiff:abc:big.c".to_string();
    let land = |app: &mut App, rows: Vec<diff::Row>| {
        let file = ScmFile { section: Section::Changes, path: "big.c".into(), orig: None, letter: 'M' };
        app.loading.insert(key.clone(), 7);
        app.load_tx.send((key.clone(), 7, Load::Diff(DiffDoc { title: "big.c".into(), rows, note: None, file, id: Default::default(), patch: None }))).unwrap();
        app.drain();
    };
    app.groups[0].tabs[0].view.anchor = Some(Pos::new(3, 0));
    land(&mut app, rows.clone());
    assert!(app.groups[0].tabs[0].view.anchor.is_some(), "the same rows: the selection stays");
    land(&mut app, rows[1..].to_vec());
    assert!(app.groups[0].tabs[0].view.anchor.is_none(), "new rows: it would mark other text");
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn diff_find_follows_the_pointer_and_keeps_the_widget_in_place() {
    let root = repo("diff-find");
    let mut app = App::new(root.clone(), None);
    let rows = open_big_diff(&mut app);
    let mut t = Terminal::new(TestBackend::new(200, 40)).unwrap();
    screen(&mut app, &mut t);
    let [left, right] = app.ui.groups[0].diff_text.unwrap();
    mouse(&mut app, MouseEventKind::Moved, left.x + 2, left.y + 6);
    key(&mut app, KeyCode::Char('f'), KeyModifiers::CONTROL);
    typ(&mut app, "changed");
    screen(&mut app, &mut t);
    assert!(app.find.as_ref().unwrap().matches.is_empty(), "the original has no 'changed'");
    let widget = app.ui.find_inputs[0].0;
    mouse(&mut app, MouseEventKind::Moved, right.x + 2, right.y + 6);
    key(&mut app, KeyCode::Char('f'), KeyModifiers::CONTROL);
    screen(&mut app, &mut t);
    assert_eq!(app.find.as_ref().unwrap().matches, vec![(Pos::new(20, 9), Pos::new(20, 16))], "the modified side has one match");
    assert_eq!(app.ui.find_inputs[0].0, widget, "changing sides never moves the search box");
    assert_eq!(t.backend().buffer()[(right.x + 9, right.y + 20)].bg, crate::theme::P.find_other, "the chosen side highlights its matches");
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    let view = &app.groups[0].tabs[0].view;
    assert_eq!((view.side, view.anchor, view.cursor), (1, Some(Pos::new(20, 9)), Pos::new(20, 16)));
    app.find.as_mut().unwrap().query = "LINE".into();
    app.find_refresh();
    assert_eq!(app.find.as_ref().unwrap().matches.len(), 297);
    app.find_button(FindBtn::Case);
    assert!(app.find.as_ref().unwrap().matches.is_empty());
    app.find_button(FindBtn::Case);
    app.find_button(FindBtn::Word);
    assert_eq!(app.find.as_ref().unwrap().matches.len(), 297);
    app.find.as_mut().unwrap().query = "inserted".into();
    app.find_refresh();
    assert_eq!(app.find.as_ref().unwrap().matches.len(), 5);
    mouse(&mut app, MouseEventKind::Moved, left.x + 2, left.y + 6);
    key(&mut app, KeyCode::Char('f'), KeyModifiers::CONTROL);
    assert!(app.find.as_ref().unwrap().matches.is_empty(), "left-side filler rows do not match right-side insertions");
    screen(&mut app, &mut t);
    let input = app.ui.find_inputs[0].0;
    mouse(&mut app, MouseEventKind::Moved, input.x + 1, input.y);
    key(&mut app, KeyCode::Char('f'), KeyModifiers::CONTROL);
    assert!(app.find.as_ref().unwrap().matches.is_empty(), "hovering the search box keeps the original target");
    key(&mut app, KeyCode::Char('h'), KeyModifiers::CONTROL);
    assert!(app.find.as_ref().unwrap().replace.is_none(), "diff search stays read-only");
    let Doc::Diff(doc) = app.docs.get("cdiff:abc:big.c").unwrap() else { panic!() };
    assert_eq!(doc.rows, rows, "find never edits either diff side");
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.find.is_none());
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn diff_find_reveals_matches_beyond_the_visible_rows_and_columns() {
    let root = repo("diff-find-scroll");
    let mut app = App::new(root.clone(), None);
    let rows = open_big_diff(&mut app);
    let mut t = Terminal::new(TestBackend::new(200, 40)).unwrap();
    screen(&mut app, &mut t);
    let left = app.ui.groups[0].diff_text.unwrap()[0];
    mouse(&mut app, MouseEventKind::Moved, left.x, left.y + 5);
    key(&mut app, KeyCode::Char('f'), KeyModifiers::CONTROL);
    typ(&mut app, "line 299");
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    let v = &app.groups[0].tabs[0].view;
    assert_eq!((v.side, v.cursor.line), (0, rows.len() - 1));
    assert!(v.scroll <= v.cursor.line && v.cursor.line < v.scroll + left.height as usize);
    app.find.as_mut().unwrap().query = "x".into();
    app.find_refresh();
    key(&mut app, KeyCode::Enter, KeyModifiers::SHIFT);
    screen(&mut app, &mut t);
    let v = &app.groups[0].tabs[0].view;
    assert_eq!((v.cursor.line, v.cursor.col), (100, 309));
    let start = v.anchor.unwrap().col;
    assert!(v.hscroll > 0 && start >= v.hscroll && v.cursor.col <= v.hscroll + left.width as usize, "the whole match is visible horizontally");
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    fs::write(root.join("wide.txt"), "x".repeat(150)).unwrap();
    app.open_file(0, "wide.txt", false);
    app.active_tab().unwrap().view.cursor = Pos::new(0, 100);
    app.reveal();
    assert_eq!(app.groups[0].tabs[app.groups[0].active].view.hscroll, 0, "a regular file never inherits the diff's half-width geometry");
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn diff_selection_copies_one_side() {
    let d = std::env::temp_dir().join(format!("termcode-dsel-{}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    let mut app = App::new(d.canonicalize().unwrap(), None);
    let rows = open_big_diff(&mut app);
    let mut t = Terminal::new(TestBackend::new(200, 40)).unwrap();
    screen(&mut app, &mut t);
    let [l, r] = app.ui.groups[0].diff_text.expect("a diff's two text areas");
    let y = |row: usize, app: &App| l.y + (row - app.groups[0].tabs[0].view.scroll) as u16;
    let copy = |app: &mut App| {
        app.clip.clear();
        key(app, KeyCode::Char('c'), KeyModifiers::CONTROL);
        app.clip.clone()
    };
    let drag = |app: &mut App, from: (u16, u16), to: (u16, u16)| {
        mouse(app, MouseEventKind::Down(MouseButton::Left), from.0, from.1);
        mouse(app, MouseEventKind::Drag(MouseButton::Left), to.0, to.1);
        mouse(app, MouseEventKind::Up(MouseButton::Left), to.0, to.1);
    };
    // A drag on the right side copies exactly that text.
    {
        let (from, to) = ((r.x + 5, y(3, &app)), (r.x + 4, y(5, &app)));
        drag(&mut app, from, to);
    }
    assert_eq!(copy(&mut app), "003\nline 004\nline");
    // One that starts on the left and crosses to the right stays on the left.
    {
        let (from, to) = ((l.x, y(1, &app)), (r.x + 3, y(2, &app)));
        drag(&mut app, from, to);
    }
    assert_eq!(app.groups[0].tabs[0].view.side, 0);
    assert_eq!(copy(&mut app), "line 001\nline 002");
    // Filler rows are skipped: the left side across the five inserted lines.
    let ins = rows.iter().position(|r| r.kind == diff::Kind::Ins).unwrap();
    app.groups[0].tabs[0].view.scroll = ins - 2;
    screen(&mut app, &mut t);
    let (before, after) = (rows[ins - 1].left.clone().unwrap().1, rows[ins + 5].left.clone().unwrap().1);
    assert!((ins..ins + 5).all(|i| rows[i].left.is_none()), "five fillers on the left");
    {
        let (from, to) = ((l.x, y(ins - 1, &app)), (l.x + 3, y(ins + 5, &app)));
        drag(&mut app, from, to);
    }
    assert_eq!(copy(&mut app), format!("{before}\n{}", &after[..3]));
    // Double-click: a word; triple-click: the line; Shift+click extends; Ctrl+A: the side.
    app.groups[0].tabs[0].view.scroll = 0;
    screen(&mut app, &mut t);
    let (wx, wy) = (r.x + 6, y(3, &app));
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), wx, wy);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), wx, wy);
    assert_eq!(copy(&mut app), "003");
    // F4 seeds Search with it, as VS Code seeds Find in Files.
    key(&mut app, KeyCode::F(4), KeyModifiers::NONE);
    assert_eq!(app.search.query, "003");
    app.focus = Focus::Editor;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), wx, wy);
    assert_eq!(copy(&mut app), "line 003", "the third click: the line");
    {
        let at = (r.x, y(7, &app));
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), at.0, at.1);
    }
    app.on_mouse(MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: r.x + 4, row: y(8, &app), modifiers: KeyModifiers::SHIFT });
    {
        let at = (r.x + 4, y(8, &app));
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), at.0, at.1);
    }
    assert_eq!(copy(&mut app), "line 007\nline");
    key(&mut app, KeyCode::Char('a'), KeyModifiers::CONTROL);
    let right: Vec<&str> = rows.iter().filter_map(|r| r.right.as_ref().map(|(_, t)| t.as_str())).collect();
    assert_eq!(copy(&mut app), right.join("\n"), "Ctrl+A: all of the modified side");
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(copy(&mut app).is_empty(), "Esc clears it");
    // Drawn in editor.selectionBackground, over the diff's word colours.
    let chg = rows.iter().position(|r| r.kind == diff::Kind::Change).unwrap();
    let cx = r.x + "line 020 ".len() as u16;
    {
        let (from, to) = ((cx, y(chg, &app)), (cx + 7, y(chg, &app)));
        drag(&mut app, from, to);
    }
    screen(&mut app, &mut t);
    assert_eq!(copy(&mut app), "changed");
    let buf = t.backend().buffer();
    assert_eq!((buf[(cx, y(chg, &app))].symbol(), buf[(cx, y(chg, &app))].bg), ("c", crate::theme::P.selection));
    assert_ne!(buf[(cx - 2, y(chg, &app))].bg, crate::theme::P.selection, "outside it, the diff's colours");
    if let Some(out) = std::env::var_os("TERMCODE_ANSI") {
        {
        let (from, to) = ((r.x + 5, y(17, &app)), (r.x + 9, y(chg, &app)));
        drag(&mut app, from, to);
    }
        screen(&mut app, &mut t);
        fs::write(out, ansi(&t)).unwrap();
    }
    // F7 goes on from the selection's row.
    key(&mut app, KeyCode::F(7), KeyModifiers::NONE);
    assert_eq!(app.groups[0].tabs[0].view.cursor.line, ins, "the next change after line 20's");
    wait_idle(&mut app);
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn tiny_terminals_with_a_diff_tab_never_panic() {
    let d = std::env::temp_dir().join(format!("termcode-dtiny-{}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    let mut app = App::new(d.canonicalize().unwrap(), None);
    open_big_diff(&mut app);
    for (w, h) in [(1, 1), (10, 3), (30, 5), (31, 6), (40, 8), (60, 10), (80, 12)] {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        app.groups[0].tabs[0].view.scroll = 98;
        screen(&mut app, &mut t);
        for kind in [MouseEventKind::ScrollDown, MouseEventKind::ScrollRight, MouseEventKind::Down(MouseButton::Left)] {
            for (x, y) in [(0, 0), (w - 1, h - 1), (w / 2, h / 2)] {
                mouse(&mut app, kind, x, y);
                mouse(&mut app, MouseEventKind::Up(MouseButton::Left), x, y);
                screen(&mut app, &mut t);
            }
        }
        app.focus = Focus::Editor;
        for k in [KeyCode::End, KeyCode::PageDown, KeyCode::F(7), KeyCode::Home] {
            key(&mut app, k, KeyModifiers::NONE);
            screen(&mut app, &mut t);
        }
    }
    wait_idle(&mut app);
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_patch_turns_into_a_diff_of_its_files_and_back() {
    let root = repo("patch-view");
    fs::write(root.join("fix.patch"), "Subject: [PATCH] Fix\n\ndiff --git a/src/a.c b/src/a.c\n--- a/src/a.c\n+++ b/src/a.c\n@@ -40,2 +40,2 @@ int main()\n keep();\n-old();\n+new();\ndiff --git a/b.c b/b.c\n--- a/b.c\n+++ b/b.c\n@@ -1 +1,2 @@\n x();\n+y();\n").unwrap();
    let mut app = App::new(root.clone(), None);
    let mut t = Terminal::new(TestBackend::new(120, 24)).unwrap();
    app.open_file(0, "fix.patch", false);
    app.focus = Focus::Editor;
    let s = screen(&mut app, &mut t);
    assert!(s.contains(&crate::ui::kit::btn_text("diff")) && s.contains(&crate::ui::kit::btn_text("source")) && s.contains("+new();"), "its text first\n{s}");
    let r = app.ui.md_btns.iter().find(|b| b.2).unwrap().0;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), r.x + 1, r.y);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), r.x + 1, r.y);
    assert_eq!(app.groups[0].tabs[0].key, "patch:fix.patch");
    let s = screen(&mut app, &mut t);
    // Both files under their bars, the hunk's @@ line, the files' own line numbers.
    assert!(s.contains(" src/a.c") && s.contains(" b.c") && s.contains("@@ -40,2 +40,2 @@ int main()"), "{s}");
    assert!(s.contains("41-old();") && s.contains("41+new();") && s.contains(" 2+y();"), "{s}");
    assert!(s.contains("Diff fix.patch"), "the tab's title\n{s}");
    // F7: its changes, as any diff's.
    key(&mut app, KeyCode::F(7), KeyModifiers::NONE);
    assert!(app.groups[0].tabs[0].view.want_x.is_some(), "jumped to a change");
    // Edited as text, the diff follows; back to the source.
    let r = app.ui.md_btns.iter().find(|b| !b.2).unwrap().0;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), r.x + 1, r.y);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), r.x + 1, r.y);
    assert_eq!(app.groups[0].tabs[0].key, "file:fix.patch");
    key(&mut app, KeyCode::Char('v'), KeyModifiers::CONTROL | KeyModifiers::SHIFT);
    assert_eq!(app.groups[0].tabs[0].key, "patch:fix.patch", "Ctrl+Shift+V too");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_diffs_minimap_in_kitty_is_pixels_with_its_changes_tinted() {
    let root = repo("diff-mini-pixels");
    let mut app = App::new(root.clone(), None);
    app.media.kitty_for_tests();
    let old: String = (0..200).map(|i| format!("line {i}\n")).collect();
    let new = old.replace("line 5\n", "line 5 changed\n").replace("line 9\n", "");
    let rows = diff::align(&old, &new);
    let changed = rows.iter().position(|r| r.kind != crate::diff::Kind::Same).unwrap();
    let key = "cdiff:abc:p.txt".to_string();
    let file = ScmFile { section: Section::Changes, path: "p.txt".into(), orig: None, letter: 'M' };
    app.docs.insert(key.clone(), Doc::Diff(DiffDoc { title: "p.txt".into(), rows, note: None, file, id: Default::default(), patch: None }));
    app.show_tab(0, key, false);
    (app.focus, app.side_visible) = (Focus::Editor, false); // room for the minimap
    let mut t = Terminal::new(TestBackend::new(140, 40)).unwrap();
    let pics = frames(&mut app, &mut t);
    let img = pics.last().expect("the diff's minimap sent as a picture, as the editor's");
    let m = app.ui.minimaps[0];
    let buf = t.backend().buffer();
    assert!(buf[(m.area.x + 3, m.area.y + 1)].symbol().starts_with('\u{10EEEE}'), "placeholder cells");
    // 8×16 px cells at scale 3: a line 6 px tall. The changed line's row is tinted
    // across the text (opaque), a line the same is clear between its glyphs.
    let opaque = |line: usize| (8..img.width()).all(|x| img.get_pixel(x, line as u32 * 6 + 2)[3] == 255);
    assert!(opaque(changed), "the change's row tinted");
    assert!(!opaque(0), "an unchanged row clear");
}

#[test]
fn a_selection_ending_on_a_diff_sides_right_edge_does_not_scroll_the_diff() {
    let root = repo("diff-edge");
    fs::write(root.join("src/main.rs"), format!("fn main() {{\n    let s = \"{}\";\n}}\n", "word ".repeat(40))).unwrap();
    let mut app = App::new(root.clone(), None);
    let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
    app.refresh();
    wait(&mut app);
    let i = app.scm_files.iter().position(|f| f.path == "src/main.rs").unwrap();
    app.open_diff(i, false);
    wait(&mut app);
    screen(&mut app, &mut t);
    let [_, r] = app.ui.groups[0].diff_text.expect("a diff's two text areas");
    let w = r.width as usize;
    let sel = |app: &mut App, end: usize| {
        let a = app.groups[0].active;
        let v = &mut app.groups[0].tabs[a].view;
        (v.side, v.anchor, v.cursor) = (1, Some(Pos::new(1, end - 4)), Pos::new(1, end));
        app.reveal();
        app.groups[0].tabs[a].view.hscroll
    };
    // A word (double-click) ending on the edge: all of it shows, a diff has no caret to show.
    assert_eq!(sel(&mut app, w), 0, "no scroll for the cell after the edge");
    screen(&mut app, &mut t);
    assert_eq!(t.backend().buffer()[(r.x, r.y)].symbol(), "f", "the first char shows");
    // One past it: scrolled to show it.
    assert_eq!(sel(&mut app, w + 1), 1);
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_click_on_or_beside_a_change_mark_on_the_diffs_scrollbar_goes_to_that_change() {
    let d = std::env::temp_dir().join(format!("termcode-diff-marks-{}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    let mut app = App::new(d.canonicalize().unwrap(), None);
    let rows = open_big_diff(&mut app);
    let mut t = Terminal::new(TestBackend::new(160, 40)).unwrap();
    screen(&mut app, &mut t);
    let sb = *app.ui.scrollbars.iter().find(|s| s.target == ScrollTarget::Editor(0)).expect("the diff's scrollbar");
    let ins = rows.iter().position(|r| r.kind == diff::Kind::Ins).unwrap();
    let h = app.ui.groups[0].text.height as usize;
    let view = |app: &App| app.groups[0].tabs[app.groups[0].active].view.clone();
    // Where the five inserted lines' mark is (below the slider: the view is at the top).
    let geo = crate::ui::decor::ScrollGeo::past_end(rows.len(), sb.track.height as usize, 0);
    let mark = crate::ui::decor::mark_row(sb.track.height, geo, ins);
    assert!(mark > sb.slider.0 + sb.slider.1 + 2, "off the slider");
    let click = |app: &mut App, y: u16| {
        mouse(app, MouseEventKind::Down(MouseButton::Left), sb.track.x, sb.track.y + y);
        mouse(app, MouseEventKind::Up(MouseButton::Left), sb.track.x, sb.track.y + y);
    };
    // On it: there, centred, marked for F7.
    click(&mut app, mark);
    let v = view(&app);
    assert_eq!((v.cursor.line, v.scroll, v.want_x), (ins, ins - h / 2, Some(0)));
    // A row beside it (as they are hard to hit), from the top again.
    app.groups[0].tabs[0].view = Default::default();
    screen(&mut app, &mut t);
    click(&mut app, mark + 1);
    assert_eq!(view(&app).cursor.line, ins, "a row below the mark");
    // Far from every mark: a page, as before.
    app.groups[0].tabs[0].view = Default::default();
    screen(&mut app, &mut t);
    let empty = (sb.slider.0 + sb.slider.1..sb.track.height)
        .find(|&y| crate::scm::change_at_mark(&rows, 0, sb.track.height, y, 1).is_none())
        .expect("a row with no change near");
    click(&mut app, empty);
    let v = view(&app);
    assert!(v.want_x.is_none() && v.scroll == sb.page.min(sb.max_off), "paged: {}", v.scroll);
    // On the slider: it drags, whatever is under it.
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), sb.track.x, sb.track.y + sb.slider.0);
    assert!(matches!(app.drag, Drag::Scroll(..)));
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), sb.track.x, sb.track.y + sb.slider.0);
    let _ = fs::remove_dir_all(&d);
}
