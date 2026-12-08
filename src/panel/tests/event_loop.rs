use super::*;
use crate::panel::event_loop::{
    finish, log_panic, on_term, panic_restores, restore_seq, setup_on, take_crash, wait_input,
    Gate, Input, FRAME, SIGNALED,
};

#[test]
fn a_wheel_that_cannot_scroll_asks_for_no_redraw() {
    let root = repo("wheel");
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "src/main.rs", false); // 3 lines
    let mut t = Terminal::new(TestBackend::new(100, 20)).unwrap();
    t.draw(|f| crate::ui::draw(&mut app, f)).unwrap();
    let tx = app.ui.groups[0].text;
    let wheel = |app: &mut App, kind, x, y| app.on_mouse(MouseEvent { kind, column: x, row: y, modifiers: KeyModifiers::NONE });
    assert!(!wheel(&mut app, MouseEventKind::ScrollUp, tx.x + 2, tx.y), "editor already at the top");
    assert!(wheel(&mut app, MouseEventKind::ScrollDown, tx.x + 2, tx.y));
    assert!(!wheel(&mut app, MouseEventKind::ScrollDown, tx.x + 2, tx.y), "editor at its last line");
    let sl = app.ui.side_list;
    assert!(!wheel(&mut app, MouseEventKind::ScrollDown, sl.x + 1, sl.y), "a short list cannot scroll");
    cleanup(&mut app, &[&root]);
}

#[test]
fn only_the_event_loops_panic_restores_the_terminal() {
    let main = std::thread::current().id();
    assert!(panic_restores(main));
    assert!(!std::thread::spawn(move || panic_restores(main)).join().unwrap(), "a job thread leaves the terminal and the gate alone");
    let d = std::env::temp_dir().join(format!("termcode-panic-{}", std::process::id()));
    log_panic(&d, "thread 'git' panicked at x.rs:1:1:\nboom");
    log_panic(&d, "thread 'nav' panicked at y.rs:2:2:\nagain");
    let log = fs::read_to_string(d.join("panic.log")).unwrap();
    assert!(log.contains("boom") && log.contains("again"), "{log}");
    assert!(log.contains(&format!(" termcode {}: thread 'git'", env!("CARGO_PKG_VERSION"))), "dated and versioned: {log}");
    // The report carries the newest one; the next start says so once.
    assert_eq!(last_error(&d).as_deref(), Some(&*format!("{} / again", log.lines().nth(2).unwrap())));
    assert!(take_crash(&d) && !take_crash(&d), "said once");
    assert!(!d.join("panic.log").exists() && last_error(&d).is_some_and(|e| e.ends_with("again")), "kept for the report");
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn output_after_restore_is_dropped() {
    static OFF: AtomicBool = AtomicBool::new(false);
    let mut out = io::BufWriter::new(Gate { w: Vec::new(), off: &OFF });
    out.write_all(b"frame").unwrap();
    out.flush().unwrap();
    out.write_all(b" half a frame").unwrap(); // a panic cut this frame short
    OFF.store(true, Ordering::SeqCst); // restore() ran
    out.flush().unwrap(); // the buffer being dropped
    assert_eq!(out.get_ref().w, b"frame");
}

/// herdr closes a pane with HUP: the loop ends, and the exit path writes the
/// session next to the backups. (The handler is called as the signal would.)
#[test]
fn hup_ends_the_loop_and_saves_the_session() {
    let root = repo("hup");
    let state = std::env::temp_dir().join(format!("termcode-hup-state-{}", std::process::id()));
    let mut app = App::new(root.clone(), Some(state.join("layout.json")));
    app.session.file = Some(crate::session::path(&state, &root));
    app.open_file(0, "README.md", false);
    app.focus = Focus::Editor;
    typ(&mut app, "x"); // unsaved: a backup too
    let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
    on_term(libc::SIGHUP);
    let r = app.event_loop(&mut t);
    SIGNALED.store(false, Ordering::SeqCst);
    r.unwrap();
    finish(&mut app);
    let saved = fs::read_to_string(app.session.file.as_ref().unwrap()).unwrap();
    assert!(saved.contains("\"file:README.md\""), "{saved}");
    assert!(fs::read_dir(state.join("backup")).unwrap().count() > 0, "and the hot-exit backup");
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
    fs::remove_dir_all(&state).unwrap();
}

#[test]
fn input_wait_tells_idle_ready_and_a_closed_terminal_apart() {
    let (mut master, mut slave) = (0, 0);
    // SAFETY: valid out pointers; the name, termios and winsize arguments may be null.
    let opened = unsafe { libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) };
    assert_eq!(opened, 0);
    // SAFETY: both descriptors are open. A child forked by another test must not inherit them.
    unsafe {
        libc::fcntl(master, libc::F_SETFD, libc::FD_CLOEXEC);
        libc::fcntl(slave, libc::F_SETFD, libc::FD_CLOEXEC);
    }
    let start = Instant::now();
    assert_eq!(wait_input(slave, Duration::from_millis(30)), Input::Idle);
    assert!(start.elapsed() >= Duration::from_millis(25), "it waited");
    // SAFETY: both are open descriptors from openpty and the buffer is 2 bytes.
    unsafe { assert_eq!(libc::write(master, b"x\n".as_ptr().cast(), 2), 2) };
    assert_eq!(wait_input(slave, Duration::from_secs(1)), Input::Ready);
    // SAFETY: each descriptor is closed once.
    unsafe { libc::close(master) };
    let deadline = Instant::now() + Duration::from_secs(5);
    while wait_input(slave, Duration::from_millis(20)) != Input::Gone {
        assert!(Instant::now() < deadline, "the other end closed");
    }
    unsafe { libc::close(slave) };
}

