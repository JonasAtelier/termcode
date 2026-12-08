//! git's editor in termcode's terminal (Settings, Assist Key: git commit, git rebase -i).
//! term.rs sets core.editor and sequence.editor for its shells (pager::git_env) to `termcode
//! git-editor --command commit|rebase`. git hands it a commit's message file (COMMIT_EDITMSG,
//! MERGE_MSG) or rebase's todo; it asks this termcode (`git.edit`) for the Commit popup as
//! git's editor (scm::commit), waits, writes back what the popup gave and ends. Cancel aborts
//! the commit or the rebase. Other files (a tag's message, a hunk to edit), or no termcode:
//! the editor git would run without termcode.

use crate::scm::commit::Edit;
use crate::panel::App;
use crate::git::pager::own_git;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

/// What git hands its editor.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    /// A commit's (or a merge's) message.
    Commit,
    /// rebase -i's todo.
    Todo,
}

/// A commit's verbs in rebase's todo (their one-letter forms are their first letters).
pub(crate) const VERBS: [&str; 6] = ["pick", "reword", "edit", "squash", "fixup", "drop"];

/// One API request holds 64 KB (api/mod.rs): `git.edit`'s, as sent (escaped), stays under this
/// (else the diff goes, then the user's editor takes the file); git's notes and diff are
/// cut short before.
const MAX_REQUEST: usize = 60 << 10;
const MAX_NOTES: usize = 8 << 10;
const MAX_DIFF: usize = 16 << 10;

/// The file git hands its editor, by its name: a commit's or a merge's message, rebase's
/// todo; anything else (TAG_EDITMSG, a hunk to edit…) is not termcode's.
pub fn kind_of(path: &Path) -> Option<Kind> {
    match path.file_name()?.to_str()? {
        "COMMIT_EDITMSG" | "MERGE_MSG" => Some(Kind::Commit),
        "git-rebase-todo" => Some(Kind::Todo),
        _ => None,
    }
}

/// git's scissors line after its comment mark: everything under it is not the message.
fn scissors() -> String {
    format!(" {0} >8 {0}", "-".repeat(24))
}

/// The comment mark git wrote its notes with: core.commentString / core.commentChar
/// (`config`), else `#`; `auto`: the one before the scissors line, else the one starting
/// the file's last line (git's notes end it).
pub fn comment(config: Option<&str>, text: &str) -> String {
    match config.map(str::trim) {
        Some("auto") => {
            let cut = scissors();
            let from_scissors = text.lines().find_map(|l| l.strip_suffix(&cut)).map(String::from);
            let last = || text.lines().rev().find(|l| !l.trim().is_empty()).and_then(|l| l.chars().next()).map(String::from);
            from_scissors.or_else(last).unwrap_or_else(|| "#".into())
        }
        Some(c) if !c.is_empty() => c.to_string(),
        _ => "#".into(),
    }
}

/// A message file as git wrote it, by its comment mark `c`: what to edit (comment lines
/// out, blank runs as git's cleanup leaves them), git's notes (its comment lines, the mark
/// off) and the --verbose diff under its scissors line.
pub fn split(text: &str, c: &str) -> (String, Vec<String>, Vec<String>) {
    let cut = format!("{c}{}", scissors());
    let (mut msg, mut notes, mut diff): (Vec<&str>, Vec<String>, Vec<String>) = Default::default();
    let mut below = false;
    for l in text.lines() {
        if l == cut {
            below = true;
            continue;
        }
        // As git's strip cleanup (the default) reads it; under another, comment lines may be
        // the message's, and the user's editor takes the file (`prepare`).
        match l.strip_prefix(c) {
            Some(rest) => notes.push(rest.strip_prefix(' ').unwrap_or(rest).to_string()),
            None if below => diff.push(l.to_string()),
            None => {
                let l = l.trim_end();
                if !(l.is_empty() && msg.last().is_none_or(|p| p.is_empty())) {
                    msg.push(l);
                }
            }
        }
    }
    while msg.last() == Some(&"") {
        msg.pop();
    }
    (msg.join("\n"), notes, diff)
}

