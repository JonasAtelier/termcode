//! The commit dialog, modelled on git-gui: Unstaged Changes over Staged
//! Changes (Will Commit) on the left, the selected file's side-by-side diff on
//! the right, and below them New Commit / Amend Last Commit, the message
//! editor (subject hint at 50, ruler at 72) and [Rescan] [Sign Off] [Commit]
//! [Commit & Push] [Cancel]. The draft survives Cancel, Esc and restarts.
//! The splitters between the panes drag (VS Code's sashes); their positions
//! are kept as ratios in layout.json, and a double click resets one.
//! As git's editor (`git commit` or `git rebase -i` in termcode's terminal; git/edit.rs)
//! it edits git's message or todo only, git's notes and diff above it in place of the
//! lists, and its Commit or Cancel goes back to the waiting git.

use crate::ui::kit::Look;
use crate::diff;
use crate::editor::{self, Buffer, Pos, View};
use crate::git::{self, ScmFile, Section};
use crate::git::edit::Kind;
use crate::git::ops::CommitOpts;
use crate::panel::{App, DiffDoc, Prompt, PromptAction};
use crate::scm::{GitAct, Msg as ScmMsg};
use crate::theme::{git_color, P};
use crate::ui::{centered, diff_view, fill, fit, popup_block, render_line, row, sash};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::prelude::*;
use ratatui::widgets::Clear;
use std::fs;
use std::path::PathBuf;
use unicode_width::UnicodeWidthStr;

/// git-gui's soft limits: the subject line, and the body ruler.
pub const SUBJECT: usize = 50;
pub const RULER: usize = 72;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Pane {
    Unstaged,
    Staged,
    Message,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Btn {
    Stage,
    StageChanged,
    Unstage,
    New,
    Amend,
    Rescan,
    SignOff,
    Commit,
    CommitPush,
    Cancel,
}

/// The splitters: lists | diff, Unstaged / Staged, upper panes / message.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sash {
    Left,
    Lists,
    Message,
}

pub const SASHES: [Sash; 3] = [Sash::Left, Sash::Lists, Sash::Message];

impl Sash {
    /// Its key in layout.json's `scm.commit_dialog`.
    pub fn name(self) -> &'static str {
        match self {
            Sash::Left => "left",
            Sash::Lists => "lists",
            Sash::Message => "message",
        }
    }
}

/// What a drag must leave: file rows per list, diff columns, message rows, list columns.
const MIN_LIST_ROWS: i32 = 3;
const MIN_DIFF_W: i32 = 20;
const MIN_MSG_H: i32 = 4;
const MIN_LEFT_W: i32 = 12;
/// A file pane: header, rows, buttons.
const MIN_PANE: i32 = MIN_LIST_ROWS + 2;
/// Unstaged, a splitter, Staged.
const MIN_UPPER: i32 = 2 * MIN_PANE + 1;
/// Fixed rows: the message splitter, the mode row, buttons (the note is in the border).
const FIXED_ROWS: i32 = 3;

/// Splitter positions as fractions of their span (`SASHES` order); None: the default.
pub type Ratios = [Option<f64>; 3];

/// `a` of `total` cells near `want`, leaving `min_a` and `min_b`; with no room
/// for both, shared in proportion to them (a drag then changes nothing).
fn split(total: i32, want: i32, min_a: i32, min_b: i32) -> i32 {
    let total = total.max(0);
    if min_a + min_b > total {
        return (total * min_a + (min_a + min_b) / 2) / (min_a + min_b);
    }
    want.clamp(min_a, total - min_b)
}

fn want(r: Option<f64>, total: i32, default: i32) -> i32 {
    r.map_or(default, |f| (f * total as f64).round() as i32)
}

/// The dialog's panes inside `inner` for the splitter `ratios`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geo {
    pub unstaged: Rect,
    pub staged: Rect,
    pub diff: Rect,
    pub mode: Rect,
    pub msg: Rect,
    pub buttons: Rect,
    pub sashes: [Rect; 3],
}

pub fn geometry(inner: Rect, ratios: Ratios) -> Geo {
    let (w, h) = (inner.width as i32, inner.height as i32);
    let rows = h - FIXED_ROWS;
    let msg_h = split(rows, want(ratios[2], rows, (h / 3).clamp(1, 8)), MIN_MSG_H, MIN_UPPER);
    let top_h = (rows - msg_h).max(0);
    let lw = split(w - 1, want(ratios[0], w - 1, (w * 2 / 5).max(w.min(24))), MIN_LEFT_W, MIN_DIFF_W);
    let avail = top_h - 1;
    let un_h = split(avail, want(ratios[1], avail, avail.max(0) / 2), MIN_PANE, MIN_PANE);
    let r = |x: i32, y: i32, rw: i32, rh: i32| Rect::new(inner.x + x as u16, inner.y + y as u16, rw.max(0) as u16, rh.max(0) as u16).intersection(inner);
    let row_at = |y: i32| r(0, y, w, 1);
    Geo {
        unstaged: r(0, 0, lw, un_h),
        staged: r(0, un_h + 1, lw, avail - un_h),
        diff: r(lw + 1, 0, w - lw - 1, top_h),
        mode: row_at(top_h + 1),
        msg: r(0, top_h + 2, w, msg_h),
        buttons: r(1, top_h + 2 + msg_h, w - 1, 1),
        sashes: [r(lw, 0, 1, top_h), r(0, un_h, lw, avail.min(1)), row_at(top_h)],
    }
}

/// The ratio that puts `s` at `p` (clamped as `geometry` draws it), to 3 places.
pub fn ratio_at(inner: Rect, ratios: Ratios, s: Sash, p: Position) -> f64 {
    let (w, h) = (inner.width as i32, inner.height as i32);
    let (dx, dy) = (p.x as i32 - inner.x as i32, p.y as i32 - inner.y as i32);
    let (a, total) = match s {
        Sash::Left => (split(w - 1, dx, MIN_LEFT_W, MIN_DIFF_W), w - 1),
        Sash::Lists => {
            let g = geometry(inner, ratios);
            let avail = g.sashes[0].height as i32 - 1;
            (split(avail, dy, MIN_PANE, MIN_PANE), avail)
        }
        Sash::Message => {
            let rows = h - FIXED_ROWS;
            (split(rows, rows - dy, MIN_MSG_H, MIN_UPPER), rows)
        }
    };
    (a as f64 / total.max(1) as f64 * 1000.0).round() / 1000.0
}

