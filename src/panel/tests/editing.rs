use super::*;

#[test]
fn folding_button_padding_is_clickable_and_uses_shared_chevrons() {
    let root = repo("fold-button");
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "src/main.rs", false);
    wait(&mut app);
    let mut t = Terminal::new(TestBackend::new(110, 26)).unwrap();
    screen(&mut app, &mut t);
    let gh = app.ui.groups[0].clone();
    let (x, y) = (gh.folds_x.unwrap(), gh.text.y);
    let original = app.editor().unwrap().0.text();
    assert_eq!(gh.marks_x.unwrap() - 1 - gh.area.x, 1, "one blank cell before a single-digit line number");
    assert_eq!(x - (gh.marks_x.unwrap() - 1) - 1, 1, "one cell between the number and the arrow");
    for dx in [0, 1] {
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x + dx, y);
        assert!(!screen(&mut app, &mut t).contains("println!"), "button column {dx} folds");
        assert_eq!(t.backend().buffer()[(x, y)].symbol(), crate::theme::icons().chev_right);
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x + dx, y);
        assert!(screen(&mut app, &mut t).contains("println!"), "button column {dx} unfolds");
        assert_eq!(t.backend().buffer()[(x, y)].symbol(), crate::theme::icons().chev_down);
    }
    let normal_bg = t.backend().buffer()[(x, y)].bg;
    assert!(app.on_mouse(MouseEvent { kind: MouseEventKind::Moved, column: x + 1, row: y, modifiers: KeyModifiers::NONE }));
    screen(&mut app, &mut t);
    assert_ne!(t.backend().buffer()[(x, y)].bg, normal_bg, "hover lights the whole button");
    assert_eq!(gh.marks_x.unwrap() + 1, x, "Git marker remains separate");
    assert_eq!(app.editor().unwrap().0.text(), original);
    assert!(!app.editor().unwrap().0.dirty());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn folding_hides_body_maps_clicks_and_preserves_text() {
    let root = repo("folding");
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "src/main.rs", false);
    wait(&mut app);
    app.focus = Focus::Editor;
    let mut t = Terminal::new(TestBackend::new(110, 26)).unwrap();
    assert!(screen(&mut app, &mut t).contains("println!"));
    let original = app.editor().unwrap().0.text();
    key(&mut app, KeyCode::Char('['), KeyModifiers::CONTROL | KeyModifiers::SHIFT);
    assert!(!screen(&mut app, &mut t).contains("println!"), "folded body must be hidden");
    let y = app.ui.groups[0].text.y;
    assert_eq!(app.line_at(0, y + 1), Some(2));
    assert_eq!(app.line_y(0, 1), None);
    key(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(app.editor().unwrap().1.view.cursor.line, 2);
    assert_eq!(app.editor().unwrap().0.text(), original);
    assert!(!app.editor().unwrap().0.dirty());
    key(&mut app, KeyCode::Up, KeyModifiers::NONE);
    key(&mut app, KeyCode::Char(']'), KeyModifiers::CONTROL | KeyModifiers::SHIFT);
    assert!(screen(&mut app, &mut t).contains("println!"));
    let x = app.ui.groups[0].folds_x.unwrap();
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x, y);
    assert!(!screen(&mut app, &mut t).contains("println!"));
    let sb = app.ui.scrollbars.iter().find(|s| s.target == ScrollTarget::Editor(0)).unwrap();
    assert_eq!(sb.max_off, 1, "scrollbar counts visible rows");
    app.set_scroll(ScrollTarget::Editor(0), 1);
    assert_eq!(app.editor().unwrap().1.view.scroll, 2);
    app.set_scroll(ScrollTarget::Editor(0), 0);
    let (b, tab) = app.editor().unwrap();
    b.move_to(&mut tab.view, Pos::new(1, 0), false);
    app.reveal();
    assert!(screen(&mut app, &mut t).contains("println!"), "navigation reveals hidden results");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn hot_exit_backup_is_offered_on_reopen() {
    let root = repo("hot");
    let state = root.join(".state");
    let mut app = App::new(root.clone(), Some(state.join("layout.json")));
    app.open_file(0, "README.md", false);
    app.focus = Focus::Editor;
    typ(&mut app, "unsaved ");
    app.sync_backups(); // what HUP/TERM/panic and the 1 s timer do
    let bak = editor::backup_file(&state.join("backup"), &app.backup.scope, &app.backup.instance, &root.join("README.md"));
    assert!(bak.exists());
    drop(app); // the panel dies without saving

    let mut app = App::new(root.clone(), Some(state.join("layout.json")));
    assert!(app.msg.contains("1 file(s) have unsaved changes"), "{}", app.msg);
    app.open_file(0, "README.md", true);
    let p = app.prompt.as_ref().expect("restore offer");
    assert_eq!(p.buttons[0].0, "Restore");
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.prompt.is_some(), "the offer must be answered");
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    let (b, tab) = app.editor().unwrap();
    assert_eq!(b.text(), "unsaved hello\n");
    assert!(b.dirty() && !tab.preview);
    assert_eq!(fs::read_to_string(root.join("README.md")).unwrap(), "hello\n");
    // Saving retires the backup.
    key(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert!(!bak.exists());
    assert_eq!(fs::read_to_string(root.join("README.md")).unwrap(), "unsaved hello\n");
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn failed_in_place_save_stays_dirty_with_backup_and_clean_save_is_a_no_op() {
    let root = repo("inplace");
    let state = root.join(".state");
    fs::hard_link(root.join("README.md"), root.join("README.link")).unwrap();
    let mut app = App::new(root.clone(), Some(state.join("layout.json")));
    app.open_file(0, "README.md", false);
    app.focus = Focus::Editor;
    // Ctrl+S on a clean buffer writes nothing.
    let before = fs::metadata(root.join("README.md")).unwrap().modified().unwrap();
    std::thread::sleep(Duration::from_millis(20));
    key(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert_eq!(fs::metadata(root.join("README.md")).unwrap().modified().unwrap(), before);
    // A hard link saves in place; make that write fail after the truncate.
    typ(&mut app, "x");
    editor::FAIL_IN_PLACE.with(|c| c.set(true));
    key(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert!(app.msg.contains("save failed"), "{}", app.msg);
    assert!(app.editor().unwrap().0.dirty());
    let bak = editor::backup_file(&state.join("backup"), &app.backup.scope, &app.backup.instance, &root.join("README.md"));
    let rec: serde_json::Value = serde_json::from_slice(&fs::read(&bak).unwrap()).unwrap();
    assert_eq!(rec["text"], "xhello");
    key(&mut app, KeyCode::Char('w'), KeyModifiers::CONTROL);
    assert!(app.prompt.is_some(), "closing still asks");
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn gutter_follows_the_index_and_scrollbars_page_and_drag() {
    let root = repo("qdiff");
    let text: String = (0..100).map(|i| format!("line {i}\n")).collect();
    fs::write(root.join("long.txt"), &text).unwrap();
    let g = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(&root).args(args).output().unwrap().status.success());
    g(&["add", "long.txt"]);
    g(&["commit", "-q", "-m", "long"]);
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "long.txt", false);
    wait(&mut app);
    assert!(app.qdiff_due.is_some(), "the new base is diffed after the debounce, not on arrival");
    app.focus = Focus::Editor;
    typ(&mut app, "x");
    app.update_qdiff();
    let marks = &app.qdiff["file:long.txt"].marks;
    assert_eq!(marks[0], Some(Mark::Modified));
    assert!(marks[1..].iter().all(Option::is_none));
    let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
    screen(&mut app, &mut t);
    let (x, y) = cell_of(&t, "xline 0", 0);
    let mark = &t.backend().buffer()[(x - 1, y)];
    assert_eq!((mark.symbol(), mark.fg), (crate::theme::icons().gutter_bar, crate::theme::P.gutter_modified));
    // Save and stage: the index now matches, so the marker goes away.
    key(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);
    app.refresh();
    wait(&mut app);
    let i = app.scm_files.iter().position(|f| f.path == "long.txt").unwrap();
    app.scm_action(ScmAct::Stage(i));
    wait(&mut app);
    app.update_qdiff();
    assert!(app.qdiff["file:long.txt"].marks.iter().all(Option::is_none), "staged: no markers");
    // Another refresh fetches the same index: no new diff is scheduled.
    app.refresh();
    wait(&mut app);
    assert!(app.qdiff_due.is_none());
    // Editor scrollbar: a click under the slider pages down, dragging it scrolls.
    screen(&mut app, &mut t);
    let sb = *app.ui.scrollbars.iter().find(|s| s.target == ScrollTarget::Editor(0)).unwrap();
    let mm = app.ui.minimaps[0].area;
    assert_eq!((mm.x, sb.track.x), (app.ui.groups[0].text.right(), mm.right() + 1), "text, minimap, a blank column, the scrollbar");
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), sb.track.x, sb.track.bottom() - 1);
    assert_eq!(app.groups[0].tabs[0].view.scroll, sb.page);
    screen(&mut app, &mut t);
    let sb = *app.ui.scrollbars.iter().find(|s| s.target == ScrollTarget::Editor(0)).unwrap();
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), sb.track.x, sb.track.y + sb.slider.0);
    assert!(matches!(app.drag, Drag::Scroll(..)));
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), sb.track.x, sb.track.bottom() + 5);
    assert_eq!(app.groups[0].tabs[0].view.scroll, 99, "dragged to the end");
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), sb.track.x, sb.track.bottom());
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

/// Popups, dialogs and the find widget on terminals from 30x5 to 40x18, in both
/// densities and with every spacing key at its maximum: nothing may draw
/// outside the buffer (that panics). `cargo test tiny` runs it.
#[test]
fn a_far_jump_highlights_in_slices_and_settles_to_the_unbudgeted_frame() {
    let root = repo("farjump");
    let text: String = (0..3000)
        .map(|i| match i {
            2500 => "/* a comment opened far above".to_string(),
            2600 => "*/".to_string(),
            _ => format!("int v{i} = {i};"),
        } + "\n")
        .collect();
    fs::write(root.join("src/far.c"), text).unwrap();
    let jump = |app: &mut App| {
        app.open_file(0, "src/far.c", false);
        app.focus = Focus::Editor;
        if let Some((_, t)) = app.editor() {
            (t.view.cursor, t.view.scroll) = (Pos::new(2560, 0), 2540);
        }
    };
    // The reference: the same view drawn with no budget, as before.
    crate::editor::set_frame_budget(None);
    let mut e = App::new(root.clone(), None);
    jump(&mut e);
    let mut te = Terminal::new(TestBackend::new(120, 30)).unwrap();
    te.draw(|f| crate::ui::draw(&mut e, f)).unwrap();
    assert!(!e.hl_pending());
    // Budgeted, through the loop's own step and no input: it keeps drawing with short
    // waits while the highlighting catches up, then stops asking.
    crate::editor::set_frame_budget(Some(Duration::from_millis(1)));
    let mut a = App::new(root.clone(), None);
    jump(&mut a);
    let mut ta = Terminal::new(TestBackend::new(120, 30)).unwrap();
    let (mut dirty, mut steps) = (true, 0);
    loop {
        let wait = a.step(&mut ta, &mut dirty, |_| Ok(None)).unwrap();
        steps += 1;
        if !a.hl_pending() {
            break;
        }
        assert!(dirty && wait <= Duration::from_millis(2), "step {steps}: pending, yet dirty {dirty} wait {wait:?}");
        assert!(steps < 20_000, "never settles");
    }
    crate::editor::set_frame_budget(Some(crate::editor::FRAME_BUDGET));
    assert!(steps > 2, "one frame did it all: not budgeted");
    assert!(!a.hl_pending() && !dirty, "settled: no more frames asked for");
    // The editor group (text, gutter, minimap) is what the budget draws; the rest of the
    // frame shows async git state (status bar, Timeline) that only `a` has drained.
    let g = a.ui.groups[0].area;
    assert_eq!(g, e.ui.groups[0].area);
    let (ba, be) = (ta.backend().buffer(), te.backend().buffer());
    for (x, y) in (g.top()..g.bottom()).flat_map(|y| (g.left()..g.right()).map(move |x| (x, y))) {
        assert!(ba[(x, y)] == be[(x, y)], "the settled editor differs from the unbudgeted one at {x},{y}");
    }
    drop(e);
    cleanup(&mut a, &[&root]);
}

#[test]
fn minimap_colours_finish_without_scrolling_or_input() {
    let root = repo("minimap-first-colours");
    fs::write(root.join("colours.c"), (0..320).map(|i| format!("// coloured minimap line {i}\n")).collect::<String>()).unwrap();
    for size in [crate::ui::minimap::Size::Proportional, crate::ui::minimap::Size::Fill] {
        for characters in [true, false] {
            let mut app = App::new(root.clone(), None);
            app.open_file(0, "colours.c", false);
            app.settings.minimap.size = size;
            app.settings.minimap.render_characters = characters;
            let mut t = Terminal::new(TestBackend::new(160, 30)).unwrap();
            crate::editor::set_frame_budget(Some(Duration::ZERO));
            let mut dirty = true;
            for step in 0..1000 {
                app.step(&mut t, &mut dirty, |_| Ok(None)).unwrap();
                if !app.hl_pending() { break; }
                assert!(step < 999, "minimap never settles");
            }
            assert_eq!(app.groups[0].tabs[0].view.scroll, 0, "no scroll is needed");
            let area = app.ui.minimaps[0].area;
            let first_access = t.backend().buffer().clone();
            crate::editor::set_frame_budget(None);
            let (b, _) = app.editor().unwrap();
            b.highlight_upto(b.lines.len());
            t.draw(|f| crate::ui::draw(&mut app, f)).unwrap();
            for p in area.positions() {
                assert_eq!(first_access[p], t.backend().buffer()[p], "{size:?}/{characters}: cold minimap differs from fully coloured one at {p:?}");
            }
            wait_idle(&mut app);
        }
    }
    crate::editor::set_frame_budget(Some(crate::editor::FRAME_BUDGET));
    fs::remove_dir_all(&root).unwrap();
}