/// A todo line with the verb `verb` (one of VERBS), in the form the line had (`p` or
/// `pick`); None: not a commit's line (exec, label, merge, update-ref, break…).
pub fn set_verb(line: &str, verb: &str) -> Option<String> {
    let t = line.trim_start();
    let (w, rest) = t.split_once(char::is_whitespace).unwrap_or((t, ""));
    if !VERBS.iter().any(|v| *v == w || (w.len() == 1 && v.starts_with(w))) {
        return None;
    }
    let mut rest = rest.trim_start();
    // fixup -C / -c: fixup's own.
    if !verb.starts_with('f') {
        if let Some(r) = rest.strip_prefix("-C ").or_else(|| rest.strip_prefix("-c ")) {
            rest = r.trim_start();
        }
    }
    let v = if w.len() == 1 { &verb[..1] } else { verb };
    Some(format!("{v} {rest}").trim_end().to_string())
}

static NEXT: AtomicU64 = AtomicU64::new(0);
/// Where the ids start: this run's start time, so after a reload's exec an old
/// `termcode git-editor` never asks after a new window by its old id.
static SEED: OnceLock<u64> = OnceLock::new();

/// `git.edit`: the first call (no `id`) opens the Commit popup as git's editor (`kind`:
/// commit or todo; `message` to edit, git's `notes` and `diff` beside it; `title`,
/// `branch`, `repo`: where git runs; `signoff`: its trailer; `pid`: the waiting
/// `termcode git-editor`; `sent`: api::stamp's, so one it gave up on opens nothing). Then,
/// by `id`: whether it is still open, else what it ended with (`text`, or `cancel`), told once.
pub fn edit(app: &mut App, p: &Value) -> Result<Value, String> {
    if let Some(id) = p["id"].as_u64() {
        if let Some((_, out)) = app.gitui.edit_done.take_if(|(i, _)| *i == id) {
            return Ok(match out {
                Some(text) => json!({"done": true, "text": text}),
                None => json!({"done": true, "cancel": true}),
            });
        }
        let open = app.gitui.dlg.as_ref().and_then(|d| d.edit.as_ref()).is_some_and(|e| e.id == id);
        return Ok(json!({"open": open}));
    }
    // termcode was too slow: its git-editor gave up and runs the user's editor.
    if crate::api::late(p) {
        return Ok(json!({"open": false, "late": true}));
    }
    let kind = if p["kind"] == "todo" { Kind::Todo } else { Kind::Commit };
    // That key off since its terminal started, or no one to see the popup: the user's editor.
    let key = if kind == Kind::Todo { "rebase" } else { "commit" };
    if !app.settings.git_assisted(key) || crate::panel::HEADLESS.load(Ordering::SeqCst) {
        return Ok(json!({"open": false, "off": true}));
    }
    // One git window at a time; one whose git is gone gives way.
    let gone = app.gitui.dlg.as_ref().and_then(|d| d.edit.as_ref()).is_some_and(|e| !crate::api::process_alive(e.pid));
    if app.pager.is_some() || (app.gitui.dlg.is_some() && !gone) {
        return Ok(json!({"open": false, "busy": true}));
    }
    let seed = *SEED.get_or_init(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_millis() as u64));
    let id = seed + NEXT.fetch_add(1, Ordering::SeqCst);
    let s = |k: &str| p[k].as_str().unwrap_or("").to_string();
    let lines = |k: &str| p[k].as_array().map_or_else(Vec::new, |a| a.iter().filter_map(Value::as_str).map(String::from).collect());
    let pid = p["pid"].as_u64().and_then(|n| u32::try_from(n).ok()).unwrap_or(0);
    let allow_empty = p["allow_empty"] == true;
    let e = Edit { id, pid, kind, title: s("title"), branch: s("branch"), repo: s("repo"), notes: lines("notes"), diff: lines("diff"), signoff: s("signoff"), allow_empty };
    crate::scm::commit::open_editor(app, e, &s("message"));
    Ok(json!({"id": id, "open": true}))
}

// ---------------------------------------------------------------- `termcode git-editor`

