use super::*;

#[test]
fn narrow_search_controls_and_text_stay_inside_the_input() {
    let root = repo("narrow-alignment");
    let mut app = App::new(root.clone(), None);
    app.search.query = "a very long search query".into();
    app.show_side(Side::SEARCH, true);
    for width in [12, 18, 28] {
        for padding in [0, 3, 8] {
            app.side_w = Some(width);
            app.settings.spacing.sidebar_padding = padding;
            let mut t = Terminal::new(TestBackend::new(75, 20)).unwrap();
            screen(&mut app, &mut t);
            let input = app.ui.side_input;
            for (r, b) in &app.ui.find_btns {
                if matches!(b, FindBtn::SearchCase | FindBtn::SearchWord | FindBtn::SearchRegex) {
                    assert_eq!(r.intersection(input), *r, "{width}/{padding}: drawn toggle stays inside input");
                    let icon = match b {
                        FindBtn::SearchCase => crate::theme::icons().case,
                        FindBtn::SearchWord => crate::theme::icons().word,
                        _ => crate::theme::icons().regex,
                    };
                    assert_eq!(t.backend().buffer()[(r.x, r.y)].symbol(), icon);
                }
            }
            assert!(input.x >= app.ui.sidebar.x && input.right() <= app.ui.sidebar.right());
        }
    }
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn reaping_closes_pipes_so_a_child_blocked_on_a_full_pipe_exits() {
    // More than a pipe buffer (64 KiB) that nobody reads.
    let c = Command::new("sh").args(["-c", "head -c 300000 /dev/zero"]).stdout(Stdio::piped()).spawn().unwrap();
    let n = Arc::new(AtomicUsize::new(1));
    let h = reap(c, Some(n.clone()));
    for _ in 0..500 {
        if h.is_finished() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(h.is_finished(), "the reaper still waits on a writer blocked on its pipe");
    assert_eq!(n.load(Ordering::SeqCst), 0);
}

#[test]
fn searches_queue_behind_abandoned_rg_processes() {
    let root = repo("rgq");
    let mut app = App::new(root.clone(), None);
    app.search.query = "needle".into();
    app.live_rg.store(MAX_LIVE_RG, Ordering::SeqCst); // two abandoned rg still running
    app.start_search();
    assert!(app.search.child.is_none() && app.search.queued.is_some());
    assert!(app.msg.contains("waiting for the previous search"), "{}", app.msg);
    // Esc cancels the queued request.
    app.focus = Focus::SearchInput;
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.search.queued.is_none() && app.msg == "search cancelled");
    // The latest submitted request runs, with its query as submitted: text typed
    // afterwards without Enter is not searched.
    app.search.query = "fn main".into();
    app.start_search();
    app.search.query = "needle".into(); // typed, not submitted
    app.drain();
    assert!(app.search.queued.is_some(), "still two live");
    app.live_rg.store(MAX_LIVE_RG - 1, Ordering::SeqCst); // one of them ended
    app.drain();
    assert!(app.search.queued.is_none() && app.search.child.is_some());
    wait(&mut app);
    assert!(!app.search.hits.is_empty() && app.search.hits.iter().all(|h| h.text.contains("fn main")), "{:?}", app.search.hits);
    assert_eq!(app.live_rg.load(Ordering::SeqCst), MAX_LIVE_RG - 1, "finished rg counted out");
    // A cancelled search is counted out once rg ends.
    app.live_rg.store(0, Ordering::SeqCst);
    app.start_search();
    app.stop_search();
    for _ in 0..300 {
        if app.live_rg.load(Ordering::SeqCst) == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(app.live_rg.load(Ordering::SeqCst), 0);
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn search_streams_and_stops_at_cap() {
    let tmp = std::env::temp_dir().join(format!("termcode-cap-{}", std::process::id()));
    fs::create_dir_all(&tmp).unwrap();
    fs::write(tmp.join("many.txt"), "e\n".repeat(MAX_HITS * 3)).unwrap();
    let mut app = App::new(tmp.clone(), None);
    app.search.query = "e".into();
    app.start_search();
    wait(&mut app);
    assert!(app.search.child.is_none(), "rg still running");
    assert_eq!(app.search.hits.len(), MAX_HITS);
    assert!(app.msg.contains("search stopped"), "{}", app.msg);
    wait_idle(&mut app);
    fs::remove_dir_all(&tmp).unwrap();
}

#[test]
fn arrows_in_search_results_show_each_match_as_they_go() {
    let root = repo("search-arrows");
    fs::write(root.join("a.txt"), "x\narrow_token here\n").unwrap();
    fs::write(root.join("b.txt"), "arrow_token there\n").unwrap();
    let mut app = App::new(root.clone(), None);
    app.show_side(Side::SEARCH, false);
    app.search.query = "arrow_token".into();
    app.start_search();
    wait(&mut app);
    (app.sel[1], app.focus) = (0, Focus::Side);
    let files: Vec<String> = app.search_rows().iter().filter_map(|r| if let SearchRow::File(p, _) = r { Some(format!("file:{p}")) } else { None }).collect();
    assert_eq!(files.len(), 2);
    // Down from a file's row onto its match: shown, the keys still in the list.
    key(&mut app, KeyCode::Down, KeyModifiers::NONE);
    let tab = |app: &App| app.groups[0].tabs.get(app.groups[0].active).map(|t| (t.key.clone(), t.preview));
    assert_eq!((tab(&app), app.focus), (Some((files[0].clone(), true)), Focus::Side));
    let line = if files[0] == "file:a.txt" { 1 } else { 0 };
    assert!(matches!(app.editor(), Some((_, t)) if t.view.cursor.line == line), "at the match");
    // On over the next file's row (nothing opens) to its match: the preview moves there.
    key(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(tab(&app).map(|t| t.0), Some(files[0].clone()), "a file's row shows nothing new");
    key(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert_eq!((tab(&app), app.groups[0].tabs.len()), (Some((files[1].clone(), true)), 1), "one preview tab, replaced");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn search_file_groups_fold_without_opening_files_or_losing_results() {
    let root = repo("search-folds");
    fs::write(root.join("aaa.txt"), "fold_token\n".repeat(30)).unwrap();
    fs::write(root.join("zzz.txt"), "fold_token\n".repeat(2)).unwrap();
    let mut app = App::new(root.clone(), None);
    app.show_side(Side::SEARCH, false);
    app.search.query = "fold_token".into();
    app.start_search();
    wait(&mut app);
    let mut t = Terminal::new(TestBackend::new(110, 30)).unwrap();
    let header = |app: &mut App, t: &mut Terminal<TestBackend>, path: &str| {
        let i = app.search_rows().iter().position(|r| matches!(r, SearchRow::File(p, _) if p == path)).unwrap();
        app.sel[1] = i;
        app.off[1] = i;
        app.focus = Focus::Side;
        screen(app, t);
        (app.ui.side_list.x + 1, app.ui.side_list.y)
    };
    let (x, y) = header(&mut app, &mut t, "aaa.txt");
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x, y);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), x, y);
    assert_eq!(app.search_rows().len(), 4, "the arrow hides only that file's matches");
    assert!(app.groups[0].tabs.is_empty(), "folding must not open the file");
    assert_eq!(app.search.hits.len(), 32, "folding keeps all search results");
    assert!(screen(&mut app, &mut t).contains("32 results in 2 files"));
    header(&mut app, &mut t, "aaa.txt");
    key(&mut app, KeyCode::Right, KeyModifiers::NONE);
    assert_eq!(app.search_rows().len(), 34);
    key(&mut app, KeyCode::Left, KeyModifiers::NONE);
    assert_eq!(app.search_rows().len(), 4);
    key(&mut app, KeyCode::Char(' '), KeyModifiers::NONE);
    assert_eq!(app.search_rows().len(), 34);
    let g = app.search_rows().iter().position(|r| matches!(r, SearchRow::File(p, _) if p == "aaa.txt")).unwrap();
    app.off[1] = g + 5;
    screen(&mut app, &mut t);
    assert_eq!(app.ui.sticky, [g]);
    let (x, y) = (app.ui.side_list.x + 1, app.ui.side_list.y);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x, y);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), x, y);
    assert_eq!(app.search_rows().len(), 4, "a pinned header's arrow also folds");
    assert_eq!(app.sel[1], g);
    assert!(app.off[1] <= g, "the folded header stays visible");
    assert!(app.groups[0].tabs.is_empty());
    header(&mut app, &mut t, "zzz.txt");
    key(&mut app, KeyCode::Left, KeyModifiers::NONE);
    assert_eq!(app.search_rows().len(), 2, "both headers remain when all matches are folded");
    assert!(screen(&mut app, &mut t).contains("32 results in 2 files"));
    app.start_search();
    wait(&mut app);
    assert_eq!(app.search_rows().len(), 34, "a new search starts expanded");
    screen(&mut app, &mut t);
    let (x, y) = cell_of(&t, "aaa.txt", 0);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x, y);
    assert_eq!(app.groups[0].tabs[0].key, "file:aaa.txt", "the file name still opens a preview");
    assert_eq!(app.search_rows().len(), 34);
    header(&mut app, &mut t, "zzz.txt");
    key(&mut app, KeyCode::Left, KeyModifiers::NONE);
    app.sel[1] = app.search_rows().iter().position(|r| matches!(r, SearchRow::Hit(h) if app.search.hits[*h].path == "aaa.txt" && app.search.hits[*h].line == 12)).unwrap();
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(app.groups[0].tabs[0].view.cursor.line, 11, "result indices still target the correct line after folding another file");
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn search_groups_and_scm_sections_stick_too() {
    let root = repo("stickyscm");
    for i in 0..40 {
        fs::write(root.join(format!("n{i:02}.txt")), "x\n").unwrap();
    }
    fs::write(root.join("many.txt"), "needle\n".repeat(30)).unwrap();
    let mut app = App::new(root.clone(), None);
    let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
    app.show_side(Side::SCM, false);
    app.off[2] = 5;
    screen(&mut app, &mut t);
    let head = app.scm_rows().iter().position(|r| matches!(r, ScmRow::Head(Section::Changes, _))).unwrap();
    assert_eq!(app.ui.sticky, [head]);
    assert!(side_line(&t, &app, app.ui.side_list.y).contains("Changes"));
    app.show_side(Side::SEARCH, false);
    app.search.query = "needle".into();
    app.start_search();
    wait(&mut app);
    let g = app.search_rows().iter().position(|r| matches!(r, SearchRow::File(p, _) if p == "many.txt")).unwrap();
    app.off[1] = g + 5;
    screen(&mut app, &mut t);
    assert_eq!(app.ui.sticky, [g]);
    let y = app.ui.side_list.y;
    assert!(side_line(&t, &app, y).contains("many.txt"));
    let (name_x, _) = cell_of(&t, "many.txt", 0);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), name_x, y);
    assert_eq!((app.off[1], app.sel[1]), (g, g), "the group's header back on top");
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