fn regex_app(tag: &str) -> (PathBuf, App) {
    let root = repo(tag);
    fs::write(root.join("a.c"), "foo1 = 1;\nbar\nfoo22 = 2;\n").unwrap();
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "a.c", false);
    wait(&mut app);
    app.focus = Focus::Editor;
    app.open_find(false);
    (root, app)
}

#[test]
fn the_regex_toggle_switches_find_to_a_regular_expression() {
    let (root, mut app) = regex_app("find-regex");
    typ(&mut app, r"foo\d+");
    assert_eq!(app.find.as_ref().unwrap().matches.len(), 0, "literal text");
    app.find_button(FindBtn::Regex);
    assert_eq!(app.find.as_ref().unwrap().matches.len(), 2);
    typ(&mut app, "(");
    app.find_refresh();
    let f = app.find.as_ref().unwrap();
    assert!(f.invalid && f.matches.is_empty(), "a pattern that does not compile says so");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn replace_all_expands_regex_groups() {
    let (root, mut app) = regex_app("find-regex-replace");
    typ(&mut app, r"foo(\d+)");
    app.find_button(FindBtn::Regex);
    app.find.as_mut().unwrap().replace = Some("bar$1".into());
    app.find_button(FindBtn::ReplaceAll);
    let Some(Doc::Text(b)) = app.docs.get("file:a.c") else { panic!() };
    assert_eq!(b.lines[..3], ["bar1 = 1;", "bar", "bar22 = 2;"]);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn alt_arrows_move_lines_and_shift_arrows_still_select() {
    let root = repo("move-lines");
    fs::write(root.join("a.c"), "one\ntwo\nthree\n").unwrap();
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "a.c", false);
    wait(&mut app);
    app.focus = Focus::Editor;
    let lines = |app: &App| match app.docs.get("file:a.c") {
        Some(Doc::Text(b)) => b.lines.clone(),
        _ => unreachable!(),
    };
    key(&mut app, KeyCode::Down, KeyModifiers::ALT);
    assert_eq!(lines(&app), ["two", "one", "three"]);
    key(&mut app, KeyCode::Up, KeyModifiers::ALT);
    assert_eq!(lines(&app), ["one", "two", "three"]);
    key(&mut app, KeyCode::Down, KeyModifiers::ALT | KeyModifiers::SHIFT);
    assert_eq!(lines(&app), ["one", "one", "two", "three"]);
    key(&mut app, KeyCode::Down, KeyModifiers::SHIFT);
    assert!(app.groups[0].tabs[0].view.selection().is_some(), "Shift+Down extends a selection");
    assert_eq!(lines(&app).len(), 4, "and changes nothing");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn ctrl_shift_arrows_edit_several_lines_at_once() {
    let root = repo("multi-cursor");
    fs::write(root.join("a.c"), "aa\nbb\ncc\n").unwrap();
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "a.c", false);
    wait(&mut app);
    app.focus = Focus::Editor;
    let both = KeyModifiers::CONTROL | KeyModifiers::SHIFT;
    let lines = |app: &App| match app.docs.get("file:a.c") {
        Some(Doc::Text(b)) => b.lines.clone(),
        _ => unreachable!(),
    };
    key(&mut app, KeyCode::Down, both);
    typ(&mut app, "X");
    assert_eq!(lines(&app), ["Xaa", "Xbb", "cc"]);
    let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
    screen(&mut app, &mut t);
    let buf = t.backend().buffer();
    let (x, y) = (0..30).flat_map(|y| (0..119).map(move |x| (x, y))).find(|&(x, y)| buf[(x, y)].symbol() == "X" && buf[(x + 1, y)].symbol() == "a").unwrap();
    assert!(buf[(x + 1, y)].modifier.contains(Modifier::REVERSED), "the other cursor is drawn");
    app.paste_text("Z");
    assert_eq!(lines(&app), ["XZaa", "XZbb", "cc"], "a paste goes to both");
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.groups[0].tabs[0].view.extra.is_empty(), "Esc leaves one cursor");
    key(&mut app, KeyCode::Up, both);
    assert_eq!(app.groups[0].tabs[0].view.extra.len(), 1);
    key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    assert!(app.groups[0].tabs[0].view.extra.is_empty(), "a key that cannot apply to all leaves one cursor");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn whitespace_is_drawn_where_the_setting_asks() {
    let root = repo("whitespace");
    fs::write(root.join("a.c"), "aq  bz\tcy dx\n").unwrap();
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "a.c", false);
    wait(&mut app);
    let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
    let cell = |t: &Terminal<TestBackend>, x: u16, y: u16| t.backend().buffer()[(x, y)].symbol().to_string();
    let origin = |t: &Terminal<TestBackend>| {
        (0..30).flat_map(|y| (0..119).map(move |x| (x, y))).find(|&(x, y)| cell(t, x, y) == "a" && cell(t, x + 1, y) == "q").unwrap()
    };
    screen(&mut app, &mut t);
    let (x, y) = origin(&t);
    assert_eq!((cell(&t, x + 2, y), cell(&t, x + 3, y)), ("·".to_string(), "·".to_string()), "two spaces");
    assert_eq!(cell(&t, x + 6, y), "→", "the tab");
    assert_eq!(cell(&t, x + 10, y), " ", "a single space between words");
    app.settings.render_whitespace = editor::Whitespace::None;
    screen(&mut app, &mut t);
    assert_eq!(cell(&t, x + 2, y), " ", "off");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn other_uses_of_the_cursor_word_are_highlighted() {
    let root = repo("word-hl");
    fs::write(root.join("a.c"), "foo Foo foobar q\nw foo\n").unwrap();
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "a.c", false);
    wait(&mut app);
    app.focus = Focus::Editor;
    app.groups[0].tabs[0].view.cursor = Pos::new(0, 1);
    let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
    screen(&mut app, &mut t);
    let buf = t.backend().buffer();
    let cells: Vec<(u16, u16)> = (0..30).flat_map(|y| (0..120).map(move |x| (x, y))).collect();
    let starts = |text: &str| -> Vec<(u16, u16)> {
        cells.iter().copied().filter(|&(x, y)| x + text.len() as u16 <= 120 && text.chars().enumerate().all(|(k, c)| buf[(x + k as u16, y)].symbol() == c.to_string())).collect()
    };
    let word = crate::theme::P.word_hl;
    let foo = starts("foo ");
    assert_ne!(buf[starts("w foo")[0]].bg, word, "other words stay plain");
    let hit = starts("w foo")[0];
    assert_eq!(buf[(hit.0 + 2, hit.1)].bg, word, "the same word on another line");
    assert_eq!(buf[foo[0]].bg, word, "the word itself");
    assert_ne!(buf[starts("Foo")[0]].bg, word, "case matters");
    assert_ne!(buf[starts("foobar")[0]].bg, word, "whole words only");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_bracket_pair_at_the_cursor_is_highlighted() {
    let root = repo("bracket");
    fs::write(root.join("a.c"), "f(x);\n").unwrap();
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "a.c", false);
    wait(&mut app);
    app.focus = Focus::Editor;
    app.groups[0].tabs[0].view.cursor = Pos::new(0, 1);
    let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
    screen(&mut app, &mut t);
    let buf = t.backend().buffer();
    let at = |s: &str| (0..120).flat_map(|x| (0..30).map(move |y| (x, y))).find(|&p| buf[p].symbol() == s).unwrap();
    let (open, close, x) = (at("("), at(")"), at("x"));
    assert_eq!(buf[open].bg, crate::theme::P.bracket);
    assert_eq!(buf[close].bg, crate::theme::P.bracket);
    assert_ne!(buf[x].bg, crate::theme::P.bracket, "only the pair");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn ctrl_s_tidies_the_file_it_saves() {
    let root = repo("save-tidy");
    fs::write(root.join("a.c"), "x\n").unwrap();
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "a.c", false);
    wait(&mut app);
    app.focus = Focus::Editor;
    typ(&mut app, "y  ");
    key(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert_eq!(fs::read_to_string(root.join("a.c")).unwrap(), "y  x\n", "spaces inside the line stay");
    let t = &mut app.groups[0].tabs[0].view;
    t.cursor = Pos::new(0, 4);
    typ(&mut app, "  ");
    key(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert_eq!(fs::read_to_string(root.join("a.c")).unwrap(), "y  x\n", "trailing ones go");
    let _ = fs::remove_dir_all(&root);
}

/// 162 lines whose first block (lines 1..=60) folds away, opened in a proportional minimap.
fn foldable_file(tag: &str) -> (PathBuf, App, Terminal<TestBackend>) {
    let root = repo(tag);
    let mut lines = vec!["void a() {".to_string()];
    lines.extend((1..=60).map(|i| format!("    int body_{i} = {i};")));
    lines.push("}".into());
    lines.extend((1..=100).map(|i| format!("int tail_{i} = {i};")));
    fs::write(root.join("f.c"), lines.join("\n") + "\n").unwrap();
    let mut app = App::new(root.clone(), None);
    app.breadcrumbs_on = false;
    app.open_file(0, "f.c", false);
    wait(&mut app);
    app.settings.minimap.size = crate::ui::minimap::Size::Proportional;
    let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
    screen(&mut app, &mut t);
    let v = &mut app.groups[0].tabs[0].view;
    v.collapsed.insert(0);
    v.rebuild_folds();
    screen(&mut app, &mut t);
    (root, app, t)
}

#[test]
fn minimap_counts_only_the_rows_a_fold_leaves() {
    let (root, mut app, mut t) = foldable_file("mini-fold");
    // The first cell's 4 dot rows are lines 0, 61, 62, 63; only "}" stops at the first dot column.
    let m = app.ui.minimaps[0];
    assert_eq!(t.backend().buffer()[(m.area.x + 1, m.area.y)].symbol(), "\u{28EF}");
    app.groups[0].tabs[0].view.scroll = 70;
    screen(&mut app, &mut t);
    let m = app.ui.minimaps[0];
    assert_eq!(m.mini.n, 102, "162 lines less the 60 folded away");
    assert_eq!(m.scroll, 10, "line 70: row 0 is line 0, row k is line 60 + k");
    // Row 10 at 4 rows a cell: the slider starts on cell 3 (2.5 rounded).
    let bg = |y: u16| t.backend().buffer()[(m.area.right() - 1, m.area.y + y)].bg;
    assert_eq!(bg(2), crate::theme::P.mini_bg, "above the slider");
    assert_ne!(bg(3), crate::theme::P.mini_bg, "the slider's first cell");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn minimap_click_past_a_fold_leaves_the_fold_closed() {
    let (root, mut app, _t) = foldable_file("mini-fold-click");
    let m = app.ui.minimaps[0];
    let want = m.mini.click_scroll(m.scroll, 8);
    assert!(want >= 1, "lands below the folded header");
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), m.area.x + 3, m.area.y + 8);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), m.area.x + 3, m.area.y + 8);
    let v = &app.groups[0].tabs[0].view;
    assert!(v.collapsed.contains(&0), "the click scrolls, it does not unfold");
    assert_eq!(v.scroll, want + 60, "row k is line 60 + k");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_find_match_shows_in_a_squeezed_minimap_wherever_it_falls() {
    let root = repo("mini-find");
    let mut lines: Vec<String> = (0..2000).map(|i| format!("int line_{i} = {i};")).collect();
    lines[1] = "int needle = 1;".into();
    fs::write(root.join("big.c"), lines.join("\n") + "\n").unwrap();
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "big.c", false);
    wait(&mut app);
    app.settings.minimap.size = crate::ui::minimap::Size::Fill;
    app.settings.minimap.slider_always = false;
    let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
    app.open_find(false);
    typ(&mut app, "needle");
    app.focus = Focus::Editor;
    screen(&mut app, &mut t);
    let m = app.ui.minimaps[0];
    let cell = &t.backend().buffer()[(m.area.right() - 1, m.area.y)];
    assert_eq!(cell.bg, crate::theme::P.mini_find, "line 1 lies between the sampled lines");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn minimap_draws_git_lane_find_and_slider_and_scrolls() {
    let (root, mut app) = changed_file("mini");
    app.settings.minimap.slider_always = false; // Explicit mouseover mode remains supported.
    let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
    screen(&mut app, &mut t);
    let m = app.ui.minimaps[0];
    let buf = t.backend().buffer();
    // Git lane: the modified line 5 (index 4) on its row, in minimapGutter.modifiedBackground.
    let row = m.mini.row_of(m.scroll, 4).unwrap();
    let lane = &buf[(m.area.x, m.area.y + row)];
    // Line 5 is its cell's first dot row (lines 5-8).
    assert_eq!((lane.symbol(), lane.fg), ("⠉", crate::theme::P.mini_modified));
    // Braille by default (VS Code's renderCharacters): 4 lines a cell, a dot per run of
    // columns with code ("int line_N = N;": the first two dot columns), nothing past it.
    let p = &crate::theme::P;
    let first = buf[(m.area.x + 1, m.area.y)].clone();
    assert_eq!(first.symbol(), "⣿", "lines 1-4, columns 0..10: all code");
    assert_eq!(buf[(m.area.x + 4, m.area.y)].symbol(), "⠀", "the fourth cell: past every line");
    // Muted: the cell's token colour over the background, never the raw colour.
    let b = match app.docs.get("file:long.c") {
        Some(Doc::Text(b)) => b,
        _ => unreachable!(),
    };
    let mut raw: Vec<Color> = b.segs(0).unwrap().iter().map(|(_, st)| Color::Rgb(st.foreground.r, st.foreground.g, st.foreground.b)).collect();
    raw.push(p.editor_fg);
    let inked = |c: Color| raw.iter().any(|&r| crate::ui::minimap::ink(r, p.mini_fg_opacity, p.mini_bg) == c);
    assert!(inked(first.fg), "{:?} from {raw:?}", first.fg);
    assert!(!raw.contains(&first.fg));
    assert_eq!(first.bg, p.mini_bg);
    // A find match colours its cell (lines 9-12 for line 9) with minimap.findMatchHighlight.
    app.open_find(false);
    typ(&mut app, "line_9 ");
    app.focus = Focus::Editor;
    screen(&mut app, &mut t);
    let m = app.ui.minimaps[0];
    let r9 = m.mini.row_of(m.scroll, 8).unwrap();
    assert_eq!(t.backend().buffer()[(m.area.right() - 1, m.area.y + r9)].bg, p.mini_find);
    // Mouseover shows the slider in explicit mouseover mode, translucent: blended
    // over the background, the dots keep their colour.
    app.find = None;
    screen(&mut app, &mut t);
    let before = t.backend().buffer()[(m.area.x + 1, m.area.y)].clone();
    app.hover = Some(Position::new(m.area.x + 2, m.area.bottom() - 1));
    screen(&mut app, &mut t);
    let top = t.backend().buffer()[(m.area.x + 1, m.area.y)].clone();
    assert_eq!((top.symbol(), top.fg), (before.symbol(), before.fg), "dots visible under the slider");
    assert_eq!(top.bg, p.mini_slider_hover.over(p.mini_bg), "slider over the viewport rows");
    let sc = p.mini_slider_hover;
    assert_ne!(top.bg, Color::Rgb(sc.0, sc.1, sc.2), "not an opaque block");
    // renderCharacters false: half blocks, a line per half (lines 1 and 2), in the same
    // muted inks; the slider tints both halves.
    app.settings.minimap.render_characters = false;
    app.hover = None;
    screen(&mut app, &mut t);
    let m = app.ui.minimaps[0];
    let half = t.backend().buffer()[(m.area.x + 1, m.area.y)].clone();
    assert_eq!(half.symbol(), "▀");
    assert!(inked(half.fg) && inked(half.bg), "{half:?}");
    assert_eq!(t.backend().buffer()[(m.area.right() - 1, m.area.y)].fg, p.mini_bg, "past the text: background");
    app.hover = Some(Position::new(m.area.x + 2, m.area.bottom() - 1));
    screen(&mut app, &mut t);
    let lit = t.backend().buffer()[(m.area.x + 1, m.area.y)].clone();
    assert_eq!((lit.fg, lit.bg), (sc.over(half.fg), sc.over(half.bg)), "the slider over both halves");
    app.hover = None;
    app.settings.minimap = crate::ui::minimap::Cfg::default();
    // Click below the slider: the clicked line is centred.
    let m = app.ui.minimaps[0];
    let y = m.area.bottom() - 1;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), m.area.x + 3, y);
    let want = m.mini.click_scroll(m.scroll, y - m.area.y);
    assert!(want > 0);
    assert_eq!(app.groups[0].tabs[0].view.scroll, want);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), m.area.x + 3, y);
    // Drag the slider back to the top.
    screen(&mut app, &mut t);
    let m = app.ui.minimaps[0];
    let (top, _) = m.mini.slider(m.scroll);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), m.area.x + 3, m.area.y + top);
    assert!(matches!(app.drag, Drag::Minimap(..)));
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), m.area.x + 3, m.area.y);
    assert_eq!(app.groups[0].tabs[0].view.scroll, 0);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), m.area.x + 3, m.area.y);
    // renderCharacters (braille) on the left side: the gutter moves right of it.
    app.settings.minimap.render_characters = true;
    app.settings.minimap.left = true;
    screen(&mut app, &mut t);
    let m = app.ui.minimaps[0];
    assert_eq!(m.area.x, app.ui.groups[0].area.x);
    assert!(app.ui.groups[0].marks_x.unwrap() > m.area.right(), "gutter right of the minimap");
    let c = t.backend().buffer()[(m.area.x + 1, m.area.y)].symbol().chars().next().unwrap();
    assert!(('\u{2800}'..='\u{28ff}').contains(&c), "braille {c:?}");
    app.settings.minimap = crate::ui::minimap::Cfg::default();
    // Toggle from the palette; too narrow an editor hides it.
    app.run_command(Cmd::ToggleMinimap);
    screen(&mut app, &mut t);
    assert!(app.ui.minimaps.is_empty());
    app.run_command(Cmd::ToggleMinimap);
    let mut narrow = Terminal::new(TestBackend::new(70, 20)).unwrap();
    screen(&mut app, &mut narrow);
    assert!(app.ui.minimaps.is_empty(), "text under 40 + 4 columns: hidden");
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn peek_opens_from_the_gutter_shifts_rows_navigates_and_reverts() {
    let (root, mut app) = changed_file("peek");
    let mut t = Terminal::new(TestBackend::new(120, 34)).unwrap();
    screen(&mut app, &mut t);
    let gh = app.ui.groups[0].clone();
    // Click the blue marker of line 5 (row 4).
    let mx = gh.marks_x.unwrap();
    assert_eq!(t.backend().buffer()[(mx, gh.text.y + 4)].symbol(), crate::theme::icons().gutter_bar);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), mx, gh.text.y + 4);
    assert_eq!(app.peek.as_ref().map(|p| p.hunk), Some(0));
    let s = screen(&mut app, &mut t);
    assert!(s.contains("long.c") && s.contains("1 of 3 changes"), "{s}");
    // The zone sits right below the hunk; the lines below it are shifted down.
    let gh = app.ui.groups[0].clone();
    let (zy, zh) = gh.zone.unwrap();
    let scroll = app.groups[0].tabs[0].view.scroll;
    assert_eq!(zy, gh.text.y + (5 - scroll) as u16, "below line 5");
    assert!(s.contains("int line_5 = 5;") && s.contains("int line_5 = 50;"), "base and buffer lines");
    assert_eq!(app.line_at(0, zy), None, "a zone row is no line");
    assert_eq!(app.line_at(0, zy + zh), Some(5), "the row under the zone is line 6");
    let (x, y) = cell_of(&t, "int line_7 ", 4);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x, y);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), x, y);
    assert_eq!(app.groups[0].tabs[0].view.cursor, Pos::new(6, 4), "clicks below the zone land on the shifted line");
    // ↓ / ↑ move between changes and wrap around.
    app.peek_button(PeekBtn::Prev);
    assert_eq!(app.peek.as_ref().unwrap().hunk, 2, "wraps to the last");
    app.peek_button(PeekBtn::Next);
    assert_eq!(app.peek.as_ref().unwrap().hunk, 0, "and back to the first");
    key(&mut app, KeyCode::F(5), KeyModifiers::ALT);
    assert_eq!(app.peek.as_ref().unwrap().hunk, 1, "Alt+F5: next change");
    key(&mut app, KeyCode::F(7), KeyModifiers::SHIFT);
    assert_eq!(app.peek.as_ref().unwrap().hunk, 0, "Shift+F7: previous");
    // (Stage: peek_stage_stages_one_hunk_and_asks_to_save_first.)
    screen(&mut app, &mut t);
    // Revert (clicked where drawn) puts back the index line as one undo step.
    let revert = app.ui.peek_btns.iter().find(|(_, b)| *b == PeekBtn::Revert).unwrap().0;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), revert.x + 1, revert.y);
    assert_eq!(app.editor().unwrap().0.lines[4], "int line_5 = 5;");
    assert_eq!(app.qdiff["file:long.c"].hunks.len(), 2, "that change is gone");
    assert_eq!(app.peek.as_ref().unwrap().hunk, 0, "the peek moves on to the next change");
    app.focus = Focus::Editor;
    key(&mut app, KeyCode::Char('z'), KeyModifiers::CONTROL);
    assert_eq!(app.editor().unwrap().0.lines[4], "int line_5 = 50;", "one undo restores the edit");
    // A Revert faster than the 200 ms re-diff must not act on moved lines.
    app.show_peek(0, "file:long.c".into(), 0);
    {
        let (b, tab) = app.editor().unwrap();
        b.move_to(&mut tab.view, Pos::new(0, 0), false);
    }
    let original = app.editor().unwrap().0.text();
    typ(&mut app, "\n"); // pushes the hunk down one line; no update_qdiff yet
    let before = app.editor().unwrap().0.text();
    app.peek_button(PeekBtn::Revert);
    assert_eq!(app.editor().unwrap().0.text(), before, "stale hunk: nothing reverted");
    assert_eq!(app.msg, "Changes moved, try again");
    // Re-diffed now: change 1 of 4 is the new empty line, and Revert takes it out.
    assert_eq!(app.qdiff["file:long.c"].hunks.len(), 4);
    app.peek_button(PeekBtn::Revert);
    assert_eq!(app.editor().unwrap().0.text(), original);
    // Esc closes the peek.
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.peek.is_none());
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