#[derive(Default)]
pub struct DlgHits {
    pub hscroll: Option<crate::panel::ScrollHit>,
    pub btns: Vec<(Rect, Btn)>,
    /// Unstaged and Staged list rows.
    pub lists: [Rect; 2],
    pub msg: Rect,
    pub diff: Rect,
    /// Each side's text area in the diff.
    pub diff_text: Option<[Rect; 2]>,
    /// The dialog inside its border, and its splitters (`SASHES` order).
    pub inner: Rect,
    pub sashes: [Rect; 3],
}

pub enum Msg {
    /// The diff of (list, path).
    Diff(usize, String, DiffDoc),
    /// Stage / unstage finished.
    Staged(Result<String, String>),
    /// The last commit's message, for Amend.
    Amend(Result<String, String>),
    /// The Signed-off-by line, for Sign Off.
    SignOff(Result<String, String>),
    /// The commit (and push) finished: a summary, or git's error.
    Done(Result<String, String>),
}

pub struct CommitDlg {
    pub amend: bool,
    pub msg: Buffer,
    pub view: View,
    /// The new-commit message that Amend replaced; New Commit puts it back.
    stash: Option<String>,
    /// 0: Unstaged Changes, 1: Staged Changes.
    pub lists: [Vec<ScmFile>; 2],
    pub sel: [usize; 2],
    pub off: [usize; 2],
    pub focus: Pane,
    /// The list the diff follows.
    pub side: usize,
    pub diff: Option<DiffDoc>,
    pub diff_view: View,
    pub diff_syntax: crate::ui::DiffSyntax,
    shown: Option<(usize, String)>,
    /// Errors, or the progress of a running commit.
    pub note: String,
    pub busy: bool,
    pub hits: DlgHits,
    /// The splitter being dragged.
    pub drag: Option<Sash>,
    pub hdrag: Option<(crate::panel::ScrollHit, u16)>,
    /// A mouse selection in the message is being dragged.
    pub msg_drag: bool,
    /// A mouse selection in the diff is being dragged.
    pub diff_drag: bool,
    /// The dialog as git's editor (`git commit` typed in the terminal; git/edit.rs).
    pub edit: Option<Edit>,
}

/// git's editor: the file git handed `termcode git-editor`, who waits for the answer.
pub struct Edit {
    pub id: u64,
    /// The waiting `termcode git-editor`.
    pub pid: u32,
    pub kind: Kind,
    /// The git command as typed, its branch and repository.
    pub title: String,
    pub branch: String,
    pub repo: String,
    /// git's comment lines (their mark off), and the --verbose diff: shown, not edited.
    pub notes: Vec<String>,
    pub diff: Vec<String>,
    /// Sign Off's trailer, from git's repository (it may not be termcode's).
    pub signoff: String,
    /// git commit --allow-empty-message: an empty message is git's to take.
    pub allow_empty: bool,
}

fn editable(text: &str) -> (Buffer, View) {
    let mut b = Buffer::from_text(text, "Git Commit", "");
    b.readonly = None;
    let v = View { cursor: Pos::new(0, b.lines[0].len()), ..Default::default() };
    (b, v)
}

fn draft_path(app: &App) -> Option<PathBuf> {
    let dir = app.layout_file.as_ref()?.parent()?;
    let key = crate::parse::lock_key("commit-draft", &app.git_root.as_ref().unwrap_or(&app.root).to_string_lossy());
    Some(dir.join("drafts").join(format!("{key}.txt")))
}

/// Keep the draft in memory and in the state dir (an empty one is removed); git's message
/// (the dialog as git's editor) is none.
fn set_draft(app: &mut App, text: &str) {
    if app.gitui.dlg.as_ref().is_some_and(|d| d.edit.is_some()) {
        return;
    }
    app.gitui.draft = Some(text.to_string());
    let Some(p) = draft_path(app) else { return };
    if text.trim().is_empty() {
        let _ = fs::remove_file(&p);
    } else if let Some(dir) = p.parent() {
        let _ = fs::create_dir_all(dir).and_then(|_| fs::write(&p, text));
    }
}

fn draft(app: &App) -> String {
    app.gitui.draft.clone().or_else(|| draft_path(app).and_then(|p| fs::read_to_string(p).ok())).unwrap_or_default()
}

/// "Add commit": open the dialog with the saved draft.
pub fn open(app: &mut App) {
    if app.git_root.is_none() {
        app.msg = app.no_git_msg();
        return;
    }
    app.gitui.card = None;
    app.gitui.dlg = Some(dlg(&draft(app)));
    relist(app);
    if let Some(d) = app.gitui.dlg.as_mut() {
        d.side = usize::from(d.lists[0].is_empty() && !d.lists[1].is_empty());
    }
    show_diff(app);
}

/// As git's editor (git/edit.rs): `message` to edit beside git's notes, in any repository;
/// git waits for Commit (or Start Rebase) or Cancel.
pub fn open_editor(app: &mut App, e: Edit, message: &str) {
    app.gitui.card = None;
    let mut d = dlg(message);
    d.edit = Some(e);
    app.gitui.dlg = Some(d);
}

fn dlg(text: &str) -> CommitDlg {
    let (msg, view) = editable(text);
    CommitDlg {
        amend: false,
        msg,
        view,
        stash: None,
        lists: [Vec::new(), Vec::new()],
        sel: [0; 2],
        off: [0; 2],
        focus: Pane::Message,
        side: 0,
        diff: None,
        diff_view: View::default(),
        diff_syntax: None,
        shown: None,
        note: String::new(),
        busy: false,
        hits: DlgHits::default(),
        drag: None,
        hdrag: None,
        msg_drag: false,
        diff_drag: false,
        edit: None,
    }
}

/// "Git: Commit (Amend)": the dialog in Amend Last Commit mode.
pub fn open_amend(app: &mut App) {
    open(app);
    set_amend(app, true);
}

/// Refill both lists from the app's status, keeping the selected paths.
pub fn relist(app: &mut App) {
    let pick = |s: Section| app.scm_files.iter().filter(|f| f.section == s).cloned().collect::<Vec<_>>();
    let new = [pick(Section::Changes), pick(Section::Staged)];
    // As git's editor: git's notes, not termcode's lists.
    let Some(d) = app.gitui.dlg.as_mut().filter(|d| d.edit.is_none()) else { return };
    for (k, files) in new.into_iter().enumerate() {
        let keep = d.lists[k].get(d.sel[k]).map(|f| f.path.clone());
        let at = keep.and_then(|p| files.iter().position(|f| f.path == p)).unwrap_or(d.sel[k]);
        d.sel[k] = at.min(files.len().saturating_sub(1));
        d.lists[k] = files;
    }
    d.shown = None;
    show_diff(app);
}

