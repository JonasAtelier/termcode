use super::*;
use crate::scm::ui_tests::{app, at, click, key, repo, screen, settle, sh, term, typ};
use ratatui::crossterm::event::{KeyCode, KeyModifiers};

const REMOTE: &str = "cd ..; git init -q --bare -b main remote.git; cd r; git remote add origin ../remote.git; \
                          echo a > a.txt; git add .; git commit -qm one; git push -q -u origin main 2>/dev/null";

fn key_of(app: &App) -> String {
    active_key(app)
}

fn active_key(app: &App) -> String {
    app.groups[app.ag].tabs[app.groups[app.ag].active].key.clone()
}

#[test]
fn status_bar_branch_picker_sync_confirm_and_publish() {
    let (t, r) = repo("status", &format!("{REMOTE}; git tag v1; git branch other; echo b >> a.txt; git commit -qam two"));
    let mut app = app(&t, &r);
    let mut tm = term();
    app.refresh();
    settle(&mut app);
    let s = screen(&mut app, &mut tm);
    assert!(s.contains("main") && s.contains("0↓ 1↑"), "{s}");
    // The sync item asks first (VS Code's text); OK pulls and pushes.
    click(&mut app, at(&tm, "0↓ 1↑"));
    let p = app.prompt.as_ref().expect("sync confirm");
    assert_eq!(p.text[0], "This action will pull and push commits from and to 'origin/main'.");
    assert_eq!(p.buttons[p.sel].0, "OK", "OK by default, as in VS Code");
    assert_eq!(p.buttons[1].0, "OK, Don't Show Again");
    app.prompt.as_mut().unwrap().sel = 2;
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(app.prompt.is_none() && app.gitui.cmds.op.is_none(), "Cancel did nothing");
    // "OK, Don't Show Again" writes git.confirmSync: false and syncs.
    let cfg = t.0.join("cfg/settings.json");
    app.settings_file = Some(cfg.clone());
    click(&mut app, at(&tm, "0↓ 1↑"));
    app.prompt.as_mut().unwrap().sel = 1;
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    let saved = crate::settings::parse_jsonc(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
    assert_eq!(saved["git.confirmSync"], false);
    assert!(!app.settings.confirm_sync);
    assert!(app.gitui.cmds.op.is_some(), "runs off the UI thread");
    let s = screen(&mut app, &mut tm);
    assert!(s.contains("Syncing…"), "spinner while it runs: {s}");
    settle(&mut app);
    settle(&mut app);
    let s = screen(&mut app, &mut tm);
    assert!(s.contains("0↓ 0↑") && app.msg == "Synced", "{} {s}", app.msg);
    // The branch item: a picker of create actions and refs; picking checks out.
    click(&mut app, at(&tm, "main"));
    let s = screen(&mut app, &mut tm);
    for want in ["Create new branch...", "Create new branch from...", "other", "origin/main", "v1"] {
        assert!(s.contains(want), "{want}: {s}");
    }
    // VS Code's order: create actions, the current branch, branches, remote branches, tags.
    let rows: Vec<(String, String)> = app.gitui.cmds.picker.as_ref().unwrap().items.iter().map(|i| (i.label.clone(), i.detail.clone())).collect();
    let names: Vec<&str> = rows.iter().skip(2).map(|r| r.0.as_str()).collect();
    assert_eq!(names, ["main", "other", "origin/main", "v1"], "{rows:?}");
    let details: Vec<&str> = rows.iter().skip(2).map(|r| r.1.rsplit(" · ").next().unwrap()).collect();
    assert_eq!(details, ["current branch", "branch", "remote branch", "tag"]);
    typ(&mut app, "othe");
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    settle(&mut app);
    assert_eq!(app.branch, "other");
    // An invalid name is refused by git's own check, and the box stays open.
    run_cmd(&mut app, GitCmd::CreateBranch);
    typ(&mut app, "bad..name");
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(app.msg.contains("not a valid branch name") && app.gitui.cmds.picker.is_some(), "{}", app.msg);
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    // Create branch… asks for a name; a branch without upstream shows Publish Branch.
    run_cmd(&mut app, GitCmd::CreateBranch);
    typ(&mut app, "feature x");
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    settle(&mut app);
    settle(&mut app);
    assert_eq!(app.branch, "feature-x");
    let s = screen(&mut app, &mut tm);
    assert!(s.contains("Publish Branch"), "{s}");
    click(&mut app, at(&tm, "Publish Branch"));
    settle(&mut app);
    settle(&mut app);
    assert_eq!(git::ops::sync_status(&r).unwrap().upstream.as_deref(), Some("origin/feature-x"));
}

#[test]
fn destructive_confirms_default_to_cancel() {
    let (t, r) = repo("confirm", "echo a > a.txt; git add .; git commit -qm one; git checkout -q -b gone; echo x > x.txt; git add .; git commit -qm x; git checkout -q main; echo s > s.txt; git stash -q -u");
    let mut app = app(&t, &r);
    let cancel_is_default = |app: &App| {
        let p = app.prompt.as_ref().expect("a confirm");
        p.buttons[p.sel].0 == "Cancel"
    };
    for c in [GitCmd::AbortMerge, GitCmd::AbortRebase] {
        run_cmd(&mut app, c);
        assert!(cancel_is_default(&app), "{c:?}");
        app.prompt = None;
    }
    // Drop Stash...: pick, then confirm (Cancel by default keeps it).
    run_cmd(&mut app, GitCmd::DropStash);
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(cancel_is_default(&app) && app.prompt.as_ref().unwrap().text[0].contains("drop the stash"));
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(git::ops::stash_list(&r).unwrap().len(), 1, "Cancel kept the stash");
    // Rebase Branch...: pick, then confirm.
    run_cmd(&mut app, GitCmd::RebaseBranch);
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(cancel_is_default(&app) && app.prompt.as_ref().unwrap().text[0].starts_with("Rebase 'main' onto"));
    app.prompt = None;
    // Delete Branch...: an unmerged branch asks to force it, Cancel by default.
    run_cmd(&mut app, GitCmd::DeleteBranch);
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    settle(&mut app);
    assert!(cancel_is_default(&app) && app.prompt.as_ref().unwrap().text[0].contains("not fully merged"));
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(git::ops::refs(&r).unwrap().iter().any(|x| x.name == "gone"), "Cancel kept the branch");
    // Undo Last Commit on a merge asks too.
    sh(&r, "git merge -q --no-ff --no-edit gone");
    run_cmd(&mut app, GitCmd::UndoLastCommit);
    settle(&mut app);
    assert!(cancel_is_default(&app) && app.prompt.as_ref().unwrap().text[0].contains("merge commit"));
    app.prompt.as_mut().unwrap().sel = 0;
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    settle(&mut app);
    assert_eq!(git::ops::last_commit_message(&r).unwrap(), "one", "{}", app.msg);
}

#[test]
fn palette_output_toast_and_cancel() {
    let (t, r) = repo("cmds", "echo a > a.txt; git add .; git commit -qm one");
    let mut app = app(&t, &r);
    let mut tm = term();
    settle(&mut app); // the startup sync-state job, so the log below is in a known order
    // F1 lists the Git commands; picking one runs it.
    let found = crate::panel::filter_commands("git push");
    assert_eq!(found.first().map(String::as_str), Some("Git: Push"));
    assert!(crate::panel::filter_commands("Git:").len() >= GIT_COMMANDS.len());
    // Push with no upstream fails: a notification, and the Git Output has the call.
    run_cmd(&mut app, GitCmd::Push);
    settle(&mut app);
    let s = screen(&mut app, &mut tm);
    assert!(app.gitui.cmds.toast.as_deref().is_some_and(|e| e.contains("no upstream")), "{s}");
    assert!(s.contains("Show Git Output"), "{s}");
    click(&mut app, at(&tm, "Show Git Output"));
    assert_eq!(active_key(&app), OUTPUT_KEY);
    // The log is this panel's own: push looked up HEAD and the upstream, then stopped.
    let log = app.gitui.log.entries();
    let args: Vec<&str> = log.iter().map(|e| e.args.as_str()).collect();
    let i = args.iter().position(|a| a.starts_with("for-each-ref")).expect("push's lookup");
    assert_eq!(
        &args[i - 2..=i],
        ["symbolic-ref -q HEAD", "rev-parse --verify -q HEAD", "for-each-ref --format=%(upstream:remotename)%1f%(upstream:remoteref) refs/heads/main"]
    );
    assert_eq!(log[i].code, Some(0));
    assert!(!args.iter().any(|a| a.starts_with("push")), "no push without an upstream");
    let Some(Doc::Text(b)) = app.docs.get(OUTPUT_KEY) else { panic!() };
    assert_eq!(b.text(), output_text(&app.gitui.log), "the tab shows exactly this log");
    // Another panel in the same process keeps its own log.
    let (t2, r2) = repo("cmds2", "echo b > b.txt; git add .; git commit -qm two");
    let mut other = crate::scm::ui_tests::app(&t2, &r2);
    run_cmd(&mut other, GitCmd::Fetch);
    settle(&mut other);
    assert!(other.gitui.log.entries().iter().any(|e| e.args == "fetch"));
    assert!(!app.gitui.log.entries().iter().any(|e| e.args == "fetch"), "not in this panel's log");
    // New calls appear in an open Git Output.
    run_cmd(&mut app, GitCmd::Fetch);
    settle(&mut app);
    let Some(Doc::Text(b)) = app.docs.get(OUTPUT_KEY) else { panic!() };
    assert!(b.text().contains(" git fetch ("), "follows new calls: {}", b.text());
    let line = b.lines.iter().find(|l| l.contains(" git fetch (")).unwrap();
    assert!(line.len() > 11 && line[..8].chars().all(|c| c.is_ascii_digit() || c == ':') && line[9..].contains(" git fetch"), "time, mark, then the command: {line}");
    // A stalled fetch is cancelled from the status bar: pipes closed, no signal.
    sh(&r, "cd ..; git init -q --bare slow.git; cd r; git remote add origin ../slow.git; git config remote.origin.uploadpack 'sleep 3; git-upload-pack'");
    run_cmd(&mut app, GitCmd::Fetch);
    std::thread::sleep(Duration::from_millis(300));
    screen(&mut app, &mut tm);
    click(&mut app, at(&tm, "Fetching…"));
    let t0 = Instant::now();
    settle(&mut app);
    assert!(t0.elapsed() < Duration::from_secs(2), "cancel did not wait for git");
    assert_eq!(app.msg, "Cancelled");
    assert!(output_text(&app.gitui.log).contains(" git fetch (") && output_text(&app.gitui.log).contains("abandoned)"));
}

#[test]
fn blame_status_item_and_ghost_text() {
    let (t, r) = repo("blame", "printf 'one\\ntwo\\n' > f.txt; git add .; git commit -qm first");
    let mut app = app(&t, &r);
    let mut tm = term();
    app.settings.blame_decoration = true;
    app.open_file(0, "f.txt", false);
    app.focus = Focus::Editor;
    let wait_blame = |app: &mut App| {
        tick(app);
        std::thread::sleep(BLAME_DELAY + Duration::from_millis(30));
        tick(app);
        settle(app);
    };
    wait_blame(&mut app);
    let s = screen(&mut app, &mut tm);
    assert!(s.contains("Tester, now") || s.contains("Tester, 1 minute ago"), "status item: {s}");
    assert!(s.contains("• first"), "ghost text: {s}");
    // An edited line is not committed yet.
    key(&mut app, KeyCode::End, KeyModifiers::NONE);
    typ(&mut app, "!");
    wait_blame(&mut app);
    let s = screen(&mut app, &mut tm);
    assert!(s.contains("You, not committed yet"), "{s}");
    // A reply for a line the cursor has left is dropped, never shown on the wrong line.
    let stale = (key_of(&app), 0, 99);
    let line = BlameLine { hash: Some("abc".into()), author: "Stale".into(), ..Default::default() };
    drain(&mut app, Msg::Blame(stale, Ok(line)));
    let s = screen(&mut app, &mut tm);
    assert!(!s.contains("Stale") && s.contains("You, not committed yet"), "{s}");
    // The setting turns the status item off.
    app.settings.blame_status = false;
    app.settings.blame_decoration = false;
    let s = screen(&mut app, &mut tm);
    assert!(!s.contains("not committed yet"), "{s}");
}

#[test]
fn conflict_actions_resolve_as_one_undoable_edit() {
    let (t, r) = repo(
        "resolve",
        "printf 'a\\nbase\\nz\\n' > f.txt; git add .; git commit -qm base; git checkout -q -b side; printf 'a\\ntheirs\\nz\\n' > f.txt; \
             git commit -qam theirs; git checkout -q main; printf 'a\\nours\\nz\\n' > f.txt; git commit -qam ours; git merge -q side || true",
    );
    let mut app = app(&t, &r);
    let mut tm = term();
    app.open_file(0, "f.txt", false);
    let s = screen(&mut app, &mut tm);
    assert!(s.contains("<<<<<<< HEAD  Current │ Incoming │ Both │ Compare"), "short labels when narrow: {s}");
    let mut tm = ratatui::Terminal::new(ratatui::backend::TestBackend::new(200, 30)).unwrap();
    let s = screen(&mut app, &mut tm);
    for want in ["Accept Current Change", "Accept Incoming Change", "Accept Both Changes", "Compare Changes"] {
        assert!(s.contains(want), "{want}: {s}");
    }
    let (mx, my) = at(&tm, "<<<<<<<");
    let (merge, _) = merge_colors(&app);
    assert_eq!(tm.backend().buffer()[(mx, my)].bg, merge[0], "current header colour");
    let (ox, oy) = at(&tm, "ours");
    assert_eq!(tm.backend().buffer()[(ox, oy)].bg, merge[1], "current content colour");
    click(&mut app, at(&tm, "Compare Changes"));
    assert!(active_key(&app).starts_with("conflict:f.txt:"));
    app.groups[0].active = 0;
    screen(&mut app, &mut tm);
    click(&mut app, at(&tm, "Accept Incoming Change"));
    let text = |app: &App| match app.docs.get("file:f.txt") {
        Some(Doc::Text(b)) => b.text(),
        _ => String::new(),
    };
    assert_eq!(text(&app), "a\ntheirs\nz\n");
    app.focus = Focus::Editor;
    key(&mut app, KeyCode::Char('z'), KeyModifiers::CONTROL);
    assert!(text(&app).contains("<<<<<<< HEAD") && text(&app).contains(">>>>>>> side"), "one undo step: {}", text(&app));
    screen(&mut app, &mut tm);
    click(&mut app, at(&tm, "Accept Both Changes"));
    assert_eq!(text(&app), "a\nours\ntheirs\nz\n");
}

#[test]
fn dont_show_again_edits_settings_json_keeping_comments() {
    use crate::settings::{parse_jsonc, set_bool};
    let t = "{\n    // my theme\n    \"workbench.density\": \"compact\",\n}\n";
    let added = set_bool(t, "git.confirmSync", false);
    assert!(added.contains("// my theme"), "{added}");
    assert_eq!(parse_jsonc(&added).unwrap()["git.confirmSync"], false);
    let flipped = set_bool(&set_bool(&added, "git.confirmSync", true), "git.confirmSync", false);
    assert_eq!(flipped.matches("git.confirmSync").count(), 1, "{flipped}");
    assert_eq!(parse_jsonc(&set_bool("", "git.confirmSync", false)).unwrap()["git.confirmSync"], false);
}

/// The settings.json rewrite either edits exactly the real key or leaves the file byte-identical.
#[test]
fn settings_rewrite_is_safe_or_refused() {
    use crate::settings::{parse_jsonc, write_bool};
    let (t, _r) = repo("setfile", "true");
    let f = t.0.join("settings.json");
    let check = |before: &[u8]| -> (Result<(), String>, Vec<u8>) {
        std::fs::write(&f, before).unwrap();
        let r = write_bool(&f, "git.confirmSync", false);
        (r, std::fs::read(&f).unwrap())
    };
    // The key only in a comment: the real key is added, the comment is untouched.
    let before = "{\n    // \"git.confirmSync\": true,\n    \"a\": 1,\n}\n";
    let (r, after) = check(before.as_bytes());
    let after = String::from_utf8(after).unwrap();
    assert!(r.is_ok() && after.contains("// \"git.confirmSync\": true,"), "{r:?} {after}");
    assert_eq!(parse_jsonc(&after).unwrap()["git.confirmSync"], false);
    // `{` in a comment and in a string before the key: still the object's own brace, real value flipped.
    let before = "// see {docs}\n{\n    \"x\": \"a{b\\\"c\",\n    \"git.confirmSync\": true\n}\n";
    let (r, after) = check(before.as_bytes());
    let after = String::from_utf8(after).unwrap();
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(after, before.replace("\"git.confirmSync\": true", "\"git.confirmSync\": false"));
    // Not UTF-8, or not parseable: refused, byte-identical.
    for bad in [&b"{ \"a\": \"\xff\" }"[..], &b"{ \"a\": }"[..]] {
        let (r, after) = check(bad);
        assert!(r.as_ref().is_err_and(|e| e.contains("manually")), "{r:?}");
        assert_eq!(after, bad);
    }
    // Unreadable: refused, untouched (file mode kept).
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(&f, "{ \"a\": 1 }\n").unwrap();
    std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o000)).unwrap();
    let r = write_bool(&f, "git.confirmSync", false);
    std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
    if std::fs::metadata(&f).is_ok() && unsafe { libc::geteuid() } != 0 {
        assert!(r.is_err(), "{r:?}");
        assert_eq!(std::fs::read(&f).unwrap(), b"{ \"a\": 1 }\n");
    }
    // A symlinked settings.json stays a link; its target gets the key. A missing file is created.
    let target = t.0.join("real.json");
    std::fs::write(&target, "{\n    \"a\": 1,\n}\n").unwrap();
    let link = t.0.join("link.json");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    write_bool(&link, "git.confirmSync", false).unwrap();
    assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
    assert_eq!(parse_jsonc(&std::fs::read_to_string(&target).unwrap()).unwrap()["git.confirmSync"], false);
    let fresh = t.0.join("new/settings.json");
    write_bool(&fresh, "git.confirmSync", false).unwrap();
    assert_eq!(parse_jsonc(&std::fs::read_to_string(&fresh).unwrap()).unwrap()["git.confirmSync"], false);
}