/// VS Code's gutter: [editorPadding][number][marker] code, the marker cell (or a
/// blank one) the single cell between number and code, in the editor, its peek and
/// diffs alike; the numbers right-aligned to the line count's width, 2 digits at least.
#[test]
fn gutters_are_one_cell_and_line_up() {
    let (root, mut app) = changed_file("gutter");
    assert_eq!(app.settings.spacing.editor_padding, 0);
    let mut t = Terminal::new(TestBackend::new(120, 34)).unwrap();
    let sym = |t: &Terminal<TestBackend>, x: u16, y: u16| t.backend().buffer()[(x, y)].symbol().to_string();
    // A short file: a two-digit field gives one blank before a single digit.
    app.open_file(0, "README.md", false);
    screen(&mut app, &mut t);
    let gh = app.ui.groups[0].clone();
    let (x, y) = cell_of(&t, "hello", 0);
    assert_eq!((x, gh.marks_x, gh.text.x), (gh.area.x + 3, Some(gh.area.x + 2), x), "two digits, the marker, the code");
    assert_eq!((sym(&t, gh.area.x, y), sym(&t, gh.area.x + 1, y), sym(&t, x - 1, y)), (" ".into(), "1".into(), " ".into()));
    assert_eq!(gh.text.y, gh.area.y + 1, "the accent uses the border without reserving a row");
    // long.c, 100 lines: the marker of a changed line sits right between number and code.
    app.open_file(0, "long.c", false);
    screen(&mut app, &mut t);
    let gh = app.ui.groups[0].clone();
    let mx = gh.marks_x.unwrap();
    let (x, y) = cell_of(&t, "int line_5 = 50;", 0);
    assert_eq!((x, sym(&t, mx - 1, y), sym(&t, mx, y)), (mx + 1, "5".into(), crate::theme::icons().gutter_bar.into()), "5▎int");
    // The quick-diff peek: its numbers and signs in the editor's columns.
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), mx, y);
    screen(&mut app, &mut t);
    let (x, y) = cell_of(&t, "int line_5 = 5;", 0);
    assert_eq!((x, sym(&t, mx, y), sym(&t, mx - 1, y)), (mx + 1, "-".into(), "5".into()), "removed row");
    let (zy, zh) = app.ui.groups[0].zone.unwrap();
    let y = (zy..zy + zh).find(|&y| line_of(&t, y).contains("int line_5 = 50;")).unwrap();
    let x = line_of(&t, y).find("int line_5 = 50;").map(|i| line_of(&t, y)[..i].chars().count() as u16).unwrap();
    assert_eq!((x, sym(&t, mx, y), sym(&t, mx - 1, y)), (mx + 1, "+".into(), "5".into()), "added row");
    app.peek = None;
    // A diff: [pad][number][sign]code on both sides, compact without the pad.
    open_big_diff(&mut app);
    for compact in [false, true] {
        app.settings.compact = compact;
        app.settings.spacing = if compact { crate::settings::Spacing::COMPACT } else { crate::settings::Spacing::COMFORTABLE };
        screen(&mut app, &mut t);
        let (x, y) = cell_of(&t, "line 020 changed", 0);
        let row = line_of(&t, y);
        assert!(row.contains(" 21+line 020 changed") && row.contains(" 21-line 020 "), "compact {compact}: {row}");
        assert_eq!(sym(&t, x - 1, y), "+");
        let gh = &app.ui.groups[0];
        assert_eq!(gh.text.y, gh.area.y + 1, "compact {compact}: only the tab row precedes the editor");
    }
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn peek_beside_a_left_minimap_and_below_a_long_hunk() {
    let (root, mut app) = changed_file("peekl");
    app.settings.minimap.left = true;
    let mut t = Terminal::new(TestBackend::new(140, 30)).unwrap();
    screen(&mut app, &mut t);
    app.peek_step(1);
    let s = screen(&mut app, &mut t);
    let m = app.ui.minimaps[0].area;
    let z = app.ui.peek_zone;
    assert!(z.x >= m.right() && z.intersection(m).is_empty(), "zone {z:?} clear of the left minimap {m:?}");
    assert!(s.contains(" of 3 changes"), "title visible: {s}");
    // The minimap still takes clicks on the zone's rows.
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), m.x + 2, z.y + 1);
    assert!(matches!(app.drag, Drag::Minimap(..)) || app.groups[0].tabs[0].view.scroll > 0);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), m.x + 2, z.y + 1);
    // A 40-line hunk in a 20-row view: the zone and its buttons are still on screen.
    let base: Vec<String> = (1..=100).map(|i| format!("int line_{i} = {i};")).collect();
    let mut cur = base.clone();
    for k in 0..40 {
        cur.insert(50, format!("int new_{k};"));
    }
    fs::write(root.join("long.c"), cur.join("\n") + "\n").unwrap();
    app.settings.minimap.left = false;
    app.refresh();
    wait(&mut app);
    app.update_qdiff();
    let mut t = Terminal::new(TestBackend::new(120, 24)).unwrap();
    screen(&mut app, &mut t);
    let i = app.qdiff["file:long.c"].hunks.iter().position(|h| h.cur.len() == 40).unwrap();
    app.show_peek(0, "file:long.c".into(), i);
    screen(&mut app, &mut t);
    assert!(app.ui.groups[0].zone.is_some(), "zone drawn below the long hunk");
    let close = app.ui.peek_btns.iter().find(|(_, b)| *b == PeekBtn::Close).expect("buttons").0;
    assert_eq!(app.groups[0].tabs[0].view.cursor.line, 89, "cursor on the hunk's last line");
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), close.x, close.y);
    assert!(app.peek.is_none());
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn peek_title_keeps_its_buttons_on_narrow_editors() {
    let (root, mut app) = changed_file("peekw");
    app.side_visible = false;
    let ic = crate::theme::icons();
    for w in [40u16, 50, 60, 72, 120] {
        let mut t = Terminal::new(TestBackend::new(w, 30)).unwrap();
        app.peek = None;
        screen(&mut app, &mut t);
        app.peek_step(1);
        let s = screen(&mut app, &mut t);
        let zone = app.ui.peek_zone;
        let gh = app.ui.groups[0].clone();
        assert_eq!(zone.right(), gh.text.right(), "{w}: the zone ends at the text, not under the minimap");
        for (b, glyph) in [(PeekBtn::Prev, ic.up), (PeekBtn::Next, ic.down), (PeekBtn::Close, ic.close)] {
            let r = app.ui.peek_btns.iter().find(|(_, x)| *x == b).map(|(r, _)| *r).unwrap_or_else(|| panic!("{w}: {b:?} missing"));
            assert!(zone.contains(r.as_position()), "{w}: {b:?} inside the zone");
            assert_eq!(t.backend().buffer()[(r.x, r.y)].symbol(), glyph, "{w}: {b:?} drawn where it is hit");
        }
        let title: String = s.lines().find(|l| l.contains(ic.close)).unwrap_or("").to_string();
        if gh.text.width >= 60 {
            assert!(s.contains(" of 3 changes"), "{w}: room for the count: {title}");
        }
        let close = app.ui.peek_btns.iter().find(|(_, x)| *x == PeekBtn::Close).unwrap().0;
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), close.x, close.y);
        assert!(app.peek.is_none(), "{w}: × closes");
    }
    assert_eq!(crate::ui::fit_left("drivers/net/sample.c", 9), "…sample.c");
    // Never Stage without Revert, at any width.
    for w in 30..=80u16 {
        let mut t = Terminal::new(TestBackend::new(w, 30)).unwrap();
        app.peek = None;
        screen(&mut app, &mut t);
        app.peek_step(1);
        screen(&mut app, &mut t);
        let has = |b: PeekBtn| app.ui.peek_btns.iter().any(|(_, x)| *x == b);
        assert!(!has(PeekBtn::Stage) || has(PeekBtn::Revert), "{w}: Stage without Revert");
    }
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn rulers_sit_after_n_columns_behind_the_text() {
    let root = repo("rulers");
    // Ruler at 10: tabs expand to 4, CJK is 2 wide.
    let text = format!("\t\tab\n中文中文中\n中文中文中文\n0123456789X\n0123456789\nnext\n{}\n", "x".repeat(120));
    fs::write(root.join("r.txt"), &text).unwrap();
    let mut app = App::new(root.clone(), None);
    app.settings.rulers = vec![(10, None), (4, Some(crate::theme::Rgba(255, 0, 0, 255)))];
    app.settings.minimap.enabled = false;
    app.toggles.minimap = false;
    app.open_file(0, "r.txt", false);
    app.focus = Focus::Editor;
    let mut t = Terminal::new(TestBackend::new(100, 20)).unwrap();
    screen(&mut app, &mut t);
    let tx = app.ui.groups[0].text.x;
    let ty = app.ui.groups[0].text.y;
    let g = crate::theme::icons().guide;
    let at = |t: &Terminal<TestBackend>, col: u16, row: u16| {
        let c = &t.backend().buffer()[(tx + col, ty + row)];
        (c.symbol().to_string(), c.fg)
    };
    let grey = crate::theme::P.ruler;
    assert_eq!(at(&t, 10, 0), (g.to_string(), grey), "after two tabs and 'ab' (10 columns)");
    assert_eq!(at(&t, 10, 1), (g.to_string(), grey), "after five CJK chars (10 columns)");
    assert_ne!(at(&t, 10, 2).0, g, "the 6th CJK char covers column 10");
    assert_eq!(at(&t, 10, 3).0, "X", "never over text");
    assert_eq!(at(&t, 10, 8), (g.to_string(), grey), "below the last line too");
    assert_eq!(at(&t, 4, 5), (g.to_string(), Color::Rgb(255, 0, 0)), "its own colour (row 5: 'next' is 4 wide)");
    assert_eq!(at(&t, 4, 3).0, "4", "under text on the other rows");
    // A selection's end-of-line cell on column 10 hides the ruler.
    {
        let (b, tab) = app.editor().unwrap();
        b.move_to(&mut tab.view, Pos::new(4, 0), false);
        b.move_to(&mut tab.view, Pos::new(5, 2), true);
    }
    screen(&mut app, &mut t);
    assert_ne!(at(&t, 10, 4).0, g, "selected: no ruler");
    // Horizontal scroll moves it with the text.
    app.groups[0].tabs[0].view.hscroll = 3;
    app.groups[0].tabs[0].view.anchor = None;
    screen(&mut app, &mut t);
    assert_eq!(at(&t, 7, 8).0, g);
    app.groups[0].tabs[0].view.hscroll = 0;
    // Toggle off for the session, and [] disables.
    app.run_command(Cmd::ToggleRulers);
    screen(&mut app, &mut t);
    assert_ne!(at(&t, 10, 8).0, g);
    app.run_command(Cmd::ToggleRulers);
    app.settings.rulers.clear();
    screen(&mut app, &mut t);
    assert_ne!(at(&t, 10, 8).0, g);
    // Both sides of the diff editor: commit, change a line, open the diff.
    let git = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(&root).args(args).output().unwrap().status.success());
    git(&["add", "r.txt"]);
    git(&["commit", "-q", "-m", "r"]);
    fs::write(root.join("r.txt"), text.replace("next", "changed")).unwrap();
    app.settings.rulers = vec![(12, None)];
    app.refresh();
    wait(&mut app);
    let i = app.scm_files.iter().position(|f| f.path == "r.txt").unwrap();
    app.open_diff(i, false);
    wait(&mut app);
    let s = screen(&mut app, &mut t);
    let row: Vec<&str> = s.lines().filter(|l| l.matches("0123456789").count() == 2 && !l.contains('X')).collect();
    assert_eq!(row.len(), 1, "{s}");
    assert_eq!(row[0].matches(g).count(), 2, "a ruler on each side: {:?}", row[0]);
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