/// `termcode git-editor --command commit|rebase FILE`: git's editor in termcode's terminal.
/// A commit's message or rebase's todo goes to the termcode of that terminal
/// ($TERMCODE_SOCKET) and comes back as the popup leaves it; anything else, or no termcode,
/// to the editor git would run without termcode.
pub fn run(args: &[String]) -> Result<(), String> {
    let (mut file, mut it) = (None, args.iter());
    while let Some(a) = it.next() {
        if a == "--command" {
            it.next();
        } else {
            file = Some(a.clone());
        }
    }
    let file = file.ok_or("usage: termcode git-editor --command commit|rebase FILE")?;
    let kind = kind_of(Path::new(&file));
    let todo = kind == Some(Kind::Todo);
    let get = |k: &str| std::env::var(k).ok();
    // A todo: the user's own GIT_EDITOR (sequence.editor would beat it), or their own
    // sequence.editor, wins.
    let theirs = todo && (std::env::var_os("GIT_EDITOR").is_some_and(|v| !v.is_empty()) || own_git(&["config", "--get", "sequence.editor"], &get, None).is_some_and(|v| !v.is_empty()));
    let sock = std::env::var_os(crate::api::ENV).filter(|s| !s.is_empty()).map(std::path::PathBuf::from);
    let (Some(_), Some(sock), false) = (kind, sock, theirs) else { return fallback(&file, todo) };
    let git = crate::git::pager::git_args();
    let Some((message, notes, diff)) = prepare(&file, todo, &git, &get, None) else { return fallback(&file, todo) };
    let (branch, repo) = crate::git::pager::where_git_runs();
    let signoff = if todo { String::new() } else { crate::git::ops::signoff_trailer(Path::new(".")).unwrap_or_default() };
    let mut open = json!({
        "kind": if todo { "todo" } else { "commit" },
        "title": crate::git::pager::git_command(),
        "branch": branch,
        "repo": repo,
        "message": message,
        "notes": cap(notes, MAX_NOTES),
        "diff": cap(diff, MAX_DIFF),
        "signoff": signoff,
        "allow_empty": git.iter().any(|a| a == "--allow-empty-message"),
        "pid": std::process::id(),
    });
    // ponytail: one request holds 64 KB; past it the diff goes, then the user's editor.
    if open.to_string().len() > MAX_REQUEST {
        open["diff"] = json!(["…"]);
    }
    if open.to_string().len() > MAX_REQUEST {
        return fallback(&file, todo);
    }
    let call = |p: &Value| -> Result<Value, String> {
        let r = crate::api::rpc(&sock, &json!({"jsonrpc": "2.0", "id": 1, "method": "git.edit", "params": p}))?;
        r.get("result").cloned().ok_or_else(|| r["error"]["message"].as_str().unwrap_or("refused").to_string())
    };
    // Another git's window open: wait for it.
    let mut said = false;
    let id = loop {
        crate::api::stamp(&mut open);
        let Ok(r) = call(&open) else { return fallback(&file, todo) };
        if r["open"] == true {
            break r["id"].as_u64().ok_or("no window")?;
        }
        if r["busy"] != true {
            return fallback(&file, todo);
        }
        if !said {
            // (Not eprintln!: it panics once the terminal is gone.)
            let _ = std::io::Write::write_all(&mut std::io::stderr(), "termcode: waiting for the other git window to close…\n".as_bytes());
            said = true;
        }
        std::thread::sleep(Duration::from_millis(300));
    };
    loop {
        std::thread::sleep(Duration::from_millis(200));
        let r = match call(&json!({"id": id})) {
            Ok(r) => r,
            // termcode slow (stopped, busy): ask again, the popup keeps what was typed.
            Err(e) if keep_waiting(&e, &sock) => continue,
            // Gone (a reload, a crash): nothing written, git aborts.
            Err(_) => return Err("termcode went away: nothing written".into()),
        };
        if r["open"] == true {
            continue;
        }
        if let Some(t) = r["text"].as_str().filter(|_| r["done"] == true) {
            return std::fs::write(&file, format!("{t}\n")).map_err(|e| format!("{file}: {e}"));
        }
        if r["done"] != true {
            return Err("the window closed: nothing written".into());
        }
        // Cancel: an empty message aborts the commit (git says so), unless git allows one;
        // a rebase aborts on its editor failing (an empty todo would wipe a --edit-todo's).
        if !todo && !git.iter().any(|a| a == "--allow-empty-message") {
            return std::fs::write(&file, "").map_err(|e| format!("{file}: {e}"));
        }
        return Err(if todo { "rebase cancelled" } else { "commit cancelled" }.into());
    }
}