/// Cancel never interrupts a local write: it detaches, git completes, then the panel refreshes.
#[test]
fn cancel_detaches_a_merge_stuck_in_a_slow_hook() {
    let (t, r) = repo(
        "detach",
        "echo a > a.txt; git add .; git commit -qm one; git checkout -q -b side; echo s > s.txt; git add .; git commit -qm s; \
             git checkout -q main; echo m > m.txt; git add .; git commit -qm m; mkdir hooks; \
             printf '#!/bin/sh\\nsleep 1.5\\n' > hooks/pre-merge-commit; chmod +x hooks/pre-merge-commit; git config core.hooksPath hooks",
    );
    let mut app = app(&t, &r);
    settle(&mut app);
    run_op(&mut app, Op::Merge("side".into()));
    std::thread::sleep(Duration::from_millis(300));
    cancel(&mut app);
    assert!(app.gitui.cmds.op.is_none(), "the UI stopped waiting");
    assert_eq!(app.msg, "Cancelled; git is finishing in the background");
    settle(&mut app);
    assert!(app.msg.contains("finished in the background"), "{}", app.msg);
    assert!(!r.join(".git/MERGE_HEAD").exists(), "not left half-merged");
    assert_eq!(git::ops::commit_hover(&r, "HEAD").unwrap().commit.parents.len(), 2, "the merge completed");
}