fn rescan(app: &mut App) {
    app.refresh();
    if let Some(d) = app.gitui.dlg.as_mut() {
        d.note.clear();
    }
}

/// Load the diff of the selected file of the list the diff follows.
fn show_diff(app: &mut App) {
    let Some(d) = app.gitui.dlg.as_mut() else { return };
    let side = d.side;
    let Some(f) = d.lists[side].get(d.sel[side]).cloned() else {
        d.diff = None;
        d.shown = None;
        return;
    };
    let want = (side, f.path.clone());
    if d.shown.as_ref() == Some(&want) {
        return;
    }
    d.shown = Some(want);
    d.diff_view = View::default();
    let Some(root) = app.git_root.clone() else { return };
    app.gitui.spawn(move || {
        let (old, new) = git::diff_sides(&root, &f);
        let binary = |b: &[u8]| b[..b.len().min(8000)].contains(&0);
        let (rows, note) = if binary(&old) || binary(&new) {
            (Vec::new(), Some("binary file: no text diff".to_string()))
        } else {
            (diff::align(&String::from_utf8_lossy(&old), &String::from_utf8_lossy(&new)), None)
        };
        let path = f.path.clone();
        ScmMsg::Dlg(Msg::Diff(side, path, DiffDoc { title: f.path.clone(), rows, note, file: f, id: Default::default(), patch: None }))
    });
}

pub fn drain(app: &mut App, m: Msg) {
    match m {
        Msg::Diff(side, path, doc) => {
            if let Some(d) = app.gitui.dlg.as_mut() {
                if d.shown.as_ref() == Some(&(side, path)) {
                    d.diff = Some(doc);
                }
            }
        }
        Msg::Done(Ok(summary)) => {
            app.gitui.dlg = None;
            set_draft(app, "");
            app.msg = summary;
            app.refresh();
        }
        Msg::Done(Err(e)) => {
            if let Some(d) = app.gitui.dlg.as_mut() {
                d.busy = false;
                d.note = e;
            }
            app.refresh();
        }
        Msg::Staged(r) => {
            if let Err(e) = r {
                app.msg = e;
            }
            app.refresh();
        }
        // (Late from a normal dialog just closed: never onto git's editor's.)
        Msg::Amend(r) => {
            let Some(d) = app.gitui.dlg.as_mut().filter(|d| d.edit.is_none()) else { return };
            match r {
                Ok(m) if !d.amend => {
                    d.stash = Some(d.msg.text());
                    set_text(d, &m);
                    d.amend = true;
                }
                Ok(_) => {}
                Err(_) => d.note = "There is no commit to amend.".into(),
            }
        }
        Msg::SignOff(_) if app.gitui.dlg.as_ref().is_some_and(|d| d.edit.is_some()) => {}
        Msg::SignOff(Ok(line)) => add_signoff(app, &line),
        Msg::SignOff(Err(e)) => {
            if let Some(d) = app.gitui.dlg.as_mut() {
                d.note = e;
            }
        }
    }
}

/// Run `job` in the repo on a thread; its message comes back through `drain`.
fn job(app: &mut App, job: impl FnOnce(&std::path::Path) -> Msg + Send + 'static) {
    let Some(g) = app.git_root.clone() else { return };
    app.gitui.spawn(move || ScmMsg::Dlg(job(&g)));
}

/// The same for a job that writes the index: on the index writer, in order.
fn write_job(app: &mut App, label: &str, job: impl FnOnce(&std::path::Path) -> Msg + Send + 'static) {
    let Some(g) = app.git_root.clone() else { return };
    app.gitui.write(label, move || ScmMsg::Dlg(job(&g)));
}

/// Esc / Cancel: close, keeping the draft (a New Commit message, not the amended one).
fn cancel(app: &mut App) {
    let Some(d) = app.gitui.dlg.take() else { return };
    // As git's editor: the commit (or rebase) aborts.
    if let Some(e) = d.edit {
        app.gitui.edit_done = Some((e.id, None));
        return;
    }
    let text = if d.amend { d.stash.unwrap_or_default() } else { d.msg.text() };
    set_draft(app, &text);
}

fn set_text(d: &mut CommitDlg, text: &str) {
    d.msg.select_all(&mut d.view);
    if text.is_empty() {
        d.msg.backspace(&mut d.view);
    } else {
        d.msg.insert(&mut d.view, text);
    }
    d.view.cursor = Pos::new(0, d.msg.lines[0].len());
    d.view.anchor = None;
}

/// Amend: the last message arrives from a job (`Msg::Amend`); New Commit puts the draft back.
fn set_amend(app: &mut App, on: bool) {
    let Some(d) = app.gitui.dlg.as_mut() else { return };
    if on == d.amend {
        return;
    }
    if on {
        return job(app, |g| Msg::Amend(git::ops::last_commit_message(g)));
    }
    let back = d.stash.take().unwrap_or_default();
    set_text(d, &back);
    d.amend = false;
}

/// git-gui's Sign Off: the committer identity comes from a job (`Msg::SignOff`); as git's
/// editor, from git's repository (a todo has none).
fn sign_off(app: &mut App) {
    if let Some(d) = app.gitui.dlg.as_mut().filter(|d| d.edit.is_some()) {
        let line = d.edit.as_ref().filter(|e| e.kind == Kind::Commit).map(|e| e.signoff.clone());
        match line {
            Some(l) if !l.is_empty() => add_signoff(app, &l),
            Some(_) => d.note = "no committer identity: set user.name and user.email".into(),
            None => {}
        }
        return;
    }
    job(app, |g| Msg::SignOff(git::ops::signoff_trailer(g)));
}

/// Add the `Signed-off-by:` line to the message, once.
fn add_signoff(app: &mut App, line: &str) {
    let Some(d) = app.gitui.dlg.as_mut() else { return };
    let text = d.msg.text();
    if text.lines().any(|l| l == line) {
        return;
    }
    let body = text.trim_end();
    // A blank line before the trailer, unless the last paragraph is trailers already.
    let last = body.rsplit("\n\n").next().unwrap_or("");
    let trailers = body.contains("\n\n") && last.lines().all(|l| l.split_once(": ").is_some_and(|(k, _)| !k.contains(' ')));
    let sep = if trailers { "\n" } else { "\n\n" };
    d.msg.select_all(&mut d.view);
    d.msg.insert(&mut d.view, &format!("{body}{sep}{line}"));
    let draft = if d.amend { None } else { Some(d.msg.text()) };
    if let Some(t) = draft {
        set_draft(app, &t);
    }
}

