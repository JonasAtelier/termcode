//! Source Control view, VS Code style: the CHANGES pane (an "Add commit"
//! button over Merge Changes, Staged Changes and Changes) above the GRAPH
//! pane, the Explorer's TIMELINE pane, the commit hover card, and the commit
//! message dialog (`commit`). Git work runs
//! on threads; `drain` folds the results in on the UI thread.
//!
//! The CHANGES list reuses the sidebar's list state (`sel`/`off` of
//! `Side::SCM`, `ui.side_list`), so its keys, clicks and scrollbar are the
//! generic ones. GRAPH and TIMELINE keep their own state here.

use crate::ui::kit::Look;
use commit::CommitDlg;
use crate::ui::decor::ScrollGeo;
use crate::diff;
use crate::git::{self, ScmFile, Section};
use crate::git::ops::{Commit, FileChange, FileCommit, Hover, Page, RefLabel, PAGE};
use crate::git::graph::{GraphRow, Lanes};
use crate::nav;
use crate::panel::{base, App, DiffDoc, Doc, Focus, ScmRow, ScrollTarget, Side};
use crate::theme::{git_color, icons, Rgba, P};
use crate::ui::{fill, fit, fit_pair, inset, popup_block, right, room_before, row, scm_row, scrollbar, spaces, width};
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::prelude::*;
use ratatui::widgets::Clear;
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use unicode_width::UnicodeWidthStr;

pub mod commit;
mod draw;
pub use draw::{
    card_rect, draw_popups, draw_refs, draw_scm, draw_timeline, split_refs, split_timeline,
};

/// Cells a commit subject keeps before its ref badges collapse into `+N` (and before a
/// TIMELINE time shortens to "1h").
const SUBJECT_MIN: usize = 20;
/// Cells a subject keeps before the short time goes too.
const SUBJECT_FLOOR: usize = 12;

/// How long the pointer rests on a commit before its card opens.
pub const HOVER: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Default, Debug)]
pub struct List {
    pub sel: usize,
    pub off: usize,
}

/// GRAPH pane rows.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum GraphItem {
    Commit(usize),
    /// File `j` of the expanded commit `i`.
    File(usize, usize),
    /// "View more": the next 100 commits.
    More,
}

#[derive(Default)]
pub struct Graph {
    pub commits: Vec<Commit>,
    pub rows: Vec<GraphRow>,
    pub more: bool,
    pub loading: bool,
    /// A page arrived since the last reset.
    loaded: bool,
    /// The expanded commit and its files (None while they load).
    pub open: Option<(usize, Option<Vec<FileChange>>)>,
    pub list: List,
    /// `git_key` as of the last load: a new one reloads the graph.
    head: Option<String>,
    gen: u64,
    /// The commit-graph cache was checked for (`git::ops::ensure_commit_graph`).
    cache_checked: bool,
}

#[derive(Default)]
pub struct Timeline {
    pub open: bool,
    /// The file shown (worktree-relative).
    pub path: Option<String>,
    pub items: Vec<FileCommit>,
    pub more: bool,
    pub loading: bool,
    pub list: List,
    gen: u64,
    /// `git_key` as of the last load: a new one reloads the timeline.
    head: Option<String>,
}

/// The commit hover card.
pub struct Card {
    pub hash: String,
    /// None while it loads.
    pub hover: Option<Result<Hover, String>>,
    /// The row it belongs to; the card sits beside it.
    pub anchor: Rect,
    /// When the pointer left both: the card closes CARD_GRACE later unless it is back.
    left: Option<Instant>,
    /// The message's first row shown (the wheel), and the last it can be (last frame).
    scroll: usize,
    max_scroll: usize,
    /// A mouse selection in its text: (row, column) where it started and where it is, rows
    /// counted in the wrapped text; `selecting` while the button is held.
    pub sel: Option<((usize, u16), (usize, u16))>,
    pub selecting: bool,
    /// The wrapped text's rows as last drawn, for a selection's text.
    rows: Vec<String>,
}

impl Card {
    /// The selected text: whole rows between its ends, cut at its columns.
    pub fn selected_text(&self) -> Option<String> {
        let (a, b) = self.sel?;
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        let rows = (a.0..=b.0).filter_map(|i| {
            let row = self.rows.get(i)?;
            let s = if i == a.0 { crate::editor::byte_at_display(row, a.1 as usize) } else { 0 };
            let e = if i == b.0 { crate::editor::byte_at_display(row, b.1 as usize) } else { row.len() };
            Some(row[s..e.max(s)].trim_end())
        });
        Some(rows.collect::<Vec<_>>().join("\n")).filter(|t| !t.is_empty())
    }
}

/// How long a card outlives the pointer leaving it: time to cross the scrollbar, the
/// border and other rows on the way from the row to the card's buttons.
pub const CARD_GRACE: Duration = Duration::from_secs(1);

/// Clickable things drawn by this module.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    ChangesHead,
    GraphHead,
    /// The line between CHANGES and GRAPH: the splitter (VS Code's sash).
    GraphSash,
    /// GRAPH row (index into `graph_rows`).
    Graph(usize),
    /// The ⓘ at a commit row's end.
    Info(usize),
    TimelineHead,
    TimelineSash,
    Timeline(usize),
    TimelineMore,
    CardCopy,
    CardOpen,
    RefsHead,
    /// REFERENCES row (index into `refs_rows`).
    Ref(usize),
    /// "Trust Repository" in a repository git is kept off in.
    Trust,
}

#[derive(Default)]
pub struct Hits {
    pub areas: Vec<(Rect, Hit)>,
    /// Rows a resting pointer opens a card for: (row, commit hash).
    hovers: Vec<(Rect, String)>,
    /// CHANGES content, GRAPH list, TIMELINE list, REFERENCES list, the card.
    pub changes: Rect,
    pub graph: Rect,
    pub timeline: Rect,
    pub refs: Rect,
    pub card: Rect,
    /// The card's text (no buttons, no border).
    pub card_text: Rect,
    /// `git::actions`: status bar items, picker rows, notification, conflict actions.
    pub cmds: Vec<(Rect, crate::git::actions::Hit)>,
    pub picker: Rect,
    pub toast: Rect,
}

impl Hits {
    /// A row a resting pointer opens `hash`'s card for.
    pub fn push_hover(&mut self, r: Rect, hash: String) {
        self.hovers.push((r, hash));
    }
}

/// Confirmable git actions, run from the app's prompt (`PromptAction::Git`).
#[derive(Clone, Debug)]
pub enum GitAct {
    /// Nothing was staged: stage every change, then commit (and push).
    StageAllCommit { push: bool },
    /// A confirmed operation (sync, rebase, aborts, drops, force delete...).
    Run(crate::git::actions::Op),
    /// Sync, and stop asking (`git.confirmSync: false`).
    SyncAlways,
    /// The peek's Stage on an unsaved buffer: save this document, then stage.
    SaveStage(String),
    /// Quitting with git still writing: wait for it, then quit.
    QuitWait,
    /// Quitting with git still writing: leave now; `run` lets git finish first.
    QuitAnyway,
}

pub enum Msg {
    Page(u64, usize, Result<Page<Commit>, String>),
    Files(String, Result<Vec<FileChange>, String>),
    Diff(String, DiffDoc),
    Card(String, Result<Hover, String>),
    /// Open the diff of `path` (or the first file) in a commit: hash, short, files, path.
    Open(String, String, Result<Vec<FileChange>, String>, Option<String>),
    Timeline(u64, String, usize, Result<Page<FileCommit>, String>),
    Dlg(commit::Msg),
    Cmd(crate::git::actions::Msg),
    /// A job panicked: only the jobs count comes back.
    Lost,
    /// A job of the index writer finished (its message inside).
    Written(Box<Msg>),
    /// An index write (stage, unstage, discard...): a note, or git's error; `reload`
    /// rereads the Explorer too (discard deletes files). Status follows either way.
    Wrote(Result<String, String>, bool),
}