#[test]
fn one_blame_in_flight_and_late_replies_dropped() {
    let (t, r) = repo("blame1", "printf 'one\\ntwo\\n' > f.txt; git add .; git commit -qm first");
    let mut app = app(&t, &r);
    settle(&mut app);
    app.open_file(0, "f.txt", false);
    app.focus = Focus::Editor;
    tick(&mut app);
    std::thread::sleep(BLAME_DELAY + Duration::from_millis(30));
    tick(&mut app);
    assert!(app.gitui.cmds.blame.inflight);
    // The cursor moves on while that blame runs: nothing new spawns, the reply is dropped.
    key(&mut app, KeyCode::Down, KeyModifiers::NONE);
    tick(&mut app);
    std::thread::sleep(BLAME_DELAY + Duration::from_millis(30));
    assert!(app.gitui.cmds.due().is_none(), "no timer while one is in flight");
    settle(&mut app);
    assert!(app.gitui.cmds.blame.line.is_none(), "the line-0 reply was dropped");
    tick(&mut app);
    settle(&mut app);
    assert_eq!(app.gitui.cmds.blame.line.as_ref().map(|l| l.0 .2), Some(1), "then line 1, once");
}

#[test]
fn stash_ops_refuse_when_the_stash_list_changed() {
    let (t, r) = repo("stashhash", "echo a > a.txt; git add .; git commit -qm one; echo b > b.txt; git stash -q -u");
    let mut app = app(&t, &r);
    settle(&mut app);
    let picked = git::ops::stash_list(&r).unwrap()[0].hash.clone();
    sh(&r, "echo c > c.txt; git stash -q -u");
    run_op(&mut app, Op::StashDrop(0, picked));
    settle(&mut app);
    assert!(app.gitui.cmds.toast.as_deref().is_some_and(|e| e.contains("stash list changed")), "{:?}", app.gitui.cmds.toast);
    assert_eq!(git::ops::stash_list(&r).unwrap().len(), 2, "nothing dropped");
}