/// Stage (0) or unstage (1) the selected file in a job; the lists follow on `Msg::Staged`.
fn stage_selected(app: &mut App, k: usize) {
    let Some(f) = app.gitui.dlg.as_ref().and_then(|d| d.lists[k].get(d.sel[k]).cloned()) else { return };
    write_job(app, if k == 0 { "stage" } else { "unstage" }, move |g| {
        let r = if k == 0 { git::stage(g, &[f]) } else { git::unstage(g, &[f]) };
        git::ops::refresh_index(g);
        Msg::Staged(r)
    });
}

fn button(app: &mut App, b: Btn) {
    match b {
        Btn::Stage => stage_selected(app, 0),
        Btn::Unstage => stage_selected(app, 1),
        Btn::StageChanged => {
            // Modified and deleted tracked files; untracked and conflicted ones stay.
            let files: Vec<ScmFile> = app.gitui.dlg.as_ref().map_or(Vec::new(), |d| d.lists[0].iter().filter(|f| !matches!(f.letter, 'U' | '!')).cloned().collect());
            if !files.is_empty() {
                write_job(app, "stage", move |g| {
                    let r = git::stage(g, &files);
                    git::ops::refresh_index(g);
                    Msg::Staged(r)
                });
            }
        }
        Btn::New => set_amend(app, false),
        Btn::Amend => set_amend(app, true),
        Btn::Rescan => rescan(app),
        Btn::SignOff => sign_off(app),
        Btn::Commit => commit(app, false),
        Btn::CommitPush => commit(app, true),
        Btn::Cancel => cancel(app),
    }
}

/// Commit (and push): refuse an empty message; with nothing staged offer to stage everything.
fn commit(app: &mut App, push: bool) {
    let Some(d) = app.gitui.dlg.as_mut() else { return };
    // (An empty todo is git's to refuse, an empty message too under --allow-empty-message.)
    if d.edit.as_ref().is_none_or(|e| e.kind == Kind::Commit && !e.allow_empty) && d.msg.text().trim().is_empty() {
        d.note = "Please supply a commit message.".into();
        d.focus = Pane::Message;
        return;
    }
    // As git's editor: the text goes back to git, which commits (or rebases).
    if let Some(e) = &d.edit {
        if !crate::api::process_alive(e.pid) {
            d.note = "git is no longer waiting: the message was not used.".into();
            return;
        }
        let done = (e.id, Some(d.msg.text()));
        app.gitui.dlg = None;
        app.gitui.edit_done = Some(done);
        return;
    }
    if !d.amend && d.lists[1].is_empty() {
        if d.lists[0].iter().all(|f| f.letter == '!') {
            d.note = "No changes to commit.".into();
            return;
        }
        app.prompt = Some(Prompt {
            text: vec!["There are no staged changes to commit.".into(), "Stage all your changes and commit them?".into()],
            buttons: vec![("Yes".into(), PromptAction::Git(GitAct::StageAllCommit { push })), ("Cancel".into(), PromptAction::Cancel)],
            // It would commit files the user may not have meant to include.
            sel: 1,
        });
        return;
    }
    run_commit(app, push, false);
}

/// Commit on a thread; the dialog shows progress and stays modal until it ends.
pub fn run_commit(app: &mut App, push: bool, stage_all: bool) {
    let Some(root) = app.git_root.clone() else { return };
    let Some(d) = app.gitui.dlg.as_mut() else { return };
    let text = d.msg.text();
    let amend = d.amend;
    let files: Vec<ScmFile> = if stage_all { d.lists[0].iter().filter(|f| f.letter != '!').cloned().collect() } else { Vec::new() };
    d.busy = true;
    d.note = if push { "Committing and pushing…" } else { "Committing…" }.into();
    app.gitui.write(if push { "commit and push" } else { "commit" }, move || {
        let run = || -> Result<String, String> {
            if !files.is_empty() {
                git::stage(&root, &files)?;
            }
            git::ops::commit(&root, &text, CommitOpts { amend, ..Default::default() })?;
            git::ops::refresh_index(&root);
            let short = git::ops::log_page(&root, 0, 1).ok().and_then(|p| p.items.first().map(|c| c.short.clone())).unwrap_or_default();
            let done = format!("Committed {short}: {}", text.lines().next().unwrap_or(""));
            if push {
                return Ok(match git::ops::push(&root) {
                    Ok(()) => format!("{done} (pushed)"),
                    Err(e) => format!("{done}; push failed: {}", e.lines().next().unwrap_or("")),
                });
            }
            Ok(done)
        };
        ScmMsg::Dlg(Msg::Done(run()))
    });
}

// ---------------------------------------------------------------- input

/// The rows above the message: the diff's, or (as git's editor) git's notes and diff.
fn upper_rows(d: &CommitDlg) -> usize {
    d.edit.as_ref().map_or_else(|| d.diff.as_ref().map_or(0, |x| x.rows.len()), |e| e.notes.len() + e.diff.len())
}

fn next_pane(p: Pane, back: bool) -> Pane {
    let order = [Pane::Message, Pane::Unstaged, Pane::Staged];
    let i = order.iter().position(|x| *x == p).unwrap_or(0);
    order[(i + if back { 2 } else { 1 }) % 3]
}