type WriteJob = (String, Box<dyn FnOnce() -> Msg + Send>);

/// Sends `Msg::Lost` if dropped before its job's message went out (a panic
/// unwinding the job), so the jobs count always comes back down.
struct Reply(Option<mpsc::Sender<Msg>>);

impl Drop for Reply {
    fn drop(&mut self) {
        if let Some(tx) = self.0.take() {
            let _ = tx.send(Msg::Lost);
        }
    }
}

pub struct GitUi {
    pub changes_open: bool,
    pub graph_open: bool,
    /// Rows of CHANGES content while both panes are open, once dragged; None = half.
    pub split: Option<u16>,
    /// Keys go to the GRAPH list rather than CHANGES.
    pub graph_focus: bool,
    pub graph: Graph,
    pub timeline: Timeline,
    pub refs: Refs,
    /// Timeline content rows, including its header, once resized.
    timeline_height: Option<u16>,
    /// Grabbed border row and original Timeline content height.
    timeline_drag: Option<(u16, u16)>,
    pub card: Option<Card>,
    /// The commit under a resting pointer: hash, its row, since when.
    hover: Option<(String, Rect, Instant)>,
    pub dlg: Option<CommitDlg>,
    /// The commit dialog's dragged splitters (layout.json `commit_dialog`).
    pub dlg_split: commit::Ratios,
    /// The commit message draft, also kept on disk (`commit`).
    pub draft: Option<String>,
    /// The dialog's answer as git's editor, until its `termcode git-editor` asks (git/edit.rs):
    /// its id, the text (None: cancelled).
    pub edit_done: Option<(u64, Option<String>)>,
    /// GRAPH header (or its sash) pressed at this row; whether it was dragged since (a
    /// sash press counts as one: releasing it never toggles GRAPH); the grabbed row's
    /// distance below the CHANGES list's end.
    drag: Option<(u16, bool, u16)>,
    pub hits: Hits,
    /// Running op, pickers, sync state, blame, notification (`git::actions`).
    pub cmds: crate::git::actions::State,
    /// This panel's Git Output: every git call of its jobs and its UI.
    pub log: git::ops::OutputLog,
    /// The index writer: one thread runs every write job in order (see `write`).
    writer: Option<mpsc::Sender<WriteJob>>,
    /// The write job running now: its label, since when.
    current: std::sync::Arc<std::sync::Mutex<Option<(String, Instant)>>>,
    /// Write jobs not finished yet, and since when there have been some (a spinner).
    writes: usize,
    pub write_since: Option<Instant>,
    /// Quit once the writes are done ([Wait]); quit despite them ([Quit Anyway]).
    pub quit_when_idle: bool,
    pub quit_anyway: bool,
    tx: mpsc::Sender<Msg>,
    rx: mpsc::Receiver<Msg>,
    jobs: usize,
}

impl GitUi {
    /// Pane state from layout.json's `scm` object.
    pub fn new(saved: &serde_json::Value) -> GitUi {
        let (tx, rx) = mpsc::channel();
        let mut g = GitUi {
            changes_open: true,
            graph_open: true,
            split: None,
            graph_focus: false,
            graph: Graph::default(),
            timeline: Timeline { open: true, ..Default::default() },
            refs: Refs { open: true, ..Default::default() },
            timeline_height: None,
            timeline_drag: None,
            card: None,
            hover: None,
            dlg: None,
            dlg_split: [None; 3],
            draft: None,
            edit_done: None,
            drag: None,
            hits: Hits::default(),
            cmds: crate::git::actions::State::default(),
            log: git::ops::OutputLog::default(),
            writer: None,
            current: Default::default(),
            writes: 0,
            write_since: None,
            quit_when_idle: false,
            quit_anyway: false,
            tx,
            rx,
            jobs: 0,
        };
        g.restore(&saved["scm"]);
        g
    }

    /// Pane state from a `layout()` object (layout.json's `scm`, a session's): what it has.
    pub fn restore(&mut self, s: &serde_json::Value) {
        self.changes_open = s["changes_open"].as_bool().unwrap_or(self.changes_open);
        self.graph_open = s["graph_open"].as_bool().unwrap_or(self.graph_open);
        self.timeline.open = s["timeline_open"].as_bool().unwrap_or(self.timeline.open);
        self.refs.open = s["references_open"].as_bool().unwrap_or(self.refs.open);
        if let Some(h) = s["timeline_height"].as_u64() {
            self.timeline_height = Some(h.clamp(4, 500) as u16);
        }
        if let Some(v) = s["split"].as_u64() {
            self.split = Some(v.clamp(1, 500) as u16);
        }
        for (k, r) in commit::SASHES.iter().zip(self.dlg_split.iter_mut()) {
            if let Some(f) = s["commit_dialog"][k.name()].as_f64().filter(|f| (0.0..=1.0).contains(f)) {
                *r = Some(f);
            }
        }
    }

    pub fn layout(&self) -> serde_json::Value {
        let mut v = serde_json::json!({
            "changes_open": self.changes_open,
            "graph_open": self.graph_open,
            "timeline_open": self.timeline.open,
            "references_open": self.refs.open,
        });
        if let Some(s) = self.split {
            v["split"] = s.into();
        }
        if let Some(h) = self.timeline_height {
            v["timeline_height"] = h.into();
        }
        let dlg: serde_json::Map<String, serde_json::Value> =
            commit::SASHES.iter().zip(self.dlg_split).filter_map(|(k, r)| Some((k.name().to_string(), r?.into()))).collect();
        if !dlg.is_empty() {
            v["commit_dialog"] = dlg.into();
        }
        v
    }

    /// Run `job` on a thread; its message comes back through `drain`.
    pub fn spawn(&mut self, job: impl FnOnce() -> Msg + Send + 'static) {
        self.jobs += 1;
        let (mut reply, log) = (Reply(Some(self.tx.clone())), self.log.clone());
        std::thread::spawn(move || {
            let m = git::ops::with_log(&log, job);
            if let Some(tx) = reply.0.take() {
                let _ = tx.send(m);
            }
        });
    }

    /// Queue a job that writes the index or refs. One worker thread runs them in the
    /// order queued, so no two git writers ever race for index.lock and stage A then
    /// stage B land in that order; the UI thread never writes the index itself. A
    /// panicking job is caught there and reported as `Msg::Lost`; the queue goes on.
    /// `label` names it while it runs ("commit", "Pulling…") for the quit wait.
    pub fn write(&mut self, label: &str, job: impl FnOnce() -> Msg + Send + 'static) {
        self.jobs += 1;
        self.writes += 1;
        self.write_since.get_or_insert_with(Instant::now);
        let (tx, log, current) = (self.tx.clone(), self.log.clone(), self.current.clone());
        let q = self.writer.get_or_insert_with(|| {
            let (qtx, qrx) = mpsc::channel::<WriteJob>();
            std::thread::spawn(move || {
                for (label, job) in qrx {
                    *current.lock().unwrap_or_else(|e| e.into_inner()) = Some((label, Instant::now()));
                    let m = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| git::ops::with_log(&log, job))).unwrap_or(Msg::Lost);
                    *current.lock().unwrap_or_else(|e| e.into_inner()) = None;
                    if tx.send(Msg::Written(Box::new(m))).is_err() {
                        break;
                    }
                }
            });
            qtx
        });
        let _ = q.send((label.to_string(), Box::new(job)));
    }

    /// The quit wait's line: "waiting for 2 git operations: commit… (3 s)".
    pub fn waiting_line(&self) -> String {
        let n = self.writes;
        let cur = self.current.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let what = cur.map_or(String::new(), |(l, t)| format!(": {}… ({} s)", l.trim_end_matches('…'), t.elapsed().as_secs()));
        format!("waiting for {n} git operation{}{what}; Ctrl+C to stop waiting", if n == 1 { "" } else { "s" })
    }

    /// Write jobs queued or running.
    pub fn writes(&self) -> usize {
        self.writes
    }

    /// Run `f` (git calls on the UI thread) logged in this panel's Git Output.
    pub fn logged<T>(&self, f: impl FnOnce() -> T) -> T {
        git::ops::with_log(&self.log, f)
    }

    /// A job is out: the event loop polls often.
    pub fn busy(&self) -> bool {
        self.jobs > 0
    }

    /// When a resting pointer opens the card.
    /// When a resting pointer opens the card, or the cursor's blame is due.
    pub fn due(&self) -> Option<Instant> {
        let hover = self.hover.as_ref().filter(|_| self.card.is_none()).map(|h| h.2 + HOVER);
        let close = self.card.as_ref().and_then(|c| c.left).map(|t| t + CARD_GRACE);
        [hover, close, self.refs.due, self.cmds.due()].into_iter().flatten().min()
    }
}