/// Records from the older key formats (no session; a session but no panel) are
/// found by content and never renamed, so every start leaves them as they are.
/// The newest is offered, and only the chosen one goes.
#[test]
fn old_backup_formats_are_found_in_place() {
    let root = repo("migrate");
    let state = root.join(".state");
    let bak = state.join("backup");
    fs::create_dir_all(&bak).unwrap();
    let readme = root.join("README.md");
    let rec = |text: &str, taken: u64| serde_json::json!({ "path": readme, "text": text, "crlf": false, "final_newline": true, "taken": taken });
    fs::write(bak.join("legacy.json"), rec("legacy edit", 1).to_string()).unwrap();
    let mut scoped = rec("scoped edit", 2);
    scoped["scope"] = "/old/socket".into();
    fs::write(bak.join("scoped.json"), scoped.to_string()).unwrap();
    fs::write(bak.join("other.json"), serde_json::json!({ "path": "/elsewhere/x.txt", "text": "y" }).to_string()).unwrap();
    let listing = || {
        let mut v: Vec<_> = fs::read_dir(&bak).unwrap().map(|e| e.unwrap().file_name()).collect();
        v.sort();
        v
    };
    let before = listing();
    for _ in 0..2 {
        let app = App::new(root.clone(), Some(state.join("layout.json")));
        assert!(app.msg.contains("1 file(s)"), "{}", app.msg);
    }
    assert_eq!(listing(), before, "a start renames nothing");
    let mut app = App::new(root.clone(), Some(state.join("layout.json")));
    app.open_file(0, "README.md", false);
    let p = app.prompt.as_ref().expect("restore offer");
    assert!(p.text.iter().any(|t| t == "2 backups found: this is the newest."), "{:?}", p.text);
    let discard = p.buttons[1].1.clone();
    app.run_prompt(discard);
    assert!(!bak.join("scoped.json").exists() && bak.join("legacy.json").exists(), "only the chosen one");
    drop(app);
    // The next open offers the one left, alone; restoring retires it into ours.
    let mut app = App::new(root.clone(), Some(state.join("layout.json")));
    app.open_file(0, "README.md", false);
    let p = app.prompt.as_ref().expect("restore offer");
    assert!(!p.text.iter().any(|t| t.contains("backups found")), "{:?}", p.text);
    let restore = p.buttons[0].1.clone();
    app.run_prompt(restore);
    assert!(app.editor().unwrap().0.text().starts_with("legacy edit"));
    assert!(!bak.join("legacy.json").exists());
    assert!(editor::backup_file(&bak, &app.backup.scope, &app.backup.instance, &readme).exists());
    assert!(bak.join("other.json").exists(), "another worktree's backup is left alone");
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn two_panels_editing_one_file_keep_two_backups() {
    let root = repo("twopanes");
    let state = root.join(".state");
    let (mut a, mut b) = (App::new(root.clone(), Some(state.join("layout.json"))), App::new(root.clone(), Some(state.join("layout.json"))));
    a.backup.instance = "w1:p1-101".into();
    b.backup.instance = "w1:p2-102".into();
    // Both open the clean file, then both edit it.
    a.open_file(0, "README.md", false);
    b.open_file(0, "README.md", false);
    for (app, t) in [(&mut a, "from a "), (&mut b, "from b ")] {
        app.focus = Focus::Editor;
        typ(app, t);
        app.sync_backups();
    }
    let file = |app: &App| editor::backup_file(&state.join("backup"), &app.backup.scope, &app.backup.instance, &root.join("README.md"));
    let (fa, fb) = (file(&a), file(&b));
    assert!(fa != fb && fa.exists() && fb.exists());
    // b saves: only b's backup goes; a's edits stay backed up.
    key(&mut b, KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert!(!fb.exists() && fa.exists());
    let rec: serde_json::Value = serde_json::from_slice(&fs::read(&fa).unwrap()).unwrap();
    assert_eq!((rec["text"].as_str(), rec["instance"].as_str()), (Some("from a hello"), Some("w1:p1-101")));
    wait_idle(&mut a);
    wait_idle(&mut b);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn code_horizontal_wheel_and_drag_reveal_long_lines_without_moving_the_cursor() {
    let root = repo("horizontal-code");
    fs::write(root.join("wide.txt"), format!("start {} END\nshort\n", "x".repeat(240))).unwrap();
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "wide.txt", false);
    wait(&mut app);
    let mut t = Terminal::new(TestBackend::new(110, 26)).unwrap();
    screen(&mut app, &mut t);
    let text = app.ui.groups[0].text;
    let cursor = app.groups[0].tabs[0].view.cursor;
    mouse(&mut app, MouseEventKind::ScrollRight, text.x + 2, text.y);
    screen(&mut app, &mut t);
    assert_eq!(app.groups[0].tabs[0].view.hscroll, 6);
    assert_eq!(app.groups[0].tabs[0].view.cursor, cursor);
    let sb = *app.ui.scrollbars.iter().find(|s| s.track.width > 1).expect("horizontal scrollbar");
    assert_eq!(sb.track.y, text.bottom(), "bar stays below the text");
    assert_eq!(sb.track.y, app.ui.groups[0].area.bottom(), "horizontal slider shares the bottom frame row");
    assert_eq!(t.backend().buffer()[(app.ui.groups[0].area.x - 1, sb.track.y)].symbol(), crate::theme::icons().border[2]);
    assert_eq!(t.backend().buffer()[(app.ui.groups[0].area.right(), sb.track.y)].symbol(), crate::theme::icons().border[3]);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), sb.track.x + sb.slider.0, sb.track.y);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), sb.track.right() + 10, sb.track.y);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), sb.track.right() + 10, sb.track.y);
    screen(&mut app, &mut t);
    assert_eq!(app.groups[0].tabs[0].view.hscroll, sb.max_off);
    assert!(line_of(&t, text.y).contains("END"));
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), sb.track.x, sb.track.y);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), sb.track.x, sb.track.y);
    screen(&mut app, &mut t);
    assert_eq!(app.groups[0].tabs[0].view.hscroll, sb.max_off.saturating_sub(sb.page));
    let before = app.groups[0].tabs[0].view.hscroll;
    mouse(&mut app, MouseEventKind::ScrollLeft, sb.track.x, sb.track.y);
    screen(&mut app, &mut t);
    assert_eq!(app.groups[0].tabs[0].view.hscroll, before.saturating_sub(6), "the border row also receives horizontal wheels");
    t.backend_mut().resize(400, 26);
    t.resize(Rect::new(0, 0, 400, 26)).unwrap();
    screen(&mut app, &mut t);
    assert_eq!(app.groups[0].tabs[0].view.hscroll, 0, "widening the editor clamps the offset");
    assert!(!app.ui.scrollbars.iter().any(|s| s.track.width > 1));
    t.backend_mut().resize(110, 26);
    t.resize(Rect::new(0, 0, 110, 26)).unwrap();
    screen(&mut app, &mut t);
    app.on_mouse(MouseEvent { kind: MouseEventKind::ScrollDown, column: text.x, row: text.y, modifiers: KeyModifiers::SHIFT });
    screen(&mut app, &mut t);
    assert_eq!(app.groups[0].tabs[0].view.scroll, 0, "horizontal limit must not turn into vertical scroll");
    for _ in 0..100 { mouse(&mut app, MouseEventKind::ScrollLeft, text.x, text.y); }
    screen(&mut app, &mut t);
    assert_eq!(app.groups[0].tabs[0].view.hscroll, 0);
    assert!(line_of(&t, text.y).contains("start"));
    let (b, tab) = app.editor().unwrap();
    b.replace_lines(&mut tab.view, 0, 1, &["tiny".into()]);
    screen(&mut app, &mut t);
    assert!(!app.ui.scrollbars.iter().any(|s| s.track.width > 1), "shortened lines remove the horizontal bar");
    let (b, tab) = app.editor().unwrap();
    b.undo(&mut tab.view);
    screen(&mut app, &mut t);
    assert!(app.ui.scrollbars.iter().any(|s| s.track.width > 1), "undo restores the horizontal range");
    let width = app.ui.groups[0].text.width as usize;
    let (b, tab) = app.editor().unwrap();
    b.replace_lines(&mut tab.view, 0, 1, &["x".repeat(width)]);
    b.end_of_line(&mut tab.view, false);
    app.reveal();
    screen(&mut app, &mut t);
    assert_eq!(app.groups[0].tabs[0].view.hscroll, 1, "the caret after an exactly full line still needs a visible cell");
    let (b, tab) = app.editor().unwrap();
    b.replace_lines(&mut tab.view, 0, 1, &["x".repeat(240)]);
    for style in [crate::ui::blocks::BlockStyle::Lines, crate::ui::blocks::BlockStyle::None] {
        app.settings.blocks = style;
        screen(&mut app, &mut t);
        let sb = app.ui.scrollbars.iter().find(|s| s.track.width > 1).unwrap();
        assert_eq!(sb.track.bottom(), app.ui.groups[0].area.bottom(), "unframed bars stay inside the pane");
    }
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