/// git's file as the popup takes it (message, notes, diff); None: the user's editor's (not
/// UTF-8, or a commit whose cleanup keeps comment lines). `git`: git's command line; `dir`:
/// where git runs (None: here).
fn prepare(file: &str, todo: bool, git: &[String], get: &dyn Fn(&str) -> Option<String>, dir: Option<&Path>) -> Option<(String, Vec<String>, Vec<String>)> {
    let text = std::fs::read_to_string(file).ok()?;
    let config = |k: &str| own_git(&["config", "--get", k], get, dir).filter(|v| !v.is_empty());
    // Only git's strip cleanup (the default when editing) drops comment lines; under
    // verbatim, whitespace or scissors they may be the message's own.
    if !todo {
        let flag = git.iter().enumerate().filter_map(|(i, a)| a.strip_prefix("--cleanup=").map(String::from).or_else(|| git.get(i + 1).filter(|_| a == "--cleanup").cloned())).next_back();
        if flag.or_else(|| config("commit.cleanup")).is_some_and(|m| !matches!(m.as_str(), "default" | "strip")) {
            return None;
        }
    }
    let c = ["core.commentString", "core.commentChar"].into_iter().find_map(config);
    Some(split(&text, &comment(c.as_deref(), &text)))
}

/// A poll that failed: termcode only slow (no answer in time, its process still there:
/// stopped, busy), so ask again; else gone (its socket refused or missing).
fn keep_waiting(err: &str, sock: &Path) -> bool {
    let owner = sock.file_stem().and_then(|s| s.to_str()).and_then(|s| s.parse::<u32>().ok());
    err.starts_with("no answer") && owner.is_some_and(crate::api::process_alive)
}

/// `lines` up to `room` bytes, then "…".
fn cap(lines: Vec<String>, mut room: usize) -> Vec<String> {
    let mut out = Vec::new();
    for l in lines {
        if l.len() + 1 > room {
            out.push("…".into());
            break;
        }
        room -= l.len() + 1;
        out.push(l);
    }
    out
}