/// The Search sidebar's REFERENCES pane: the references of the symbol at the cursor
/// (`nav::references`), looked up again once the cursor rests on another symbol, as
/// VS Code's References view would follow it. Off a symbol, the last ones stay.
#[derive(Default)]
pub struct Refs {
    pub open: bool,
    /// The symbol shown and its references, grouped by file (`group_refs`).
    pub sym: String,
    pub items: Vec<nav::Location>,
    /// Why the last lookup failed.
    err: Option<String>,
    pub list: List,
    /// (file, symbol) at the cursor last seen: its lookup runs at `due`.
    want: Option<(String, String)>,
    due: Option<Instant>,
    pending: Option<nav::Pending>,
}

impl Refs {
    /// A lookup runs: the loop wakes to take its result.
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
}

/// How long the cursor rests on a symbol before its references are looked up.
const REFS_SETTLE: Duration = Duration::from_millis(400);

/// REFERENCES rows: a file (its first reference, count), then its references.
#[derive(Clone, Copy, PartialEq, Debug)]
enum RefRow {
    File(usize, usize),
    Ref(usize),
}

fn refs_rows(r: &Refs) -> Vec<RefRow> {
    let mut v = Vec::new();
    for (i, l) in r.items.iter().enumerate() {
        if i == 0 || r.items[i - 1].path != l.path {
            v.push(RefRow::File(i, r.items[i..].iter().take_while(|m| m.path == l.path).count()));
        }
        v.push(RefRow::Ref(i));
    }
    v
}

/// Files in the order `nav` ranks their best reference, each file's in line order.
fn group_refs(mut v: Vec<nav::Location>) -> Vec<nav::Location> {
    let mut files: Vec<String> = Vec::new();
    for l in &v {
        if !files.contains(&l.path) {
            files.push(l.path.clone());
        }
    }
    v.sort_by_key(|l| (files.iter().position(|p| *p == l.path), l.line, l.col));
    v
}

/// The active editor's file and the symbol at its cursor.
fn cursor_symbol(app: &App) -> Option<(String, String)> {
    let g = app.groups.get(app.ag)?;
    let t = g.tabs.get(g.active)?;
    let Some(Doc::Text(b)) = app.docs.get(&t.key) else { return None };
    let path = t.key.strip_prefix("file:")?;
    let c = b.clamp(t.view.cursor);
    Some((path.to_string(), nav::symbol_at(&b.lines[c.line], c.col)?.0))
}

/// Take a finished lookup; while REFERENCES shows, follow the cursor's symbol. True
/// when the pane changed.
fn refs_tick(app: &mut App) -> bool {
    let mut changed = false;
    let r = &mut app.gitui.refs;
    let res = match r.pending.as_ref().map(|p| p.rx.try_recv()) {
        None | Some(Err(mpsc::TryRecvError::Empty)) => None,
        Some(Ok(res)) => Some(res),
        Some(Err(mpsc::TryRecvError::Disconnected)) => Some(Err("lookup failed".to_string())),
    };
    if let Some(res) = res {
        r.pending = None;
        (r.items, r.err) = match res {
            Ok(v) => (group_refs(v), None),
            Err(e) => (Vec::new(), Some(e)),
        };
        r.list = List::default();
        changed = true;
    }
    if !(app.side == Side::SEARCH && app.side_visible && app.gitui.refs.open) {
        return changed;
    }
    let at = cursor_symbol(app);
    let r = &mut app.gitui.refs;
    if at.is_some() && at != r.want {
        r.want = at;
        r.due = Some(Instant::now() + REFS_SETTLE);
    }
    if r.due.is_some_and(|d| Instant::now() >= d) {
        r.due = None;
        if let Some((path, sym)) = r.want.clone() {
            r.sym = sym.clone();
            // A running lookup is dropped, which cancels it.
            r.pending = Some(nav::spawn(app.root.clone(), sym, nav::lang_for(&path), nav::Query::References, app.live_rg.clone()));
            changed = true;
        }
    }
    changed
}

// ---------------------------------------------------------------- colours

/// Source Control colours: the theme's, else VS Code's dark registry defaults.
pub struct ScmColors {
    pub lanes: [Color; 5],
    pub ref_local: Color,
    pub ref_remote: Color,
    pub label_fg: Color,
    pub added: Color,
    pub deleted: Color,
}

impl ScmColors {
    pub fn lane(&self, k: usize) -> Color {
        match k {
            crate::git::graph::CURRENT => self.ref_local,
            crate::git::graph::REMOTE => self.ref_remote,
            crate::git::graph::BRANCH => P.badge_bg,
            k => self.lanes[k % self.lanes.len()],
        }
    }
}

pub fn colors(app: &App) -> ScmColors {
    let empty = serde_json::Map::new();
    let t = app.settings.theme.json["colors"].as_object().unwrap_or(&empty);
    let get = |k: &str, d: &str, bg: Color| crate::theme::lookup(t, k).or_else(|| Rgba::parse(d)).map_or(P.sidebar_fg, |c| c.over(bg));
    let s = P.sidebar_bg;
    ScmColors {
        lanes: [
            get("scmGraph.foreground1", "#FFB000", s),
            get("scmGraph.foreground2", "#DC267F", s),
            get("scmGraph.foreground3", "#994F00", s),
            get("scmGraph.foreground4", "#40B0A6", s),
            get("scmGraph.foreground5", "#B66DFF", s),
        ],
        ref_local: get("scmGraph.historyItemRefColor", "#3794FF", s),
        ref_remote: get("scmGraph.historyItemRemoteRefColor", "#B180D7", s),
        label_fg: get("scmGraph.historyItemHoverLabelForeground", "#FFFFFF", s),
        added: get("scmGraph.historyItemHoverAdditionsForeground", "#81B88B", s),
        deleted: get("scmGraph.historyItemHoverDeletionsForeground", "#C74E39", s),
    }
}

/// Codicons for refs and the info button (without a Nerd Font: none, and `i`).
fn ref_icon(r: &RefLabel) -> &'static str {
    if !crate::theme::nerd() {
        return "";
    }
    match r {
        RefLabel::Current(_) | RefLabel::Branch(_) => "\u{ea68} ",
        RefLabel::Remote(_) => "\u{ebaa} ",
        RefLabel::Tag(_) => "\u{ea66} ",
        RefLabel::Head => "\u{ebf8} ",
    }
}

fn info_icon() -> &'static str {
    if crate::theme::nerd() {
        "\u{ea74}"
    } else {
        "i"
    }
}