#[test]
fn a_panicking_job_still_counts_down() {
    let (t, r) = repo("panicjob", "true");
    let mut app = app(&t, &r);
    settle(&mut app);
    assert!(!app.gitui.busy());
    app.gitui.spawn(|| {
        std::thread::sleep(Duration::from_millis(50));
        panic!("job panics on purpose")
    });
    assert!(app.gitui.busy(), "counted while it runs");
    settle(&mut app);
    assert!(!app.gitui.busy(), "the Reply guard's Msg::Lost counted it back down");
    assert_eq!(app.msg, "a background git job failed");
}

/// No timer outlives its point: after any input settles, `due()` is None or in the future.
#[test]
fn timers_never_stay_past_due() {
    let (t, r) = repo("timers", "printf 'one\\ntwo\\nthree\\n' > f.txt; git add .; git commit -qm first");
    let mut app = app(&t, &r);
    let mut tm = term();
    settle(&mut app);
    // scm::tick is what the loop runs: the hover timer, then actions::tick (blame).
    let ok = |app: &mut App| {
        crate::scm::tick(app);
        settle(app);
        crate::scm::tick(app);
        app.gitui.due().is_none_or(|d| d > Instant::now())
    };
    app.open_file(0, "f.txt", false);
    app.focus = Focus::Editor;
    // Blame line 0, then Down and back Up within the delay (the spin hc-sup5 found).
    tick(&mut app);
    std::thread::sleep(BLAME_DELAY + Duration::from_millis(30));
    tick(&mut app);
    settle(&mut app);
    key(&mut app, KeyCode::Down, KeyModifiers::NONE);
    tick(&mut app);
    key(&mut app, KeyCode::Up, KeyModifiers::NONE);
    std::thread::sleep(BLAME_DELAY + Duration::from_millis(30));
    assert!(ok(&mut app), "blame back on the blamed line");
    assert!(app.gitui.due().is_none(), "nothing left to wait for");
    // A resting pointer: the card opens and its timer is gone; leaving clears a fresh one.
    app.show_side(Side::SCM, false);
    settle(&mut app);
    screen(&mut app, &mut tm);
    let row = at(&tm, "first");
    crate::scm::ui_tests::mouse(&mut app, ratatui::crossterm::event::MouseEventKind::Moved, row);
    std::thread::sleep(crate::scm::HOVER + Duration::from_millis(30));
    assert!(ok(&mut app), "hover fired");
    assert!(app.gitui.card.is_some());
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    crate::scm::ui_tests::mouse(&mut app, ratatui::crossterm::event::MouseEventKind::Moved, row);
    crate::scm::ui_tests::mouse(&mut app, ratatui::crossterm::event::MouseEventKind::Moved, (110, 1));
    std::thread::sleep(crate::scm::HOVER + Duration::from_millis(30));
    assert!(ok(&mut app), "hover left before its delay");
    // Blame with the cursor moving while one is in flight.
    if let Some(i) = app.groups[app.ag].tabs.iter().position(|t| t.key == "file:f.txt") {
        app.groups[app.ag].active = i;
    }
    app.focus = Focus::Editor;
    for _ in 0..3 {
        key(&mut app, KeyCode::Down, KeyModifiers::NONE);
        tick(&mut app);
    }
    std::thread::sleep(BLAME_DELAY + Duration::from_millis(30));
    assert!(ok(&mut app), "after moves during a blame");
}

#[test]
fn tiny_terminals_never_panic_with_pickers_toasts_and_status_items() {
    let (t, r) = repo("tinycmds", &format!("{REMOTE}; echo b >> a.txt"));
    for compact in [false, true] {
        let mut app = app(&t, &r);
        app.settings.compact = compact;
        app.refresh();
        settle(&mut app);
        app.open_file(0, "a.txt", false);
        for w in 20..=44 {
            for h in 3..=16 {
                let mut tm = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
                let mut draw = |app: &mut App| {
                    tm.draw(|f| crate::ui::draw(app, f)).unwrap();
                };
                app.gitui.cmds.toast = Some("error: one\nfatal: two\nthree".into());
                draw(&mut app);
                branch_picker(&mut app);
                draw(&mut app);
                app.gitui.cmds.picker = None;
                ask(&mut app, "Branch name", Input::Branch(None));
                draw(&mut app);
                app.gitui.cmds.picker = None;
                sync_clicked(&mut app);
                draw(&mut app);
                app.prompt = None;
                app.side = Side::SCM;
                draw(&mut app);
                app.side = Side::EXPLORER;
                app.gitui.cmds.toast = None;
            }
        }
    }
}
