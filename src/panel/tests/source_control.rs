use super::*;
use crate::panel::event_loop::leave;

#[test]
fn a_repository_whose_settings_run_programs_gets_no_git_until_trusted() {
    let root = repo("untrusted");
    fs::write(root.join("a.txt"), "changed\n").unwrap();
    let marker = root.join("../untrusted-ran");
    let _ = fs::remove_file(&marker);
    let hook = root.join(".git/evil.sh");
    fs::write(&hook, format!("#!/bin/sh\ntouch {}\n", marker.display())).unwrap();
    let _ = Command::new("chmod").arg("+x").arg(&hook).status();
    let _ = Command::new("git").arg("-C").arg(&root).args(["config", "core.fsmonitor"]).arg(&hook).status();
    let mut app = App::new(root.clone(), None);
    assert!(app.git_root.is_none() && app.untrusted.as_ref().is_some_and(|(_, r)| r[0].starts_with("core.fsmonitor=")));
    // Every view and a refresh: still nothing runs the hook.
    let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
    app.refresh();
    for side in [Side::EXPLORER, Side::SEARCH, Side::SCM] {
        app.side = side;
        screen(&mut app, &mut t);
        wait_idle(&mut app);
    }
    app.commit();
    assert_eq!(app.msg, "Git is off until you trust this repository (see Source Control).");
    let s = screen(&mut app, &mut t);
    assert!(s.contains("Git is off in this repository") && s.contains("core.fsmonitor="), "{s}");
    assert!(!marker.exists(), "the repository's program ran");
    // Trust Repository: saved, and the panel reloads with git on.
    let (x, y) = cell_of(&t, "Trust Repository", 0);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x, y);
    assert!(app.reload && app.quit, "reloads to start git");
    let again = App::new(root.clone(), None);
    assert!(again.git_root.is_some() && again.untrusted.is_none(), "trusted now");
    // Its git (now on) done before the folder goes: a dropped panel finishes its jobs.
    drop((app, again));
    let _ = fs::remove_file(crate::git::trust::store());
    fs::remove_dir_all(&root).unwrap();
    let _ = fs::remove_file(&marker);
}