pub fn key(app: &mut App, k: KeyEvent) {
    let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
    let alt = k.modifiers.contains(KeyModifiers::ALT);
    let shift = k.modifiers.contains(KeyModifiers::SHIFT);
    let Some(d) = app.gitui.dlg.as_mut() else { return };
    if d.busy {
        return;
    }
    match k.code {
        KeyCode::Esc => return cancel(app),
        // Ctrl+Enter is git-gui's commit key; legacy terminals send it as Enter, so Alt+Enter too.
        KeyCode::Enter if ctrl || alt => return commit(app, false),
        KeyCode::F(5) if d.edit.is_none() => return rescan(app),
        KeyCode::Char('s') if ctrl => return sign_off(app),
        KeyCode::Char('q') if ctrl => {
            cancel(app);
            return app.request_quit();
        }
        // As git's editor: the message is all there is to edit.
        KeyCode::Tab | KeyCode::BackTab if d.edit.is_some() => return,
        KeyCode::Tab | KeyCode::BackTab => {
            d.focus = next_pane(d.focus, k.code == KeyCode::BackTab);
            if d.focus != Pane::Message {
                d.side = usize::from(d.focus == Pane::Staged);
                show_diff(app);
            }
            return;
        }
        KeyCode::PageUp | KeyCode::PageDown if d.focus != Pane::Message || d.edit.is_some() => {
            let page = d.hits.diff.height.max(1) as isize;
            let dir = if k.code == KeyCode::PageUp { -page } else { page };
            let n = upper_rows(d);
            d.diff_view.scroll = (d.diff_view.scroll as isize + dir).clamp(0, n.saturating_sub(1) as isize) as usize;
            return;
        }
        _ => {}
    }
    if d.focus != Pane::Message {
        let l = usize::from(d.focus == Pane::Staged);
        let n = d.lists[l].len();
        // Ctrl+C copies what is selected in the diff; Ctrl+A selects its side.
        match k.code {
            KeyCode::Char('c' | 'C') if ctrl => {
                let Some(text) = d.diff.as_ref().and_then(|doc| crate::panel::diff_selected_text(doc, &d.diff_view)).filter(|t| !t.is_empty()) else { return };
                app.msg = format!("copied via {}", crate::panel::clipboard_set(&text));
                app.clip = text;
                return;
            }
            KeyCode::Char('a' | 'A') if ctrl => {
                if let Some(doc) = &d.diff {
                    if let Some(last) = doc.rows.len().checked_sub(1) {
                        let end = crate::panel::diff_cell(doc, last, d.diff_view.side).map_or(0, str::len);
                        (d.diff_view.anchor, d.diff_view.cursor) = (Some(Pos::new(0, 0)), Pos::new(last, end));
                    }
                }
                return;
            }
            _ => {}
        }
        match k.code {
            KeyCode::Up => d.sel[l] = d.sel[l].saturating_sub(1),
            KeyCode::Down => d.sel[l] = (d.sel[l] + 1).min(n.saturating_sub(1)),
            KeyCode::Home => d.sel[l] = 0,
            KeyCode::End => d.sel[l] = n.saturating_sub(1),
            KeyCode::Enter | KeyCode::Char(' ') => return stage_selected(app, l),
            _ => return,
        }
        d.side = l;
        return show_diff(app);
    }
    if let KeyCode::Char(c @ ('c' | 'x' | 'v' | 'C' | 'X' | 'V')) = k.code {
        if ctrl {
            return clip_key(app, c.to_ascii_lowercase());
        }
    }
    let todo = d.edit.as_ref().is_some_and(|e| e.kind == Kind::Todo);
    let (b, v) = (&mut d.msg, &mut d.view);
    let before = b.version();
    match k.code {
        KeyCode::Char(c) if ctrl => match c.to_ascii_lowercase() {
            'a' => b.select_all(v),
            'z' => {
                b.undo(v);
            }
            'y' => {
                b.redo(v);
            }
            _ => return,
        },
        KeyCode::Char(c) if alt && todo => set_verbs(b, v, c),
        KeyCode::Char(_) if alt => return,
        KeyCode::Char(c) => b.insert(v, &c.to_string()),
        KeyCode::Enter => b.insert(v, "\n"),
        KeyCode::Backspace => b.backspace(v),
        KeyCode::Delete => b.delete(v),
        KeyCode::Left => b.left(v, shift, ctrl),
        KeyCode::Right => b.right(v, shift, ctrl),
        KeyCode::Up | KeyCode::Down if alt => b.move_lines(v, k.code == KeyCode::Down),
        KeyCode::Up => b.vertical(v, -1, shift),
        KeyCode::Down => b.vertical(v, 1, shift),
        KeyCode::Home => b.home(v, shift),
        KeyCode::End => b.end_of_line(v, shift),
        _ => return,
    }
    if b.version() != before && !d.amend {
        let t = b.text();
        set_draft(app, &t);
    }
}

/// Alt+P/R/E/S/F/D in rebase's todo: pick, reword, edit, squash, fixup or drop on the
/// caret's (or the selection's) lines that are a commit's.
fn set_verbs(b: &mut Buffer, v: &mut View, key: char) {
    let Some(verb) = crate::git::edit::VERBS.into_iter().find(|w| w.starts_with(key.to_ascii_lowercase())) else { return };
    let (a, e) = v.selection().map_or((v.cursor.line, v.cursor.line), |(a, e)| (a.line, e.line));
    for i in a..=e.min(b.lines.len() - 1) {
        let Some(line) = crate::git::edit::set_verb(&b.lines[i], verb) else { continue };
        b.move_to(v, Pos::new(i, 0), false);
        b.move_to(v, Pos::new(i, b.lines[i].len()), true);
        b.insert(v, &line);
    }
}

/// Ctrl+C / Ctrl+X the message's selection; Ctrl+V the clipboard into it.
fn clip_key(app: &mut App, c: char) {
    if c == 'v' {
        let t = crate::panel::clipboard_get().unwrap_or_else(|| app.clip.clone());
        return paste(app, &t);
    }
    let Some(d) = app.gitui.dlg.as_mut() else { return };
    let Some(text) = d.msg.selected_text(&d.view).filter(|t| !t.is_empty()) else { return };
    if c == 'x' {
        d.msg.backspace(&mut d.view);
        if !d.amend {
            let t = d.msg.text();
            set_draft(app, &t);
        }
    }
    app.msg = format!("{} via {}", if c == 'x' { "cut" } else { "copied" }, crate::panel::clipboard_set(&text));
    app.clip = text;
}

/// The message position under `p`; past an edge, the line beyond it (a drag scrolls).
fn msg_pos(d: &CommitDlg, p: Position) -> Pos {
    let m = d.hits.msg;
    let y = if p.y < m.y { d.view.scroll.saturating_sub(1) } else { d.view.scroll + (p.y - m.y).min(m.height) as usize };
    let line = y.min(d.msg.lines.len() - 1);
    let x = d.view.hscroll + p.x.saturating_sub(m.x + 1) as usize;
    Pos::new(line, editor::byte_at_display(&d.msg.lines[line], x))
}

pub fn paste(app: &mut App, text: &str) {
    let Some(d) = app.gitui.dlg.as_mut() else { return };
    if d.busy || d.focus != Pane::Message {
        return;
    }
    d.msg.insert(&mut d.view, text);
    if !d.amend {
        let t = d.msg.text();
        set_draft(app, &t);
    }
}