/// Ref badges within `budget` cells; the rest becomes `+N`.
pub fn badges(refs: &[RefLabel], pal: &ScmColors, budget: usize) -> Vec<Span<'static>> {
    // HEAD's own ref first, as in VS Code: when they collapse it stays, the rest become +N.
    let mut refs: Vec<&RefLabel> = refs.iter().collect();
    refs.sort_by_key(|r| !matches!(r, RefLabel::Current(_) | RefLabel::Head));
    let mut v = Vec::new();
    let mut used = 0;
    for (k, r) in refs.iter().copied().enumerate() {
        let (name, bg) = match r {
            RefLabel::Current(b) => (b.as_str(), pal.ref_local),
            RefLabel::Remote(b) => (b.as_str(), pal.ref_remote),
            RefLabel::Branch(b) | RefLabel::Tag(b) => (b.as_str(), P.badge_bg),
            RefLabel::Head => ("HEAD", P.badge_bg),
        };
        let fg = if matches!(r, RefLabel::Current(_) | RefLabel::Remote(_)) { pal.label_fg } else { P.badge_fg };
        let mut text = format!(" {}{name} ", ref_icon(r));
        let rest = refs.len() - k;
        // Room kept for the "+N" the refs after this one may need.
        let more = if rest > 1 { format!(" +{}", rest - 1).width() } else { 0 };
        if k == 0 && matches!(r, RefLabel::Current(_) | RefLabel::Head) {
            // Shrunk before it collapses (keeping room for "+N"): the icon goes first, then
            // the name is cut, to 3 letters at least ("mai…"); under that it is a +N too.
            let room = budget.saturating_sub(1 + more);
            if text.width() > room {
                text = format!(" {name} ");
            }
            if text.width() > room && room >= 5 {
                text = fit(&text, room);
            }
        }
        if used + 1 + text.width() + more > budget {
            let plus = format!(" +{rest}");
            if used + plus.width() <= budget {
                v.push(Span::styled(plus, Style::new().fg(P.dim)));
            }
            break;
        }
        used += 1 + text.width();
        v.push(Span::raw(" "));
        v.push(Span::styled(text, Style::new().fg(fg).bg(bg)));
    }
    v
}

// ---------------------------------------------------------------- dates