/// A write failing after raw mode is on still hands the shell a cooked terminal.
#[test]
fn a_failed_setup_restores_the_terminal() {
    static RAW: AtomicBool = AtomicBool::new(false);
    fn raw() -> io::Result<()> {
        RAW.store(true, Ordering::SeqCst);
        Ok(())
    }
    fn cooked() -> io::Result<()> {
        RAW.store(false, Ordering::SeqCst);
        Ok(())
    }
    /// Fails its first write (the alt-screen switch), then takes the rest.
    struct FailOnce(Vec<u8>, bool);
    impl Write for FailOnce {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            if !self.1 {
                self.1 = true;
                return Err(io::Error::other("EIO"));
            }
            self.0.extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut w = FailOnce(Vec::new(), false);
    assert!(setup_on(&mut w, raw, cooked).is_err());
    assert!(!RAW.load(Ordering::SeqCst), "raw mode undone");
    let s = String::from_utf8(w.0).unwrap();
    assert!(s.contains("\x1b[?1049l") && s.contains("\x1b[?1000l") && s.contains("\x1b[?25h"), "{s:?}");
    let mut ok = Vec::new();
    setup_on(&mut ok, raw, cooked).unwrap();
    assert!(RAW.load(Ordering::SeqCst) && String::from_utf8(ok).unwrap().contains("\x1b[?1049h"));
}

/// Quitting in place hands the shell its terminal back: every mode `setup` set is undone.
#[test]
fn quit_restores_the_terminal() {
    let mut v = Vec::new();
    restore_seq(&mut v).unwrap();
    let s = String::from_utf8(v).unwrap();
    for (seq, what) in [
        ("\x1b[<1u", "keyboard enhancement popped"),
        ("\x1b[?2004l", "bracketed paste off"),
        ("\x1b[?1004l", "focus events off"),
        ("\x1b[?1000l", "mouse capture off"),
        ("\x1b[?1006l", "SGR mouse off"),
        ("\x1b[?1049l", "main screen back"),
        ("\x1b[?25h", "cursor shown"),
    ] {
        assert!(s.contains(seq), "{what}: {s:?}");
    }
}

/// The sweep on a real tree, read only:
/// `TERMCODE_BIG_TREE=<kernel tree> cargo test -- --ignored --nocapture sticky_sweep`
/// expands arch, arch/sh, arch/sh/boards and scrolls one row at a time to past arch.
#[test]
#[ignore]
fn sticky_sweep_on_a_big_tree() {
    let Some(root) = std::env::var_os("TERMCODE_BIG_TREE").map(PathBuf::from) else { return };
    let mut app = App::new(root.canonicalize().unwrap(), None);
    for p in ["arch", "arch/sh", "arch/sh/boards"] {
        let i = at(&app, p);
        app.toggle(i);
    }
    let mut t = Terminal::new(TestBackend::new(120, 40)).unwrap();
    let arch = at(&app, "arch");
    let end = (arch + 1..app.tree.len()).find(|&j| app.tree[j].depth == 0).unwrap();
    let mut bad = Vec::new();
    for cap in [1, 3] {
        app.settings.sticky_max = cap;
        for off in arch..end + 3 {
            app.off[0] = off;
            screen(&mut app, &mut t);
            let depth = |j: usize| app.tree.get(j).map(|n| n.depth);
            let pinned: Vec<&str> = app.ui.sticky.iter().map(|&a| app.tree[a].path.as_str()).collect();
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if cap == 1 {
                    assert_breadcrumb_holds(&app, off, "")
                } else {
                    assert_sticky_holds(&depth, &app.ui.sticky, off, cap, app.sticky_sep(), "")
                }
            }));
            if r.is_err() {
                bad.push(format!("cap {cap}: top {} | pinned {pinned:?} | first visible {}", app.tree[off].path, app.tree.get(off + pinned.len()).map_or("-", |n| n.path.as_str())));
            }
        }
    }
    eprintln!("{} rows swept twice, {} wrong:\n{}", end + 3 - arch, bad.len(), bad.join("\n"));
    assert!(bad.is_empty());
    // The default row deep in boards reads its full path.
    app.settings.sticky_max = 1;
    app.off[0] = at(&app, "arch/sh/boards") + 5;
    screen(&mut app, &mut t);
    let row = side_line(&t, &app, app.ui.side_list.y);
    eprintln!("sticky row: {}", row.trim_end());
    assert!(row.contains("arch › sh › boards"), "{row}");
}