pub fn click(app: &mut App, p: Position, double: bool) {
    let Some(d) = app.gitui.dlg.as_mut() else { return };
    if d.busy {
        return;
    }
    if let Some(sb) = d.hits.hscroll.filter(|s| s.track.contains(p)) {
        match crate::ui::decor::track_hit(p.x - sb.track.x, sb.slider) {
            crate::ui::decor::TrackHit::PageUp => d.diff_view.hscroll = d.diff_view.hscroll.saturating_sub(sb.page),
            crate::ui::decor::TrackHit::PageDown => d.diff_view.hscroll = (d.diff_view.hscroll + sb.page).min(sb.max_off),
            crate::ui::decor::TrackHit::Slider(grab) => d.hdrag = Some((sb, grab)),
        }
        return;
    }
    if let Some(i) = d.hits.sashes.iter().position(|r| r.contains(p)) {
        if double {
            app.gitui.dlg_split[i] = None; // back to the default
            return app.save_layout();
        }
        d.drag = Some(SASHES[i]);
        return;
    }
    if let Some(&(_, b)) = d.hits.btns.iter().find(|(r, _)| r.contains(p)) {
        return button(app, b);
    }
    for k in 0..2 {
        let r = d.hits.lists[k];
        if r.contains(p) {
            let i = d.off[k] + (p.y - r.y) as usize;
            if i < d.lists[k].len() {
                d.sel[k] = i;
                d.side = k;
                d.focus = if k == 0 { Pane::Unstaged } else { Pane::Staged };
                if double {
                    return stage_selected(app, k);
                }
                show_diff(app);
            }
            return;
        }
    }
    if let Some(texts) = d.hits.diff_text.filter(|_| d.hits.diff.contains(p)) {
        // A press in the diff: the cursor on the side under it (a double-click: the word);
        // a drag selects on that side. The keys go to the file list.
        let side = u8::from(p.x >= texts[0].right());
        let Some(doc) = d.diff.as_ref() else { return };
        let Some(at) = crate::panel::diff_pos_in(doc, &d.diff_view, p, texts, side) else { return };
        let v = &mut d.diff_view;
        let word = crate::panel::diff_cell(doc, at.line, side).and_then(|t| editor::word_at(t, at.col)).filter(|_| double);
        let (a, c) = word.unwrap_or((at.col, at.col));
        (v.side, v.anchor, v.cursor) = (side, (a != c).then_some(Pos::new(at.line, a)), Pos::new(at.line, c));
        d.diff_drag = !double;
        if d.focus == Pane::Message {
            d.focus = if d.side == 0 { Pane::Unstaged } else { Pane::Staged };
        }
        return;
    }
    let m = d.hits.msg;
    if m.contains(p) {
        d.focus = Pane::Message;
        let at = msg_pos(d, p);
        d.view.want_x = None;
        if double {
            d.msg.select_word(&mut d.view, at);
        } else {
            d.msg.move_to(&mut d.view, at, false);
            d.msg_drag = true;
        }
    }
}

/// Dragging a splitter: true while one is held.
pub fn drag(app: &mut App, p: Position) -> bool {
    let Some(d) = app.gitui.dlg.as_mut() else { return false };
    if let Some((sb, grab)) = d.hdrag {
        d.diff_view.hscroll = crate::ui::decor::drag_offset(p.x as i32 - sb.track.x as i32, grab, sb.track.width, sb.slider.1, sb.max_off);
        return true;
    }
    if d.msg_drag {
        let at = msg_pos(d, p);
        d.msg.move_to(&mut d.view, at, true);
        return true;
    }
    if let (true, Some(texts), Some(doc)) = (d.diff_drag, d.hits.diff_text, d.diff.as_ref()) {
        // Past the top or bottom edge it scrolls.
        let r = d.hits.diff;
        let v = &mut d.diff_view;
        if p.y < r.y {
            v.scroll = v.scroll.saturating_sub(1);
        } else if p.y >= r.bottom() {
            v.scroll = (v.scroll + 1).min(doc.rows.len().saturating_sub(1));
        }
        let q = Position::new(p.x, p.y.clamp(r.y, r.bottom().saturating_sub(1)));
        if let Some(at) = crate::panel::diff_pos_in(doc, v, q, texts, v.side) {
            v.anchor.get_or_insert(v.cursor);
            v.cursor = at;
        }
        return true;
    }
    let Some(s) = d.drag else { return false };
    let r = ratio_at(d.hits.inner, app.gitui.dlg_split, s, p);
    app.gitui.dlg_split[s as usize] = Some(r);
    true
}

/// Releasing a splitter keeps its position in layout.json.
pub fn release(app: &mut App) -> bool {
    if app.gitui.dlg.as_mut().and_then(|d| d.hdrag.take()).is_some() { return true; }
    if app.gitui.dlg.as_mut().is_some_and(|d| std::mem::take(&mut d.msg_drag) | std::mem::take(&mut d.diff_drag)) {
        return true;
    }
    if app.gitui.dlg.as_mut().and_then(|d| d.drag.take()).is_none() {
        return false;
    }
    app.save_layout();
    true
}

pub fn wheel(app: &mut App, p: Position, delta: isize) {
    let Some(d) = app.gitui.dlg.as_mut() else { return };
    let step = |v: usize, n: usize| (v as isize + delta).clamp(0, n.saturating_sub(1) as isize) as usize;
    if let Some(sb) = d.hits.hscroll.filter(|s| s.track.contains(p)) {
        d.diff_view.hscroll = d.diff_view.hscroll.saturating_add_signed(delta).min(sb.max_off);
    } else if d.hits.diff.contains(p) {
        let n = upper_rows(d);
        d.diff_view.scroll = step(d.diff_view.scroll, n);
    } else if d.hits.msg.contains(p) {
        d.view.scroll = step(d.view.scroll, d.msg.lines.len());
    } else {
        for k in 0..2 {
            if d.hits.lists[k].contains(p) {
                let h = d.hits.lists[k].height as usize;
                d.off[k] = step(d.off[k], d.lists[k].len().saturating_sub(h) + 1);
            }
        }
    }
}

pub fn hwheel(app: &mut App, p: Position, delta: isize) -> bool {
    let Some(d) = app.gitui.dlg.as_mut() else { return false };
    if !d.busy && d.hits.diff.contains(p) {
        d.diff_view.hscroll = d.diff_view.hscroll.saturating_add_signed(delta);
        return true;
    }
    false
}

// ---------------------------------------------------------------- drawing

/// Buttons left to right from `r`'s first cell (the kit's); each is drawn and hit only
/// where it fits.
fn buttons(f: &mut Frame, hits: &mut Vec<(Rect, Btn)>, r: Rect, items: &[(&str, Btn, bool)]) {
    let looks: Vec<(&str, Look)> = items.iter().map(|&(l, _, primary)| (l, if primary { Look::Primary } else { Look::Secondary })).collect();
    for (br, (_, b, _)) in crate::ui::kit::button_row(f, r, &looks, P.widget_bg).into_iter().zip(items) {
        if br.is_empty() {
            break;
        }
        hits.push((br, *b));
    }
}