/// VS Code's `fromNow` with full words: "now", "5 minutes ago", "1 year ago".
pub fn ago(t: i64, now: i64) -> String {
    ago_unit(t, now).map_or("now".into(), |(n, unit, _)| format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" }))
}

/// `ago` in a few cells, for a narrow row: "now", "5m", "1h", "3d", "2w", "4mo", "1y".
pub fn ago_short(t: i64, now: i64) -> String {
    ago_unit(t, now).map_or("now".into(), |(n, _, u)| format!("{n}{u}"))
}

/// (count, unit, short unit) of the time since `t`; None under 30 s ("now").
fn ago_unit(t: i64, now: i64) -> Option<(i64, &'static str, &'static str)> {
    let s = (now - t).max(0);
    if s < 30 {
        return None;
    }
    Some(match s {
        s if s < 3600 => ((s / 60).max(1), "minute", "m"),
        s if s < 86_400 => (s / 3600, "hour", "h"),
        s if s < 7 * 86_400 => (s / 86_400, "day", "d"),
        s if s < 30 * 86_400 => (s / (7 * 86_400), "week", "w"),
        s if s < 365 * 86_400 => (s / (30 * 86_400), "month", "mo"),
        s => (s / (365 * 86_400), "year", "y"),
    })
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Local "YYYY-MM-DD HH:MM".
pub fn local_time(t: i64) -> String {
    #[allow(deprecated)] // libc marks musl's time_t for a future change; it is 64-bit here
    let tt = t as libc::time_t;
    // SAFETY: tm is plain data; localtime_r only writes into it.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&tt, &mut tm) }.is_null() {
        return String::new();
    }
    format!("{:04}-{:02}-{:02} {:02}:{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min)
}

// ---------------------------------------------------------------- loading

/// Load the first page (`reset`) or the next one ("View more").
pub fn load_graph(app: &mut App, reset: bool) {
    let Some(root) = app.git_root.clone() else { return };
    let g = &mut app.gitui.graph;
    if g.loading && !reset {
        return;
    }
    g.gen += 1;
    g.loading = true;
    let (gen, skip) = (g.gen, if reset { 0 } else { g.commits.len() });
    // Once a session, outside the jobs count: a long first write (a kernel-size
    // history) must not hold up quitting or a reload. Tests skip it so their Git
    // Output stays exact; git::ops tests cover the write.
    if !std::mem::replace(&mut g.cache_checked, true) && !cfg!(test) {
        let (r, log) = (root.clone(), app.gitui.log.clone());
        std::thread::spawn(move || git::ops::with_log(&log, || git::ops::ensure_commit_graph(&r)));
    }
    app.gitui.spawn(move || Msg::Page(gen, skip, git::ops::log_page(&root, skip, PAGE)));
}

/// HEAD and every ref, from the last status: what the graph and the timeline show.
fn git_key(app: &App) -> Option<String> {
    app.gitui.cmds.sync.as_ref().map(|s| format!("{:?} {:x}", s.head, s.refs))
}

/// After a status landed (HEAD and the refs came with it, in the sync state): a commit,
/// checkout, branch, tag, fetch, push or stash, in termcode or in a shell, reloads a
/// visible graph and the timeline; an open dialog relists. No git runs here.
pub fn on_refresh(app: &mut App) {
    if app.git_root.is_none() {
        return;
    }
    let key = git_key(app);
    if app.side == Side::SCM && app.side_visible {
        let g = &mut app.gitui.graph;
        if key != g.head || !g.loaded && !g.loading {
            g.head = key.clone();
            load_graph(app, true);
        }
    }
    let t = &mut app.gitui.timeline;
    if t.open && t.path.is_some() && key != t.head {
        t.head = key;
        load_timeline(app, true);
    }
    if app.gitui.dlg.is_some() {
        commit::relist(app);
    }
}

/// The first page (`reset`: it replaces what shows once it lands) or the next one.
fn load_timeline(app: &mut App, reset: bool) {
    let Some(root) = app.git_root.clone() else { return };
    let Some(path) = app.gitui.timeline.path.clone() else { return };
    let Some(rp) = app.repo_path(&path) else { return };
    let t = &mut app.gitui.timeline;
    t.gen += 1;
    t.loading = true;
    let (gen, skip) = (t.gen, if reset { 0 } else { t.items.len() });
    app.gitui.spawn(move || {
        let page = git::ops::file_history(&root, &rp, skip, PAGE);
        Msg::Timeline(gen, path, skip, page)
    });
}

/// Follow the active editor: its file's history, loaded once per file.
fn sync_timeline(app: &mut App) {
    if !app.gitui.timeline.open || app.git_root.is_none() {
        return;
    }
    let active = app.groups.get(app.ag).and_then(|g| g.tabs.get(g.active)).map(|t| t.key.clone());
    let Some(rel) = active.and_then(|k| k.strip_prefix("file:").map(String::from)) else { return };
    if app.repo_path(&rel).is_none() || app.gitui.timeline.path.as_deref() == Some(rel.as_str()) {
        return;
    }
    let head = git_key(app);
    let t = &mut app.gitui.timeline;
    *t = Timeline { open: true, path: Some(rel), gen: t.gen, head, ..Default::default() };
    load_timeline(app, true);
}

/// Fold finished jobs in; true when something changed.
pub fn drain(app: &mut App) -> bool {
    let mut changed = false;
    while let Ok(m) = app.gitui.rx.try_recv() {
        app.gitui.jobs = app.gitui.jobs.saturating_sub(1);
        changed = true;
        let m = match m {
            Msg::Written(inner) => {
                app.gitui.writes = app.gitui.writes.saturating_sub(1);
                if app.gitui.writes == 0 {
                    app.gitui.write_since = None;
                }
                *inner
            }
            m => m,
        };
        match m {
            Msg::Page(gen, skip, page) => {
                let g = &mut app.gitui.graph;
                if gen != g.gen {
                    continue;
                }
                g.loading = false;
                match page {
                    Ok(p) => {
                        if skip == 0 {
                            let sel = g.list;
                            *g = Graph { head: g.head.take(), gen: g.gen, list: sel, ..Default::default() };
                        }
                        if skip == g.commits.len() {
                            // All pages laid out again: a merged branch's colour reaches
                            // back up to its merge once its commit has loaded.
                            g.commits.extend(p.items);
                            g.rows = Lanes::default().rows(&g.commits);
                            g.more = p.more;
                            g.loaded = true;
                        }
                    }
                    Err(e) => app.msg = e,
                }
            }
            Msg::Files(hash, files) => {
                let g = &mut app.gitui.graph;
                let Some((i, slot)) = g.open.as_mut() else { continue };
                if g.commits.get(*i).is_none_or(|c| c.hash != hash) {
                    continue;
                }
                match files {
                    Ok(f) => *slot = Some(f),
                    Err(e) => {
                        g.open = None;
                        app.msg = e;
                    }
                }
            }
            Msg::Diff(key, doc) => {
                // A tab closed meanwhile does not resurrect its document.
                if app.groups.iter().any(|g| g.tabs.iter().any(|t| t.key == key)) {
                    app.docs.insert(key, Doc::Diff(doc));
                }
            }
            Msg::Card(hash, r) => {
                if let Some(c) = app.gitui.card.as_mut().filter(|c| c.hash == hash) {
                    c.hover = Some(r);
                }
            }
            Msg::Open(hash, short, files, want) => match files {
                Ok(files) => {
                    let f = match &want {
                        Some(p) => files.iter().find(|f| &f.path == p || f.orig_path.as_ref() == Some(p)),
                        None => files.first(),
                    };
                    match f.cloned() {
                        Some(f) => open_commit_diff(app, &hash, &short, f, true),
                        None => app.msg = format!("{short} changes no file"),
                    }
                }
                Err(e) => app.msg = e,
            },
            Msg::Timeline(gen, path, skip, page) => {
                let t = &mut app.gitui.timeline;
                if gen != t.gen || t.path.as_deref() != Some(path.as_str()) || skip != 0 && skip != t.items.len() {
                    continue;
                }
                t.loading = false;
                match page {
                    Ok(p) => {
                        if skip == 0 {
                            t.items.clear();
                        }
                        t.items.extend(p.items);
                        t.more = p.more;
                    }
                    Err(e) => app.msg = e,
                }
            }
            Msg::Dlg(m) => commit::drain(app, m),
            Msg::Cmd(m) => crate::git::actions::drain(app, m),
            Msg::Lost => app.msg = "a background git job failed".into(),
            Msg::Written(_) => {}
            Msg::Wrote(r, reload) => {
                match r {
                    Ok(m) if m.is_empty() => {}
                    Ok(m) => app.msg = m,
                    Err(e) => app.msg = e,
                }
                if reload {
                    app.reload_all();
                } else {
                    app.refresh();
                }
            }
        }
    }
    // [Wait] was chosen: quit now that git is done (unsaved files still get asked about).
    if app.gitui.quit_when_idle && app.gitui.writes == 0 {
        app.gitui.quit_when_idle = false;
        app.request_quit();
        changed = true;
    }
    changed | crate::git::actions::sync_output(app)
}

/// After the UI is gone: let queued and running writes finish (their pipes stay open
/// and are drained, so git never takes SIGPIPE), for at most `limit` if one is given.
/// It shows what runs on stderr, if there still is one (not eprint!: with the terminal gone,
/// its window closed, that panics). Ctrl+C there just ends this process: every git runs in
/// its own session (no SIGINT) with its output in files (no SIGPIPE), and finishes alone.
pub fn finish_writes(app: &mut App, limit: Option<Duration>) {
    let start = Instant::now();
    let mut shown = String::new();
    while app.gitui.writes > 0 && limit.is_none_or(|l| start.elapsed() < l) {
        let line = app.gitui.waiting_line();
        if line != shown {
            let _ = std::io::Write::write_all(&mut std::io::stderr(), format!("\r\x1b[Ktermcode: {line}").as_bytes());
            shown = line;
        }
        drain(app);
        std::thread::sleep(Duration::from_millis(50));
    }
    if !shown.is_empty() {
        let _ = std::io::Write::write_all(&mut std::io::stderr(), b"\n");
    }
}

/// The DiffDoc VS Code shows for a file of a commit: first parent left, commit right.
pub fn commit_diff_doc(root: &std::path::Path, hash: &str, short: &str, f: FileChange) -> DiffDoc {
    let title = format!("{} ({short})", base(&f.path));
    let file = ScmFile { section: Section::Changes, path: f.path.clone(), orig: f.orig_path.clone(), letter: f.status };
    let (rows, note) = match git::ops::commit_sides(root, hash, &f) {
        Err(e) => (Vec::new(), Some(e)),
        Ok((a, b)) if a.binary || b.binary => (Vec::new(), Some("binary file: no text diff".to_string())),
        Ok((a, b)) => (diff::align(&String::from_utf8_lossy(&a.bytes), &String::from_utf8_lossy(&b.bytes)), None),
    };
    DiffDoc { title, rows, note, file, id: Default::default(), patch: None }
}

/// Open (or show again) the read-only side-by-side diff of `f` in commit `hash`.
pub fn open_commit_diff(app: &mut App, hash: &str, short: &str, f: FileChange, preview: bool) {
    let Some(root) = app.git_root.clone() else { return };
    let key = format!("cdiff:{hash}:{}", f.path);
    app.show_tab(app.ag, key.clone(), preview);
    app.focus = Focus::Editor;
    if !app.docs.contains_key(&key) {
        let (hash, short) = (hash.to_string(), short.to_string());
        app.gitui.spawn(move || Msg::Diff(key, commit_diff_doc(&root, &hash, &short, f)));
    }
}

/// A restored commit-diff tab's document: `path` of `hash`, built off the UI thread.
pub fn load_commit_diff(app: &mut App, key: &str, hash: &str, path: &str) {
    let Some(root) = app.git_root.clone() else { return };
    let (key, hash, path) = (key.to_string(), hash.to_string(), path.to_string());
    app.gitui.spawn(move || {
        let short = hash.get(..7).unwrap_or(&hash).to_string();
        let f = git::ops::commit_files(&root, &hash).ok().and_then(|fs| fs.into_iter().find(|f| f.path == path || f.orig_path.as_deref() == Some(path.as_str())));
        let doc = match f {
            Some(f) => commit_diff_doc(&root, &hash, &short, f),
            None => DiffDoc { title: format!("{} ({short})", base(&path)), rows: Vec::new(), note: Some(format!("{path} is not in {short}")), file: ScmFile { section: Section::Changes, path, orig: None, letter: 'M' }, id: Default::default(), patch: None },
        };
        Msg::Diff(key, doc)
    });
}

/// Open one file of `hash` (`path`, or the first) once its file list is known.
fn open_commit(app: &mut App, hash: &str, short: &str, path: Option<String>) {
    let Some(root) = app.git_root.clone() else { return };
    let (hash, short) = (hash.to_string(), short.to_string());
    app.gitui.spawn(move || {
        let files = git::ops::commit_files(&root, &hash);
        Msg::Open(hash, short, files, path)
    });
}

/// F7 / Shift+F7 in a diff view: the next / previous change, wrapping.
/// `from` is the change row last jumped to (None before the first jump).
pub fn next_change(rows: &[diff::Row], from: Option<usize>, dir: isize) -> Option<usize> {
    let starts: Vec<usize> = (0..rows.len())
        .filter(|&i| rows[i].kind != diff::Kind::Same && (i == 0 || rows[i - 1].kind == diff::Kind::Same))
        .collect();
    if dir > 0 {
        let next = from.map_or(starts.first(), |f| starts.iter().find(|&&s| s > f).or(starts.first()));
        next.copied()
    } else {
        let prev = from.map_or(starts.last(), |f| starts.iter().rev().find(|&&s| s < f).or(starts.last()));
        prev.copied()
    }
}

/// F7 in the active diff tab. The view's `want_x` marks that a jump happened
/// and `cursor.line` holds its row (diff views have no caret of their own).
pub fn jump_change(app: &mut App, dir: isize) {
    let Some(grp) = app.groups.get(app.ag) else { return };
    let Some(tab) = grp.tabs.get(grp.active) else { return };
    let Some(Doc::Diff(d)) = app.docs.get(&tab.key) else { return };
    let from = tab.view.want_x.map(|_| tab.view.cursor.line);
    match next_change(&d.rows, from, dir) {
        Some(i) => go_to_change(app, app.ag, i),
        None => app.msg = "No changes".into(),
    }
}

/// Group `g`'s diff at the change starting at row `i`: revealed centred, as VS Code's diff
/// editor does, and marked on the scrollbar (F7 goes on from it).
pub fn go_to_change(app: &mut App, g: usize, i: usize) {
    let h = app.ui.groups.get(g).map_or(20, |gh| gh.text.height as usize);
    let Some(tab) = app.groups.get_mut(g).and_then(|grp| grp.tabs.get_mut(grp.active)) else { return };
    tab.view.cursor.line = i;
    tab.view.want_x = Some(0);
    tab.view.scroll = i.saturating_sub(h / 2);
}

/// The change a click at row `y` of a diff's scrollbar (`track` rows, the view at
/// `scroll`) is on, or within `near` rows of: its first row. Its marks lie where the
/// overview ruler draws them (ui::diffs::diff_overview); the nearest wins.
pub fn change_at_mark(rows: &[diff::Row], scroll: usize, track: u16, y: u16, near: u16) -> Option<usize> {
    let (n, th) = (rows.len(), usize::from(track));
    if n == 0 || th == 0 {
        return None;
    }
    let row_of = |i: usize| crate::ui::decor::mark_row(track, ScrollGeo::past_end(n, th, scroll), i).min(track - 1);
    let mut best: Option<(u16, usize)> = None;
    let mut i = 0;
    while i < n {
        if rows[i].kind == diff::Kind::Same {
            i += 1;
            continue;
        }
        let start = i;
        while i < n && rows[i].kind != diff::Kind::Same {
            i += 1;
        }
        let (top, bottom) = (row_of(start), row_of(i - 1));
        let off = if y < top { top - y } else { y.saturating_sub(bottom) };
        if off <= near && best.is_none_or(|(b, _)| off < b) {
            best = Some((off, start));
        }
    }
    best.map(|b| b.1)
}

// ---------------------------------------------------------------- rows and actions

pub fn graph_rows(g: &Graph) -> Vec<GraphItem> {
    let mut v = Vec::with_capacity(g.commits.len() + 1);
    for i in 0..g.commits.len() {
        v.push(GraphItem::Commit(i));
        if let Some((o, Some(files))) = &g.open {
            if *o == i {
                v.extend((0..files.len()).map(|j| GraphItem::File(i, j)));
            }
        }
    }
    if g.more {
        v.push(GraphItem::More);
    }
    v
}

/// Click or Enter on GRAPH row `i`: a commit expands or collapses its files,
/// a file opens its diff, "View more" loads the next page.
pub fn activate_graph(app: &mut App, i: usize, pin: bool) {
    match graph_rows(&app.gitui.graph).get(i).copied() {
        Some(GraphItem::Commit(ci)) => toggle_commit(app, ci),
        Some(GraphItem::File(ci, j)) => {
            let g = &app.gitui.graph;
            let c = &g.commits[ci];
            let f = g.open.as_ref().and_then(|o| o.1.as_ref()).and_then(|fs| fs.get(j)).cloned();
            if let Some(f) = f {
                let (h, s) = (c.hash.clone(), c.short.clone());
                open_commit_diff(app, &h, &s, f, !pin);
            }
        }
        Some(GraphItem::More) => load_graph(app, false),
        None => {}
    }
}

fn toggle_commit(app: &mut App, ci: usize) {
    let g = &mut app.gitui.graph;
    if g.open.as_ref().is_some_and(|o| o.0 == ci) {
        g.open = None;
        return;
    }
    let Some(hash) = g.commits.get(ci).map(|c| c.hash.clone()) else { return };
    g.open = Some((ci, None));
    let Some(root) = app.git_root.clone() else { return };
    app.gitui.spawn(move || {
        let files = git::ops::commit_files(&root, &hash);
        Msg::Files(hash, files)
    });
}

pub fn open_card(app: &mut App, hash: String, anchor: Rect) {
    if app.gitui.card.as_ref().is_some_and(|c| c.hash == hash) {
        return;
    }
    // Cleared first: a timer left in the past would keep the event loop from sleeping.
    app.gitui.hover = None;
    let Some(root) = app.git_root.clone() else { return };
    app.gitui.card = Some(Card { hash: hash.clone(), hover: None, anchor, left: None, scroll: 0, max_scroll: 0, sel: None, selecting: false, rows: Vec::new() });
    app.gitui.spawn(move || {
        let card = git::ops::commit_hover(&root, &hash);
        Msg::Card(hash, card)
    });
}

/// The resting-pointer timer fired: open the card; or the pointer stayed off a card for
/// CARD_GRACE: close it. True when either did.
pub fn tick(app: &mut App) -> bool {
    let mut changed = crate::git::actions::tick(app) | refs_tick(app);
    if app.gitui.card.as_ref().and_then(|c| c.left).is_some_and(|t| t.elapsed() >= CARD_GRACE) {
        app.gitui.card = None;
        changed = true;
    }
    let Some((hash, rect, t)) = app.gitui.hover.clone() else { return changed };
    if app.gitui.card.is_some() || t.elapsed() < HOVER {
        return changed;
    }
    open_card(app, hash, rect);
    true
}

/// Pointer motion (no button): start or stop the hover timer; leaving a card and its
/// row starts its CARD_GRACE, coming back stops it. True when a redraw is needed.
pub fn moved(app: &mut App, p: Position) -> bool {
    let gu = &mut app.gitui;
    if let Some(c) = &mut gu.card {
        if gu.hits.card.contains(p) || c.anchor.contains(p) {
            c.left = None;
            return false;
        }
        c.left.get_or_insert_with(Instant::now);
    }
    match gu.hits.hovers.iter().find(|(r, _)| r.contains(p)) {
        Some((r, h)) => {
            if gu.hover.as_ref().is_none_or(|x| &x.0 != h) {
                gu.hover = Some((h.clone(), *r, Instant::now()));
            }
        }
        None => gu.hover = None,
    }
    false
}

fn save_layout(app: &App) {
    app.save_layout();
}

/// Mouse down: true when this module handled it. The CHANGES list, the
/// "Add commit" button and scrollbars fall through to the generic handlers.
pub fn click(app: &mut App, p: Position, double: bool) -> bool {
    if app.gitui.dlg.is_some() {
        commit::click(app, p, double);
        return true;
    }
    if crate::git::actions::click(app, p) {
        return true;
    }
    // A press in the card's text: a selection starts (a double-click: the word).
    let t = app.gitui.hits.card_text;
    if let Some(c) = app.gitui.card.as_mut().filter(|_| t.contains(p)) {
        let at = (c.scroll + (p.y - t.y) as usize, p.x - t.x);
        let word = c.rows.get(at.0).filter(|_| double).and_then(|row| {
            let (s, e) = crate::editor::word_at(row, crate::editor::byte_at_display(row, at.1 as usize))?;
            Some(((at.0, crate::editor::display_col(row, s) as u16), (at.0, crate::editor::display_col(row, e) as u16)))
        });
        c.sel = Some(word.unwrap_or((at, at)));
        c.selecting = word.is_none();
        return true;
    }
    let hit = app.gitui.hits.areas.iter().rev().find(|(r, _)| r.contains(p)).map(|(_, h)| *h);
    if app.gitui.card.is_some() && !app.gitui.hits.card.contains(p) {
        app.gitui.card = None;
        app.gitui.hover = None;
    }
    if app.ui.scrollbars.iter().any(|s| s.track.contains(p)) {
        return false;
    }
    if app.side == Side::SCM && app.ui.side_list.contains(p) {
        app.gitui.graph_focus = false;
        return false;
    }
    let Some(hit) = hit else { return false };
    match hit {
        Hit::Trust => app.trust_repo(),
        Hit::ChangesHead => {
            app.gitui.changes_open = !app.gitui.changes_open;
            save_layout(app);
        }
        Hit::GraphHead => app.gitui.drag = Some((p.y, false, between(app.settings.blocks))),
        Hit::GraphSash => app.gitui.drag = Some((p.y, true, 0)),
        Hit::Graph(i) => {
            app.focus = Focus::Side;
            app.gitui.graph_focus = true;
            app.gitui.graph.list.sel = i;
            activate_graph(app, i, double);
        }
        Hit::Info(ci) => {
            let Some(hash) = app.gitui.graph.commits.get(ci).map(|c| c.hash.clone()) else { return true };
            let anchor = app.gitui.hits.hovers.iter().find(|(_, h)| *h == hash).map_or(Rect::new(p.x, p.y, 1, 1), |x| x.0);
            open_card(app, hash, anchor);
        }
        Hit::TimelineSash => app.gitui.timeline_drag = Some((p.y, app.gitui.hits.timeline.height + 1)),
        Hit::TimelineHead => {
            app.gitui.timeline.open = !app.gitui.timeline.open;
            save_layout(app);
        }
        Hit::Timeline(i) => {
            app.gitui.timeline.list.sel = i;
            if let Some(it) = app.gitui.timeline.items.get(i) {
                let (h, s, path) = (it.commit.hash.clone(), it.commit.short.clone(), it.path.clone());
                open_commit(app, &h, &s, Some(path));
            }
        }
        Hit::TimelineMore => load_timeline(app, false),
        Hit::RefsHead => {
            app.gitui.refs.open = !app.gitui.refs.open;
            save_layout(app);
        }
        Hit::Ref(k) => {
            app.gitui.refs.list.sel = k;
            // A file row goes to its first reference.
            let i = match refs_rows(&app.gitui.refs).get(k) {
                Some(RefRow::File(i, _) | RefRow::Ref(i)) => *i,
                None => return true,
            };
            if let Some(l) = app.gitui.refs.items.get(i).cloned() {
                crate::nav::goto::jump(app, &l);
            }
        }
        Hit::CardCopy => {
            if let Some(c) = &app.gitui.card {
                let hash = c.hash.clone();
                let how = crate::panel::clipboard_set(&hash);
                app.msg = format!("copied {} via {how}", &hash[..hash.len().min(7)]);
            }
        }
        Hit::CardOpen => {
            if let Some(c) = app.gitui.card.take() {
                let short = c.hash[..c.hash.len().min(7)].to_string();
                // Expanded in the graph too, when it is there.
                if let Some(ci) = app.gitui.graph.commits.iter().position(|x| x.hash == c.hash) {
                    if app.gitui.graph.open.as_ref().is_none_or(|o| o.0 != ci) {
                        toggle_commit(app, ci);
                    }
                }
                open_commit(app, &c.hash, &short, None);
            }
        }
    }
    true
}

/// Forget a drag whose release never arrived: a sidebar or dialog splitter's.
pub fn drop_drags(app: &mut App) {
    app.gitui.drag = None;
    app.gitui.timeline_drag = None;
    if let Some(d) = app.gitui.dlg.as_mut() {
        d.drag = None;
        d.hdrag = None;
    }
}

/// Rows between the CHANGES list and the GRAPH header: the cards' shared border (cards),
/// the shared line (lines), none (none).
fn between(st: crate::ui::blocks::BlockStyle) -> u16 {
    u16::from(st != crate::ui::blocks::BlockStyle::None)
}

/// Dragging a sidebar splitter resizes its panes. True while that drag is on.
pub fn drag(app: &mut App, p: Position) -> bool {
    if commit::drag(app, p) {
        return true;
    }
    let t = app.gitui.hits.card_text;
    if let Some(c) = app.gitui.card.as_mut().filter(|c| c.selecting) {
        // Past the top or bottom edge it scrolls.
        if p.y < t.y {
            c.scroll = c.scroll.saturating_sub(1);
        } else if p.y >= t.bottom() {
            c.scroll = (c.scroll + 1).min(c.max_scroll);
        }
        let y = p.y.clamp(t.y, t.bottom().saturating_sub(1)) - t.y;
        let x = p.x.clamp(t.x, t.right()) - t.x;
        if let Some(s) = c.sel.as_mut() {
            s.1 = (c.scroll + y as usize, x);
        }
        return true;
    }
    if let Some((y, h)) = app.gitui.timeline_drag {
        if app.side == Side::EXPLORER && app.side_visible && app.gitui.timeline.open {
            app.gitui.timeline_height = Some((i32::from(h) + i32::from(y) - i32::from(p.y)).clamp(4, 500) as u16);
        }
        return true;
    }
    let Some((y0, moved, off)) = app.gitui.drag.as_mut() else { return false };
    if p.y != *y0 {
        *moved = true;
    }
    if *moved && app.gitui.changes_open && app.gitui.graph_open {
        let top = app.gitui.hits.changes.y + *off;
        app.gitui.split = Some(p.y.saturating_sub(top).max(1));
    }
    true
}

/// Releasing the GRAPH header: a click (no drag) collapses or expands it.
pub fn release(app: &mut App) -> bool {
    if commit::release(app) {
        return true;
    }
    if app.gitui.card.as_mut().is_some_and(|c| std::mem::take(&mut c.selecting)) {
        return true;
    }
    if app.gitui.timeline_drag.take().is_some() {
        save_layout(app);
        return true;
    }
    let Some((_, moved, _)) = app.gitui.drag.take() else { return false };
    if !moved {
        app.gitui.graph_open = !app.gitui.graph_open;
    }
    save_layout(app);
    true
}

/// Wheel over GRAPH or TIMELINE (or the dialog). True when handled.
pub fn wheel(app: &mut App, p: Position, d: isize) -> bool {
    if app.gitui.dlg.is_some() {
        commit::wheel(app, p, d);
        return true;
    }
    if let Some(c) = app.gitui.card.as_mut().filter(|_| app.gitui.hits.card.contains(p)) {
        c.scroll = c.scroll.saturating_add_signed(d).min(c.max_scroll);
        return true;
    }
    let which = if app.gitui.hits.graph.contains(p) {
        0
    } else if app.gitui.hits.timeline.contains(p) {
        1
    } else if app.gitui.hits.refs.contains(p) {
        2
    } else {
        return false;
    };
    let cur = scroll_of(app, which);
    set_scroll(app, which, (cur as isize + d).max(0) as usize);
    true
}

fn list_len(app: &App, which: u8) -> (usize, usize) {
    match which {
        0 => (graph_rows(&app.gitui.graph).len(), app.gitui.hits.graph.height as usize),
        1 => (timeline_rows(app), app.gitui.hits.timeline.height as usize),
        _ => (refs_rows(&app.gitui.refs).len(), app.gitui.hits.refs.height as usize),
    }
}

fn list_mut(app: &mut App, which: u8) -> &mut List {
    match which {
        0 => &mut app.gitui.graph.list,
        1 => &mut app.gitui.timeline.list,
        _ => &mut app.gitui.refs.list,
    }
}

/// `ScrollTarget::Git(which)`: 0 = GRAPH, 1 = TIMELINE, 2 = REFERENCES.
pub fn scroll_of(app: &App, which: u8) -> usize {
    match which {
        0 => app.gitui.graph.list.off,
        1 => app.gitui.timeline.list.off,
        _ => app.gitui.refs.list.off,
    }
}

/// A commit card's text scroll (its scrollbar's).
pub fn card_scroll(app: &App) -> usize {
    app.gitui.card.as_ref().map_or(0, |c| c.scroll)
}

pub fn set_card_scroll(app: &mut App, off: usize) {
    if let Some(c) = app.gitui.card.as_mut() {
        c.scroll = off.min(c.max_scroll);
    }
}

pub fn set_scroll(app: &mut App, which: u8, off: usize) {
    let (n, h) = list_len(app, which);
    list_mut(app, which).off = off.min(n.saturating_sub(h));
}

fn timeline_rows(app: &App) -> usize {
    let t = &app.gitui.timeline;
    t.items.len() + usize::from(t.more)
}

/// Keys while the Source Control list has focus. True when consumed; CHANGES
/// keys other than Tab fall through to the generic sidebar keys.
pub fn key(app: &mut App, k: KeyEvent) -> bool {
    let gu = &mut app.gitui;
    // Tab / Shift+Tab cycle between the CHANGES and GRAPH lists; Esc leaves for the editor.
    if !gu.graph_focus {
        // With GRAPH collapsed, Tab falls through to the sidebar's own (to the editor).
        if matches!(k.code, KeyCode::Tab | KeyCode::BackTab) && gu.graph_open {
            gu.graph_focus = true;
            return true;
        }
        if k.code == KeyCode::Char('r') {
            load_graph(app, true);
        }
        return false;
    }
    let n = graph_rows(&gu.graph).len();
    let page = (gu.hits.graph.height as isize).max(1);
    let mv = |gu: &mut GitUi, d: isize| {
        let l = &mut gu.graph.list;
        l.sel = (l.sel as isize + d).clamp(0, n.saturating_sub(1) as isize) as usize;
        let h = (gu.hits.graph.height as usize).max(1);
        if l.sel < l.off {
            l.off = l.sel;
        } else if l.sel >= l.off + h {
            l.off = l.sel + 1 - h;
        }
    };
    let sel = gu.graph.list.sel;
    let row_rect = {
        let g = gu.hits.graph;
        Rect::new(g.x, g.y + sel.saturating_sub(gu.graph.list.off) as u16, g.width, 1)
    };
    match k.code {
        KeyCode::Up => mv(gu, -1),
        KeyCode::Down => mv(gu, 1),
        KeyCode::PageUp => mv(gu, -page),
        KeyCode::PageDown => mv(gu, page),
        KeyCode::Home => mv(gu, -(n as isize)),
        KeyCode::End => mv(gu, n as isize),
        KeyCode::Enter => activate_graph(app, sel, true),
        KeyCode::Char(' ') => activate_graph(app, sel, false),
        KeyCode::Left | KeyCode::Right => {
            let rows = graph_rows(&gu.graph);
            let ci = match rows.get(sel) {
                Some(GraphItem::Commit(ci)) | Some(GraphItem::File(ci, _)) => *ci,
                _ => return true,
            };
            let open = gu.graph.open.as_ref().is_some_and(|o| o.0 == ci);
            if open == (k.code == KeyCode::Left) {
                if let Some(at) = rows.iter().position(|r| *r == GraphItem::Commit(ci)) {
                    gu.graph.list.sel = at;
                }
                toggle_commit(app, ci);
            }
        }
        KeyCode::Char('i') => {
            if let Some(GraphItem::Commit(ci)) = graph_rows(&gu.graph).get(sel) {
                let hash = gu.graph.commits[*ci].hash.clone();
                open_card(app, hash, row_rect);
            }
        }
        KeyCode::Char('r') => {
            load_graph(app, true);
            app.refresh();
        }
        KeyCode::Tab | KeyCode::BackTab => gu.graph_focus = !gu.changes_open,
        KeyCode::Esc if gu.card.is_some() => gu.card = None,
        KeyCode::Esc => {
            gu.graph_focus = false;
            app.focus = Focus::Editor;
        }
        _ => {}
    }
    true
}

/// `PromptAction::Git` from the app's prompt.
pub fn run_act(app: &mut App, a: GitAct) {
    match a {
        GitAct::StageAllCommit { push } => commit::run_commit(app, push, true),
        GitAct::Run(op) => crate::git::actions::run_op(app, op),
        GitAct::SyncAlways => crate::git::actions::sync_always(app),
        GitAct::QuitWait => {
            app.gitui.quit_when_idle = true;
            app.msg = "Waiting for git to finish, then quitting…".into();
        }
        GitAct::QuitAnyway => {
            app.gitui.quit_anyway = true;
            app.request_quit();
        }
        GitAct::SaveStage(key) => {
            if let Err(e) = app.save_doc(&key).and_then(|_| app.stage_peek_hunk()) {
                app.msg = e;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::{Kind, Row};

    #[test]
    fn relative_dates_read_like_vscode() {
        assert_eq!(ago(100, 110), "now");
        assert_eq!(ago(0, 60), "1 minute ago");
        assert_eq!(ago(0, 7200), "2 hours ago");
        assert_eq!(ago(0, 3 * 86_400), "3 days ago");
        assert_eq!(ago(0, 14 * 86_400), "2 weeks ago");
        assert_eq!(ago(0, 400 * 86_400), "1 year ago");
        assert_eq!(local_time(0).len(), 16);
    }

    #[test]
    fn f7_walks_change_blocks_and_wraps() {
        let r = |kind| Row { left: None, right: None, kind };
        let rows = [r(Kind::Same), r(Kind::Change), r(Kind::Change), r(Kind::Same), r(Kind::Ins), r(Kind::Same)];
        assert_eq!(next_change(&rows, None, 1), Some(1));
        assert_eq!(next_change(&rows, Some(1), 1), Some(4));
        assert_eq!(next_change(&rows, Some(4), 1), Some(1), "wraps");
        assert_eq!(next_change(&rows, Some(4), -1), Some(1));
        assert_eq!(next_change(&rows, None, -1), Some(4));
        assert_eq!(next_change(&rows[..1], None, 1), None);
    }

    #[test]
    fn badges_fit_their_budget() {
        let refs = [RefLabel::Current("main".into()), RefLabel::Remote("origin/main".into()), RefLabel::Tag("v1".into())];
        let p = ScmColors {
            lanes: [Color::Reset; 5],
            ref_local: Color::Blue,
            ref_remote: Color::Magenta,
            label_fg: Color::White,
            added: Color::Green,
            deleted: Color::Red,
        };
        let all: String = badges(&refs, &p, 80).iter().map(|s| s.content.to_string()).collect();
        assert!(all.contains("main") && all.contains("origin/main") && all.contains("v1"), "{all}");
        let few = badges(&refs, &p, 14);
        assert!(width(&few) <= 14, "{few:?}");
        assert!(few.iter().any(|s| s.content.contains('+')), "{few:?}");
        // The current branch stays visible however the refs are ordered or narrow the room.
        let mixed = [RefLabel::Remote("origin/main".into()), RefLabel::Tag("v1".into()), RefLabel::Current("main".into())];
        for budget in [12, 20] {
            let b = badges(&mixed, &p, budget);
            let text: String = b.iter().map(|s| s.content.to_string()).collect();
            assert!(text.contains("main") && !text.starts_with(" +"), "{budget}: {text:?}");
            assert!(usize::from(width(&b)) <= budget, "{budget}: {text:?}");
        }
    }
}

/// TestBackend runs of the Source Control view, the Timeline, the card and the
/// commit dialog, driven by keys and mouse events at the drawn positions.
#[cfg(test)]
pub(crate) mod ui_tests;