/// Frame time over big lists, sticky scroll on and off. Read only:
/// `TERMCODE_BIG_TREE=<kernel tree> cargo test --release -- --ignored --nocapture frame_time`
/// expands its drivers/ in full; Search gets 5000 synthetic hits.
#[test]
#[ignore]
fn frame_time_with_big_lists() {
    let Some(root) = std::env::var_os("TERMCODE_BIG_TREE").map(PathBuf::from) else { return };
    let mut app = App::new(root.canonicalize().unwrap(), None);
    let d = at(&app, "drivers");
    app.toggle(d);
    let mut j = d + 1;
    while j < app.tree.len() && app.tree[j].depth > app.tree[d].depth {
        if app.tree[j].dir && !app.tree[j].open {
            app.toggle(j);
        }
        j += 1;
    }
    let mut t = Terminal::new(TestBackend::new(200, 60)).unwrap();
    let mut frame = |app: &mut App, label: &str| {
        for on in [true, false] {
            app.settings.sticky = on;
            t.draw(|f| crate::ui::draw(app, f)).unwrap();
            let start = Instant::now();
            for _ in 0..40 {
                t.draw(|f| crate::ui::draw(app, f)).unwrap();
            }
            eprintln!("{label}, sticky {}: {:?}/frame", if on { "on " } else { "off" }, start.elapsed() / 40);
        }
        // As a frame does it: the rows are built for drawing anyway.
        let (search, off) = (app.search_rows(), app.off[app.side.idx()]);
        app.tree_parents.get_mut().clear(); // as after a tree change
        let start = Instant::now();
        std::hint::black_box(app.pinned(off, 1, &search, &[]));
        let first = start.elapsed();
        let start = Instant::now();
        for _ in 0..200 {
            std::hint::black_box(app.pinned(off, 1, &search, &[]));
        }
        eprintln!("{label}, the sticky rows alone: {:?} (first call after a tree change {first:?})", start.elapsed() / 200);
    };
    // Deep at the end of drivers/: the farthest walk back to the drivers row.
    app.off[0] = j.saturating_sub(5);
    let label = format!("Explorer, {} rows, off {}", app.tree.len(), app.off[0]);
    frame(&mut app, &label);
    app.search.hits = (0..5000).map(|i| SearchHit { path: "big.c".into(), line: i + 1, col: 1, text: format!("needle {i}") }).collect();
    (app.side, app.search.query, app.off[1]) = (Side::SEARCH, "needle".into(), 4990);
    frame(&mut app, "Search, 1 file x 5000 hits, off 4990");
    app.search.hits = (0..5000).map(|i| SearchHit { path: format!("dir/f{:03}.c", i / 10), line: i + 1, col: 1, text: format!("needle {i}") }).collect();
    app.off[1] = 5400;
    frame(&mut app, "Search, 500 files x 10 hits, off 5400");
}