/// Every cell of the first 20 columns of `area` (rows from the view's scroll; `line` gives
/// each row's text, None for none): inside a match, find's other-match colour; outside
/// every match, no find colour. The selection (the current match) and the find widget
/// are drawn over find, so their cells are left out. Returns the rows that showed a match.
fn find_cells(
    app: &App,
    t: &Terminal<TestBackend>,
    area: Rect,
    line: impl Fn(usize) -> Option<String>,
) -> Vec<usize> {
    let (g, b, p) = (&app.groups[0], t.backend().buffer(), &crate::theme::P);
    let v = &g.tabs[g.active].view;
    let (f, sel) = (app.find.as_ref().unwrap(), v.selection());
    let mut lit = Vec::new();
    for y in area.y..area.bottom() {
        let l = v.scroll + (y - area.y) as usize;
        let Some(text) = line(l) else { continue };
        for col in 0..text.len().min(20).min(area.width as usize) {
            let (at, x) = (Pos::new(l, col), area.x + col as u16);
            let under = app.ui.find_area.contains(Position::new(x, y));
            if under || sel.is_some_and(|(a, e)| a <= at && at < e) {
                continue;
            }
            let bg = b[(x, y)].bg;
            if f.matches.iter().any(|(a, e)| *a <= at && at < *e) {
                assert_eq!(bg, p.find_other, "{at:?}");
                if lit.last() != Some(&l) {
                    lit.push(l);
                }
            } else {
                assert!(![p.find_match, p.find_other].contains(&bg), "{at:?}");
            }
        }
    }
    lit
}

