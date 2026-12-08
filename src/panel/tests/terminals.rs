use super::*;

#[test]
fn the_terminal_button_opens_a_shell_under_the_editors_and_its_top_edge_resizes_it() {
    let root = repo("terminal");
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "src/main.rs", false);
    wait(&mut app);
    let mut t = Terminal::new(TestBackend::new(110, 30)).unwrap();
    assert!(!screen(&mut app, &mut t).contains(" Terminal "), "hidden until asked for");
    let full = app.ui.editor_area;
    let btn = app.ui.term_btns[0];
    let split_down = app.ui.split_btns.iter().find(|b| b.2).unwrap().0;
    assert_eq!(btn.right(), split_down.x, "just before Split Editor Down (then Right)");
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), btn.x, btn.y);
    assert!(app.term_open && app.focus == Focus::Term);
    let s = screen(&mut app, &mut t);
    assert!(s.contains(" Terminal "), "{s}");
    let (ed, term) = (app.ui.editor_area, app.ui.term);
    assert_eq!((ed.x, ed.width, ed.bottom()), (full.x, full.width, app.ui.term_sash.y), "the editors above it");
    assert_eq!((term.x - 1, term.width + 2, term.bottom() + 1), (full.x, full.width, full.bottom()), "as wide as the editors");

    // Keys go to the shell, and its output is drawn.
    typ(&mut app, "echo hi-$((40+2))");
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !screen(&mut app, &mut t).contains("hi-42") {
        assert!(Instant::now() < deadline, "no output");
        app.term_pump();
        std::thread::sleep(Duration::from_millis(10));
    }

    // Its top edge, dragged up 4 rows, makes it 4 rows taller.
    let (sash, h) = (app.ui.term_sash, app.ui.term.height + 2);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), sash.x + 20, sash.y);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), sash.x + 20, sash.y - 4);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), sash.x + 20, sash.y - 4);
    screen(&mut app, &mut t);
    assert_eq!((app.term_h, app.ui.term.height + 2), (Some(h + 4), h + 4));
    // And down 6 rows, the pointer over the shell's text on the way: 6 shorter.
    let sash = app.ui.term_sash;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), sash.x + 20, sash.y);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), sash.x + 20, sash.y + 6);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), sash.x + 20, sash.y + 6);
    screen(&mut app, &mut t);
    assert_eq!((app.term_h, app.ui.term.height + 2), (Some(h - 2), h - 2), "dragged down");

    // Ctrl+` hides it with the shell still running; the button shows it again.
    key(&mut app, KeyCode::Char('`'), KeyModifiers::CONTROL);
    assert!(!app.term_open && !app.terms.is_empty() && app.focus == Focus::Editor);
    assert!(!screen(&mut app, &mut t).contains(" Terminal "));
    assert_eq!(app.ui.editor_area, full);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), btn.x, btn.y);
    let s = screen(&mut app, &mut t);
    assert!(s.contains("hi-42"), "the same shell: {s}");

    // The shell exiting closes the panel.
    typ(&mut app, "exit");
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    while !app.terms.is_empty() {
        assert!(Instant::now() < deadline, "the shell exited");
        app.term_pump();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!app.term_open && app.focus == Focus::Editor);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_drag_in_the_terminal_selects_and_copies_its_text_and_a_double_click_a_word() {
    let root = repo("term-select");
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "src/main.rs", false);
    wait(&mut app);
    let mut t = Terminal::new(TestBackend::new(110, 30)).unwrap();
    screen(&mut app, &mut t);
    app.toggle_terminal();
    screen(&mut app, &mut t);
    typ(&mut app, "clear; echo hello wide-world");
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    let deadline = Instant::now() + Duration::from_secs(10);
    let row = loop {
        app.term_pump();
        let s = screen(&mut app, &mut t);
        let tx = app.ui.term.x as usize;
        if let Some(y) = s.lines().position(|l| l.chars().skip(tx).collect::<String>().starts_with("hello wide-world")) {
            break y as u16;
        }
        assert!(Instant::now() < deadline, "no output: {s}");
        std::thread::sleep(Duration::from_millis(10));
    };
    let x = app.ui.term.x;
    // Drag over "hello": copied on release, drawn selected.
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x, row);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), x + 4, row);
    screen(&mut app, &mut t);
    assert_eq!(t.backend().buffer()[(x + 2, row)].bg, crate::theme::P.selection);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), x + 4, row);
    assert_eq!((app.clip.as_str(), app.focus), ("hello", Focus::Term));
    // A click (no drag) selects nothing; a double-click takes the word under it.
    std::thread::sleep(DOUBLE_CLICK);
    for kind in [MouseEventKind::Down(MouseButton::Left), MouseEventKind::Up(MouseButton::Left)].repeat(2) {
        mouse(&mut app, kind, x + 9, row);
    }
    assert_eq!(app.clip, "wide-world");
    // Ctrl+C with a selection copies it; without one it goes to the shell as ^C.
    app.clip.clear();
    key(&mut app, KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert_eq!(app.clip, "wide-world");
    assert!(app.term().unwrap().selected().is_none(), "and the selection goes");
    app.hide_terminal();
    app.terms.clear();
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_program_that_asks_for_the_mouse_gets_the_terminals_clicks() {
    let root = repo("term-mouse");
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "src/main.rs", false);
    wait(&mut app);
    let mut t = Terminal::new(TestBackend::new(110, 30)).unwrap();
    screen(&mut app, &mut t);
    app.toggle_terminal();
    screen(&mut app, &mut t);
    // SGR mouse mode on, then cat: the terminal echoes what the click sends as ^[[<…
    typ(&mut app, "printf '\\033[?1000h\\033[?1006h'; cat");
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !app.term().unwrap().wants_mouse() {
        assert!(Instant::now() < deadline, "mouse mode never came on");
        app.term_pump();
        std::thread::sleep(Duration::from_millis(10));
    }
    let a = app.ui.term;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), a.x + 9, a.y + 4);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), a.x + 9, a.y + 4);
    while !screen(&mut app, &mut t).contains("^[[<0;10;5M^[[<0;10;5m") {
        assert!(Instant::now() < deadline, "the press and release reach the program");
        app.term_pump();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(app.term().unwrap().selected().is_none(), "the program's click, not a selection");
    app.hide_terminal();
    app.terms.clear();
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn quitting_waits_on_a_program_in_the_terminal_and_a_reload_keeps_it_running() {
    let root = repo("term-busy");
    let mut app = App::new(root.clone(), None);
    let mut t = Terminal::new(TestBackend::new(110, 30)).unwrap();
    screen(&mut app, &mut t);
    app.toggle_terminal();
    screen(&mut app, &mut t);
    let deadline = Instant::now() + Duration::from_secs(10);
    // Busy: until the forked shell has become sleep.
    let settle = |app: &mut App, busy: bool| {
        while app.term().unwrap().running().is_some_and(|p| p == "sleep") != busy || !busy && app.term().unwrap().running().is_some() {
            assert!(Instant::now() < deadline, "running: {busy}");
            app.term_pump();
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    typ(&mut app, "sleep 30");
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    settle(&mut app, true);
    while app.gitui.writes() > 0 {
        assert!(Instant::now() < deadline, "startup's git writes finish");
        app.drain();
        std::thread::sleep(Duration::from_millis(10));
    }
    // Quit asks; Cancel keeps everything.
    app.request_quit();
    let text = app.prompt.as_ref().map(|p| p.text.join(" ")).unwrap_or_default();
    assert!(text.contains("sleep is still running"), "{text}");
    app.run_prompt(PromptAction::Cancel);
    assert!(!app.quit && !app.terms.is_empty());
    // A new termcode installed meanwhile does not wait: the program goes on across the
    // reload (its terminal is handed over).
    let exe = root.join("exe");
    fs::write(&exe, "x").unwrap();
    app.upgrade_tick(Some(exe.clone()));
    app.upgrade_tick(Some(exe.clone()));
    assert!(app.reload && app.quit, "{}", app.msg);
    (app.reload, app.quit) = (false, false);
    // Interrupted: the shell idles.
    app.focus = Focus::Term;
    key(&mut app, KeyCode::Char('c'), KeyModifiers::CONTROL);
    settle(&mut app, false);
    app.request_quit();
    assert!(app.quit && app.prompt.is_none(), "an idle shell: no question");
    app.terms.clear();
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn terminals_open_as_tabs_switch_close_and_find_in_the_scrollback() {
    let root = repo("term-tabs");
    let mut app = App::new(root.clone(), None);
    let mut t = Terminal::new(TestBackend::new(110, 30)).unwrap();
    screen(&mut app, &mut t);
    let deadline = Instant::now() + Duration::from_secs(20);
    let until = |app: &mut App, t: &mut Terminal<TestBackend>, what: &str| {
        while !screen(app, t).contains(what) {
            assert!(Instant::now() < deadline, "no {what}");
            app.term_pump();
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    app.toggle_terminal();
    screen(&mut app, &mut t);
    // Many lines: most scroll into the scrollback, with a marker far up.
    // (printf: the command line itself never holds the word sought.)
    typ(&mut app, "printf 'ne%sle-1\\n' ed; seq 1 300; printf 'ne%sle-2\\n' ed; echo done-$((6*7))");
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    until(&mut app, &mut t, "done-42");
    // The + on the border: a second shell, shown; both get a tab.
    let plus = app.ui.term_new;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), plus.x + 1, plus.y);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), plus.x + 1, plus.y);
    assert_eq!((app.terms.len(), app.term_at), (2, 1));
    let s = screen(&mut app, &mut t);
    assert!(s.contains(" 1: ") && s.contains(" 2: ") && !s.contains("done-42"), "{s}");
    // Ctrl+PgUp: back to the first; a click on tab 2 and back again.
    key(&mut app, KeyCode::PageUp, KeyModifiers::CONTROL);
    assert_eq!(app.term_at, 0);
    screen(&mut app, &mut t);
    let tab2 = app.ui.term_tabs[1].0;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), tab2.x + 1, tab2.y);
    assert_eq!(app.term_at, 1);
    key(&mut app, KeyCode::PageDown, KeyModifiers::CONTROL);
    assert_eq!(app.term_at, 0);
    // Ctrl+F: find, from the newest match up (Enter), wrapping round.
    key(&mut app, KeyCode::Char('f'), KeyModifiers::CONTROL);
    assert!(app.term_find.is_some());
    typ(&mut app, "needle");
    let f = app.term_find.as_ref().unwrap();
    assert_eq!(f.count, (2, 2), "the newest of the two: {:?}", app.terms[0].lines().iter().filter(|l| l.contains("needle") || l.contains("ne%s")).collect::<Vec<_>>());
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(app.term_find.as_ref().unwrap().count.0, 1);
    let s = screen(&mut app, &mut t);
    assert!(s.contains("needle-1") && s.contains("1 of 2") && !s.contains("done-42"), "scrolled back to it: {s}");
    assert_eq!(app.term().unwrap().selected().as_deref(), Some("needle"));
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(app.term_find.as_ref().unwrap().count.0, 2, "wraps round");
    typ(&mut app, "zzz");
    assert!(screen(&mut app, &mut t).contains("No results"));
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.term_find.is_none() && screen(&mut app, &mut t).contains("done-42"), "back at the bottom");
    // × closes the shown one; the other stays.
    let x = app.ui.term_kill;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x.x + 1, x.y);
    assert_eq!((app.terms.len(), app.term_at, app.term_open), (1, 0, true));
    app.terms.clear();
    fs::remove_dir_all(&root).unwrap();
}