// ---- event batching: coalescing, hover keys, the frame cap, async status --------

fn mev(kind: MouseEventKind, x: u16, y: u16) -> Event {
    Event::Mouse(MouseEvent { kind, column: x, row: y, modifiers: KeyModifiers::NONE })
}

fn many_files(tag: &str, n: usize) -> PathBuf {
    let root = repo(tag);
    for i in 0..n {
        fs::write(root.join(format!("f{i:03}.txt")), "x\n").unwrap();
    }
    root
}

/// Wheel ticks batch before one frame; the click that ends the batch runs after that
/// frame (hit-testing what was drawn), the key after it, and nothing is lost.
#[test]
fn coalescing_batches_wheel_and_keeps_clicks_and_keys_in_order() {
    let root = many_files("coalesce", 80);
    let mut app = App::new(root.clone(), None);
    let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
    let mut dirty = true;
    app.step(&mut t, &mut dirty, |_| Ok(None)).unwrap();
    let l = app.ui.side_list;
    let wheel = mev(MouseEventKind::ScrollDown, l.x + 2, l.y + 2);
    let click = mev(MouseEventKind::Down(MouseButton::Left), l.x + 2, l.y + 1);
    let key = Event::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    let mut q: std::collections::VecDeque<Event> = [wheel.clone(), wheel.clone(), wheel.clone(), click, key, wheel].into();
    app.step(&mut t, &mut dirty, |_| Ok(q.pop_front())).unwrap();
    assert_eq!(app.off[0], 9, "three ticks in one batch");
    assert!(app.pending_ev.is_some() && q.len() == 2, "the click waits for the frame; the rest stays queued");
    assert_eq!(app.sel[0], 0);
    let drawn = app.last_draw;
    let mut calls = 0;
    let wait = app
        .step(&mut t, &mut dirty, |_| {
            calls += 1;
            Ok(None)
        })
        .unwrap();
    assert!(app.last_draw > drawn && calls == 0, "drawn first, then the held click, without waiting");
    assert_eq!(app.sel[0], 10, "the click hit row 1 of the scrolled list");
    assert!(wait > Duration::ZERO);
    app.step(&mut t, &mut dirty, |_| Ok(q.pop_front())).unwrap();
    assert_eq!(app.sel[0], 11, "then the key");
    app.step(&mut t, &mut dirty, |_| Ok(q.pop_front())).unwrap();
    assert!(q.is_empty() && app.off[0] > 9, "and the last tick");
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

/// Tab drags through the real loop: pointer motion mixed in batches, drags never
/// coalesced, and a press that ends a batch still drops a drag whose release was lost.
#[test]
fn tab_drags_survive_the_batching_loop_and_a_held_press_drops_a_stale_one() {
    let root = repo("tabstep");
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "src/main.rs", false);
    app.open_file(0, "README.md", false);
    wait(&mut app);
    let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
    let mut dirty = true;
    let run = |app: &mut App, t: &mut Terminal<TestBackend>, dirty: &mut bool, evs: Vec<Event>| {
        let mut q: std::collections::VecDeque<Event> = evs.into();
        while !q.is_empty() || app.pending_ev.is_some() {
            app.step(t, dirty, |_| Ok(q.pop_front())).unwrap();
        }
        app.step(t, dirty, |_| Ok(None)).unwrap();
    };
    run(&mut app, &mut t, &mut dirty, vec![]);
    let (tab, a) = (app.ui.groups[0].tabs[1].0, app.ui.groups[0].area);
    let (rx, ry) = (a.right() - 2, a.y + 5);
    let moved = |x, y| mev(MouseEventKind::Moved, x, y);
    let lmb = |k: fn(MouseButton) -> MouseEventKind, x, y| mev(k(MouseButton::Left), x, y);
    // Motion, press, drags with motion between them, release: a split right.
    let evs = vec![moved(tab.x, tab.y), moved(tab.x + 1, tab.y), lmb(MouseEventKind::Down, tab.x + 1, tab.y), lmb(MouseEventKind::Drag, tab.x + 9, ry), moved(rx, ry), lmb(MouseEventKind::Drag, rx, ry), lmb(MouseEventKind::Up, rx, ry)];
    run(&mut app, &mut t, &mut dirty, evs);
    assert_eq!(tab_names(&app), vec![vec!["main.rs".to_string()], vec!["README.md".to_string()]]);
    // A drag whose release was lost, motion, then a press on the title bar inside that
    // motion batch (held for the frame): the next drag splits nothing.
    // README.md (group 1) towards group 0's left side would split there.
    let tab = app.ui.groups[1].tabs[0].0;
    let a = app.ui.groups[0].area;
    let evs = vec![lmb(MouseEventKind::Down, tab.x + 1, tab.y), lmb(MouseEventKind::Drag, a.x + 2, a.y + 5), moved(a.x + 3, a.y + 5), moved(a.x + 4, a.y + 5), lmb(MouseEventKind::Down, a.x + 5, 0), lmb(MouseEventKind::Drag, a.x + 2, a.y + 6), lmb(MouseEventKind::Up, a.x + 2, a.y + 6)];
    run(&mut app, &mut t, &mut dirty, evs);
    assert_eq!(tab_names(&app), vec![vec!["main.rs".to_string()], vec!["README.md".to_string()]], "no split left from the stale drag");
    assert!(app.drop.is_none() && matches!(app.drag, Drag::None));
    fs::remove_dir_all(&root).unwrap();
}