#[test]
fn find_highlights_every_visible_match_row_by_row() {
    let root = repo("find-rows");
    let text: Vec<String> = (0..80)
        .map(|i| match i {
            1 | 4 => "cd".to_string(),
            i if i % 2 == 0 => "ab ab ab".to_string(),
            i => format!("x{i} ab"),
        })
        .collect();
    fs::write(root.join("f.txt"), text.join("\n") + "\n").unwrap();
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "f.txt", false);
    wait(&mut app);
    app.focus = Focus::Editor;
    app.open_find(false);
    typ(&mut app, "ab");
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    let mut t = Terminal::new(TestBackend::new(200, 40)).unwrap();
    screen(&mut app, &mut t);
    let area = app.ui.groups[0].text;
    // The widget leaves the text's first 20 columns to check.
    assert!(app.ui.find_area.x >= area.x + 20);
    let lit = find_cells(&app, &t, area, |l| text.get(l).cloned());
    // Every row but the two cd rows, the first and the last included; more past the screen.
    let last = area.height as usize - 1;
    assert_eq!((lit.first(), lit.last()), (Some(&0), Some(&last)));
    assert_eq!(lit.len(), last - 1);
    let f = app.find.as_ref().unwrap();
    assert!(f.cur.is_some() && f.matches.iter().any(|(a, _)| a.line > last));
    wait_idle(&mut app);

    // A diff's chosen side, its rows its lines.
    let mut app = App::new(root.clone(), None);
    let rows = open_big_diff(&mut app);
    let mut t = Terminal::new(TestBackend::new(200, 40)).unwrap();
    screen(&mut app, &mut t);
    let [_, right] = app.ui.groups[0].diff_text.unwrap();
    mouse(&mut app, MouseEventKind::Moved, right.x + 2, right.y + 6);
    key(&mut app, KeyCode::Char('f'), KeyModifiers::CONTROL);
    typ(&mut app, "0");
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    screen(&mut app, &mut t);
    let side = |l: usize| rows.get(l).and_then(|r| r.right.clone()).map(|(_, s)| s);
    let lit = find_cells(&app, &t, right, side);
    let scroll = app.groups[0].tabs[0].view.scroll;
    let end = scroll + right.height as usize - 1;
    assert_eq!((lit.first(), lit.last()), (Some(&scroll), Some(&end)));
    let f = app.find.as_ref().unwrap();
    assert!(f.cur.is_some() && f.matches.iter().any(|(a, _)| a.line > end));
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn the_find_box_is_the_query_and_its_count_and_toggles_show_while_on() {
    let root = repo("find-box");
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "README.md", false);
    app.focus = Focus::Editor;
    let mut t = Terminal::new(TestBackend::new(110, 20)).unwrap();
    key(&mut app, KeyCode::Char('f'), KeyModifiers::CONTROL);
    typ(&mut app, "l");
    screen(&mut app, &mut t);
    let (q, _) = app.ui.find_inputs[0];
    let row: String = (q.x..app.ui.find_area.right()).map(|x| t.backend().buffer()[(x, q.y)].symbol()).collect();
    let ic = crate::theme::icons();
    assert!(row.trim_end_matches([' ', '│']).ends_with("1 of 2"), "found as typed, the count against the right edge: {row:?}");
    assert_eq!(app.groups[0].tabs[0].view.selection(), Some((Pos::new(0, 2), Pos::new(0, 3))), "the first match selected without Enter");
    let mark = &t.backend().buffer()[(q.x, q.y)];
    assert_eq!((mark.symbol(), mark.fg), ("▎", crate::theme::P.focus_border), "a thin focus mark, as a tab's");
    let line = |y: u16| -> String { (app.ui.find_area.x..app.ui.find_area.right()).map(|x| t.backend().buffer()[(x, y)].symbol()).collect() };
    let (top, head) = (line(app.ui.find_area.y), line(app.ui.find_area.y + 1));
    assert!(top.trim_matches(['╭', '╮']).chars().all(|c| c == '─') && head.contains("SEARCH"), "named inside, its top line unbroken: {top:?} {head:?}");
    typ(&mut app, "lo");
    assert_eq!(app.groups[0].tabs[0].view.selection(), Some((Pos::new(0, 2), Pos::new(0, 5))), "llo: a longer query keeps the match it extends");
    typ(&mut app, "x");
    screen(&mut app, &mut t);
    assert_eq!(t.backend().buffer()[(q.x, q.y)].fg, crate::theme::P.error_fg, "red while nothing is found");
    for _ in 0..3 {
        key(&mut app, KeyCode::Backspace, KeyModifiers::NONE);
    }
    assert!(![ic.case, ic.word, ic.regex, ic.up, ic.down, ic.close, ic.chev_right].iter().any(|g| row.contains(g)), "no buttons: {row:?}");
    assert!(app.ui.find_btns.is_empty());
    key(&mut app, KeyCode::Char('c'), KeyModifiers::ALT);
    assert!(app.find.as_ref().unwrap().opts.case);
    screen(&mut app, &mut t);
    let row: String = (q.x..app.ui.find_area.right()).map(|x| t.backend().buffer()[(x, q.y)].symbol()).collect();
    assert!(row.contains(ic.case), "Match Case on: shown in the box");
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.find.is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_find_fields_move_the_caret_with_the_arrows_home_end_and_delete() {
    let root = repo("find-caret");
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "README.md", false);
    app.focus = Focus::Editor;
    let mut t = Terminal::new(TestBackend::new(110, 20)).unwrap();
    let press = |app: &mut App, code| key(app, code, KeyModifiers::NONE);
    let query = |app: &App| app.find.as_ref().unwrap().query.clone();
    let cur = |app: &App| app.find.as_ref().unwrap().cur;
    key(&mut app, KeyCode::Char('f'), KeyModifiers::CONTROL);
    typ(&mut app, "l");
    press(&mut app, KeyCode::Down);
    assert_eq!(cur(&app), Some(1), "↓ still goes to the next match");
    press(&mut app, KeyCode::Left);
    assert_eq!(cur(&app), Some(1), "← moves the caret, not the match");
    typ(&mut app, "x");
    assert_eq!(query(&app), "xl", "typed where the caret is");
    press(&mut app, KeyCode::End);
    typ(&mut app, "o");
    press(&mut app, KeyCode::Home);
    typ(&mut app, "a");
    assert_eq!(query(&app), "axlo");
    press(&mut app, KeyCode::Delete);
    assert_eq!(query(&app), "alo", "Delete: the character after the caret");
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Backspace);
    assert_eq!(query(&app), "ao", "Backspace: the one before it");
    screen(&mut app, &mut t);
    let (q, _) = app.ui.find_inputs[0];
    assert_eq!(t.get_cursor_position().unwrap(), Position::new(q.x + 2, q.y), "the terminal cursor at the caret");
    app.paste_text("Z");
    assert_eq!(query(&app), "aZo", "a paste goes in at the caret");
    // The Replace field has a caret of its own.
    key(&mut app, KeyCode::Char('h'), KeyModifiers::CONTROL);
    typ(&mut app, "ac");
    press(&mut app, KeyCode::Left);
    typ(&mut app, "b");
    assert_eq!(app.find.as_ref().unwrap().replace.as_deref(), Some("abc"));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn breadcrumbs_show_the_path_and_symbols_and_open_go_to_symbol() {
    let root = repo("crumbs");
    fs::write(root.join("src/lib.rs"), "struct A;\nimpl A {\n    fn run(&self) {\n        let x = 1;\n    }\n}\n").unwrap();
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "src/lib.rs", false);
    app.groups[0].tabs[0].view.cursor = Pos::new(3, 8);
    let mut t = Terminal::new(TestBackend::new(110, 20)).unwrap();
    let shown = screen(&mut app, &mut t);
    let gh = app.ui.groups[0].clone();
    assert_eq!((gh.crumbs.y, gh.text.y), (gh.tabbar.y + 1, gh.tabbar.y + 2), "the code starts under the breadcrumbs");
    let row = shown.lines().nth(gh.crumbs.y as usize).unwrap();
    assert!(row.contains(" src › ") && row.contains("lib.rs › impl A › run"), "{row}");
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), gh.crumbs.x + 3, gh.crumbs.y);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), gh.crumbs.x + 3, gh.crumbs.y);
    let q = app.quick.as_ref().expect("Go to Symbol");
    assert_eq!((q.query.as_str(), q.items.clone()), ("@", vec!["A".to_string(), "impl A".into(), "run".into()]));
    typ(&mut app, "ru");
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(app.groups[0].tabs[0].view.cursor, Pos::new(2, 7), "on the name");
    app.breadcrumbs_on = false;
    screen(&mut app, &mut t);
    assert_eq!(app.ui.groups[0].text.y, gh.tabbar.y + 1);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_paste_goes_into_quick_open_at_its_caret_and_finds_again() {
    let root = repo("quick-paste");
    let mut app = App::new(root.clone(), None);
    key(&mut app, KeyCode::Char('p'), KeyModifiers::CONTROL);
    typ(&mut app, "mrs");
    key(&mut app, KeyCode::Left, KeyModifiers::NONE);
    key(&mut app, KeyCode::Left, KeyModifiers::NONE);
    app.paste_text("ain.\nnot this line");
    let q = app.quick.as_ref().unwrap();
    assert_eq!(q.query, "main.rs", "its first line, at the caret");
    assert_eq!(q.items.first().map(String::as_str), Some("src/main.rs"), "{:?}", q.items);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn quick_open_goes_to_a_line_and_the_palette_lists_it_first_after() {
    let root = repo("goto-line");
    fs::write(root.join("a.txt"), (1..=50).map(|i| format!("line {i}\n")).collect::<String>()).unwrap();
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "a.txt", false);
    app.focus = Focus::Editor;
    let mut t = Terminal::new(TestBackend::new(100, 20)).unwrap();
    screen(&mut app, &mut t);
    key(&mut app, KeyCode::Char('p'), KeyModifiers::CONTROL);
    typ(&mut app, ":");
    assert!(app.quick.as_ref().unwrap().items[0].starts_with("Current Line: 1, Character: 1. Type a line number between 1 and 50"));
    typ(&mut app, "30:4");
    assert_eq!(app.quick.as_ref().unwrap().items, ["Go to line 30, character 4."]);
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(app.quick.is_none());
    assert_eq!(app.groups[0].tabs[0].view.cursor, Pos::new(29, 3));
    let scroll = app.groups[0].tabs[0].view.scroll;
    assert!((15..=29).contains(&scroll), "near the middle: {scroll}");
    key(&mut app, KeyCode::F(1), KeyModifiers::NONE);
    typ(&mut app, "go to line");
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(app.quick.as_ref().map(|q| q.query.as_str()), Some(":"), "the command opens Quick Open at :");
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    key(&mut app, KeyCode::F(1), KeyModifiers::NONE);
    assert_eq!(app.quick.as_ref().unwrap().items[0], "Go to Line/Column...", "recently used first");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn markdown_wraps_long_lines_and_clicks_land_on_the_wrapped_text() {
    let root = repo("wrap");
    let long = (0..40).map(|i| format!("w{i:02}")).collect::<Vec<_>>().join(" ");
    fs::write(root.join("README.md"), format!("{long}\nnext\n")).unwrap();
    let mut app = App::new(root.clone(), None);
    app.toggles.minimap = false;
    app.open_file(0, "README.md", false);
    app.focus = Focus::Editor;
    let mut t = Terminal::new(TestBackend::new(100, 20)).unwrap();
    screen(&mut app, &mut t);
    assert!(app.wraps("file:README.md") && !app.wraps("file:src/main.rs"), "Markdown wraps by default");
    let gh = app.ui.groups[0].clone();
    let rows: Vec<usize> = gh.rows.iter().flatten().filter(|r| r.0 == 0).map(|r| r.1).collect();
    assert!(rows.len() >= 2, "{rows:?}");
    assert!(gh.rows.iter().flatten().any(|r| r.0 == 1), "the next line follows the wrapped rows");
    let (x, y) = cell_of(&t, &format!("w{:02} ", rows[1] / 4), 0);
    assert_eq!((x, y), (gh.text.x, gh.text.y + 1), "the second row starts with a whole word");
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x + 1, y);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), x + 1, y);
    assert_eq!(app.groups[0].tabs[0].view.cursor, Pos::new(0, rows[1] + 1));
    key(&mut app, KeyCode::Down, KeyModifiers::NONE);
    let c = app.groups[0].tabs[0].view.cursor;
    assert_eq!(c.line, usize::from(rows.len() == 2), "Down goes one screen row: {c:?}");
    key(&mut app, KeyCode::Char('z'), KeyModifiers::ALT);
    screen(&mut app, &mut t);
    assert!(app.ui.groups[0].rows.is_empty(), "Alt+Z turns it off");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn markdown_preview_follows_the_unsaved_buffer_and_scrolls() {
    let root = repo("md-preview");
    let body: String = (1..=60).map(|i| format!("Paragraph {i}.\n\n")).collect();
    fs::write(root.join("README.md"), format!("# Title\n\n{body}")).unwrap();
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "README.md", false);
    app.focus = Focus::Editor;
    key(&mut app, KeyCode::End, KeyModifiers::NONE);
    typ(&mut app, " Now");
    key(&mut app, KeyCode::Char('k'), KeyModifiers::CONTROL);
    key(&mut app, KeyCode::Char('v'), KeyModifiers::NONE);
    assert_eq!((app.groups.len(), app.groups[1].tabs[0].key.as_str(), app.ag), (2, "preview:README.md", 0), "to the side, source focused");
    let mut t = Terminal::new(TestBackend::new(120, 24)).unwrap();
    let shown = screen(&mut app, &mut t);
    assert!(shown.contains("Preview README.md"), "the tab title");
    let gh = app.ui.groups[1].clone();
    let row = |t: &Terminal<TestBackend>, y: u16| (gh.text.x..gh.text.right()).map(|x| t.backend().buffer()[(x, y)].symbol()).collect::<String>();
    assert_eq!(row(&t, gh.text.y).trim_end(), "Title Now", "the heading without its marks, unsaved text included");
    assert!(gh.preview_rows > gh.text.height as usize);
    app.ag = 1;
    key(&mut app, KeyCode::PageDown, KeyModifiers::NONE);
    screen(&mut app, &mut t);
    assert!(app.groups[1].tabs[0].view.scroll > 0);
    assert!((gh.text.y..gh.text.y + 2).any(|y| row(&t, y).starts_with("Paragraph")), "scrolled");
    key(&mut app, KeyCode::Char('v'), KeyModifiers::CONTROL | KeyModifiers::SHIFT);
    assert_eq!(app.groups[1].tabs[app.groups[1].active].key, "file:README.md", "again: back to the source");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn markdown_turns_to_its_preview_and_back_in_place() {
    let root = repo("md-toggle");
    fs::write(root.join("README.md"), "# Title\n\nSome *text*.\n").unwrap();
    fs::write(root.join("notes.md"), "# Notes\n").unwrap();
    let mut app = App::new(root.clone(), None);
    let mut t = Terminal::new(TestBackend::new(100, 20)).unwrap();
    app.open_file(0, "README.md", false);
    app.focus = Focus::Editor;
    let s = screen(&mut app, &mut t);
    assert!(s.contains(&crate::ui::kit::btn_text("preview")) && s.contains(&crate::ui::kit::btn_text("source")) && s.contains("# Title"), "{s}");
    let press = |app: &mut App, rendered: bool| {
        let r = app.ui.md_btns.iter().find(|b| b.2 == rendered).unwrap().0;
        mouse(app, MouseEventKind::Down(MouseButton::Left), r.x + 1, r.y);
        mouse(app, MouseEventKind::Up(MouseButton::Left), r.x + 1, r.y);
    };
    // Rendered in the same tab; then its source again, edited: the preview follows.
    press(&mut app, true);
    assert_eq!(app.groups[0].tabs.iter().map(|t| t.key.as_str()).collect::<Vec<_>>(), ["preview:README.md"]);
    let s = screen(&mut app, &mut t);
    assert!(s.contains("Title") && !s.contains("# Title"), "{s}");
    // Opened again from the Explorer: this tab, not a second one.
    app.open_file(0, "README.md", false);
    assert_eq!(app.groups[0].tabs.len(), 1);
    press(&mut app, false);
    assert_eq!(app.groups[0].tabs.iter().map(|t| t.key.as_str()).collect::<Vec<_>>(), ["file:README.md"]);
    key(&mut app, KeyCode::End, KeyModifiers::NONE);
    typ(&mut app, " Now");
    press(&mut app, true);
    let s = screen(&mut app, &mut t);
    assert!(s.contains("Title Now") && !s.contains("# Title"), "{s}");
    // Back: the cursor where it was.
    press(&mut app, false);
    assert_eq!(app.groups[0].tabs[0].view.cursor, Pos::new(0, 11));
    // Shown rendered, then closed: its clean source goes with it.
    app.open_file(0, "notes.md", false);
    screen(&mut app, &mut t);
    press(&mut app, true);
    let i = app.groups[0].active;
    assert_eq!(app.groups[0].tabs[i].key, "preview:notes.md");
    app.close_tab(0, i, false);
    assert_eq!((app.docs.contains_key("file:notes.md"), app.docs.contains_key("file:README.md")), (false, true), "the dirty README stays");
    // The unsaved README closed from its preview: asked about, as its source.
    let r = app.groups[0].tabs.iter().position(|t| t.key == "file:README.md").unwrap();
    app.groups[0].active = r;
    screen(&mut app, &mut t);
    press(&mut app, true);
    app.close_tab(0, r, false);
    assert!(app.prompt.is_some() && app.groups[0].tabs[r].key == "file:README.md", "Save?");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_map_file_turns_into_its_memory_use_and_an_elf_shows_its_size() {
    let root = repo("size-view");
    fs::write(root.join("fw.map"), "Memory Configuration\n\nName             Origin             Length             Attributes\nFLASH            0x0000000008000000 0x0000000000010000 xr\n*default*        0x0000000000000000 0xffffffffffffffff\n\nLinker script and memory map\n\n.text           0x0000000008000000     0x800\n .text.main     0x0000000008000000     0x800 Core/Src/main.o\n").unwrap();
    let mut app = App::new(root.clone(), None);
    let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
    app.open_file(0, "fw.map", false);
    (app.focus, app.side_visible, app.toggles.minimap) = (Focus::Editor, false, false);
    let s = screen(&mut app, &mut t);
    assert!(s.contains(&crate::ui::kit::btn_text("usage")) && s.contains("Memory Configuration"), "its text first\n{s}");
    let r = app.ui.md_btns.iter().find(|b| b.2).unwrap().0;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), r.x + 1, r.y);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), r.x + 1, r.y);
    assert_eq!(app.groups[0].tabs[0].key, "usage:fw.map");
    let s = screen(&mut app, &mut t);
    assert!(s.contains("Usage fw.map") && s.contains("3.1%") && s.contains("2.0 KB of 64.0 KB") && s.contains("Core/Src/main.o"), "{s}");
    // An ELF: size beside readelf and hexdump (with readelf here).
    if std::process::Command::new("readelf").arg("--version").output().is_ok() {
        fs::copy("/bin/true", root.join("tool")).unwrap();
        app.open_file(0, "tool", false);
        screen(&mut app, &mut t);
        let r = app.ui.view_btns.iter().find(|(_, h)| *h == crate::media::As::Size).unwrap().0;
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), r.x + 1, r.y);
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), r.x + 1, r.y);
        let s = screen(&mut app, &mut t);
        assert!(s.contains("tool: size") && s.contains("text ") && s.contains(" · bss "), "{s}");
        let Some(Doc::Text(b)) = app.docs.get_mut("file:tool") else { panic!("a text view") };
        assert!(b.shows == editor::Shows::Size && !b.symbols().is_empty(), "its parts in the Outline");
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_log_reads_by_level_filters_jumps_to_problems_and_follows_its_end() {
    let root = repo("log-view");
    let mut text = String::new();
    for i in 0..100 {
        let lv = if i == 40 { "ERROR" } else if i == 70 { "WARN" } else { "INFO" };
        text.push_str(&format!("2026-11-17 12:00:{:02}.{:03} {lv} step {i}\n", i / 10, (i % 10) * 100));
        if i == 40 {
            text.push_str("    at trace.line()\n");
        }
    }
    fs::write(root.join("app.log"), &text).unwrap();
    let mut app = App::new(root.clone(), None);
    let mut t = Terminal::new(TestBackend::new(120, 24)).unwrap();
    app.open_file(0, "app.log", false);
    (app.focus, app.side_visible) = (Focus::Editor, false);
    screen(&mut app, &mut t);
    let r = app.ui.md_btns.iter().find(|b| b.2).unwrap().0;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), r.x + 1, r.y);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), r.x + 1, r.y);
    assert_eq!(app.groups[0].tabs[0].key, "log:app.log");
    let settle = |app: &mut App, t: &mut Terminal<TestBackend>, want: &str| {
        for _ in 0..200 {
            crate::look::log::tick(app);
            let s = screen(app, t);
            if s.contains(want) {
                return s;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("no {want:?}\n{}", screen(app, t));
    };
    let s = settle(&mut app, &mut t, "101 lines");
    assert!(s.contains("● 1 errors") && s.contains("● 1 warnings") && s.contains("● 98 info"), "{s}");
    assert!(s.contains("+100 ms") && s.contains("INFO step 1"), "the time since the line before\n{s}");
    // F8: the error, selected; again: the warning.
    key(&mut app, KeyCode::F(8), KeyModifiers::NONE);
    let s = screen(&mut app, &mut t);
    assert!(s.contains("ERROR step 40"), "{s}");
    key(&mut app, KeyCode::F(8), KeyModifiers::NONE);
    assert!(screen(&mut app, &mut t).contains("WARN step 70"));
    // A filter: the error alone, with its trace when only errors show.
    key(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
    typ(&mut app, "step 4");
    let s = settle(&mut app, &mut t, "11 of 101 lines");
    assert!(s.contains("INFO step 41") && !s.contains("step 50"), "{s}");
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    let info = app.logs_hit_for_test("info");
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), info.x + 2, info.y);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), info.x + 2, info.y);
    let warn = app.logs_hit_for_test("warnings");
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), warn.x + 2, warn.y);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), warn.x + 2, warn.y);
    let s = settle(&mut app, &mut t, "2 of 101 lines");
    assert!(s.contains("ERROR step 40") && s.contains("at trace.line()"), "{s}");
    // All levels again; at the end, lines written later show as they come.
    for l in ["info", "warnings"] {
        let r = app.logs_hit_for_test(l);
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), r.x + 2, r.y);
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), r.x + 2, r.y);
    }
    settle(&mut app, &mut t, "101 lines");
    key(&mut app, KeyCode::End, KeyModifiers::NONE);
    screen(&mut app, &mut t);
    let mut f = fs::OpenOptions::new().append(true).open(root.join("app.log")).unwrap();
    std::io::Write::write_all(&mut f, b"2026-11-17 12:01:00.000 INFO later\n").unwrap();
    std::thread::sleep(Duration::from_millis(600));
    let s = settle(&mut app, &mut t, "INFO later");
    assert!(s.contains("102 lines"), "{s}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_minimap_slider_held_at_its_edge_scrolls_on_faster_the_farther() {
    let root = repo("mini-auto");
    let body: String = (0..2000).map(|i| format!("let v{i} = {i};\n")).collect();
    fs::write(root.join("long.rs"), body).unwrap();
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "long.rs", false);
    app.focus = Focus::Editor;
    let mut t = Terminal::new(TestBackend::new(120, 40)).unwrap();
    app.set_scroll(ScrollTarget::Editor(0), 1000);
    screen(&mut app, &mut t);
    let m = app.ui.minimaps[0];
    let (top, _) = m.mini.slider(m.scroll);
    let x = m.area.x + 1;
    let row = |app: &App| { let g = &app.groups[0]; g.tabs[g.active].view.scroll };
    // The slider by its top row, to the minimap's top edge: touching, a slow step.
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x, m.area.y + top);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), x, m.area.y);
    screen(&mut app, &mut t);
    let at = row(&app);
    std::thread::sleep(crate::panel::mouse::MINI_STEP + Duration::from_millis(5));
    assert!(app.minimap_auto());
    screen(&mut app, &mut t);
    let slow = at - row(&app);
    assert_eq!(slow, 4, "touching the edge: 4 lines a step");
    // Two rows past it: 4 × 3² a step; held still, it goes on.
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), x, m.area.y - 2);
    screen(&mut app, &mut t);
    for _ in 0..2 {
        let at = row(&app);
        std::thread::sleep(crate::panel::mouse::MINI_STEP + Duration::from_millis(5));
        assert!(app.minimap_auto());
        screen(&mut app, &mut t);
        assert_eq!(at - row(&app), 36, "farther, faster; held still, on");
    }
    // Let go: it stops, and the slider goes to the middle.
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), x, m.area.y - 2);
    std::thread::sleep(crate::panel::mouse::MINI_STEP + Duration::from_millis(5));
    assert!(!app.minimap_auto() && app.mini_auto.is_none());
    screen(&mut app, &mut t);
    let h = app.ui.minimaps[0];
    let (top, len) = h.mini.slider(h.scroll);
    assert!((top + len / 2).abs_diff(h.area.height / 2) <= 1, "middle: {top}+{len} of {}", h.area.height);
    // A click held at the bottom edge (off the slider): after its jump, on down.
    screen(&mut app, &mut t);
    let m = app.ui.minimaps[0];
    let bottom = m.area.y + m.area.height - 1;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x, bottom);
    screen(&mut app, &mut t);
    let at = row(&app);
    std::thread::sleep(crate::panel::mouse::MINI_STEP + Duration::from_millis(5));
    assert!(app.minimap_auto());
    assert!(row(&app) > at, "held: on down");
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), x, bottom);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_minimap_in_kitty_is_pixels_at_vscodes_scales() {
    let root = repo("mini-pixels");
    let body: String = (0..300).map(|i| format!("{}\n", "x".repeat(i % 40 + 1))).collect();
    fs::write(root.join("p.rs"), body).unwrap();
    let mut app = App::new(root.clone(), None);
    app.media.kitty_for_tests();
    app.open_file(0, "p.rs", false);
    app.focus = Focus::Editor;
    let mut t = Terminal::new(TestBackend::new(120, 40)).unwrap();
    let pics = frames(&mut app, &mut t);
    let m = app.ui.minimaps[0];
    // The last picture sent (one a frame at most, as its colours came) is what shows.
    let img = pics.last().expect("the minimap sent as a picture");
    // 8×16 px cells: a line 2 px tall, a character 1 px wide, after the lane's cell.
    assert_eq!(img.dimensions(), (u32::from(m.area.width) * 8, u32::from(m.area.height) * 16));
    // Clear where there is no code; at scale 3 (the default) each character its glyph
    // shrunk to 3×6 px (some of it lit), a line 6 px tall.
    let lit = |x: u32, y: u32| img.get_pixel(x, y)[3] > 0;
    let char_lit = |c: u32, line: u32| (0..3).any(|dx| (0..6).any(|dy| lit(8 + c * 3 + dx, line * 6 + dy)));
    assert!((0..6).all(|c| char_lit(c, 5)) && !char_lit(6, 5), "line 5: 6 characters");
    assert!((0..11).all(|c| char_lit(c, 50)) && !char_lit(11, 50), "line 50: 11 characters");
    assert!((0..6).any(|dy| (8..26).any(|x| !lit(x, 30 + dy))), "clear between strokes: the slider shows through");
    // The slider: cell backgrounds under the picture.
    let p = &crate::theme::P;
    let buf = t.backend().buffer();
    assert!(buf[(m.area.x + 3, m.area.y + 2)].symbol().starts_with('\u{10EEEE}'), "placeholder cells");
    assert_ne!(buf[(m.area.x + 3, m.area.y)].bg, p.mini_bg, "the slider's rows");
    assert_eq!(buf[(m.area.x + 3, m.area.y + m.area.height - 1)].bg, p.mini_bg);
    // Scrolled inside the stretch: cells change, the picture is not sent again.
    app.set_scroll(ScrollTarget::Editor(0), 3);
    assert!(frames(&mut app, &mut t).is_empty(), "scrolling sends no pixels");
    // An edit: the picture again, the one before deleted a frame later (in whichever
    // frame that is: highlighting may take a few on a slow machine).
    app.set_scroll(ScrollTarget::Editor(0), 0);
    key(&mut app, KeyCode::Char('Z'), KeyModifiers::NONE);
    let (mut sent, mut deleted) = (false, false);
    for _ in 0..10_000 {
        t.draw(|f| crate::ui::draw(&mut app, f)).unwrap();
        sent |= sent_pictures(&t).iter().any(|p| p.width() >= 40 && p.height() >= 100);
        deleted |= sent && t.backend().buffer().content.iter().any(|c| c.symbol().contains("a=d"));
        if deleted && !app.hl_pending() {
            break;
        }
    }
    assert!(sent, "the picture again");
    assert!(deleted, "the one before deleted");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn ghosttys_22_px_cells_keep_every_minimap_line_a_glyph_6_px_apart() {
    let root = repo("mini-ghostty");
    // 'l' over and over: a glyph with clear columns, never a full 3×6 block.
    let body: String = (0..200).map(|_| "llll llll\n".to_string()).collect();
    fs::write(root.join("g.rs"), body).unwrap();
    let mut app = App::new(root.clone(), None);
    app.media.kitty_cells_for_tests((8, 22));
    app.open_file(0, "g.rs", false);
    app.focus = Focus::Editor;
    let mut t = Terminal::new(TestBackend::new(140, 40)).unwrap();
    let img = frames(&mut app, &mut t).pop().expect("the minimap's picture");
    if crate::ui::minimap::glyphs(3).is_none() {
        return; // no font here: blocks by design
    }
    // Every line the same: 6 px apart, its glyph's pixels not all lit (no block).
    let row = |line: u32| (0..6).map(|dy| (8..20).map(|x| img.get_pixel(x, line * 6 + dy)[3]).collect::<Vec<_>>()).collect::<Vec<_>>();
    let first = row(0);
    for line in 1..60 {
        assert_eq!(row(line), first, "line {line}: the same as line 0, 6 px on");
    }
    assert!(first.iter().flatten().any(|&a| a == 0) && first.iter().flatten().any(|&a| a > 0), "a glyph, not a block");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn brackets_are_coloured_by_depth_and_a_stray_closer_stands_out() {
    let root = repo("brackets");
    fs::write(root.join("b.c"), "f(a[1]);\n)\n").unwrap();
    let mut app = App::new(root.clone(), None);
    app.toggles.minimap = false;
    app.open_file(0, "b.c", false);
    let mut t = Terminal::new(TestBackend::new(100, 20)).unwrap();
    screen(&mut app, &mut t);
    let (x, y) = cell_of(&t, "f(a[1]);", 0);
    let fg = |dx: u16, dy: u16| t.backend().buffer()[(x + dx, y + dy)].fg;
    let p = &crate::theme::P;
    assert_eq!([fg(1, 0), fg(3, 0), fg(5, 0), fg(6, 0)], [p.bracket_fg[0], p.bracket_fg[1], p.bracket_fg[1], p.bracket_fg[0]]);
    assert_eq!(fg(0, 1), p.bracket_bad);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_large_files_minimap_never_highlights_the_whole_file() {
    let root = repo("largefile");
    let n = crate::editor::LARGE_LINES + 10_000;
    fs::write(root.join("big.rs"), "fn f() { let x = 1; }\n".repeat(n)).unwrap();
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "big.rs", false);
    let mut t = Terminal::new(TestBackend::new(140, 40)).unwrap();
    for _ in 0..50 {
        t.draw(|f| crate::ui::draw(&mut app, f)).unwrap();
    }
    assert!(!app.hl_pending(), "nothing more to do once the view is coloured");
    let (b, _) = app.editor().unwrap();
    assert!(b.readonly.is_none() && b.lines.len() == n, "opened whole and editable");
    assert!(b.segs(10).is_some() && b.segs(n - 10).is_none(), "the view coloured, the far end left alone");
    cleanup(&mut app, &[&root]);
}

#[test]
fn minimap_git_lane_lights_only_the_dot_rows_of_changed_lines() {
    let root = repo("mini-lane");
    let body: String = (1..=200).map(|i| format!("let line_{i} = {i};\n")).collect();
    fs::write(root.join("f.rs"), &body).unwrap();
    let git = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(&root).args(args).status().unwrap().success());
    git(&["add", "f.rs"]);
    git(&["commit", "-qm", "f"]);
    let mut lines: Vec<String> = body.lines().map(String::from).collect();
    lines[49] = "let changed = 50;".into();
    lines.insert(120, "let added = 0;".into());
    lines.remove(171); // marked on the line above: index 170
    fs::write(root.join("f.rs"), lines.join("\n") + "\n").unwrap();
    let mut app = App::new(root.clone(), None);
    // The whole file in the minimap ("fill"): all three changes in view.
    app.settings.minimap.size = crate::ui::minimap::Size::Fill;
    app.open_file(0, "f.rs", false);
    wait(&mut app);
    app.update_qdiff();
    // 200 lines in 34 rows: about 6 lines a cell, 1.5 a dot row.
    let mut t = Terminal::new(TestBackend::new(120, 40)).unwrap();
    screen(&mut app, &mut t);
    let m = app.ui.minimaps[0];
    let p = &crate::theme::P;
    let changed = [(49, p.mini_modified), (120, p.mini_added), (170, p.mini_deleted)];
    let mut seen = 0;
    for row in 0..m.area.height {
        let mut dots = 0u32;
        let mut color = None;
        for (k, d) in [0x09, 0x12, 0x24, 0xc0].into_iter().enumerate() {
            let slot = m.mini.slot_rows(m.scroll, row, k);
            if let Some(&(_, c)) = changed.iter().find(|(l, _)| slot.contains(l)) {
                (dots, color) = (dots | d, Some(c));
            }
        }
        let lane = &t.backend().buffer()[(m.area.x, m.area.y + row)];
        match color {
            Some(c) => {
                seen += 1;
                assert_eq!((lane.symbol(), lane.fg), (char::from_u32(0x2800 + dots).unwrap().to_string().as_str(), c), "row {row}");
            }
            None => assert_eq!(lane.symbol(), " ", "row {row}"),
        }
    }
    assert_eq!(seen, 3);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_outline_button_lists_the_symbols_right_of_the_editors_and_a_click_jumps() {
    let root = repo("outline");
    let src = "struct S;\nimpl S {\n    fn one(&self) {\n        let x = 1;\n    }\n    fn two(&self) {}\n}\nfn free() {}\n";
    fs::write(root.join("src/lib.rs"), src).unwrap();
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "src/lib.rs", false);
    wait(&mut app);
    let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
    assert!(!screen(&mut app, &mut t).contains(" Outline "), "hidden until asked for");
    let full = app.ui.editor_area;
    let btn = app.ui.outline_btns[0];
    assert_eq!(btn.right(), app.ui.term_btns[0].x, "just before Toggle Terminal");
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), btn.x, btn.y);
    let s = screen(&mut app, &mut t);
    assert!(app.outline_open && s.contains(" Outline "), "{s}");
    let (ed, out) = (app.ui.editor_area, app.ui.outline);
    assert_eq!((ed.x, ed.right() + 1, out.right() + 1), (full.x, out.x, full.right()), "right of the editors, to the edge");
    // Nested as the breadcrumbs nest them.
    let rows: Vec<String> = (0..5).map(|i| (0..out.width).map(|x| t.backend().buffer()[(out.x + x, out.y + i)].symbol()).collect::<String>().trim_end().to_string()).collect();
    let ic = crate::theme::icons().symbols; // function, struct, class (impl), …
    let down = crate::theme::icons().chev_down;
    assert_eq!(rows, [format!("   {} S", ic[1]), format!(" {down} {} impl S", ic[2]), format!("     {} one", ic[0]), format!("     {} two", ic[0]), format!("   {} free", ic[0])]);
    assert_eq!(t.backend().buffer()[(out.x + 5, out.y + 2)].fg, crate::theme::P.symbol[0], "a function's icon in symbolIcon.functionForeground");
    // The symbol holding the cursor is lit; a click goes to another.
    let lit = |app: &App, t: &Terminal<TestBackend>, i: u16| t.backend().buffer()[(out.x + 2, out.y + i)].bg == crate::theme::P.list_inactive_bg && app.outline_cur == Some(i as usize);
    assert!(lit(&app, &t, 0), "the cursor is on line 1: struct S");
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), out.x + 8, out.y + 3);
    assert_eq!((app.editor().unwrap().1.view.cursor, app.focus), (editor::Pos::new(5, 7), Focus::Outline), "fn two: its name; the Outline keeps the keys");
    screen(&mut app, &mut t);
    assert_eq!((t.backend().buffer()[(out.x + 2, out.y + 3)].bg, app.outline_cur), (crate::theme::P.list_active_bg, Some(3)), "selected, focused");
    // Its left edge, dragged 6 columns left, makes it 6 wider.
    let (sash, w) = (app.ui.outline_sash, app.ui.outline.width + 2);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), sash.x, sash.y + 5);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), sash.x - 6, sash.y + 5);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), sash.x - 6, sash.y + 5);
    screen(&mut app, &mut t);
    assert_eq!((app.outline_w, app.ui.outline.width + 2), (Some(w + 6), w + 6));
    // The button (moved left with the narrower editors) hides it again.
    let btn = app.ui.outline_btns[0];
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), btn.x, btn.y);
    assert!(!screen(&mut app, &mut t).contains(" Outline "));
    assert_eq!(app.ui.editor_area, full);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn the_find_fields_select_whole_by_ctrl_a_or_double_click_to_copy_cut_or_replace() {
    let root = repo("find-sel");
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "src/main.rs", false);
    wait(&mut app);
    app.focus = Focus::Editor;
    let mut t = Terminal::new(TestBackend::new(110, 26)).unwrap();
    key(&mut app, KeyCode::Char('f'), KeyModifiers::CONTROL);
    typ(&mut app, "needle");
    key(&mut app, KeyCode::Char('a'), KeyModifiers::CONTROL);
    assert!(app.find.as_ref().unwrap().all, "focus {:?}", app.focus);
    key(&mut app, KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert_eq!(app.clip, "needle");
    assert!(app.find.as_ref().unwrap().all, "still selected after copying");
    screen(&mut app, &mut t);
    let q = app.ui.find_inputs[0].0;
    assert_eq!(t.backend().buffer()[(q.x + 2, q.y)].bg, crate::theme::P.selection, "shown selected");
    typ(&mut app, "pin");
    assert_eq!(app.find.as_ref().unwrap().query, "pin", "typing replaced it");
    // The Replace field: a double-click selects it, Ctrl+X cuts it.
    key(&mut app, KeyCode::Char('h'), KeyModifiers::CONTROL);
    typ(&mut app, "thread");
    screen(&mut app, &mut t);
    let r = app.ui.find_inputs[1].0;
    for kind in [MouseEventKind::Down(MouseButton::Left), MouseEventKind::Up(MouseButton::Left)].repeat(2) {
        mouse(&mut app, kind, r.x + 2, r.y);
    }
    key(&mut app, KeyCode::Char('x'), KeyModifiers::CONTROL);
    assert_eq!((app.clip.as_str(), app.find.as_ref().unwrap().replace.as_deref()), ("thread", Some("")));
    // A paste replaces a selected field.
    typ(&mut app, "abc");
    key(&mut app, KeyCode::Char('a'), KeyModifiers::CONTROL);
    app.on_paste("xyz");
    assert_eq!(app.find.as_ref().unwrap().replace.as_deref(), Some("xyz"));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_outline_folds_and_walks_by_keys_and_its_chevrons() {
    let root = repo("outline-keys");
    let src = "struct S;\nimpl S {\n    fn one(&self) {\n        let x = 1;\n    }\n    fn two(&self) {}\n}\nfn free() {}\n";
    fs::write(root.join("src/lib.rs"), src).unwrap();
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "src/lib.rs", false);
    wait(&mut app);
    let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
    app.run_command(Cmd::FocusOutline);
    screen(&mut app, &mut t);
    let names = |app: &App| app.ui.outline_items.iter().map(|it| it.path.clone()).collect::<Vec<_>>();
    let sel = |app: &App| app.outline_sel.clone().unwrap_or_default();
    assert_eq!((app.focus, sel(&app)), (Focus::Outline, "S".into()), "starts on the cursor's symbol");
    let k = |app: &mut App, t: &mut Terminal<TestBackend>, code| {
        key(app, code, KeyModifiers::NONE);
        screen(app, t);
    };
    k(&mut app, &mut t, KeyCode::Down);
    assert_eq!(sel(&app), "impl S");
    // ← folds it, → unfolds it, → again steps in, ← steps out.
    k(&mut app, &mut t, KeyCode::Left);
    assert_eq!(names(&app), ["S", "impl S", "free"]);
    assert!(!app.ui.outline_items[1].open);
    k(&mut app, &mut t, KeyCode::Right);
    assert_eq!(names(&app).len(), 5);
    k(&mut app, &mut t, KeyCode::Right);
    assert_eq!(sel(&app), "impl S/one");
    k(&mut app, &mut t, KeyCode::Left);
    assert_eq!(sel(&app), "impl S");
    // Space shows the symbol and keeps the keys; Enter goes there with them.
    k(&mut app, &mut t, KeyCode::End);
    k(&mut app, &mut t, KeyCode::Char(' '));
    assert_eq!((app.editor().unwrap().1.view.cursor.line, app.focus), (7, Focus::Outline));
    k(&mut app, &mut t, KeyCode::Up);
    k(&mut app, &mut t, KeyCode::Enter);
    assert_eq!((app.editor().unwrap().1.view.cursor.line, app.focus), (5, Focus::Editor));
    // A click on a chevron folds; the cursor inside lights the row it is folded into.
    let chev = app.ui.outline_chevs[0].0;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), chev.x, chev.y);
    screen(&mut app, &mut t);
    assert_eq!(names(&app), ["S", "impl S", "free"]);
    app.focus = Focus::Editor;
    screen(&mut app, &mut t);
    assert_eq!((app.outline_cur, sel(&app)), (Some(1), "impl S".into()), "fn two is inside the folded impl");
    // A double-click on a row gives the editor the keys.
    let r = app.ui.outline_rows[2].0;
    for kind in [MouseEventKind::Down(MouseButton::Left), MouseEventKind::Up(MouseButton::Left)].repeat(2) {
        mouse(&mut app, kind, r.x + 8, r.y);
    }
    assert_eq!((app.editor().unwrap().1.view.cursor.line, app.focus), (7, Focus::Editor));
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_long_query_scrolls_and_leaves_the_caret_a_blank_cell_before_the_toggles() {
    let root = repo("long-query");
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "src/main.rs", false);
    wait(&mut app);
    let mut t = Terminal::new(TestBackend::new(110, 20)).unwrap();
    let long = "a_very_long_search_query_that_runs_past_the_box_end_XYZ";
    // Search: the end of the query, then the caret on a blank cell, then the toggles.
    app.show_side(Side::SEARCH, true);
    typ(&mut app, long);
    screen(&mut app, &mut t);
    let caret = t.get_cursor_position().unwrap();
    let b = t.backend().buffer();
    assert_eq!((b[(caret.x - 3, caret.y)].symbol(), b[(caret.x - 1, caret.y)].symbol(), b[(caret.x, caret.y)].symbol()), ("X", "Z", " "));
    let toggle = app.ui.find_btns.iter().map(|(r, _)| r.x).min().unwrap();
    assert_eq!(toggle, caret.x + 1, "the toggles follow the caret's cell");
    // Find, with all three toggles on: the same, its text never under them.
    app.focus = Focus::Editor;
    key(&mut app, KeyCode::Char('f'), KeyModifiers::CONTROL);
    typ(&mut app, long);
    for c in ['c', 'w', 'r'] {
        key(&mut app, KeyCode::Char(c), KeyModifiers::ALT);
    }
    screen(&mut app, &mut t);
    let caret = t.get_cursor_position().unwrap();
    let b = t.backend().buffer();
    assert_eq!((b[(caret.x - 1, caret.y)].symbol(), b[(caret.x, caret.y)].symbol()), ("Z", " "));
    let q = app.ui.find_inputs[0].0;
    let rest: String = (caret.x + 1..q.right()).map(|x| b[(x, caret.y)].symbol()).collect();
    assert!(!rest.contains(|c: char| c.is_ascii_alphanumeric() || c == '_'), "only toggles after the caret: {rest:?}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_binarys_banner_chooses_between_readelf_and_hexdump() {
    if Command::new("readelf").arg("--version").output().is_err() || !Path::new("/bin/true").exists() {
        return; // no binutils here
    }
    let root = repo("elf-view");
    fs::copy("/bin/true", root.join("t.so")).unwrap();
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "t.so", false);
    wait(&mut app);
    let mut t = Terminal::new(TestBackend::new(170, 30)).unwrap();
    let s = screen(&mut app, &mut t);
    assert!(s.contains("# t.so: ELF") && s.contains(&crate::ui::kit::btn_text("readelf")) && s.contains(&crate::ui::kit::btn_text("hexdump")) && s.contains("ELF"), "{s}");
    let btn = |app: &App, hex: bool| {
        let how = if hex { crate::media::As::Hex } else { crate::media::As::Main };
        app.ui.view_btns.iter().find(|(_, h)| *h == how).map(|(r, _)| *r).unwrap()
    };
    let elf = |app: &App| match app.docs.get("file:t.so") { Some(Doc::Text(b)) => (b.shows == editor::Shows::Elf, b.shows == editor::Shows::Hex), _ => panic!() };
    let r = btn(&app, true);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), r.x + 1, r.y);
    assert_eq!(elf(&app), (false, true), "its bytes");
    assert!(screen(&mut app, &mut t).contains("00000000  7f 45 4c 46"));
    let r = btn(&app, false);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), r.x + 1, r.y);
    assert_eq!(elf(&app), (true, false), "readelf's report again");
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_moving_picture_in_a_markdown_preview_asks_for_its_next_frame_a_still_one_does_not() {
    use image::codecs::gif::GifEncoder;
    use image::{Delay, Frame, Rgba, RgbaImage};
    let root = repo("md-gif");
    let frame = |c: [u8; 4]| Frame::from_parts(RgbaImage::from_pixel(80, 40, Rgba(c)), 0, 0, Delay::from_numer_denom_ms(80, 1));
    let mut enc = GifEncoder::new(fs::File::create(root.join("moving.gif")).unwrap());
    enc.encode_frames([frame([255, 0, 0, 255]), frame([0, 0, 255, 255])]).unwrap();
    drop(enc);
    RgbaImage::from_pixel(80, 40, Rgba([0, 200, 0, 255])).save(root.join("still.png")).unwrap();
    let mut t = Terminal::new(TestBackend::new(120, 40)).unwrap();
    for (name, moves) in [("still.png", false), ("moving.gif", true)] {
        fs::write(root.join("README.md"), format!("# Pic\n\n![a]({name})\n")).unwrap();
        let mut app = App::new(root.clone(), None);
        app.open_file(0, "README.md", false);
        app.run_command(Cmd::MdPreview(false));
        let s = screen(&mut app, &mut t);
        assert!(s.contains('▀'), "{name}: drawn: {s}");
        assert_eq!(app.anim_due.is_some(), moves, "{name}");
        if moves {
            // Its cells show one of its frames whole (red or blue), not a blend.
            let b = t.backend().buffer();
            let frame = |c: Color| matches!(c, Color::Rgb(255, 0, 0) | Color::Rgb(0, 0, 255));
            let cells: Vec<_> = b.area.positions().filter(|&p| b[p].symbol() == "▀" && (frame(b[p].fg) || frame(b[p].bg))).collect();
            assert!(cells.len() > 20 && cells.iter().all(|&p| b[p].fg == b[cells[0]].fg && b[p].bg == b[cells[0]].fg), "one frame's colour");
        }
    }
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_logs_filter_box_moves_its_caret() {
    let root = repo("log-caret");
    fs::write(root.join("app.log"), "INFO one\nINFO two\n").unwrap();
    let mut app = App::new(root.clone(), None);
    let mut t = Terminal::new(TestBackend::new(120, 24)).unwrap();
    app.open_file(0, "app.log", false);
    (app.focus, app.side_visible) = (Focus::Editor, false);
    screen(&mut app, &mut t);
    let r = app.ui.md_btns.iter().find(|b| b.2).unwrap().0;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), r.x + 1, r.y);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), r.x + 1, r.y);
    for _ in 0..200 {
        crate::look::log::tick(&mut app);
        if screen(&mut app, &mut t).contains("Filter (/)") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    key(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
    caret_edit(&mut app);
    let s = screen(&mut app, &mut t);
    assert!(s.contains(" zyaxb "), "{s}");
    let _ = fs::remove_dir_all(&root);
}