fn file_pane(f: &mut Frame, d: &mut CommitDlg, k: usize, r: Rect, title: &str, btns: &[(&str, Btn, bool)]) {
    if r.height == 0 {
        return;
    }
    let focused = d.focus == if k == 0 { Pane::Unstaged } else { Pane::Staged };
    let hdr = Rect::new(r.x, r.y, r.width, 1);
    let st = Style::new().fg(if focused { P.focus_border } else { P.widget_fg }).bold();
    row(f, hdr, P.section_bg, vec![Span::styled(fit(&format!(" {title}"), r.width as usize), st)]);
    let list = Rect::new(r.x, r.y + 1, r.width, r.height.saturating_sub(2));
    d.hits.lists[k] = list;
    let h = list.height as usize;
    if d.sel[k] < d.off[k] {
        d.off[k] = d.sel[k];
    } else if h > 0 && d.sel[k] >= d.off[k] + h {
        d.off[k] = d.sel[k] + 1 - h;
    }
    for (i, file) in d.lists[k].iter().enumerate().skip(d.off[k]).take(h) {
        let rr = Rect::new(list.x, list.y + (i - d.off[k]) as u16, list.width, 1);
        let bg = match (i == d.sel[k], focused) {
            (true, true) => P.list_active_bg,
            (true, false) => P.list_inactive_bg,
            _ => P.widget_bg,
        };
        let c = git_color(file.letter);
        row(f, rr, bg, vec![Span::styled(format!(" {} ", file.letter), Style::new().fg(c)), Span::styled(fit(&file.path, (rr.width as usize).saturating_sub(4)), Style::new().fg(c))]);
        if i == d.sel[k] {
            crate::ui::pixels::round_box(f, rr, P.widget_bg);
        }
    }
    if d.lists[k].is_empty() && h > 0 {
        row(f, Rect::new(list.x, list.y, list.width, 1), P.widget_bg, vec![Span::styled(" (none)", Style::new().fg(P.dim))]);
    }
    if r.height >= 2 {
        buttons(f, &mut d.hits.btns, Rect::new(r.x + 1, r.bottom() - 1, r.width.saturating_sub(1), 1), btns);
    }
}

pub fn draw(app: &mut App, f: &mut Frame, area: Rect) {
    let comfy = !app.settings.compact;
    let gap = app.settings.spacing.editor_padding;
    let (ratios, hover) = (app.gitui.dlg_split, app.hover);
    let Some(d) = app.gitui.dlg.as_mut() else { return };
    // Over everything: no caret behind it shows through.
    crate::ui::cover();
    d.hits = DlgHits::default();
    // Five rows clear above and below it (the title and status bars stay in view).
    let outer = centered(area, area.width.saturating_sub(4).min(160), area.height.saturating_sub(10), false);
    if outer.width < 24 || outer.height < 8 {
        return;
    }
    f.render_widget(Clear, outer);
    // The note (an error, or the commit under way) sits in the bottom border: no row is
    // kept empty for it under the buttons.
    let mut block = popup_block(P.widget_bg, P.widget_fg, (1, 0));
    if !d.note.is_empty() {
        let c = if d.busy { P.dim } else { P.error_fg };
        let note = fit(&format!(" {} ", d.note), outer.width.saturating_sub(4) as usize);
        block = block.title_bottom(Line::from(Span::styled(note, Style::new().fg(c).bg(P.widget_bg))));
    }
    let inner = block.inner(outer);
    f.render_widget(block, outer);
    let todo = d.edit.as_ref().is_some_and(|e| e.kind == Kind::Todo);
    let title = if todo { "Rebase" } else { "Commit" };
    let inner = crate::ui::kit::title_row(f, inner, Span::styled(title, Style::new().fg(P.widget_fg).bg(P.widget_bg).bold()));
    // Lists | diff over the message splitter, the mode row, message, buttons. As git's
    // editor: git's notes over them, no splitter to drag; a todo gets two thirds.
    let g = geometry(inner, if todo { [None, None, Some(0.66)] } else { ratios });
    d.hits.inner = inner;
    let mode = g.mode;
    let mut x = mode.x + 1;
    if let Some(e) = &d.edit {
        sash(f, g.sashes[2], false, P.widget_border, P.widget_bg);
        let top = Rect::new(inner.x, inner.y, inner.width, g.sashes[2].y.saturating_sub(inner.y));
        d.hits.diff = top;
        notes(f, e, &mut d.diff_view.scroll, top);
        // The git command as typed, where it runs.
        let mut head = vec![Span::styled(format!(" {}", e.title), Style::new().fg(P.widget_fg).bold())];
        if !e.branch.is_empty() {
            head.push(Span::styled(format!("   {} {}", crate::theme::icons().branch, e.branch), Style::new().fg(P.focus_border).bold()));
        }
        if !e.repo.is_empty() {
            head.push(Span::styled(format!("   {}", e.repo), Style::new().fg(P.dim)));
        }
        let head = Line::from(head);
        x = mode.x + head.width() as u16 + 2;
        f.render_widget(head, mode);
    } else {
        draw_upper(f, d, g, hover, comfy, gap);
        for (label, b, on) in [("New Commit", Btn::New, !d.amend), ("Amend Last Commit", Btn::Amend, d.amend)] {
            let radio = if on { "(•)" } else { "( )" };
            let t = format!("{radio} {label}");
            let r = Rect::new(x, mode.y, t.width() as u16, 1).intersection(mode);
            f.render_widget(Span::styled(t.clone(), Style::new().fg(P.widget_fg)), r);
            crate::ui::kit::radio_px(f, Rect::new(r.x, r.y, 3, 1).intersection(r), on);
            d.hits.btns.push((r, b));
            x += t.width() as u16 + 3;
        }
    }
    let subject = d.msg.lines[0].chars().count();
    let hint = format!("Subject {subject}/{SUBJECT} ");
    let hc = if subject > SUBJECT { P.git_modified } else { P.dim };
    if !todo && mode.width as usize > x.saturating_sub(mode.x) as usize + hint.width() {
        f.render_widget(Span::styled(hint.clone(), Style::new().fg(hc)), Rect::new(mode.right() - hint.width() as u16, mode.y, hint.width() as u16, 1));
    }
    message(f, d, g.msg);
    let items: &[(&str, Btn, bool)] = match d.edit.as_ref().map(|e| e.kind) {
        None => &[("Rescan", Btn::Rescan, false), ("Sign Off", Btn::SignOff, false), ("Commit", Btn::Commit, true), ("Commit & Push", Btn::CommitPush, false), ("Cancel", Btn::Cancel, false)],
        // git's command decides amend; git, not termcode, commits (so no push after it).
        Some(Kind::Commit) => &[("Sign Off", Btn::SignOff, false), ("Commit", Btn::Commit, true), ("Cancel", Btn::Cancel, false)],
        Some(Kind::Todo) => &[("Start Rebase", Btn::Commit, true), ("Cancel", Btn::Cancel, false)],
    };
    if g.buttons.height > 0 {
        buttons(f, &mut d.hits.btns, g.buttons, items);
    }
}