/// Plain motion asks for a frame only when what is drawn under the pointer changes.
#[test]
fn motion_redraws_only_when_the_hover_target_changes() {
    let root = many_files("hoverkey", 10);
    let mut app = App::new(root.clone(), None);
    let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
    app.open_file(0, "f001.txt", false);
    app.open_file(0, "f002.txt", false);
    screen(&mut app, &mut t);
    let (l, text, tab) = (app.ui.side_list, app.ui.groups[0].text, app.ui.groups[0].tabs[0].0);
    let mv = |app: &mut App, x: u16, y: u16| app.on_mouse(MouseEvent { kind: MouseEventKind::Moved, column: x, row: y, modifiers: KeyModifiers::NONE });
    assert!(mv(&mut app, l.x + 1, l.y), "into a row");
    assert!(!mv(&mut app, l.x + 6, l.y), "along the same row");
    assert!(mv(&mut app, l.x + 1, l.y + 1), "the next row");
    assert!(mv(&mut app, text.x + 4, text.y + 2), "off the list");
    assert!(!mv(&mut app, text.x + 9, text.y + 3), "over plain text: nothing changes");
    assert!(mv(&mut app, tab.x + 1, tab.y), "onto a tab");
    assert!(!mv(&mut app, tab.x + 2, tab.y), "within it");
    let moves: usize = (0..200).map(|k| usize::from(mv(&mut app, l.x + (k % 20) as u16, l.y + (k / 50) as u16))).sum();
    assert_eq!(moves, 4, "200 moves over 4 rows (from the tab): one frame per row entered");
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

/// The 16 ms cap holds wheel frames, never keys: a key ends the wait at once and runs
/// on the next turn without waiting; a key on its own is handled when it arrives.
#[test]
fn the_frame_cap_never_delays_keys() {
    let root = many_files("cap", 40);
    let mut app = App::new(root.clone(), None);
    let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
    let mut dirty = true;
    app.step(&mut t, &mut dirty, |_| Ok(None)).unwrap();
    let l = app.ui.side_list;
    let key = Event::Key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    // Right after a frame: the tick may wait up to 16 ms for more, but the key ends it.
    let mut q: std::collections::VecDeque<Event> = [mev(MouseEventKind::ScrollDown, l.x + 2, l.y), key.clone()].into();
    let mut asked = Vec::new();
    let ret = app
        .step(&mut t, &mut dirty, |w| {
            asked.push(w);
            Ok(q.pop_front())
        })
        .unwrap();
    assert!(asked.len() == 2 && asked[1] <= FRAME, "the batch waited at most a frame for more: {asked:?}");
    assert_eq!(ret, Duration::ZERO, "the next turn runs at once");
    let sel = app.sel[0];
    app.step(&mut t, &mut dirty, |_| panic!("the held key must not wait for input")).unwrap();
    assert_eq!(app.sel[0], sel + 1);
    // A key alone, right after a frame: handled when it arrives, no batch, no cap.
    let mut calls = 0;
    let mut one = Some(key);
    app.step(&mut t, &mut dirty, |_| {
        calls += 1;
        Ok(one.take())
    })
    .unwrap();
    assert_eq!((calls, app.sel[0]), (1, sel + 2));
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

/// git status runs as a job: the old status shows (never cleared) until the new one
/// lands; it is right after a stage and a discard; focus flicker runs one refresh;
/// and once it all settles the loop goes idle (no busy wake-ups).
#[test]
fn status_refreshes_in_the_background_and_the_loop_goes_idle() {
    let root = repo("asyncstatus");
    fs::write(root.join("README.md"), "changed\n").unwrap();
    fs::write(root.join("junk.txt"), "x\n").unwrap();
    let mut app = App::new(root.clone(), None);
    assert_eq!(app.scm_files.len(), 2, "startup reads it at once");
    let i = app.scm_files.iter().position(|f| f.path == "README.md").unwrap();
    let rows = app.scm_files.len();
    app.scm_action(ScmAct::Stage(i));
    assert!(app.gitui.write_since.is_some() && app.scm_files.len() == rows, "queued: the old rows stay");
    wait(&mut app);
    assert!(app.status_since.is_none() && app.scm_files.iter().any(|f| f.path == "README.md" && f.section == Section::Staged));
    let j = app.scm_files.iter().position(|f| f.path == "junk.txt").unwrap();
    app.scm_action(ScmAct::Discard(j));
    app.prompt.as_mut().unwrap().sel = 0;
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    wait(&mut app);
    assert!(!app.scm_files.iter().any(|f| f.path == "junk.txt"), "{:?}", app.scm_files);
    // Three FocusGained in a row: one refresh, after the debounce.
    let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
    let mut dirty = true;
    let mut q: std::collections::VecDeque<Event> = [Event::FocusGained, Event::FocusGained, Event::FocusGained].into();
    for _ in 0..3 {
        app.step(&mut t, &mut dirty, |_| Ok(q.pop_front())).unwrap();
    }
    let due = app.refresh_due.expect("debounced");
    assert!(app.status_since.is_none(), "not yet");
    // Then idle: no timer left, no job, the loop asks for its long wait.
    let start = Instant::now();
    loop {
        let w = app
            .step(&mut t, &mut dirty, |w| {
                std::thread::sleep(w.min(Duration::from_millis(20)));
                Ok(None)
            })
            .unwrap();
        if Instant::now() > due && w >= Duration::from_secs(1) {
            assert!(!dirty && app.refresh_due.is_none() && app.loading.is_empty());
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(5), "never went idle");
    }
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_new_install_reloads_once_it_holds_still_and_nothing_is_unsaved() {
    assert_eq!(replaced(Path::new("/x/termcode (deleted)")), Some(PathBuf::from("/x/termcode")));
    assert_eq!(replaced(Path::new("/x/termcode")), None, "still the installed one");
    let root = repo("upgrade");
    let bin = root.join("termcode-new");
    fs::write(&bin, "v2").unwrap();
    let mut app = App::new(root.clone(), None);
    wait_idle(&mut app); // its first git job done
    app.upgrade_tick(Some(bin.clone()));
    assert!(!app.quit, "just written: maybe still being copied");
    app.upgrade_tick(Some(bin.clone()));
    assert!(app.quit && app.reload, "held still, nothing unsaved: reload");
    // Unsaved edits: told once, no reload; the manual command refuses too.
    let mut app = App::new(root.clone(), None);
    wait_idle(&mut app);
    app.open_file(0, "README.md", false);
    app.focus = Focus::Editor;
    typ(&mut app, "x");
    app.upgrade_tick(Some(bin.clone()));
    app.upgrade_tick(Some(bin.clone()));
    assert!(!app.quit && app.msg.contains("reloads once every file is saved"));
    app.msg.clear();
    app.upgrade_tick(Some(bin.clone()));
    assert!(app.msg.is_empty(), "said once");
    app.run_command(Cmd::ReloadWindow);
    assert!(!app.quit && app.msg.contains("save the unsaved files first"));
    key(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);
    app.upgrade_tick(Some(bin.clone()));
    assert!(app.quit && app.reload, "saved: it goes");
    wait_idle(&mut app);
    let _ = fs::remove_dir_all(&root);
}