/// The same sweep over Search file groups and the CHANGES sections.
#[test]
fn search_groups_and_changes_sections_hold_the_first_visible_row() {
    let root = repo("sweepscm");
    let mut app = App::new(root.clone(), None);
    app.search.hits = (0..40).map(|i| SearchHit { path: format!("f{}.c", i / [1, 7, 2, 13][i % 4].max(1)), line: i + 1, col: 1, text: "x".into() }).collect();
    app.search.hits.sort_by(|a, b| a.path.cmp(&b.path));
    app.side = Side::SEARCH;
    let rows = app.search_rows();
    let depth = |j: usize| rows.get(j).map(|r| matches!(r, SearchRow::Hit(_)) as usize);
    for cap in [1, 2] {
        for off in 0..rows.len() {
            assert_sticky_holds(&depth, &app.pinned(off, cap, &rows, &[]), off, cap, app.sticky_sep(), "search");
        }
    }
    let file = |section, path: String, letter| ScmFile { section, path, orig: None, letter };
    app.scm_files = (0..3)
        .map(|i| file(Section::Changes, format!("m{i}"), '!'))
        .chain((0..1).map(|i| file(Section::Staged, format!("s{i}"), 'M')))
        .chain((0..4).map(|i| file(Section::Changes, format!("c{i}"), 'M')))
        .collect();
    app.side = Side::SCM;
    let rows = app.scm_rows();
    let depth = |j: usize| rows.get(j).map(|r| matches!(r, ScmRow::File(_)) as usize);
    for off in 0..rows.len() {
        assert_sticky_holds(&depth, &app.pinned(off, 1, &[], &rows), off, 1, app.sticky_sep(), "changes");
    }
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn search_runs_once_typing_pauses_without_enter() {
    let root = repo("search-on-type");
    let mut app = App::new(root.clone(), None);
    let mut t = Terminal::new(TestBackend::new(110, 20)).unwrap();
    key(&mut app, KeyCode::F(4), KeyModifiers::NONE);
    assert_eq!(app.focus, Focus::SearchInput);
    typ(&mut app, "need");
    assert!(app.search.child.is_none() && app.search.hits.is_empty(), "not on every key");
    typ(&mut app, "le");
    let due = app.search.due.expect("a search is due");
    assert!(due > Instant::now() + SEARCH_DEBOUNCE / 2, "each key pushes it back");
    app.search.due = Some(Instant::now()); // the pause
    let mut dirty = false;
    app.step(&mut t, &mut dirty, |_| Ok(None)).unwrap();
    wait(&mut app);
    assert!(app.search.hits.iter().any(|h| h.path == "src/main.rs"), "found without Enter");
    assert_eq!(app.focus, Focus::SearchInput, "still typing");
    // Emptied: the results go.
    for _ in 0..6 {
        key(&mut app, KeyCode::Backspace, KeyModifiers::NONE);
    }
    app.search.due = Some(Instant::now());
    app.step(&mut t, &mut dirty, |_| Ok(None)).unwrap();
    assert!(app.search.hits.is_empty());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_search_query_selects_whole_by_ctrl_a_or_double_click_to_copy_cut_or_replace() {
    let root = repo("search-sel");
    let mut app = App::new(root.clone(), None);
    let mut t = Terminal::new(TestBackend::new(110, 26)).unwrap();
    app.show_side(Side::SEARCH, true);
    typ(&mut app, "needle");
    // Ctrl+A, Ctrl+C: the whole query copied, shown selected, still there.
    key(&mut app, KeyCode::Char('a'), KeyModifiers::CONTROL);
    key(&mut app, KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert_eq!((app.clip.as_str(), app.search.query.as_str()), ("needle", "needle"));
    screen(&mut app, &mut t);
    let inp = app.ui.side_input;
    assert_eq!(t.backend().buffer()[(inp.x + 2, inp.y)].bg, crate::theme::P.selection);
    // Typing replaces it; then it is unselected and typing adds.
    typ(&mut app, "pin");
    typ(&mut app, "e");
    assert_eq!(app.search.query, "pine");
    // A double-click selects it all; Ctrl+X cuts it.
    screen(&mut app, &mut t);
    for kind in [MouseEventKind::Down(MouseButton::Left), MouseEventKind::Up(MouseButton::Left)].repeat(2) {
        mouse(&mut app, kind, inp.x + 2, inp.y);
    }
    key(&mut app, KeyCode::Char('x'), KeyModifiers::CONTROL);
    assert_eq!((app.clip.as_str(), app.search.query.as_str()), ("pine", ""));
    // A paste replaces a selected query; Backspace clears one.
    typ(&mut app, "abc");
    key(&mut app, KeyCode::Char('a'), KeyModifiers::CONTROL);
    app.on_paste("xyz");
    assert_eq!(app.search.query, "xyz");
    key(&mut app, KeyCode::Char('a'), KeyModifiers::CONTROL);
    key(&mut app, KeyCode::Backspace, KeyModifiers::NONE);
    assert_eq!(app.search.query, "");
    // A single click leaves it unselected.
    typ(&mut app, "q");
    key(&mut app, KeyCode::Char('a'), KeyModifiers::CONTROL);
    screen(&mut app, &mut t);
    std::thread::sleep(DOUBLE_CLICK);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), inp.x + 3, inp.y);
    typ(&mut app, "r");
    assert_eq!(app.search.query, "qr");
    let _ = fs::remove_dir_all(&root);
}