/// The editor git would run without termcode (GIT_EDITOR, core.editor, VISUAL, EDITOR; for a
/// todo GIT_SEQUENCE_EDITOR and sequence.editor first), on `file`, in this terminal.
fn fallback(file: &str, todo: bool) -> Result<(), String> {
    let get = |k: &str| std::env::var(k).ok();
    // Never termcode's own again: it would call itself.
    let var = |v: &str| own_git(&["var", v], &get, None).filter(|e| !e.is_empty() && !e.contains(" git-editor --command "));
    // (git var GIT_SEQUENCE_EDITOR: not in older git; there sequence.editor, then git's editor.)
    let seq = || var("GIT_SEQUENCE_EDITOR").or_else(|| own_git(&["config", "--get", "sequence.editor"], &get, None).filter(|e| !e.is_empty() && !e.contains(" git-editor --command ")));
    let ed = if todo { seq().or_else(|| var("GIT_EDITOR")) } else { var("GIT_EDITOR") }.unwrap_or_else(|| "vi".into());
    let ok = std::process::Command::new("sh").args(["-c", &format!("{ed} \"$@\""), &ed, file]).status().map_err(|e| format!("{ed}: {e}"))?.success();
    if ok { Ok(()) } else { Err(format!("{ed} failed")) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Client, Reply};
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    fn app() -> App {
        App::new(std::env::temp_dir(), None)
    }

    fn lines(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_message_file_splits_into_what_to_edit_and_gits_notes_and_diff() {
        // git commit -v: the message, git's comment lines, its scissors line, the diff.
        let text = "Subject  \n\n\n\nbody\n\n# Please enter the commit message for your changes.\n#\n# On branch main\n# Changes to be committed:\n#\tmodified:   a.txt\n#\n# ------------------------ >8 ------------------------\n# Do not modify or remove the line above.\ndiff --git a/a.txt b/a.txt\n-old\n+new\n";
        let (msg, notes, diff) = split(text, "#");
        assert_eq!(msg, "Subject\n\nbody", "comment lines out, blank runs as git's cleanup leaves them");
        assert_eq!(notes, lines(&["Please enter the commit message for your changes.", "", "On branch main", "Changes to be committed:", "\tmodified:   a.txt", "", "Do not modify or remove the line above."]));
        assert_eq!(diff, lines(&["diff --git a/a.txt b/a.txt", "-old", "+new"]));
        // A squash's message (comments between the commits' messages), with another mark.
        let (msg, notes, diff) = split("; This is a combination of 2 commits.\n; This is the 1st commit message:\n\none\n\n; This is the commit message #2:\n\ntwo\n# kept\n", ";");
        assert_eq!(msg, "one\n\ntwo\n# kept");
        assert_eq!((notes.len(), diff.len()), (3, 0));
        assert_eq!(split("", "#"), (String::new(), Vec::new(), Vec::new()));
    }

    #[test]
    fn the_comment_mark_is_gits_setting_else_hash_and_auto_reads_it_from_the_file() {
        assert_eq!(comment(None, "x\n# y\n"), "#");
        assert_eq!(comment(Some(";"), "x\n# y\n"), ";");
        assert_eq!(comment(Some("//"), ""), "//", "core.commentString");
        assert_eq!(comment(Some("auto"), "#1 fix\n\n; Please enter\n;\n"), ";", "auto: git's notes end the file");
        assert_eq!(comment(Some("auto"), "x\n@ ------------------------ >8 ------------------------\n@ Do not\ndiff --git a/x b/x\n+y\n"), "@", "auto with --verbose: its scissors line");
        assert_eq!(comment(Some("auto"), ""), "#");
    }

    #[test]
    fn only_commit_and_merge_messages_and_rebases_todo_open_in_termcode() {
        let k = |p: &str| kind_of(Path::new(p));
        assert_eq!((k(".git/COMMIT_EDITMSG"), k("/r/.git/worktrees/w/MERGE_MSG")), (Some(Kind::Commit), Some(Kind::Commit)));
        assert_eq!(k("/r/.git/rebase-merge/git-rebase-todo"), Some(Kind::Todo));
        for other in [".git/TAG_EDITMSG", ".git/NOTES_EDITMSG", ".git/addp-hunk-edit.diff", ".git/EDIT_DESCRIPTION", ".git/config", "notes.txt"] {
            assert_eq!(k(other), None, "{other}: the user's editor");
        }
    }

    #[test]
    fn a_verb_key_changes_only_a_commits_line_and_keeps_its_form() {
        assert_eq!(set_verb("pick 1a2b3c4 one", "reword").as_deref(), Some("reword 1a2b3c4 one"));
        assert_eq!(set_verb("p 1a2b3c4 one", "squash").as_deref(), Some("s 1a2b3c4 one"), "rebase.abbreviateCommands: one letter stays one");
        assert_eq!(set_verb("fixup -C 1a2b3c4 one", "pick").as_deref(), Some("pick 1a2b3c4 one"), "-C is fixup's own");
        assert_eq!(set_verb("fixup -C 1a2b3c4 one", "fixup").as_deref(), Some("fixup -C 1a2b3c4 one"));
        assert_eq!(set_verb("d 1a2b3c4 one", "edit").as_deref(), Some("e 1a2b3c4 one"));
        for other in ["exec make test", "x make", "label onto", "reset onto", "merge -C 1a2b3c4 topic", "update-ref refs/heads/x", "break", "b", ""] {
            assert_eq!(set_verb(other, "drop"), None, "{other:?}");
        }
    }

    fn open(app: &mut App, kind: &str) -> Value {
        let p = json!({"kind": kind, "title": "git commit", "branch": "main", "repo": "proj", "message": "fix it", "notes": ["On branch main"], "diff": [], "signoff": "Signed-off-by: T <t@t>", "pid": std::process::id()});
        edit(app, &p).unwrap()
    }

    #[test]
    fn git_edit_opens_one_window_at_a_time_and_tells_its_answer_once() {
        let mut app = app();
        let r = open(&mut app, "commit");
        let id = r["id"].as_u64().expect("an id");
        assert_eq!(r["open"], true);
        let d = app.gitui.dlg.as_ref().expect("the Commit popup");
        assert_eq!((d.msg.text().as_str(), d.edit.as_ref().map(|e| e.id)), ("fix it", Some(id)));
        assert_eq!(open(&mut app, "todo"), json!({"open": false, "busy": true}), "one at a time");
        assert_eq!(edit(&mut app, &json!({"id": id})).unwrap(), json!({"open": true}));
        // Commit: the message, told once.
        crate::scm::commit::key(&mut app, KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL));
        assert!(app.gitui.dlg.is_none());
        assert_eq!(edit(&mut app, &json!({"id": id})).unwrap(), json!({"done": true, "text": "fix it"}));
        assert_eq!(edit(&mut app, &json!({"id": id})).unwrap(), json!({"open": false}), "told once");
        // Esc: cancelled.
        let id = open(&mut app, "todo")["id"].as_u64().unwrap();
        crate::scm::commit::key(&mut app, KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(edit(&mut app, &json!({"id": id})).unwrap(), json!({"done": true, "cancel": true}));
        // A window whose git is gone gives way to the next.
        let id = open(&mut app, "commit")["id"].as_u64().unwrap();
        app.gitui.dlg.as_mut().unwrap().edit.as_mut().unwrap().pid = u32::MAX;
        let r = open(&mut app, "commit");
        assert!(r["open"] == true && r["id"].as_u64() != Some(id), "{r}");
        // The pager's window, or the user's own Commit dialog, keeps it waiting.
        app.gitui.dlg = None;
        crate::git::pager::feed(&mut app, &json!({"title": "git log", "text": ""})).unwrap();
        assert_eq!(open(&mut app, "commit")["busy"], true, "the pager's window");
        app.pager = None;
        // That key off (since its terminal started): the user's editor.
        app.settings.assist_git_off = vec!["rebase".into()];
        assert_eq!(open(&mut app, "todo"), json!({"open": false, "off": true}));
        assert_eq!(open(&mut app, "commit")["open"], true);
    }

    #[test]
    fn an_open_its_git_editor_gave_up_on_opens_no_window() {
        let mut app = app();
        let mut p = json!({"kind": "commit", "message": "x", "pid": std::process::id()});
        crate::api::stamp(&mut p); // as `run` sends it
        let mut gave_up = p.clone();
        gave_up["sent"] = json!(crate::api::mono_ms().saturating_sub(crate::api::ANSWER_WAIT.as_millis() as u64));
        assert_eq!(edit(&mut app, &gave_up).unwrap(), json!({"open": false, "late": true}));
        assert!(app.gitui.dlg.is_none(), "no popup that nobody waits on");
        assert_eq!(edit(&mut app, &p).unwrap()["open"], true, "in time: the popup");
    }

    #[test]
    fn only_programs_from_its_own_terminals_may_open_it() {
        let mut app = app();
        let req = json!({"jsonrpc": "2.0", "id": 1, "method": "git.edit", "params": {"kind": "commit", "message": "x", "pid": 1}});
        let outsider = Client { key: (1, 0), label: "pid 1".into(), ..Client::default() };
        let Reply::Now(v) = crate::api::respond(&mut app, &req, &outsider, true) else { panic!("answered at once") };
        assert!(v["error"]["message"].as_str().unwrap_or("").contains("only from this termcode's terminals"), "{v}");
        assert!(app.gitui.dlg.is_none());
    }

    #[test]
    fn a_message_not_in_utf8_or_whose_cleanup_keeps_comment_lines_goes_to_the_users_editor() {
        let dir = std::env::temp_dir().join(format!("termcode-prepare-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sh = |a: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(&dir).args(a).status().unwrap().success());
        sh(&["init", "-q"]);
        sh(&["config", "commit.cleanup", "default"]);
        let file = dir.join("COMMIT_EDITMSG");
        let file = file.to_str().unwrap();
        let none = |_: &str| None;
        let git = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let prep = |todo, a: &[&str]| prepare(file, todo, &git(a), &none, Some(&dir));
        // git commit -v with a Latin-1 file staged: its diff is not UTF-8.
        std::fs::write(file, b"subject\n# On branch main\n# ------------------------ >8 ------------------------\n+caf\xe9\n").unwrap();
        assert!(prep(false, &["git", "commit", "-v"]).is_none(), "not UTF-8: the user's editor, not an aborted commit");
        // `#123 …`: a comment to git's strip cleanup, the message's own under another.
        std::fs::write(file, "#123 is the issue\n# Please enter the commit message\n").unwrap();
        assert_eq!(prep(false, &["git", "commit"]).map(|p| p.0), Some(String::new()), "strip (the default): a comment, as git reads it");
        assert!(prep(false, &["git", "commit", "--cleanup=strip"]).is_some());
        for a in [&["git", "commit", "--cleanup=scissors"][..], &["git", "commit", "--cleanup", "verbatim"], &["git", "merge", "--cleanup=whitespace"]] {
            assert!(prep(false, a).is_none(), "{a:?}");
        }
        sh(&["config", "commit.cleanup", "scissors"]);
        assert!(prep(false, &["git", "commit"]).is_none(), "commit.cleanup in git's config");
        assert!(prep(false, &["git", "commit", "--cleanup=default"]).is_some(), "the flag over the config");
        assert!(prep(true, &["git", "rebase", "-i"]).is_some(), "a todo's comment lines are always git's");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_poll_with_no_answer_asks_again_while_termcode_is_there_and_ends_once_it_is_gone() {
        let mine = std::path::PathBuf::from(format!("/run/termcode/{}.sock", std::process::id()));
        assert!(keep_waiting("no answer: Resource temporarily unavailable (os error 11)", &mine), "stopped or busy: ask again");
        assert!(!keep_waiting("/run/termcode/1.sock: Connection refused (os error 111)", &mine), "refused: gone");
        assert!(!keep_waiting("/run/termcode/1.sock: No such file or directory (os error 2)", &mine), "no socket: gone");
        assert!(!keep_waiting("no answer: timed out", Path::new("/run/termcode/4294967295.sock")), "its process gone");
        assert!(!keep_waiting("the API is off (termcode.api in settings)", &mine), "refused by the API");
    }

    #[test]
    fn the_users_editor_is_the_one_git_runs_without_termcodes_entries() {
        let dir = std::env::temp_dir().join(format!("termcode-owneditor-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let git = |a: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(&dir).args(a).status().unwrap().success());
        git(&["init", "-q"]);
        git(&["config", "sequence.editor", "myseq"]);
        let env = |theirs: &'static str| {
            move |k: &str| match k {
                "GIT_CONFIG_COUNT" => Some("2".to_string()),
                "GIT_CONFIG_KEY_0" | "GIT_CONFIG_KEY_1" => Some("sequence.editor".to_string()),
                "GIT_CONFIG_VALUE_0" => Some(theirs.to_string()),
                "GIT_CONFIG_VALUE_1" => Some("'/t/termcode' git-editor --command rebase".to_string()),
                _ => None,
            }
        };
        let own = |get: &dyn Fn(&str) -> Option<String>| crate::git::pager::own_git(&["config", "--get", "sequence.editor"], get, Some(&dir));
        assert_eq!(own(&env("other")).as_deref(), Some("other"), "an entry before termcode's counts");
        assert_eq!(own(&env("'/t/termcode' git-editor --command commit")).as_deref(), Some("myseq"), "from termcode's first on, none");
        if std::env::var_os("GIT_SEQUENCE_EDITOR").is_none() {
            let var = crate::git::pager::own_git(&["var", "GIT_SEQUENCE_EDITOR"], &env("'/t/termcode' git-editor --command commit"), Some(&dir));
            assert_eq!(var.as_deref(), Some("myseq"), "the editor git runs without termcode");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