/// The splitters, the file lists and the selected file's diff.
fn draw_upper(f: &mut Frame, d: &mut CommitDlg, g: Geo, hover: Option<Position>, comfy: bool, gap: u16) {
    let diff = g.diff;
    d.hits.sashes = g.sashes;
    for (s, r) in SASHES.into_iter().zip(g.sashes) {
        sash(f, r, d.drag == Some(s) || hover.is_some_and(|p| r.contains(p)), P.widget_border, P.widget_bg);
    }
    file_pane(f, d, 0, g.unstaged, "Unstaged Changes", &[("Stage →", Btn::Stage, false), ("Stage Changed", Btn::StageChanged, false)]);
    file_pane(f, d, 1, g.staged, "Staged Changes (Will Commit)", &[("← Unstage", Btn::Unstage, false)]);
    if diff.width > 4 && diff.height > 1 {
        let name = d.lists[d.side].get(d.sel[d.side]).map_or(String::new(), |f| f.path.clone());
        let which = if d.side == 0 { "Working Tree" } else { "Index" };
        let title = if name.is_empty() { " No file selected".to_string() } else { format!(" {name} ({which})") };
        row(f, Rect::new(diff.x, diff.y, diff.width, 1), P.section_bg, vec![Span::styled(fit(&title, diff.width as usize), Style::new().fg(P.widget_fg))]);
        let body = Rect::new(diff.x, diff.y + 1, diff.width, diff.height - 1);
        d.hits.diff = body;
        fill(f, body, P.editor_bg);
        if let Some(doc) = &d.diff {
            let (_, _, texts, hsb, _) = diff_view(f, doc, &mut d.diff_view, body, P.slider, u16::from(comfy), gap, &[], None, true, &mut d.diff_syntax, None, false);
            (d.hits.hscroll, d.hits.diff_text) = (hsb, texts);
            if let Some(sb) = hsb {
                let color = if d.hdrag.is_some() { P.slider_active } else if hover.is_some_and(|p| sb.track.contains(p)) { P.slider_hover } else { P.slider };
                crate::ui::paint_slider(f, sb.track, sb.slider, color);
            }
        }
    }
}

/// As git's editor: git's notes (dim) and its --verbose diff, read-only, from row `scroll`.
fn notes(f: &mut Frame, e: &Edit, scroll: &mut usize, r: Rect) {
    fill(f, r, P.editor_bg);
    *scroll = (*scroll).min((e.notes.len() + e.diff.len()).saturating_sub(1));
    let diff = |l: &str| match l.as_bytes().first() {
        _ if l.starts_with("diff ") || l.starts_with("+++") || l.starts_with("---") => Style::new().fg(P.editor_fg).bold(),
        Some(b'+') => Style::new().fg(P.git_added),
        Some(b'-') => Style::new().fg(P.git_deleted),
        Some(b'@') => Style::new().fg(P.focus_border),
        _ => Style::new().fg(P.editor_fg),
    };
    let rows = e.notes.iter().map(|l| (l, Style::new().fg(P.dim))).chain(e.diff.iter().map(|l| (l, diff(l))));
    for (k, (l, st)) in rows.skip(*scroll).take(r.height as usize).enumerate() {
        let t = fit(&format!(" {}", l.replace('\t', "    ")), r.width as usize);
        f.render_widget(Span::styled(t, st.bg(P.editor_bg)), Rect::new(r.x, r.y + k as u16, r.width, 1));
    }
}

/// The message editor: selection, caret, and a faint ruler at column 72.
fn message(f: &mut Frame, d: &mut CommitDlg, r: Rect) {
    d.hits.msg = r;
    fill(f, r, P.input_bg);
    if r.height == 0 || r.width < 3 {
        return;
    }
    let todo = d.edit.as_ref().is_some_and(|e| e.kind == Kind::Todo);
    let (b, v) = (&d.msg, &mut d.view);
    let c = b.clamp(v.cursor);
    // A blank column each side: the box's rounded corners (ui::pixels) go there.
    let (h, w) = (r.height as usize, (r.width - 2) as usize);
    if c.line < v.scroll {
        v.scroll = c.line;
    } else if c.line >= v.scroll + h {
        v.scroll = c.line + 1 - h;
    }
    let cx = editor::display_col(&b.lines[c.line], c.col);
    if cx < v.hscroll {
        v.hscroll = cx;
    } else if cx >= v.hscroll + w {
        v.hscroll = cx + 1 - w;
    }
    if b.text().is_empty() {
        let ph = if todo { "Empty: nothing left to do" } else { "Message (subject, blank line, body)" };
        f.render_widget(Span::styled(fit(&format!(" {ph}"), r.width as usize), Style::new().fg(P.placeholder)), r);
    }
    let sel = v.selection();
    for k in 0..h {
        let i = v.scroll + k;
        let Some(line) = b.lines.get(i) else { break };
        let mut overlays = Vec::new();
        if let Some((a, e)) = sel.filter(|(a, e)| a.line <= i && i <= e.line) {
            let s = if a.line == i { a.col } else { 0 };
            let t = if e.line == i { e.col } else { line.len() };
            overlays.push((s, t, P.selection));
        }
        let lr = Rect::new(r.x + 1, r.y + k as u16, r.width - 1, 1);
        if !line.is_empty() {
            f.render_widget(render_line(line, None, &overlays, None, v.hscroll, w, Style::new().fg(P.input_fg).bg(P.input_bg)), lr);
        }
        if !todo && RULER >= v.hscroll && RULER - v.hscroll < w {
            let cell = &mut f.buffer_mut()[(lr.x + (RULER - v.hscroll) as u16, lr.y)];
            if cell.symbol() == " " {
                cell.set_symbol("│").set_fg(P.guide);
            }
        }
    }
    if d.focus == Pane::Message && c.line >= v.scroll && c.line < v.scroll + h {
        crate::ui::caret((r.x + 1 + (cx - v.hscroll) as u16, r.y + (c.line - v.scroll) as u16));
    }
    crate::ui::pixels::round_box(f, r, P.widget_bg);
}

#[cfg(test)]
#[path = "commit_tests.rs"]
mod tests;