#[test]
fn revert_uses_the_index_bytes_and_refuses_non_utf8() {
    let root = repo("revb");
    let git = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(&root).args(args).output().unwrap().status.success());
    // CRLF file with a lone \r inside a line: Revert must give back exactly those lines.
    fs::write(root.join("crlf.txt"), "a\r\nb\rc\r\nd\r\n").unwrap();
    fs::write(root.join("bad.txt"), b"x\xff\ny\n").unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "b"]);
    fs::write(root.join("crlf.txt"), "a\r\nCHANGED\r\nd\r\n").unwrap();
    fs::write(root.join("bad.txt"), "x\nY\n").unwrap(); // valid UTF-8 now
    let mut app = App::new(root.clone(), None);
    for f in ["crlf.txt", "bad.txt"] {
        app.open_file(0, f, false);
    }
    wait(&mut app);
    app.update_qdiff();
    app.show_peek(0, "file:crlf.txt".into(), 0);
    app.peek_button(PeekBtn::Revert);
    let b = match app.docs.get("file:crlf.txt") { Some(Doc::Text(b)) => b, _ => unreachable!() };
    assert_eq!(b.text(), "a\r\nb\rc\r\nd\r\n", "the index line with its lone \\r");
    app.show_peek(0, "file:bad.txt".into(), 0);
    app.peek_button(PeekBtn::Revert);
    assert!(app.msg.contains("not UTF-8"), "{}", app.msg);
    let b = match app.docs.get("file:bad.txt") { Some(Doc::Text(b)) => b, _ => unreachable!() };
    assert_eq!(b.text(), "x\nY\n", "nothing written");
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_subfolder_root_maps_paths_to_its_repo() {
    let root = repo("ws");
    fs::write(root.join("README.md"), "changed\n").unwrap();
    fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
    let mut app = App::new(root.join("src"), None);
    assert_eq!((app.git_root.as_deref(), app.prefix.as_str(), app.repo.as_str()), (Some(root.as_path()), "src/", "src"));
    // Source Control lists the whole repo; the Explorer marks what is under the root.
    let scm: Vec<&str> = app.scm_files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(scm, ["README.md", "src/main.rs"]);
    assert_eq!(app.marks, HashMap::from([("main.rs".to_string(), 'M')]));
    let readme = root.join("README.md").to_string_lossy().into_owned();
    assert_eq!(app.doc_path("src/main.rs"), "main.rs");
    assert_eq!(app.doc_path("README.md"), readme, "outside the root: absolute");
    assert_eq!(app.repo_path("main.rs").as_deref(), Some("src/main.rs"));
    assert_eq!(app.repo_path(&readme).as_deref(), Some("README.md"));
    assert_eq!(app.repo_path("/elsewhere/x"), None);
    // SCM rows open as documents; their quick diff is against the repo's index.
    app.scm_action(ScmAct::OpenFile(1));
    app.scm_action(ScmAct::OpenFile(0));
    let keys: Vec<String> = app.groups[0].tabs.iter().map(|t| t.key.clone()).collect();
    assert_eq!(keys, ["file:main.rs".to_string(), format!("file:{readme}")]);
    wait(&mut app);
    app.update_qdiff();
    for k in &keys {
        assert!(app.qdiff[k].marks.iter().any(Option::is_some), "{k}: changed against the index");
    }
    // An Explorer file's history (the TIMELINE) follows its repo path.
    app.groups[0].active = 0;
    let mut t = Terminal::new(TestBackend::new(120, 40)).unwrap();
    screen(&mut app, &mut t);
    wait(&mut app);
    assert_eq!(app.gitui.timeline.path.as_deref(), Some("main.rs"));
    let tl: Vec<&str> = app.gitui.timeline.items.iter().map(|i| i.path.as_str()).collect();
    assert_eq!(tl, ["src/main.rs"]);
    // Staging from a subfolder root stages the repo path.
    app.scm_action(ScmAct::Stage(1));
    wait(&mut app);
    assert!(app.scm_files.iter().any(|f| f.section == Section::Staged && f.path == "src/main.rs"), "{:?}", app.scm_files);
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

/// The peek's Stage stages that one hunk; an unsaved buffer asks to save first (Cancel by default).
#[test]
fn peek_stage_stages_one_hunk_and_asks_to_save_first() {
    let root = repo("peekstage");
    fs::write(root.join("README.md"), "1\n2\n3\n4\n5\n6\n7\n8\n").unwrap();
    let ok = Command::new("git").arg("-C").arg(&root).args(["commit", "-qam", "lines"]).status().unwrap().success();
    assert!(ok);
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "README.md", false);
    wait(&mut app);
    app.focus = Focus::Editor;
    for (line, text) in [(0, "one"), (7, "eight")] {
        let (b, t) = app.editor().unwrap();
        t.view.anchor = Some(Pos::new(line, 0));
        t.view.cursor = Pos::new(line, 1);
        b.insert(&mut t.view, text);
    }
    app.update_qdiff();
    assert_eq!(app.hunks("file:README.md").len(), 2);
    app.show_peek(0, "file:README.md".into(), 1);
    app.peek_button(PeekBtn::Stage);
    let p = app.prompt.as_ref().expect("save first?");
    assert!(p.text[0].contains("Save the file and stage") && p.buttons[p.sel].0 == "Cancel", "{:?}", p.text);
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(fs::read_to_string(root.join("README.md")).unwrap(), "1\n2\n3\n4\n5\n6\n7\n8\n", "Cancel: nothing saved");
    app.peek_button(PeekBtn::Stage);
    app.prompt.as_mut().unwrap().sel = 0;
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    wait(&mut app);
    assert!(app.msg.contains("staged"), "{}", app.msg);
    let index = Command::new("git").arg("-C").arg(&root).args(["show", ":README.md"]).output().unwrap().stdout;
    assert_eq!(String::from_utf8(index).unwrap(), "1\n2\n3\n4\n5\n6\n7\neight\n", "only that hunk");
    assert_eq!(fs::read_to_string(root.join("README.md")).unwrap(), "one\n2\n3\n4\n5\n6\n7\neight\n", "saved");
    wait(&mut app);
    app.update_qdiff();
    assert_eq!(app.hunks("file:README.md").len(), 1, "the base was refetched");
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

/// The peek stages its change only if the file still has those lines there.
#[test]
fn peek_stage_refuses_a_different_change_at_the_same_lines() {
    let root = repo("peekcontent");
    fs::write(root.join("README.md"), "1\n2\n3\n").unwrap();
    let _ = Command::new("git").arg("-C").arg(&root).args(["commit", "-qam", "three"]).status();
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "README.md", false);
    wait(&mut app);
    app.focus = Focus::Editor;
    let (b, t) = app.editor().unwrap();
    t.view.anchor = Some(Pos::new(1, 0));
    t.view.cursor = Pos::new(1, 1);
    b.insert(&mut t.view, "two");
    key(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);
    app.update_qdiff();
    app.show_peek(0, "file:README.md".into(), 0);
    // Someone else writes another change to the same line before Stage runs.
    fs::write(root.join("README.md"), "1\nTWO\n3\n").unwrap();
    app.peek_button(PeekBtn::Stage);
    wait(&mut app);
    // Range overlap alone would have staged TWO; the content check refused it.
    let index = Command::new("git").arg("-C").arg(&root).args(["show", ":README.md"]).output().unwrap().stdout;
    assert_eq!(String::from_utf8_lossy(&index), "1\n2\n3\n", "nothing staged");
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

/// Status, HEAD and the sync state come in one job: a refresh runs no git on the UI
/// thread, and the last sync state shows until the new one lands.
#[test]
fn a_refresh_runs_no_git_on_the_ui_thread() {
    let root = repo("uigit");
    let mut app = App::new(root.clone(), None);
    app.show_side(Side::SCM, false);
    wait(&mut app);
    let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
    screen(&mut app, &mut t);
    let before = git::CALLS.with(|n| n.get());
    app.refresh();
    assert!(app.gitui.cmds.sync.is_some(), "the last sync state shows meanwhile");
    wait(&mut app);
    screen(&mut app, &mut t);
    assert_eq!(git::CALLS.with(|n| n.get()), before, "git ran on the UI thread");
    assert!(app.gitui.cmds.sync.is_some());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_folder_without_git_has_no_scm_and_runs_no_git() {
    let d = std::env::temp_dir().join(format!("termcode-nogit-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(d.join("sub")).unwrap();
    fs::write(d.join("sub/a.txt"), "alpha\nbeta\n").unwrap();
    let d = d.canonicalize().unwrap();
    let mut app = App::new(d.clone(), None);
    assert_eq!(app.git_root, None);
    let before = git::CALLS.with(|n| n.get());
    let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
    assert!(screen(&mut app, &mut t).contains("sub"));
    app.open_file(0, "sub/a.txt", false);
    app.refresh();
    wait(&mut app);
    app.show_side(Side::SCM, false);
    assert_eq!(app.focus, Focus::Side, "no commit box to type into");
    let s = screen(&mut app, &mut t);
    assert!(s.contains("The folder currently open") && s.contains("git repository."), "{s}");
    assert!(!s.contains("Commit") && !s.contains("Changes"), "{s}");
    app.open_quick();
    assert_eq!(app.quick.as_ref().unwrap().items, ["sub/a.txt"]);
    app.quick = None;
    screen(&mut app, &mut t);
    assert_eq!(git::CALLS.with(|n| n.get()), before, "no git command at all");
    assert!(app.loading.is_empty() && app.qdiff.is_empty() && app.branch.is_empty());
    wait_idle(&mut app);
    fs::remove_dir_all(&d).unwrap();
}

/// The git UI's CHANGES list: each section header (Merge Changes, Staged Changes,
/// Changes) sticks over its files, and a click on it hits the header, not the
/// file drawn under it.
#[test]
fn changes_section_headers_stick_and_take_the_click() {
    let root = repo("stickychg");
    let mut app = App::new(root.clone(), None);
    app.side = Side::SCM;
    let file = |section, path: String, letter| ScmFile { section, path, orig: None, letter };
    app.scm_files = (0..20)
        .map(|i| file(Section::Changes, format!("m{i:02}.c"), '!'))
        .chain((0..20).map(|i| file(Section::Staged, format!("s{i:02}.c"), 'M')))
        .chain((0..20).map(|i| file(Section::Changes, format!("c{i:02}.c"), 'M')))
        .collect();
    let rows = app.scm_rows();
    let at_row = |want: &dyn Fn(&ScmRow) -> bool| rows.iter().position(want).unwrap();
    let heads = [
        (at_row(&|r| matches!(r, ScmRow::MergeHead(_))), "Merge Changes"),
        (at_row(&|r| matches!(r, ScmRow::Head(Section::Staged, _))), "Staged Changes"),
        (at_row(&|r| matches!(r, ScmRow::Head(Section::Changes, _))), "Changes"),
    ];
    let mut t = Terminal::new(TestBackend::new(100, 40)).unwrap();
    for (h, name) in heads {
        app.off[2] = h + 5;
        screen(&mut app, &mut t);
        assert_eq!(app.ui.sticky, [h], "{name}");
        let (x, y) = (app.ui.side_list.x, app.ui.side_list.y);
        assert!(side_line(&t, &app, y).contains(name), "{name}: {}", side_line(&t, &app, y));
        assert!(t.backend().buffer()[(x, y)].modifier.contains(Modifier::UNDERLINED), "{name}: separator shares the header row");
        assert!(side_line(&t, &app, y + 1).contains("05.c"), "{name}: files follow the header immediately");
        let tabs = app.groups[0].tabs.len();
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x + 3, y);
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), x + 3, y);
        assert_eq!((app.off[2], app.sel[2]), (h, h), "{name}: the header back on top");
        assert_eq!(app.groups[0].tabs.len(), tabs, "{name}: no file under it opened");
        // The wheel over it scrolls the list.
        app.off[2] = h + 5;
        screen(&mut app, &mut t);
        mouse(&mut app, MouseEventKind::ScrollDown, x + 3, y);
        assert_eq!(app.off[2], (h + 8).min(rows.len() - app.ui.side_rows), "{name}: clamped at the end");
    }
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

/// git never takes optional locks: a status running alongside the user's stage
/// cannot hold index.lock. With a lock already held it still works and leaves it
/// alone; and it never rewrites the index, even for a stat-stale file.
#[test]
fn status_takes_no_optional_locks() {
    let envs: Vec<_> = git::cmd(Path::new("/")).get_envs().map(|(k, v)| (k.to_owned(), v.map(|v| v.to_owned()))).collect();
    assert!(envs.contains(&("GIT_OPTIONAL_LOCKS".into(), Some("0".into()))), "{envs:?}");
    let root = repo("nolocks");
    let (index, lock) = (root.join(".git/index"), root.join(".git/index.lock"));
    // Startup refreshes the index once (on purpose); then a stat-stale entry, which
    // git status would normally refresh and write back.
    let mut app = App::new(root.clone(), None);
    std::thread::sleep(Duration::from_millis(1100));
    fs::write(root.join("README.md"), "hello\n").unwrap();
    let before = fs::metadata(&index).unwrap().modified().unwrap();
    fs::write(&lock, "held by someone else").unwrap();
    fs::write(root.join("new.txt"), "n\n").unwrap();
    app.refresh();
    wait(&mut app);
    assert!(app.scm_files.iter().any(|f| f.path == "new.txt"), "status worked under a held lock: {:?}", app.scm_files);
    assert_eq!(fs::read_to_string(&lock).unwrap(), "held by someone else", "the lock was left alone");
    fs::remove_file(&lock).unwrap();
    app.refresh();
    wait(&mut app);
    assert!(!lock.exists(), "no lock left behind");
    assert_eq!(fs::metadata(&index).unwrap().modified().unwrap(), before, "the index was never rewritten");
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

/// A refresh queued behind a running status keeps the spinner on when the older one lands.
#[test]
fn a_queued_rerun_keeps_the_spinner() {
    let root = repo("rerun");
    let mut app = App::new(root.clone(), None);
    app.refresh();
    let started = app.status_since.expect("running");
    app.refresh();
    assert!(app.status_again, "queued behind it");
    // Let the first land: the rerun starts and the spinner keeps the first start.
    let t0 = Instant::now();
    while app.status_again && t0.elapsed() < Duration::from_secs(5) {
        app.drain();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(app.status_since, Some(started), "still the original start: the shown status is stale");
    wait(&mut app);
    assert!(app.status_since.is_none());
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

/// A stat-stale file (touched, same content) is written back to the index right
/// after a write op, so later statuses stop re-hashing it.
#[test]
fn a_write_op_refreshes_stale_index_stat() {
    let root = repo("statrefresh");
    let stale = |r: &Path| String::from_utf8(Command::new("git").arg("-C").arg(r).args(["diff-files", "--name-only"]).output().unwrap().stdout).unwrap();
    let mut app = App::new(root.clone(), None);
    std::thread::sleep(Duration::from_millis(1100));
    fs::write(root.join("README.md"), "hello\n").unwrap();
    fs::write(root.join("new.txt"), "n\n").unwrap();
    assert_eq!(stale(&root), "README.md\n", "stat-dirty, same content");
    app.refresh();
    wait(&mut app);
    assert_eq!(stale(&root), "README.md\n", "a status alone takes no lock, writes nothing");
    let i = app.scm_files.iter().position(|f| f.path == "new.txt").unwrap();
    app.scm_action(ScmAct::Stage(i));
    wait(&mut app);
    assert_eq!(stale(&root), "", "refreshed right after the stage");
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

/// The index writer: 20 quick stages never meet index.lock and all land; stage then
/// unstage lands in that order; with git made slow (a sleeping fsmonitor hook) the UI
/// thread only queues work, and steps stay quick while it runs.
#[test]
fn index_writes_are_serialized_off_the_ui_thread() {
    let root = repo("writer");
    for i in 0..20 {
        fs::write(root.join(format!("n{i:02}.txt")), "n\n").unwrap();
    }
    let mut app = App::new(root.clone(), None);
    let new: Vec<usize> = (0..app.scm_files.len()).filter(|&i| app.scm_files[i].path.starts_with('n')).collect();
    assert_eq!(new.len(), 20);
    for &i in &new {
        app.scm_action(ScmAct::Stage(i));
    }
    wait(&mut app);
    let staged = app.scm_files.iter().filter(|f| f.section == Section::Staged).count();
    assert!(staged == 20 && !app.msg.contains("index.lock"), "{staged} staged; {}", app.msg);
    // In order: unstage n00 then stage it again ends staged; the reverse ends unstaged.
    let at = |app: &App| app.scm_files.iter().position(|f| f.path == "n00.txt").unwrap();
    let i = at(&app);
    app.scm_action(ScmAct::Unstage(i));
    app.scm_action(ScmAct::Stage(i));
    wait(&mut app);
    assert!(app.scm_files.iter().any(|f| f.path == "n00.txt" && f.section == Section::Staged));
    // A slow git: the UI thread queues and returns; steps stay quick meanwhile.
    let hook = root.join(".git/slow-fsmonitor");
    fs::write(&hook, "#!/bin/sh\nsleep 0.4\nexit 1\n").unwrap();
    let _ = Command::new("chmod").arg("+x").arg(&hook).status();
    let _ = Command::new("git").arg("-C").arg(&root).args(["config", "core.fsmonitor"]).arg(&hook).status();
    let i = at(&app);
    let t0 = Instant::now();
    app.scm_action(ScmAct::Unstage(i));
    assert!(t0.elapsed() < Duration::from_millis(20), "queued, not run: {:?}", t0.elapsed());
    let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
    let (mut dirty, mut worst, start) = (true, Duration::ZERO, Instant::now());
    while app.gitui.busy() || !app.loading.is_empty() {
        let s0 = Instant::now();
        let mut slept = Duration::ZERO;
        app.step(&mut t, &mut dirty, |w| {
            let w0 = Instant::now();
            std::thread::sleep(w.min(Duration::from_millis(10)));
            slept += w0.elapsed();
            Ok(None)
        })
        .unwrap();
        worst = worst.max(s0.elapsed() - slept);
        assert!(start.elapsed() < Duration::from_secs(10));
    }
    assert!(start.elapsed() >= Duration::from_millis(400), "git really was slow");
    // Each slowed git call takes ≥ 400 ms: a step that waited on one would take that
    // long. (A busy machine — the other tests running — can hold any step for tens of ms,
    // so the bound sits well between the two.)
    assert!(worst < Duration::from_millis(200), "a UI step took {worst:?} while git ran");
    assert!(app.scm_files.iter().any(|f| f.path == "n00.txt" && f.section == Section::Changes));
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

fn slow_write(app: &mut App, ms: u64) {
    app.gitui.write("slow test write", move || {
        std::thread::sleep(Duration::from_millis(ms));
        crate::scm::Msg::Wrote(Ok(String::new()), false)
    });
}

fn slow_git(root: &Path) {
    let hook = root.join(".git/slow-fsmonitor");
    fs::write(&hook, "#!/bin/sh\nsleep 0.4\nexit 1\n").unwrap();
    let _ = Command::new("chmod").arg("+x").arg(&hook).status();
    let _ = Command::new("git").arg("-C").arg(root).args(["config", "core.fsmonitor"]).arg(&hook).status();
}

/// A Ctrl+C in run()'s git wait ends the process there: the token file (what herdr
/// requests go through) is already gone when the wait starts.
#[test]
fn leaving_removes_the_token_before_the_git_wait() {
    let root = repo("leave");
    let mut app = App::new(root.clone(), None);
    wait(&mut app);
    let token = root.join(".git/test-token");
    fs::write(&token, "t").unwrap();
    app.token = Some("t".into());
    // The queued write watches for the token during the wait (3 s at most).
    let (gone, tok) = (Arc::new(AtomicBool::new(false)), token.clone());
    let g = gone.clone();
    app.gitui.write("watch the token", move || {
        let t0 = Instant::now();
        while tok.exists() && t0.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(10));
        }
        g.store(!tok.exists(), Ordering::SeqCst);
        crate::scm::Msg::Wrote(Ok(String::new()), false)
    });
    leave(&mut app, Some(token.clone()), false);
    assert!(gone.load(Ordering::SeqCst), "the token was still there while git ran");
    assert_eq!(app.gitui.writes(), 0, "and the wait still let git finish");
    fs::remove_dir_all(&root).unwrap();
}

/// Quitting with git still writing asks first, [Wait] by default: it quits once the
/// writes are done. [Quit Anyway] leaves at once, and `finish_writes` (what run()
/// does after the UI) lets the running git complete. HUP/TERM gets ~2 s of that.
#[test]
fn quitting_never_drops_queued_git_writes() {
    let root = repo("quitwrites");
    let mut app = App::new(root.clone(), None);
    wait(&mut app);
    slow_write(&mut app, 300);
    app.request_quit();
    let p = app.prompt.as_ref().expect("asks");
    assert!(p.text[0].contains("Git is still writing (1 operation)") && p.buttons[p.sel].0 == "Wait", "{:?}", p.text);
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(!app.quit && app.gitui.quit_when_idle);
    wait(&mut app);
    assert!(app.quit, "quit once git was done");
    drop(app);
    // Quit Anyway: a slow real stage still lands.
    slow_git(&root);
    // slow_git's fsmonitor is a program the repository runs: trusted, as the user would.
    crate::git::trust::trust(&root, &crate::git::trust::risky(&root)).unwrap();
    fs::write(root.join("new.txt"), "n\n").unwrap();
    let mut app = App::new(root.clone(), None);
    let _ = fs::remove_file(crate::git::trust::store()); // read at start only
    wait(&mut app);
    let i = app.scm_files.iter().position(|f| f.path == "new.txt").unwrap();
    app.scm_action(ScmAct::Stage(i));
    app.request_quit();
    app.prompt.as_mut().unwrap().sel = 1;
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(app.quit && app.gitui.writes() > 0, "left with git still writing");
    crate::scm::finish_writes(&mut app, None);
    let staged = Command::new("git").arg("-C").arg(&root).args(["diff", "--cached", "--name-only"]).output().unwrap().stdout;
    assert_eq!(String::from_utf8_lossy(&staged), "new.txt\n", "the write completed");
    drop(app);
    // HUP/TERM: a short grace, not forever.
    let mut app = App::new(root.clone(), None);
    slow_write(&mut app, 4000);
    let t0 = Instant::now();
    crate::scm::finish_writes(&mut app, Some(Duration::from_secs(2)));
    assert!(t0.elapsed() >= Duration::from_millis(1900) && t0.elapsed() < Duration::from_secs(3), "{:?}", t0.elapsed());
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

/// A discard confirmed behind a slow op checks the files again before acting: saved
/// edits made meanwhile are never thrown away.
#[test]
fn a_queued_discard_refuses_files_changed_since_confirming() {
    let root = repo("stalediscard");
    fs::write(root.join("README.md"), "changed\n").unwrap();
    let mut app = App::new(root.clone(), None);
    wait(&mut app);
    slow_write(&mut app, 500);
    let j = app.scm_files.iter().position(|f| f.path == "README.md").unwrap();
    app.scm_action(ScmAct::Discard(j));
    app.prompt.as_mut().unwrap().sel = 0;
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    fs::write(root.join("README.md"), "newer edits, saved after confirming\n").unwrap();
    wait(&mut app);
    assert_eq!(fs::read_to_string(root.join("README.md")).unwrap(), "newer edits, saved after confirming\n");
    assert!(app.msg.contains("discard cancelled"), "{}", app.msg);
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

/// The quit wait names what git is doing: "waiting for 2 git operations: … (N s)".
#[test]
fn the_quit_wait_names_the_running_git_operation() {
    let root = repo("waitline");
    let mut app = App::new(root.clone(), None);
    wait(&mut app);
    slow_write(&mut app, 400);
    slow_write(&mut app, 10);
    std::thread::sleep(Duration::from_millis(100));
    let line = app.gitui.waiting_line();
    assert!(line.starts_with("waiting for 2 git operations: slow test write… (0 s)") && line.ends_with("Ctrl+C to stop waiting"), "{line}");
    crate::scm::finish_writes(&mut app, None);
    assert_eq!(app.gitui.writes(), 0);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn changes_follow_the_disk_without_a_focus_or_view_switch() {
    let root = repo("status-poll");
    let mut app = App::new(root.clone(), None);
    wait(&mut app);
    app.poll_status = true;
    let mut t = Terminal::new(TestBackend::new(100, 20)).unwrap();
    fs::write(root.join("new.txt"), "n\n").unwrap();
    assert!(!app.scm_files.iter().any(|f| f.path == "new.txt"));
    let mut dirty = false;
    app.step(&mut t, &mut dirty, |_| Ok(None)).unwrap();
    wait(&mut app);
    assert!(app.scm_files.iter().any(|f| f.path == "new.txt"), "picked up by the poll");
    let logged = app.gitui.log.gen();
    assert!(app.status_poll_due.is_some_and(|d| d > Instant::now()), "the next one is scheduled");
    // Nothing changed since: the next poll asks for no frame.
    app.status_poll_due = Some(Instant::now());
    app.step(&mut t, &mut dirty, |_| Ok(None)).unwrap();
    let mut changed = true;
    for _ in 0..300 {
        changed = app.drain();
        if !app.loading.contains_key(STATUS_KEY) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!changed && !app.loading.contains_key(STATUS_KEY), "an unchanged status draws nothing");
    assert_eq!(app.gitui.log.gen(), logged, "polls stay out of Git Output");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn source_control_groups_fold_from_their_header() {
    let root = repo("scm-fold");
    fs::write(root.join("README.md"), "changed\n").unwrap();
    fs::write(root.join("new.txt"), "n\n").unwrap();
    let mut app = App::new(root.clone(), None);
    wait(&mut app);
    app.show_side(Side::SCM, false);
    let mut t = Terminal::new(TestBackend::new(110, 24)).unwrap();
    screen(&mut app, &mut t);
    let files = |app: &App| app.scm_rows().iter().filter(|r| matches!(r, ScmRow::File(_))).count();
    assert_eq!(files(&app), 2);
    let (x, y) = cell_of(&t, "Changes", 0);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x + 2, y);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), x + 2, y);
    assert_eq!(files(&app), 0, "a click on the header folds it");
    let shown = screen(&mut app, &mut t);
    assert!(!shown.contains("new.txt"));
    assert_eq!(t.backend().buffer()[(x - 2, y)].symbol(), crate::theme::icons().chev_right, "the chevron says so");
    key(&mut app, KeyCode::Right, KeyModifiers::NONE);
    assert_eq!(files(&app), 2, "Right unfolds the selected header");
    key(&mut app, KeyCode::Left, KeyModifiers::NONE);
    assert_eq!(files(&app), 0, "Left folds it");
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(files(&app), 2, "Enter toggles");
    let _ = fs::remove_dir_all(&root);
}
