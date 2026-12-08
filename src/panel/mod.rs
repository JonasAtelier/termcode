//! App state and input for the VS Code-like panel: activity bar, sidebar
//! (Explorer with Timeline / Search / Source Control with Graph), editor groups with preview
//! tabs, find widget, prompts. Drawing lives in ui.rs.

use crate::decor::{self, Hunk, Mark, TrackHit};
use crate::minimap::Mini;
use crate::diff;
use crate::editor::{self, Buffer, Pos, View};
use crate::git::{self, ScmFile, Section};
use crate::nav::{reap, take_slot, MAX_LIVE_RG};
use crate::parse::{self, SearchHit, StatusEntry};
use crate::settings::{self, Settings, ThemeData};
use crate::theme;
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
    EnableFocusChange, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers,
    KeyboardEnhancementFlags, MouseButton, MouseEvent, MouseEventKind, PopKeyboardEnhancementFlags,
    PushKeyboardEnhancementFlags,
};
use ratatui::crossterm::{cursor, execute, terminal};
use ratatui::prelude::*;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant, SystemTime};

// `impl App`, by topic.
mod qdiff;
mod gitfs;
pub(crate) mod rename;
mod search;
mod outline;
mod tabs;
mod find;
mod sidebar;
mod quick;
mod keys;
mod mouse;
pub(crate) use mouse::diff_pos_in;
mod event_loop;
mod layout;
use event_loop::last_error;
pub use event_loop::{run, run_headless, HEADLESS};
use layout::same;
pub use layout::{columns_layout, remove_group_in, tiles, Frac};

/// A file's (mtime, length), or None when it does not exist.
type Stamp = Option<(SystemTime, u64)>;
/// Quick-diff recompute delay after an edit.
const QDIFF_DEBOUNCE: Duration = Duration::from_millis(200);
pub const MAX_HITS: usize = 5_000;
/// A group splits while each half keeps at least MIN_GROUP_W columns and MIN_GROUP_H
/// rows: a wide or tall monitor takes more. MAX_GROUPS only bounds it.
pub const MIN_GROUP_W: u16 = 30;
pub const MIN_GROUP_H: u16 = 7;
pub const MAX_GROUPS: usize = 64;

pub(crate) const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// How long a dragged item rests on a closed folder before it opens.
const SPRING: Duration = Duration::from_millis(700);

/// A new termcode installed over the running one (`cargo install` renames a new file
/// over it): seen once its size and mtime hold still between two checks.
#[derive(Default)]
pub struct Upgrade {
    /// Only the real panel looks (`run`), never a test.
    pub watch: bool,
    next: Option<Instant>,
    seen: Option<(Option<SystemTime>, u64)>,
    /// "reloads once saved" was said: said once.
    told: bool,
}

/// The installed path when `/proc/self/exe` says the running binary was replaced.
#[cfg(any(not(target_os = "macos"), test))]
fn replaced(link: &Path) -> Option<PathBuf> {
    link.to_str()?.strip_suffix(" (deleted)").map(PathBuf::from)
}

/// The installed path when a new binary was installed over the running one.
pub(crate) fn replaced_exe() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        // No "(deleted)" link to read: the file at our path is no longer the one we started
        // from (first called at startup, see `run`).
        use std::os::unix::fs::MetadataExt;
        static RUNNING: std::sync::OnceLock<Option<(u64, u64)>> = std::sync::OnceLock::new();
        let exe = std::env::current_exe().ok()?;
        let id = |p: &Path| fs::metadata(p).ok().map(|m| (m.dev(), m.ino()));
        let running = (*RUNNING.get_or_init(|| id(&exe)))?;
        id(&exe).is_some_and(|now| now != running).then_some(exe)
    }
    #[cfg(not(target_os = "macos"))]
    {
        fs::read_link("/proc/self/exe").ok().and_then(|l| replaced(&l))
    }
}

/// Search on type: the pause after the last change to the query before it runs
/// (VS Code's `search.searchOnTypeDebouncePeriod`).
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(300);
/// How long the pointer rests on a cut Explorer name before its tooltip shows.
const TIP_DELAY: Duration = Duration::from_millis(500);

impl Tip {
    /// The row grown to show the whole name: from the name's column, one blank after it,
    /// up to `right` (the screen's edge); nothing when the name was not cut.
    pub fn full_name_rect(&self, right: u16) -> Rect {
        let Some(text) = &self.text else { return Rect::default() };
        let w = (unicode_width::UnicodeWidthStr::width(text.as_str()) as u16 + 1).min(right.saturating_sub(self.x));
        Rect::new(self.x, self.rect.y, w, 1)
    }

    /// Shown now: a file's MD5 starts on a thread, `tick` takes it in; the tooltip going
    /// stops it (`Drop`).
    fn show(&mut self, root: &Path) {
        self.shown = true;
        // A link: where it points, as written (missing: said so).
        if let Some(rel) = &self.link {
            let p = root.join(rel);
            let raw = fs::read_link(&p).map(|t| t.to_string_lossy().into_owned()).unwrap_or_default();
            self.link_to = Some(if p.exists() { raw } else { format!("{raw}  (missing)") });
        }
        let Some(path) = self.file.as_ref().map(|f| root.join(f)) else { return };
        let (tx, rx) = mpsc::channel();
        let stop = self.stop.clone();
        std::thread::spawn(move || match crate::md5::file(&path, &stop) {
            Ok(Some(sum)) => drop(tx.send(Ok(sum))),
            Ok(None) => {} // nobody waits for it any more
            Err(e) => drop(tx.send(Err(format!("unreadable: {e}")))),
        });
        self.md5_rx = Some(rx);
    }

    /// The MD5 once it came; true when it just did.
    fn tick(&mut self) -> bool {
        let Some(got) = self.md5_rx.as_ref().and_then(|rx| rx.try_recv().ok()) else { return false };
        (self.md5, self.md5_rx) = (Some(got), None);
        true
    }
}

/// An Explorer name being edited in place (double-click a file or folder): the item, the new
/// name, the caret and the other end of the selection (bytes).
pub struct Rename {
    pub path: String,
    pub text: String,
    pub cur: usize,
    pub anchor: Option<usize>,
}

impl Rename {
    /// The name with a file's stem (a folder's whole name) selected, as VS Code starts a rename.
    fn new(path: &str, name: &str, dir: bool) -> Rename {
        let stem = name.rfind('.').filter(|&i| i > 0 && !dir).unwrap_or(name.len());
        Rename { path: path.to_string(), text: name.to_string(), cur: stem, anchor: Some(0) }
    }

    pub fn selection(&self) -> Option<(usize, usize)> {
        let a = self.anchor.filter(|&a| a != self.cur)?;
        Some((a.min(self.cur), a.max(self.cur)))
    }

    /// Pasted text replaces the selection; a name is one line, so only the first counts.
    pub(crate) fn paste(&mut self, text: &str) {
        let line = text.lines().next().unwrap_or("").trim_end_matches('\r');
        self.take_selection();
        self.text.insert_str(self.cur, line);
        self.cur += line.len();
    }

    fn take_selection(&mut self) -> bool {
        let Some((a, b)) = self.selection() else { return false };
        self.text.replace_range(a..b, "");
        (self.cur, self.anchor) = (a, None);
        true
    }

    /// The byte the caret goes to for screen column `x` of the box `(field, scrolled)`.
    fn caret_at(&self, (field, skip): (Rect, usize), x: u16) -> usize {
        editor::byte_at_display(&self.text, skip + x.clamp(field.x, field.right()).saturating_sub(field.x) as usize)
    }

    /// Move the caret to `to`; with `extend` the selection grows from where it was.
    fn move_caret(&mut self, to: usize, extend: bool) {
        if extend {
            self.anchor.get_or_insert(self.cur);
        } else {
            self.anchor = None;
        }
        self.cur = to;
    }

    /// One key of the field; false for keys it does not use.
    pub(crate) fn key(&mut self, k: KeyEvent) -> bool {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);
        let prev = |s: &str, i: usize| s[..i].chars().next_back().map_or(i, |c| i - c.len_utf8());
        let next = |s: &str, i: usize| s[i..].chars().next().map_or(i, |c| i + c.len_utf8());
        match k.code {
            KeyCode::Char('a') if ctrl => (self.anchor, self.cur) = (Some(0), self.text.len()),
            KeyCode::Char(c) if !ctrl && !k.modifiers.contains(KeyModifiers::ALT) => {
                self.take_selection();
                self.text.insert(self.cur, c);
                self.cur += c.len_utf8();
            }
            KeyCode::Backspace => {
                if !self.take_selection() && self.cur > 0 {
                    let p = prev(&self.text, self.cur);
                    self.text.replace_range(p..self.cur, "");
                    self.cur = p;
                }
            }
            KeyCode::Delete => {
                if !self.take_selection() && self.cur < self.text.len() {
                    let n = next(&self.text, self.cur);
                    self.text.replace_range(self.cur..n, "");
                }
            }
            // Shift extends the selection; without it an arrow first collapses one.
            KeyCode::Left => {
                let to = match self.selection().filter(|_| !shift) {
                    Some((a, _)) => a,
                    None => prev(&self.text, self.cur),
                };
                self.move_caret(to, shift);
            }
            KeyCode::Right => {
                let to = match self.selection().filter(|_| !shift) {
                    Some((_, b)) => b,
                    None => next(&self.text, self.cur),
                };
                self.move_caret(to, shift);
            }
            KeyCode::Home => self.move_caret(0, shift),
            KeyCode::End => self.move_caret(self.text.len(), shift),
            _ => return false,
        }
        true
    }
}

/// The tooltip of the Explorer row under the pointer: its row, a cut name's full name,
/// since when; a file's MD5 (with a Copy button) on the line under it.
pub struct Tip {
    pub rect: Rect,
    pub text: Option<String>,
    /// The column the name starts at: a cut one is drawn in full from there.
    pub x: u16,
    since: Instant,
    pub shown: bool,
    /// The file's path, its MD5 (or why there is none) once `md5sum` gave it.
    pub file: Option<String>,
    /// A symlink's path, and (once shown) where it points.
    pub link: Option<String>,
    pub link_to: Option<String>,
    pub md5: Option<Result<String, String>>,
    md5_rx: Option<mpsc::Receiver<Result<String, String>>>,
    /// Set when the tooltip goes: its MD5 stops.
    stop: Arc<AtomicBool>,
}

impl Drop for Tip {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
/// /proc/<pid>/comm of a running panel (herdr-code: its name before termcode): its
/// backups are its own.
const PANEL_COMM: &[&str] = &["termcode", "herdr-code"];

/// The view the side bar shows: a driver's (ext/), by its number. Every view is one, the
/// code views (Explorer, Search, Source Control) too.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    View(u16),
}
impl Side {
    pub const EXPLORER: Side = Side::View(crate::ext::EXPLORER);
    pub const SEARCH: Side = Side::View(crate::ext::SEARCH);
    pub const SCM: Side = Side::View(crate::ext::SCM);
    pub const PROGRAMMER: Side = Side::View(crate::ext::PROGRAMMER);
    pub const GITHUB: Side = Side::View(crate::ext::GITHUB);

    /// Its place in the per-view arrays (`sel`, `off`: the code views' lists).
    pub fn idx(self) -> usize {
        match self {
            Side::EXPLORER => 0,
            Side::SEARCH => 1,
            Side::SCM => 2,
            Side::View(_) => 3,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Focus {
    Side,
    Editor,
    SearchInput,
    Find,
    /// The integrated terminal: keys go to its shell.
    Term,
    /// The Outline's list.
    Outline,
}

/// An Outline row as last drawn: where its symbol is, its tree path, its depth, whether
/// symbols nest in it and whether they show.
#[derive(Clone, Debug, PartialEq)]
pub struct OutlineItem {
    pub to: editor::Pos,
    pub path: String,
    pub depth: usize,
    pub kids: bool,
    pub open: bool,
}

/// An Explorer row with a tooltip: its rect, a cut name's full name, the column the name
/// starts at, a file's path, a symlink's path.
pub type TipRow = (Rect, Option<String>, u16, Option<String>, Option<String>);

pub struct Node {
    pub path: String,
    pub name: String,
    pub depth: usize,
    pub dir: bool,
    pub open: bool,
    /// A symlink: where it points, as written, and whether that is there.
    pub link: Option<(String, bool)>,
}

/// A file tab's other look, from either of its keys: a Markdown file's preview, a
/// patch's diff. The file and the look's key prefix.
pub(crate) fn other_look(key: &str) -> Option<(&str, &'static str)> {
    if let Some(rel) = key.strip_prefix("file:") {
        return if crate::symbols::is_markdown(rel) {
            Some((rel, "preview:"))
        } else if crate::patch::is_patch(rel) {
            Some((rel, "patch:"))
        } else if rel.to_ascii_lowercase().ends_with(".map") {
            Some((rel, "usage:"))
        } else if crate::logview::is_log(rel) {
            Some((rel, "log:"))
        } else {
            None
        };
    }
    ["preview:", "patch:", "usage:", "log:"].into_iter().find_map(|look| key.strip_prefix(look).map(|r| (r, look)))
}

pub struct DiffDoc {
    pub title: String,
    pub rows: Vec<diff::Row>,
    pub note: Option<String>,
    pub file: ScmFile,
    /// Keys this diff's syntax and minimap buffers in the panel.
    pub id: DiffId,
    /// A patch file's view: its files' and hunks' heads, its own line numbers.
    pub patch: Option<Box<crate::patch::PatchRows>>,
}

/// One DiffDoc, unique per construction (`Default` draws the next number): the
/// editor buffers are not Send, so they live in the panel, not in the doc.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiffId(u64);

impl Default for DiffId {
    fn default() -> DiffId {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        DiffId(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

pub enum Doc {
    Text(Buffer),
    Diff(DiffDoc),
}

pub struct Tab {
    pub key: String,
    pub preview: bool,
    pub view: View,
}

#[derive(Default)]
pub struct Group {
    pub tabs: Vec<Tab>,
    pub active: usize,
    /// Its place in its view's editor area (fractions of it), and the halvings that made
    /// it, outermost first: (down, its second half). Closed, its other half takes it back.
    pub frac: Frac,
    pub path: Vec<(bool, bool)>,
    /// The space it belongs to: only the current view's groups show.
    pub space: Space,
    /// Its tab bar scrolled: the first tab shown; the active tab last brought into view
    /// (the bar follows the active tab when that changes, else stays where it was put).
    pub tab_off: usize,
    pub tab_follow: Option<usize>,
}

/// What the editor area is for: code (the Explorer, Search, Source Control), serial
/// streams, GitHub's pages, the Programmer's. Each keeps its own groups and tabs; a view
/// shows its space's, and a tab opens in its own space (switching to it).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Space {
    #[default]
    Code,
    /// A driver's view's (ext.rs).
    View(u16),
}

impl Space {

    pub fn of_side(s: Side) -> Space {
        match s {
            Side::View(n) if crate::ext::ops(n).code => Space::Code,
            Side::View(n) => Space::View(n),
        }
    }

    /// The space a tab belongs to, by its key: its driver's, else code's.
    pub fn of_key(key: &str) -> Space {
        crate::ext::owner(key).map_or(Space::Code, Space::View)
    }
}

/// Match Case, Match Whole Word, Use Regular Expression: Search's and Find's toggles.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct MatchOpts {
    pub case: bool,
    pub word: bool,
    pub regex: bool,
}

/// The editor view toggles the Settings dialog puts back when its changes are discarded.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ViewToggles {
    pub rainbow: bool,
    pub guides: bool,
    pub overview_ruler: bool,
    pub minimap: bool,
    pub rulers: bool,
}

/// What Find's matches were found for: they are found again when any of it changes.
#[derive(PartialEq)]
struct FindStamp {
    key: String,
    version: u64,
    query: String,
    opts: MatchOpts,
    diff_side: Option<u8>,
}

impl Default for FindStamp {
    fn default() -> Self {
        // No document has this version, so the first search always runs.
        FindStamp { key: String::new(), version: u64::MAX, query: String::new(), opts: MatchOpts::default(), diff_side: None }
    }
}

pub struct Find {
    pub query: String,
    pub replace: Option<String>,
    /// 0 = find field, 1 = replace field.
    pub field: usize,
    /// The focused field's whole text is selected (Ctrl+A, a double-click).
    pub all: bool,
    /// Each field's caret, as chars from its end (`kit::line_caret`).
    pub back: [usize; 2],
    pub matches: Vec<(Pos, Pos)>,
    pub cur: Option<usize>,
    /// The toggles; `invalid` when the query, as a regular expression, does not compile.
    pub opts: MatchOpts,
    pub invalid: bool,
    /// Diff side chosen when opening Find; None for a regular editor.
    pub diff_side: Option<u8>,
    stamp: FindStamp,
}

impl Find {
    /// The document and its version the matches are for.
    pub fn matched_doc(&self) -> (&str, u64) {
        (&self.stamp.key, self.stamp.version)
    }

    /// The matches of the query in `lines`; `invalid` when its regular expression is.
    fn search<'a>(&mut self, lines: impl IntoIterator<Item = (usize, &'a str)>) {
        self.invalid = false;
        self.matches = if self.opts.regex && !self.query.is_empty() {
            match editor::find_regex(&self.query, self.opts.case, self.opts.word) {
                Ok(re) => editor::find_re(lines, &re),
                Err(_) => {
                    self.invalid = true;
                    Vec::new()
                }
            }
        } else {
            editor::find_in(lines, &self.query, self.opts.case, self.opts.word)
        };
        // The drawing finds a line's matches by binary search (ui/text.rs, ui/diffs.rs).
        debug_assert!(self.matches.is_sorted_by_key(|m| m.0.line));
    }

    /// The regular expression in use, when the toggle is on and the query compiles.
    fn compiled(&self) -> Option<fancy_regex::Regex> {
        self.opts.regex.then(|| editor::find_regex(&self.query, self.opts.case, self.opts.word).ok()).flatten()
    }
}

/// Prompt actions. Tab actions name the document, not a (group, index) that
/// may have moved while the prompt was open.
#[derive(Clone, Debug)]
pub enum PromptAction {
    Cancel,
    Discard(Vec<ScmFile>),
    SaveClose(String),
    DropClose(String),
    /// A Source Control action asked for confirmation.
    Git(crate::scm::GitAct),
    SaveAllQuit,
    QuitNoSave,
    /// Quit although a program runs in the terminal (it ends with the window).
    QuitEndTerminal,
    /// Close terminal N although a program runs in it.
    KillTerminal(usize),
    /// An Explorer item dropped on a folder ("" the root): move it there.
    Move(Vec<String>, String),
    /// Delete an Explorer item: to the Trash, or (`true`) for good.
    Delete(Vec<String>, bool),
    /// A change on GitHub, confirmed.
    GitHub(crate::github::Act),
    /// An STM32 erase, confirmed.
    Prog(crate::programmer::Op),
    /// A document and the backup file chosen for it; the backup file to drop.
    RestoreBackup(String, PathBuf),
    DiscardBackup(PathBuf),
    /// An API client's request: 0 deny, 1 allow once, 2 allow while it runs.
    Api(u8),
    /// An API client's question (`ui.prompt` number), button picked.
    ApiPick(u64, usize),
    /// A Rust workspace: checked with cargo on save (true), or its syntax only.
    RustCheck(PathBuf, bool),
    /// The extension fetched in the Extensions view: installed (true), or not.
    ExtInstall(bool),
    /// An extension removed (the Extensions view), by id.
    ExtRemove(String),
}

/// The running `git status` shows a spinner after this long.
pub const STATUS_SLOW: Duration = Duration::from_millis(300);
const STATUS_KEY: &str = "status:";

/// See `App::hover_key`.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct HoverKey {
    close: bool,
    row: Option<usize>,
    sticky: Option<usize>,
    git_row: Option<u16>,
    tab: Option<(usize, usize)>,
    fold: Option<(usize, u16)>,
    scrollbar: Option<usize>,
    minimap: Option<usize>,
    peek: Option<usize>,
    /// A commit-dialog or sidebar splitter (usize::MAX): sash.hoverBorder.
    sash: Option<usize>,
    /// The Outline row under the pointer (its screen row).
    outline: Option<u16>,
    /// The GitHub view's cell under the pointer (its rows and buttons light up).
    gh: Option<(u16, u16)>,
    /// An activity bar item (its icon lights up).
    activity: Option<usize>,
    /// A commit-dialog button, a commit card's button, or (usize::MAX) Source Control's
    /// "Add commit": lit grey.
    button: Option<usize>,
    /// The status bar item under the pointer (its column): statusBarItem.hoverBackground.
    status: Option<u16>,
    /// A tab bar's button under the pointer (its cell): a scroll arrow (lit white), split,
    /// terminal, outline.
    bar_btn: Option<(u16, u16)>,
    /// A kit button under the pointer (ui/kit.rs: every view's buttons).
    kit_btn: Option<(u16, u16)>,
}

/// (mtime, length) of each file, None for a missing one: what a confirmed discard re-checks.
fn file_stamps(g: &Path, files: &[ScmFile]) -> Vec<Option<(SystemTime, u64)>> {
    files.iter().map(|f| fs::symlink_metadata(g.join(&f.path)).ok().and_then(|m| Some((m.modified().ok()?, m.len())))).collect()
}

/// The branch label, `git status -z` and the sync state (HEAD, upstream, ahead/behind).
type Status = (String, Vec<u8>, Option<crate::git::ops::SyncStatus>);

/// The `Status` of the repo at `g` (runs git: off the UI thread, but for the first frame).
fn read_status(g: &Path) -> Status {
    let run = |args: &[&str]| git::cmd(g).args(args).stderr(Stdio::null()).output().ok().filter(|o| o.status.success()).map(|o| o.stdout);
    let line = |args: &[&str]| String::from_utf8_lossy(&run(args).unwrap_or_default()).trim().to_string();
    let b = line(&["branch", "--show-current"]);
    let branch = if !b.is_empty() {
        b
    } else {
        match line(&["rev-parse", "--short", "HEAD"]) {
            h if h.is_empty() => "(no commits)".into(),
            h => format!("detached {h}"),
        }
    };
    let raw = run(&["status", "--porcelain=v1", "-z", "--untracked-files=all"]).unwrap_or_default();
    (branch, raw, crate::git::ops::sync_status(g).ok())
}

pub struct Prompt {
    pub text: Vec<String>,
    pub buttons: Vec<(String, PromptAction)>,
    pub sel: usize,
}

pub struct Quick {
    pub query: String,
    /// Its caret, as chars from the end (`kit::line_caret`).
    pub back: usize,
    /// File paths, or command labels in the command palette.
    pub items: Vec<String>,
    pub sel: usize,
    pub off: usize,
    /// F1 command palette rather than Quick Open.
    pub commands: bool,
    /// `:` (Go to Line) and `@` (Go to Symbol): where each row goes, and its detail.
    pub goto: Vec<(Pos, String)>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cmd {
    /// An STM32 Programmer job.
    Prog(crate::programmer::Op),
    Fold,
    Unfold,
    FoldAll,
    UnfoldAll,
    OpenSettings,
    SettingsPanel,
    ToggleRainbow,
    ToggleRuler,
    ToggleGuides,
    ToggleSidebar,
    ToggleMinimap,
    ToggleRulers,
    NextChange,
    PrevChange,
    QuickOpen,
    Save,
    ReloadSettings,
    RefreshSettings,
    /// Focus the pane beside the focused one: 0 left, 1 right, 2 up, 3 down.
    Navigate(u8),
    /// Close the active terminal; the last one: the panel hidden, its shell kept.
    CloseTerminal,
    /// The active tab again in a new group: to the right, or (true) below.
    Split(bool),
    Nav(crate::nav::goto::Act),
    Git(crate::git::actions::GitCmd),
    GotoLine,
    GotoSymbol,
    ToggleComment,
    ToggleWrap,
    ToggleHex,
    ToggleBreadcrumbs,
    ToggleTerminal,
    NewTerminal,
    KillTerminal,
    /// Terminal: Focus Next (true) / Previous Terminal.
    NextTerminal(bool),
    TermFind,
    ToggleOutline,
    FocusOutline,
    /// Markdown: Open Preview; `true` to the side.
    MdPreview(bool),
    ReloadWindow,
    ReportIssue,
    ShowSide(Side),
    Quit,
    /// Find, or Find and Replace.
    Find(bool),
    /// An action the default keys do: the key, as if pressed (no keybinding in between).
    Keys(KeyCode, KeyModifiers),
}

/// The F1 command palette: label, command, key hint.
pub const COMMANDS: &[(&str, Cmd, &str)] = &[
    ("Fold", Cmd::Fold, "Ctrl+Shift+["),
    ("Unfold", Cmd::Unfold, "Ctrl+Shift+]"),
    ("Fold All", Cmd::FoldAll, "Ctrl+K Ctrl+0"),
    ("Unfold All", Cmd::UnfoldAll, "Ctrl+K Ctrl+J"),
    ("Toggle Line Comment", Cmd::ToggleComment, "Ctrl+/"),
    ("Preferences: Open Settings (JSON)", Cmd::OpenSettings, ""),
    ("Preferences: Open Settings", Cmd::SettingsPanel, ""),
    ("View: Toggle Indent Rainbow", Cmd::ToggleRainbow, ""),
    ("View: Toggle Minimap Ruler", Cmd::ToggleRuler, ""),
    ("View: Toggle Indent Guides", Cmd::ToggleGuides, ""),
    ("View: Toggle Primary Side Bar Visibility", Cmd::ToggleSidebar, ""),
    ("View: Toggle Minimap", Cmd::ToggleMinimap, ""),
    ("View: Toggle Rulers", Cmd::ToggleRulers, ""),
    ("View: Toggle Word Wrap", Cmd::ToggleWrap, "Alt+Z"),
    ("View: Toggle Hexdump", Cmd::ToggleHex, ""),
    ("View: Toggle Breadcrumbs", Cmd::ToggleBreadcrumbs, ""),
    ("View: Toggle Terminal", Cmd::ToggleTerminal, "Ctrl+`"),
    ("Terminal: Create New Terminal", Cmd::NewTerminal, "Ctrl+Shift+`"),
    ("Terminal: Kill the Active Terminal Instance", Cmd::KillTerminal, ""),
    ("Terminal: Focus Next Terminal", Cmd::NextTerminal(true), "Ctrl+PgDn"),
    ("Terminal: Focus Previous Terminal", Cmd::NextTerminal(false), "Ctrl+PgUp"),
    ("Terminal: Find", Cmd::TermFind, "Ctrl+F"),
    ("View: Toggle Outline", Cmd::ToggleOutline, ""),
    ("View: Focus Outline", Cmd::FocusOutline, ""),
    ("Go to Next Change", Cmd::NextChange, "Alt+F5 / F7"),
    ("Go to Previous Change", Cmd::PrevChange, "Shift+Alt+F5 / Shift+F7"),
    ("Go to File...", Cmd::QuickOpen, "Ctrl+P"),
    ("Go to Line/Column...", Cmd::GotoLine, "Ctrl+P :"),
    ("Go to Symbol in Editor...", Cmd::GotoSymbol, "Ctrl+Shift+O"),
    ("File: Save", Cmd::Save, "Ctrl+S"),
    ("Developer: Reload Settings", Cmd::ReloadSettings, ""),
    ("Preferences: Refresh Settings File", Cmd::RefreshSettings, ""),
    ("Terminal: Close Terminal", Cmd::CloseTerminal, "Ctrl+T X"),
    ("View: Navigate Left", Cmd::Navigate(0), "Ctrl+T ←"),
    ("View: Navigate Right", Cmd::Navigate(1), "Ctrl+T →"),
    ("View: Navigate Up", Cmd::Navigate(2), "Ctrl+T ↑"),
    ("View: Navigate Down", Cmd::Navigate(3), "Ctrl+T ↓"),
    ("Developer: Reload Window", Cmd::ReloadWindow, ""),
    ("Help: Report Issue", Cmd::ReportIssue, ""),
    ("Go to Definition", Cmd::Nav(crate::nav::goto::Act::Definition), "F12"),
    ("Peek Definition", Cmd::Nav(crate::nav::goto::Act::Peek), "Alt+F12"),
    ("Find All References", Cmd::Nav(crate::nav::goto::Act::References), "Shift+F12"),
    ("Go Back", Cmd::Nav(crate::nav::goto::Act::Back), "Alt+←"),
    ("Go Forward", Cmd::Nav(crate::nav::goto::Act::Forward), "Alt+→"),
    ("Markdown: Toggle Preview", Cmd::MdPreview(false), "Ctrl+Shift+V"),
    ("Markdown: Open Preview to the Side", Cmd::MdPreview(true), "Ctrl+K V"),
    ("View: Show Explorer", Cmd::ShowSide(Side::EXPLORER), "Alt+1, Ctrl+E"),
    ("View: Show Search", Cmd::ShowSide(Side::SEARCH), "Alt+4, F4"),
    ("View: Show Source Control", Cmd::ShowSide(Side::SCM), "Alt+2, F2, Ctrl+G"),
    ("View: Show GitHub", Cmd::ShowSide(Side::GITHUB), ""),
    ("View: Show Programmer", Cmd::ShowSide(Side::PROGRAMMER), ""),
    ("View: Split Editor Right", Cmd::Split(false), "Ctrl+T \\"),
    ("View: Split Editor Down", Cmd::Split(true), "Ctrl+T -"),
    ("STM32: Connect", Cmd::Prog(crate::programmer::Op::Connect), ""),
    ("STM32: Start Programming", Cmd::Prog(crate::programmer::Op::Program), ""),
    ("STM32: Reset Target", Cmd::Prog(crate::programmer::Op::Reset), ""),
    ("STM32: Read Option Bytes", Cmd::Prog(crate::programmer::Op::ReadOb), ""),
    ("View: Open Next Editor", Cmd::Keys(KeyCode::PageDown, KeyModifiers::CONTROL), "Ctrl+PgDn"),
    ("View: Open Previous Editor", Cmd::Keys(KeyCode::PageUp, KeyModifiers::CONTROL), "Ctrl+PgUp"),
    ("View: Focus First Editor Group", Cmd::Keys(KeyCode::Char('1'), KeyModifiers::CONTROL), "Ctrl+1"),
    ("View: Focus Second Editor Group", Cmd::Keys(KeyCode::Char('2'), KeyModifiers::CONTROL), "Ctrl+2"),
    ("View: Focus Third Editor Group", Cmd::Keys(KeyCode::Char('3'), KeyModifiers::CONTROL), "Ctrl+3"),
    ("View: Close Editor", Cmd::Keys(KeyCode::Char('w'), KeyModifiers::CONTROL), "Ctrl+W"),
    ("File: Quit", Cmd::Quit, "Ctrl+Q"),
    ("Find", Cmd::Find(false), "Ctrl+F"),
    ("Replace", Cmd::Find(true), "Ctrl+H"),
    ("Add Cursor Above", Cmd::Keys(KeyCode::Up, KeyModifiers::CONTROL.union(KeyModifiers::SHIFT)), "Ctrl+Shift+↑"),
    ("Add Cursor Below", Cmd::Keys(KeyCode::Down, KeyModifiers::CONTROL.union(KeyModifiers::SHIFT)), "Ctrl+Shift+↓"),
];

/// Recently used palette commands kept (in the layout file).
const MAX_RECENT: usize = 10;

/// Every palette command: the app's, then the Git ones.
pub fn all_commands() -> impl Iterator<Item = (&'static str, Cmd)> {
    COMMANDS.iter().map(|c| (c.0, c.1)).chain(crate::git::actions::GIT_COMMANDS.iter().map(|(l, g)| (*l, Cmd::Git(*g))))
}

/// Commands matching `q`, best tier first, palette order within a tier.
#[cfg(test)]
pub fn filter_commands(q: &str) -> Vec<String> {
    filter_commands_recent(q, &[], &[])
}

/// `filter_commands`, with the recently used ones first (newest first) while nothing is
/// typed, as VS Code lists them.
pub fn filter_commands_recent(q: &str, recent: &[String], extra: &[String]) -> Vec<String> {
    let mut v: Vec<(usize, usize, &str)> =
        all_commands().map(|c| c.0).chain(extra.iter().map(String::as_str)).enumerate().filter_map(|(i, c)| parse::match_score(c, q).map(|s| (s / 100_000, i, c))).collect();
    v.sort();
    let mut out: Vec<String> = v.into_iter().map(|(_, _, l)| l.to_string()).collect();
    if q.is_empty() {
        let mut front: Vec<String> = recent.iter().filter(|r| out.contains(r)).cloned().collect();
        out.retain(|l| !front.contains(l));
        front.append(&mut out);
        out = front;
    }
    out
}

/// Something with a scrollbar.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ScrollTarget {
    Editor(usize),
    EditorHorizontal(usize),
    Side,
    Quick,
    /// Source Control lists: 0 = GRAPH, 1 = Explorer TIMELINE.
    Git(u8),
    /// A PDF's pages in group `g` (in points).
    Media(usize),
    /// A commit's hover card's text; a GitHub pane's list; the Programmer's page.
    Card,
    Gh(usize),
    Prog,
}

#[derive(Clone, Copy, Debug)]
pub struct ScrollHit {
    pub track: Rect,
    pub target: ScrollTarget,
    /// Slider (first row, rows) within the track.
    pub slider: (u16, u16),
    pub max_off: usize,
    pub page: usize,
}

/// Quick diff of one open file against its index version.
#[derive(Default)]
pub struct QDiff {
    /// None: the file is not in the index (untracked, outside the repo).
    pub base: Option<Vec<String>>,
    pub marks: Vec<Option<Mark>>,
    pub hunks: Vec<Hunk>,
    /// The index blob is valid UTF-8 (else Revert would write replacement characters).
    pub base_utf8: bool,
    /// Buffer version the marks are for.
    ver: Option<u64>,
}

/// The quick-diff peek (VS Code's dirty-diff widget): one hunk of one editor,
/// drawn as a zone below the hunk.
#[derive(Clone, Debug, PartialEq)]
pub struct Peek {
    pub group: usize,
    pub key: String,
    pub hunk: usize,
    /// First body row shown (the body scrolls when the hunk is taller than the zone).
    pub scroll: usize,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum PeekBtn {
    Stage,
    Revert,
    Prev,
    Next,
    Close,
}

/// A drawn minimap, for clicks and slider drags.
#[derive(Clone, Copy, Debug)]
pub struct MiniHit {
    pub area: Rect,
    pub group: usize,
    pub mini: Mini,
    /// The editor's first row when it was drawn (folded lines do not count).
    pub scroll: usize,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Zone {
    Left,
    Right,
    /// The top or bottom edge: a new group in its upper or lower half.
    Up,
    Down,
    Center,
    /// A dragged tab over a tab bar: inserted before tab n (n = the count: at the end).
    Tab(usize),
}

pub enum Drag {
    None,
    Close,
    /// Released inside Close; paint its hover state before starting the quit procedure.
    ClosePending,
    Divider,
    /// The terminal panel's top border, its height's handle.
    TermSash,
    /// Selecting in the terminal from this (row, column) of its screen.
    TermSelect((u16, u16)),
    /// A press the program in the terminal is getting (its drag and release go there too).
    TermMouse,
    /// The Outline's left border, its width's handle.
    OutlineSash,
    /// The line between editor groups at fraction `at` of the editor area, across
    /// (`vertical`: a column, moved left and right) or along: the groups on it follow,
    /// `grab` cells from the pointer (where it was taken).
    Group { vertical: bool, at: f64, grab: f64 },
    /// A line in a driver's view (between the Serial view's ports and channels, GitHub's
    /// panes, an extension's sections): its `drag_to` follows the pointer.
    View(u16),
    /// An Explorer item (`dir`: a folder): onto an editor (a file), or into a folder.
    File { rel: String, from: Position, active: bool, dir: bool, keep: bool },
    /// Tab `i` of group `g` (VS Code's tab drag and drop); active once moved 2 cells.
    Tab { g: usize, i: usize, from: Position, active: bool },
    Select(usize),
    /// Selecting in the rename box.
    Rename,
    /// Scrollbar slider grabbed `grab` rows below its top.
    Scroll(ScrollHit, u16),
    /// Minimap slider grabbed `grab` rows below its top.
    Minimap(MiniHit, u16),
    /// Selecting a PDF's text.
    Media,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ScmAct {
    OpenFile(usize),
    Stage(usize),
    Unstage(usize),
    Discard(usize),
    StageAll,
    UnstageAll,
    DiscardAll,
    /// "Stage All Merge Changes": mark every conflict resolved.
    StageMerge,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum FindBtn {
    ReplaceOne,
    ReplaceAll,
    Case,
    Word,
    Regex,
    /// Search view toggles share this hit list.
    SearchCase,
    SearchWord,
    SearchRegex,
}

/// Source Control list rows (indices into `scm_files`).
pub enum ScmRow {
    Head(Section, usize),
    /// "Merge Changes": the conflicts, above Staged Changes.
    MergeHead(usize),
    File(usize),
    /// Blank row between sections (comfortable density).
    Gap,
}

/// Search result rows.
pub enum SearchRow {
    File(String, usize),
    Hit(usize),
}

/// Screen areas from the last draw, for mouse hit-testing.
#[derive(Default)]
pub struct Hits {
    /// Explorer rows with a tooltip: a cut name's full name, where the name starts, a file's
    /// path (its tooltip adds its MD5), a symlink's path (where it points).
    pub tips: Vec<TipRow>,
    /// The hovered cut row grown to its whole name (part of that row for the mouse).
    pub tip_ext: Rect,
    /// The hovered row's lines under it (a link's target, a file's MD5), and the MD5's Copy
    /// button.
    pub tip_md5: Rect,
    pub tip_copy: Rect,
    /// The read-only banner's way-to-show buttons: each one, and whether it is the hexdump.
    pub view_btns: Vec<(Rect, crate::media::As)>,
    /// A Markdown tab's preview and source buttons: group, the preview's.
    pub md_btns: Vec<(Rect, usize, bool)>,
    /// The Explorer row being renamed, its box and the display columns scrolled off it.
    pub rename: Rect,
    pub rename_field: (Rect, usize),
    pub close: Rect,
    pub settings_btn: Rect,
    pub activity: Vec<(Rect, Side)>,
    pub divider: Rect,
    pub side_list: Rect,
    pub side_input: Rect,
    pub commit_btn: Rect,
    /// The status bar row, its items on the right (each lit under the pointer), and
    /// Ln/Col among them (a click: Go to Line).
    pub status_bar: Rect,
    pub status_items: Vec<Rect>,
    pub status_line: Rect,
    /// The settings.json error notification and its Close button.
    pub notice_close: Rect,
    pub scm_btns: Vec<(Rect, ScmAct)>,
    pub search_folds: Vec<(Rect, usize)>,
    pub groups: Vec<GroupHit>,
    pub editor_area: Rect,
    pub find_btns: Vec<(Rect, FindBtn)>,
    pub find_inputs: Vec<(Rect, usize)>,
    pub find_area: Rect,
    pub prompt_btns: Vec<(Rect, usize)>,
    /// "Split Editor Right" button per group.
    pub split_btns: Vec<(Rect, usize, bool)>,
    /// Every kit button drawn this frame (ui/kit.rs): hover redraws, the pressed look.
    pub btns: Vec<Rect>,
    /// A drop's preview as drawn (where the split it makes goes).
    pub drop_preview: Rect,
    /// The terminal: its toggle button per group, its panel's top border (the height
    /// handle) and its screen.
    pub term_btns: Vec<Rect>,
    pub term_sash: Rect,
    pub term: Rect,
    /// The panel's border: a tab per terminal (when more than one), + and ×.
    pub term_tabs: Vec<(Rect, usize)>,
    pub term_new: Rect,
    pub term_kill: Rect,
    /// The Outline: its toggle button per group, its left border (the width handle), its
    /// list, and each drawn row with where it goes.
    pub outline_btns: Vec<Rect>,
    /// The left edge of the panel right of the editors (the Outline, or a view's right
    /// panel: Serial's settings), its width's handle; that panel.
    pub outline_sash: Rect,
    pub right_panel: Rect,
    /// The lines between editor groups, each where it can be grabbed (both borders, with
    /// cards): (cells, a column, its fraction of the editor area).
    pub group_sashes: Vec<(Rect, bool, f64)>,
    pub outline: Rect,
    pub outline_rows: Vec<(Rect, usize)>,
    /// Every row the Outline shows (scrolled out of view too), and each drawn chevron.
    pub outline_items: Vec<OutlineItem>,
    pub outline_chevs: Vec<(Rect, usize)>,
    /// Empty editor shortcuts: group and optional sidebar (None opens Quick Open).
    pub welcome: Vec<(Rect, usize, Option<Side>)>,
    pub quick: Rect,
    pub quick_list: Rect,
    pub scrollbars: Vec<ScrollHit>,
    /// The sidebar, and how its list was laid out: items that fit, blank rows between items.
    pub sidebar: Rect,
    pub side_rows: usize,
    pub side_gap: u16,
    /// Sticky scroll: the list items pinned over slots 0, 1, …, how many may be, the
    /// rows they and their separator line take, and the breadcrumb's names.
    pub sticky: Vec<usize>,
    pub sticky_cap: usize,
    pub sticky_h: u16,
    pub sticky_segs: Vec<(Rect, usize)>,
    pub minimaps: Vec<MiniHit>,
    pub peek_btns: Vec<(Rect, PeekBtn)>,
    /// The peek zone, and its body rows (for the wheel).
    pub peek_zone: Rect,
    pub peek_body: Rect,
    /// Body rows that do not fit (the peek's scroll range).
    pub peek_max: usize,
}

impl Hits {
    /// The sidebar list item drawn at screen row `y` (None on a gap row).
    pub fn side_item(&self, y: u16, off: usize) -> Option<usize> {
        let rel = y.checked_sub(self.side_list.y)?;
        let step = 1 + self.side_gap;
        (rel % step == 0 && rel < self.side_list.height).then(|| off + (rel / step) as usize)
    }

    /// The pinned (sticky) item drawn at screen row `y`: its slot's item row and gap
    /// row; the separator line under them counts as the last one.
    pub fn sticky_at(&self, y: u16) -> Option<usize> {
        let rel = y.checked_sub(self.side_list.y).filter(|&r| r < self.sticky_h)?;
        let slot = (rel / (1 + self.side_gap)) as usize;
        self.sticky.get(slot.min(self.sticky.len().saturating_sub(1))).copied()
    }
}

#[derive(Default, Clone)]
pub struct GroupHit {
    pub area: Rect,
    pub tabbar: Rect,
    /// (title area, close-button cell) per tab drawn, from tab `tab_first`; the arrows
    /// shown when tabs are hidden left or right of them.
    pub tabs: Vec<(Rect, Rect)>,
    pub tab_first: usize,
    pub tab_prev: Rect,
    pub tab_next: Rect,
    /// Text area right of the gutter.
    pub text: Rect,
    /// The quick-diff marker column.
    pub marks_x: Option<u16>,
    pub folds_x: Option<u16>,
    /// The peek zone's rows (first row, height): text rows below it are shifted down.
    pub zone: Option<(u16, u16)>,
    /// A side-by-side diff: each side's text area (original, modified), for selecting.
    pub diff_text: Option<[Rect; 2]>,
    /// With word wrap: the (line, first display column) each text row shows, `None` on
    /// the peek zone's rows. Empty without wrap (a row is `scroll` + its offset).
    pub rows: Vec<Option<(usize, usize)>>,
    /// The breadcrumbs row (a click opens Go to Symbol).
    pub crumbs: Rect,
    /// A Markdown preview's rendered rows, for scrolling it.
    pub preview_rows: usize,
}

enum Load {
    Diff(DiffDoc),
    /// `git status` and the sync state, off the UI thread.
    Status(Status),
    /// Quick-diff base (the index blob) for a `file:` document.
    Base(Option<Vec<u8>>),
    Cancelled,
}

pub struct App {
    /// The workspace root: Explorer, Search, Quick Open and document paths.
    pub root: PathBuf,
    /// The git worktree holding the root (VS Code's parent-repo detection); None = no git.
    pub git_root: Option<PathBuf>,
    /// The repository git is kept off in until the user trusts it, and its settings
    /// that run programs (`git::trust`).
    pub untrusted: Option<(PathBuf, Vec<String>)>,
    /// The root relative to git_root, "" or "sub/dir/": git paths under the root start with it.
    prefix: String,
    /// Launcher requests carry this (see `on_paste`); None = take none.
    pub token: Option<String>,
    pub repo: String,
    pub branch: String,
    pub side: Side,
    pub side_visible: bool,
    /// Dragged sidebar width; None = `termcode.spacing.sidebarWidth`.
    pub side_w: Option<u16>,
    /// `side_w` came from a layout.json before version 2: a content width, not an outer one.
    pub side_w_legacy: bool,
    /// The integrated terminals (their shells kept while the panel is hidden), the one
    /// shown, whether the panel shows, and its dragged height (None: a third of the editor
    /// area).
    pub terms: Vec<crate::term::Term>,
    pub term_at: usize,
    /// Find in the shown terminal's scrollback.
    pub term_find: Option<crate::term::TermFind>,
    pub term_open: bool,
    pub term_h: Option<u16>,
    /// The Outline right of the editors: shown, its dragged width (None: 30 columns),
    /// its scroll, and the symbol it last followed the cursor to.
    /// Quit was confirmed over a program running in the terminal.
    pub term_quit_ok: bool,
    /// The folder an Explorer drag would drop into ("" the root), lit while it is over it;
    /// the item Ctrl+C (or Ctrl+X: `true`) took for Ctrl+V.
    pub tree_drop: Option<String>,
    pub tree_clip: Option<(Vec<String>, bool)>,
    /// The Explorer's selected items beyond the cursor's (Ctrl+click, Shift+click, Shift+↑↓).
    pub tree_marks: Vec<String>,
    /// Markdown previews as last rendered, by file: (what they were rendered from, lines).
    pub(crate) md_cache: HashMap<String, (u64, crate::mdpreview::Rendered)>,
    /// A Markdown tab's other look (source or preview), its view as it was, by its key.
    pub(crate) md_views: HashMap<String, View>,
    /// A patch's diff, by key: what it was made from (patch.rs).
    pub(crate) patch_stamps: HashMap<String, u64>,
    /// Where a Shift+click or Shift+↑↓ range starts.
    pub tree_anchor: Option<String>,
    /// A dragged item resting on this closed folder opens it at this time.
    pub tree_spring: Option<(String, Instant)>,
    /// git's pager window (`git log` in a terminal), over everything while open.
    pub pager: Option<crate::git::pager::Pager>,
    /// A moving picture's next frame is due (set while one shows, each frame).
    pub anim_due: Option<Instant>,
    /// A paste running on its thread.
    pub file_job: Option<rename::FileJob>,
    /// The last mouse event's modifiers (Ctrl+click, a Ctrl+drag's copy).
    pub mouse_mods: KeyModifiers,
    /// The Trash Delete moves to (freedesktop's: $XDG_DATA_HOME/Trash; macOS: ~/.Trash).
    pub(crate) trash: PathBuf,
    /// Explorer file operations Ctrl+Z can take back, and those it took back (Ctrl+Y).
    pub file_undo: Vec<Vec<rename::FileOp>>,
    pub file_redo: Vec<Vec<rename::FileOp>>,
    /// The GitHub view and its status bar item.
    pub gh: crate::github::GitHub,
    /// The STM32 Programmer view, its page and its log.
    pub prog: crate::programmer::Programmer,
    /// The Serial view's ports and open channels.
    /// The extensions installed (ext.rs).
    pub exts: crate::ext::Exts,
    /// This termcode's socket (`termcode PATH` from its terminals); a herdr tab's pane.
    pub api: Option<crate::api::Server>,
    /// What API clients may do, as the user answered.
    pub api_gate: crate::api::Gate,
    /// Each space's active group when last left; the code view last shown (to go back to).
    space_ag: std::collections::HashMap<Space, usize>,
    code_side: Side,
    pub tab: bool,
    /// A switch to another folder asked for: termcode starts again there (this argument).
    pub reroot: Option<String>,
    /// The editor last shown in the Explorer (explorer.autoReveal).
    revealed: Option<String>,
    /// Pictures and PDFs in editor tabs: their zoom, pages, pixels.
    pub media: crate::media::State,
    /// Log files' log looks: their lines' index, filters (logview.rs).
    pub logs: crate::logview::State,
    pub outline_open: bool,
    pub outline_w: Option<u16>,
    pub outline_off: usize,
    pub outline_cur: Option<usize>,
    /// The Outline's selected row (its tree path), and the folded ones ("key\npath").
    pub outline_sel: Option<String>,
    pub outline_folded: std::collections::HashSet<String>,
    pub(crate) layout_file: Option<PathBuf>,
    pub focus: Focus,
    pub status: Vec<StatusEntry>,
    pub marks: HashMap<String, char>,
    pub dirty_dirs: HashMap<String, char>,
    /// Staged files first, then Changes.
    pub scm_files: Vec<ScmFile>,
    /// Folded Source Control groups: Merge Changes, Staged Changes, Changes.
    pub scm_folded: [bool; 3],
    pub tree: Vec<Node>,
    pub query: String,
    /// The whole Search query is selected (Ctrl+A, a double-click): copied by Ctrl+C,
    /// cut by Ctrl+X, replaced by typing or a paste.
    pub query_all: bool,
    /// The Search query's caret, as chars from its end (`kit::line_caret`).
    pub query_back: usize,
    /// Search toggles; all off like VS Code.
    pub search_opts: MatchOpts,
    pub hits: Vec<SearchHit>,
    pub search_closed: HashSet<String>,
    pub search: Option<Child>,
    /// Tells the running search's reader thread to stop.
    search_stop: Arc<AtomicBool>,
    /// rg processes not yet reaped (running or abandoned), Search and nav lookups alike.
    pub(crate) live_rg: Arc<AtomicUsize>,
    /// A search waits until fewer than MAX_LIVE_RG rg processes are left.
    pub queued_search: Option<(String, MatchOpts)>,
    /// The query changed: it runs at this time unless it changes again first.
    search_due: Option<Instant>,
    gen: u64,
    tx: mpsc::SyncSender<(u64, Option<SearchHit>)>,
    rx: mpsc::Receiver<(u64, Option<SearchHit>)>,
    pub sel: [usize; 4],
    pub off: [usize; 4],
    pub docs: HashMap<String, Doc>,
    pub groups: Vec<Group>,
    /// Active (focused) editor group.
    pub ag: usize,
    pub find: Option<Find>,
    pub prompt: Option<Prompt>,
    pub quick: Option<Quick>,
    files: Vec<String>,
    pub drag: Drag,
    /// A pane's edge taken this many cells before the cell its size counts from (the
    /// other card's border, beside it): the size follows the pointer from there.
    pub grab: u16,
    /// The prefix (termcode.prefix) pressed: the next key is a quick key.
    pub prefix_armed: bool,
    /// A minimap slider held at (or past) its edge: how far (rows, up negative) and the
    /// last step; the editor scrolls on by itself, faster the farther (`minimap_auto`).
    pub(crate) mini_auto: Option<(i32, Instant)>,
    pub drop: Option<(usize, Zone)>,
    pub(crate) last_click: Option<(Instant, Position)>,
    pub tip: Option<Tip>,
    pub rename: Option<Rename>,
    /// Clicks in a row on one spot (2: a word, 3: a line, in a diff).
    clicks: u8,
    pub hover: Option<Position>,
    /// A button held down: drawn pressed until the mouse is let go.
    pub pressed: Option<Rect>,
    pending_k: bool,
    /// Running a `Cmd::Keys`: its key does what it does by default, past the keybindings.
    replaying: bool,
    /// A key or click that ended a wheel/motion batch: handled after that batch's frame.
    pending_ev: Option<Event>,
    /// When the last frame was drawn (wheel/motion frames are at most one per FRAME).
    last_draw: Option<Instant>,
    /// FocusGained, debounced: the refresh it asked for.
    refresh_due: Option<Instant>,
    /// A refresh came while `git status` ran: run it again when that one lands.
    status_again: bool,
    /// The running `git status` started then (a spinner after STATUS_SLOW).
    pub status_since: Option<Instant>,
    /// The activity bar was clicked last: its card has the focus border, until the next
    /// key or click elsewhere hands it back to `focus`'s card.
    pub activity_lit: bool,
    /// Poll `git status` (the real panel only, never a test), when next, how long the
    /// last one took, whether the running one is a poll, and what the last one said.
    pub poll_status: bool,
    status_poll_due: Option<Instant>,
    status_took: Duration,
    status_polled: bool,
    status_seen: Option<(String, Vec<u8>, String)>,
    pub(crate) clip: String,
    load_tx: mpsc::Sender<(String, u64, Load)>,
    load_rx: mpsc::Receiver<(String, u64, Load)>,
    pub(crate) loading: HashMap<String, u64>,
    load_gen: u64,
    /// The last interactive diff load, cancelled when the next one replaces it.
    diff_cancel: Option<(String, Arc<AtomicBool>)>,
    /// Hot-exit backups: directory, the version backed up per document, next write.
    pub backup_dir: Option<PathBuf>,
    backed: HashMap<String, u64>,
    backup_due: Option<Instant>,
    backup_first: Option<Instant>,
    /// herdr socket path ("local" outside herdr) and this panel (pane id or
    /// `local`, plus pid): the backups this panel writes and removes.
    backup_scope: String,
    backup_instance: String,
    pub msg: String,
    pub quit: bool,
    /// Quit to exec the installed binary in place (`run`), not to end.
    pub reload: bool,
    pub upgrade: Upgrade,
    pub ui: Hits,
    pub settings: Settings,
    pub settings_dlg: Option<crate::settings::dialog::Dialog>,
    /// settings.json; None in tests unless set.
    pub settings_file: Option<PathBuf>,
    /// mtimes of settings.json (and VS Code's, when followed) at the last load.
    settings_stamp: Option<(Stamp, Stamp)>,
    /// The last load failed: shown in the status bar until a good save.
    pub settings_err: Option<String>,
    /// The settings error the user closed the notification of (shown again if it changes).
    pub settings_err_closed: Option<String>,
    /// The theme last installed, so an unrelated settings change does not recolour.
    installed: ThemeData,
    /// Command-palette toggles; settings.json resets all but the overview ruler on each load.
    pub toggles: ViewToggles,
    pub breadcrumbs_on: bool,
    /// Alt+Z's word wrap, over `editor.wordWrap` until settings reload.
    pub wrap_on: Option<bool>,
    /// Palette commands, most recent first.
    pub recent_cmds: Vec<String>,
    pub peek: Option<Peek>,
    pub qdiff: HashMap<String, QDiff>,
    qdiff_due: Option<Instant>,
    /// Each Explorer row's parent folder row (usize::MAX at the top), for sticky
    /// scroll; empty until needed and after the tree changes.
    tree_parents: std::cell::RefCell<Vec<usize>>,
    /// Per diff tab: the modified side as a buffer (one line per row) and each
    /// row's mark, for its minimap; rebuilt when the doc is replaced.
    pub diff_minis: HashMap<String, (DiffId, Buffer, Vec<Option<Mark>>)>,
    pub diff_syntax: HashMap<String, crate::ui::DiffSyntax>,
    /// Go to Definition / Peek / References state.
    pub nav: crate::nav::goto::Nav,
    /// Source Control view, Timeline, hover card and commit dialog state.
    pub gitui: crate::scm::GitUi,
    /// Problems from shellcheck and the C/C++ compiler (`lint`).
    pub lints: crate::lint::Lints,
    /// The saved session of the root (`session`).
    pub session: crate::session::State,
}

/// Whether a key acts at every cursor (or adds one). Any other key leaves one cursor.
fn keeps_cursors(code: KeyCode, ctrl: bool, alt: bool, shift: bool) -> bool {
    match code {
        KeyCode::Char('v') if ctrl => !alt && !shift,
        KeyCode::Char(_) | KeyCode::Enter | KeyCode::Backspace | KeyCode::Delete => !ctrl && !alt,
        KeyCode::Left | KeyCode::Right => !alt && !shift,
        KeyCode::Up | KeyCode::Down => !alt && ctrl == shift,
        KeyCode::Home | KeyCode::End => !ctrl && !alt && !shift,
        _ => false,
    }
}

/// Put text on the system clipboard: pbcopy on macOS, wl-copy/xclip on Linux,
/// then OSC 52 (which herdr forwards to the outer terminal; not every terminal honours it).
pub(crate) fn clipboard_set(text: &str) -> &'static str {
    // Tests never touch the user's clipboard (they read `App::clip`).
    if cfg!(test) {
        return "test";
    }
    let osc52 = || {
        let mut out = io::stdout();
        let _ = write!(out, "\x1b]52;c;{}\x07", parse::base64(text.as_bytes()));
        let _ = out.flush();
    };
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some() && !HEADLESS.load(Ordering::SeqCst);
    #[cfg(target_os = "macos")]
    let tools = [&["pbcopy"][..]];
    #[cfg(not(target_os = "macos"))]
    let tools = [&["wl-copy"][..], &["xclip", "-selection", "clipboard"][..]];
    for argv in tools {
        let Ok(mut c) = Command::new(argv[0])
            .args(&argv[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            continue;
        };
        if let Some(mut i) = c.stdin.take() {
            let _ = i.write_all(text.as_bytes());
        }
        if c.wait().is_ok_and(|s| s.success()) {
            // xclip on Wayland reaches X apps only (GNOME may not pass it on): the
            // terminal sets the Wayland clipboard too.
            if argv[0] == "xclip" && wayland {
                osc52();
                return "xclip + OSC 52";
            }
            return argv[0];
        }
    }
    if HEADLESS.load(Ordering::SeqCst) {
        return "nothing (headless)";
    }
    osc52();
    "OSC 52"
}

/// System clipboard text via pbpaste or wl-paste/xclip, each given 500 ms.
pub(crate) fn clipboard_get() -> Option<String> {
    // Tests never read the user's clipboard either (`App::clip` stands in).
    if cfg!(test) {
        return None;
    }
    // The tool that worked last time first: a missing or hung first one is not waited for
    // on every paste.
    static LAST: AtomicUsize = AtomicUsize::new(0);
    #[cfg(target_os = "macos")]
    let tools = [&["pbpaste"][..]];
    #[cfg(not(target_os = "macos"))]
    let tools = [&["wl-paste", "-n"][..], &["xclip", "-o", "-selection", "clipboard"][..]];
    let first = LAST.load(Ordering::Relaxed);
    for k in (0..tools.len()).map(|offset| (first + offset) % tools.len()) {
        let argv = tools[k];
        let Ok(mut c) = Command::new(argv[0])
            .args(&argv[1..])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            continue;
        };
        let deadline = Instant::now() + Duration::from_millis(500);
        loop {
            match c.try_wait() {
                Ok(Some(st)) => {
                    let mut s = String::new();
                    if st.success() && c.stdout.take().is_some_and(|mut o| o.read_to_string(&mut s).is_ok()) {
                        LAST.store(k, Ordering::Relaxed);
                        return Some(s);
                    }
                    break;
                }
                Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
                _ => {
                    reap(c, None);
                    break;
                }
            }
        }
    }
    None
}


fn filter(files: &[String], q: &str) -> Vec<String> {
    let mut v: Vec<(usize, &String)> = files.iter().filter_map(|f| parse::match_score(f, q).map(|s| (s, f))).collect();
    v.sort_by_key(|(s, _)| *s);
    v.into_iter().take(500).map(|(_, f)| f.clone()).collect()
}

/// Row `i`'s text on `side` of a diff (0 original, 1 modified); None on a filler row.
pub fn diff_cell(d: &DiffDoc, i: usize, side: u8) -> Option<&str> {
    let r = d.rows.get(i)?;
    (if side == 0 { &r.left } else { &r.right }).as_ref().map(|(_, t)| t.as_str())
}

/// A diff selection's text: that side's text of its rows, filler rows skipped, no
/// line numbers or +/- signs.
pub fn diff_selected_text(d: &DiffDoc, v: &View) -> Option<String> {
    let (a, b) = v.selection()?;
    let rows = (a.line..=b.line).filter_map(|i| {
        let t = diff_cell(d, i, v.side)?;
        let start = if i == a.line { a.col.min(t.len()) } else { 0 };
        let end = if i == b.line { b.col.min(t.len()) } else { t.len() };
        Some(t.get(start..end.max(start)).unwrap_or(""))
    });
    Some(rows.collect::<Vec<_>>().join("\n"))
}

pub fn base(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

impl App {
    /// Why termcode must not switch to another folder now (`termcode FOLDER` from its
    /// terminal), if anything would be cut short or lost: a flash, a git write, unsaved
    /// edits.
    pub fn busy_for_switch(&self) -> Option<String> {
        if self.prog.busy_job() {
            return Some("a Programmer job is running".into());
        }
        if self.gitui.writes() > 0 {
            return Some("Git is still writing".into());
        }
        let dirty = self.docs.values().filter(|d| matches!(d, Doc::Text(b) if b.dirty())).count();
        (dirty > 0).then(|| format!("{dirty} unsaved file{}: save {} first", if dirty == 1 { "" } else { "s" }, if dirty == 1 { "it" } else { "them" }))
    }

    pub fn new(root: PathBuf, layout_file: Option<PathBuf>) -> App {
        #[cfg(test)]
        sweep_test_dirs();
        let (tx, rx) = mpsc::sync_channel(MAX_HITS + 1);
        let (load_tx, load_rx) = mpsc::channel();
        let repo = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut git_root = crate::repo_root(&root);
        // A repository whose own settings run programs gets no git until it is trusted.
        let untrusted = git_root.as_ref().and_then(|g| {
            let risky = crate::git::trust::risky(g);
            (!risky.is_empty() && !crate::git::trust::trusted(g, &risky)).then(|| (g.clone(), risky))
        });
        if untrusted.is_some() {
            git_root = None;
        }
        let prefix = git_root
            .as_ref()
            .and_then(|g| root.strip_prefix(g).ok())
            .map(|p| p.to_string_lossy().into_owned())
            .filter(|p| !p.is_empty())
            .map_or(String::new(), |p| p + "/");
        let saved: serde_json::Value = layout_file
            .as_ref()
            .and_then(|p| fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let gh_here = git_root.as_deref().and_then(crate::github::detect);
        let mut a = App {
            root,
            git_root,
            untrusted,
            prefix,
            token: None,
            repo,
            branch: String::new(),
            side: Side::EXPLORER,
            side_visible: saved["sidebar_visible"].as_bool().unwrap_or(true),
            // Only a dragged width is kept (older files saved the default too).
            side_w: saved["sidebar_width"]
                .as_u64()
                .filter(|_| saved["sidebar_dragged"] == true)
                .map(|w| w.clamp(12, 200) as u16),
            // Before layout_version 2 the width was the content's: a card adds its frame.
            side_w_legacy: saved["layout_version"].as_u64().unwrap_or(1) < 2,
            terms: Vec::new(),
            term_at: 0,
            term_find: None,
            term_open: false,
            term_h: saved["terminal_height"].as_u64().map(|h| h.clamp(3, 500) as u16),
            term_quit_ok: false,
            tree_drop: None,
            tree_clip: None,
            tree_marks: Vec::new(),
            md_cache: HashMap::new(),
            md_views: HashMap::new(),
            patch_stamps: HashMap::new(),
            tree_anchor: None,
            tree_spring: None,
            pager: None,
            anim_due: None,
            file_job: None,
            mouse_mods: KeyModifiers::NONE,
            // Tests never reach the user's Trash.
            file_undo: Vec::new(),
            file_redo: Vec::new(),
            trash: if cfg!(test) { std::env::temp_dir().join(format!("termcode-test-trash-{}", std::process::id())) } else if cfg!(target_os = "macos") {
                std::env::var_os("HOME").map_or_else(std::env::temp_dir, |h| PathBuf::from(h).join(".Trash"))
            } else {
                crate::data_home().join("Trash")
            },
            prog: Default::default(),
            api: None,
            api_gate: crate::api::Gate::from_env(),
            space_ag: std::collections::HashMap::new(),
            code_side: Side::EXPLORER,
            exts: crate::ext::Exts::load(),
            tab: false,
            reroot: None,
            revealed: None,
            media: Default::default(),
            logs: Default::default(),
            gh: crate::github::GitHub::new(
                gh_here,
                saved["github_repo"].as_str().map(String::from),
                saved["github_split"].as_u64().map(|h| h.clamp(1, 500) as u16),
            ),
            outline_open: false,
            outline_w: saved["outline_width"].as_u64().map(|w| w.clamp(16, 500) as u16),
            outline_off: 0,
            outline_cur: None,
            outline_sel: None,
            outline_folded: Default::default(),
            layout_file,
            focus: Focus::Side,
            status: Vec::new(),
            marks: HashMap::new(),
            dirty_dirs: HashMap::new(),
            scm_files: Vec::new(),
            scm_folded: [false; 3],
            tree: Vec::new(),
            query: String::new(),
            query_all: false,
            query_back: 0,
            search_opts: MatchOpts::default(),
            hits: Vec::new(),
            search_closed: HashSet::new(),
            search: None,
            search_stop: Arc::new(AtomicBool::new(false)),
            live_rg: Arc::new(AtomicUsize::new(0)),
            queued_search: None,
            search_due: None,
            gen: 0,
            tx,
            rx,
            sel: [0; 4],
            off: [0; 4],
            docs: HashMap::new(),
            groups: vec![Group::default()],
            ag: 0,
            find: None,
            prompt: None,
            quick: None,
            files: Vec::new(),
            drag: Drag::None,
            grab: 0,
            prefix_armed: false,
            mini_auto: None,
            drop: None,
            last_click: None,
            tip: None,
            rename: None,
            clicks: 0,
            hover: None,
            pressed: None,
            pending_k: false,
            replaying: false,
            pending_ev: None,
            last_draw: None,
            refresh_due: None,
            status_again: false,
            status_since: None,
            activity_lit: false,
            poll_status: false,
            status_poll_due: None,
            status_took: Duration::ZERO,
            status_polled: false,
            status_seen: None,
            clip: String::new(),
            load_tx,
            load_rx,
            loading: HashMap::new(),
            load_gen: 0,
            diff_cancel: None,
            backup_dir: None,
            backed: HashMap::new(),
            backup_due: None,
            backup_first: None,
            // Outside herdr (in place in a plain terminal) the session is "local".
            backup_scope: std::env::var("HERDR_SOCKET_PATH").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "local".into()),
            // The pid too: panels run one after another in one pane never share a file.
            backup_instance: format!(
                "{}-{}",
                std::env::var("HERDR_PANE_ID").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "local".into()),
                std::process::id()
            ),
            msg: String::new(),
            quit: false,
            reload: false,
            upgrade: Upgrade::default(),
            ui: Hits::default(),
            settings: Settings::default(),
            settings_dlg: None,
            settings_file: None,
            settings_stamp: None,
            settings_err: None,
            settings_err_closed: None,
            installed: Settings::default().theme,
            toggles: ViewToggles {
                rainbow: true,
                guides: true,
                overview_ruler: true,
                minimap: true,
                rulers: true,
            },
            breadcrumbs_on: true,
            wrap_on: None,
            recent_cmds: saved["recent_commands"].as_array().map_or_else(Vec::new, |a| {
                a.iter().filter_map(|c| c.as_str().map(str::to_string)).take(MAX_RECENT).collect()
            }),
            peek: None,
            qdiff: HashMap::new(),
            qdiff_due: None,
            tree_parents: Default::default(),
            diff_minis: HashMap::new(),
            diff_syntax: HashMap::new(),
            nav: Default::default(),
            gitui: crate::scm::GitUi::new(&saved),
            lints: Default::default(),
            session: Default::default(),
        };
        a.backup_dir = a.layout_file.as_ref().and_then(|p| p.parent()).map(|d| d.join("backup"));
        // The first frame shows the real status: read it here, once, synchronously.
        a.refresh_files();
        if let Some(g) = a.git_root.clone() {
            // The index stat refresh is the writer's first job (slow on a big repo).
            let gw = g.clone();
            a.gitui.write("refresh the index", move || {
                crate::git::ops::refresh_index(&gw);
                crate::scm::Msg::Wrote(Ok(String::new()), false)
            });
            a.apply_status(a.gitui.logged(|| read_status(&g)));
        }
        a.tree = a.read_dir("", 0);
        let pending = a.pending_backups();
        if pending > 0 {
            a.msg = format!("{pending} file(s) have unsaved changes from a closed session; open one to restore");
        }
        a
    }

    /// Reload settings.json when it (or VS Code's, when followed) changed on disk.
    pub fn check_settings(&mut self) {
        if self.settings_dlg.is_some() { return; }
        let Some(path) = self.settings_file.clone() else { return };
        let mtime = |p: &Path| fs::metadata(p).ok().and_then(|m| Some((m.modified().ok()?, m.len())));
        let stamp = (mtime(&path), self.settings.follow_vscode.then(|| mtime(&settings::vscode_path())).flatten());
        if self.settings_stamp == Some(stamp) {
            return;
        }
        self.settings_stamp = Some(stamp);
        match settings::load(&path) {
            Ok(s) => {
                if self.settings_err.take().is_some() {
                    self.msg = "settings.json applied".into();
                }
                self.apply_settings(s);
            }
            Err(e) => {
                self.msg = format!("settings.json not applied: {e}");
                self.settings_err = Some(e);
            }
        }
    }

    pub fn apply_settings(&mut self, s: Settings) {
        theme::set_icons(s.icons.unwrap_or_else(theme::auto_icons));
        crate::colors::set(s.colors);
        // Tests run no checker unless one turns it on (`lint::Lints`).
        self.lints.on = s.error_checking && !cfg!(test);
        editor::set_tab(s.tab_size);
        if s.theme != self.installed {
            let colors = s.theme.json["colors"].as_object().cloned().unwrap_or_default();
            theme::install(theme::build_pal(&colors), theme::build_syntax(&s.theme.json, &s.theme.extra_rules));
            self.installed = s.theme.clone();
        }
        self.toggles.rainbow = s.rainbow.enabled;
        self.toggles.guides = s.guides;
        self.toggles.minimap = s.minimap.enabled;
        self.toggles.rulers = true;
        self.breadcrumbs_on = s.breadcrumbs;
        self.wrap_on = None;
        if !s.warnings.is_empty() {
            self.msg = format!("settings.json: {}", s.warnings.join("; "));
        }
        self.settings = s;
    }

    /// "Help: Report Issue": what a bug report needs about this setup, and nothing private
    /// (no paths, file or repository names).
    fn report_details(&self) -> String {
        #[cfg(target_os = "macos")]
        let (os, kernel) = {
            let out = |prog: &str, arg: &str| Command::new(prog).arg(arg).stdin(Stdio::null()).stderr(Stdio::null()).output().ok().filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
            (out("sw_vers", "-productVersion").map_or_else(|| "unknown".into(), |v| format!("macOS {v}")), format!("Darwin {}", out("uname", "-r").unwrap_or_default()))
        };
        #[cfg(not(target_os = "macos"))]
        let (os, kernel) = (
            fs::read_to_string("/etc/os-release").ok()
                .and_then(|t| t.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=").map(|v| v.trim_matches('"').to_string())))
                .unwrap_or_else(|| "unknown".into()),
            format!("Linux {}", fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default().trim()),
        );
        let env = |k: &str| std::env::var(k).unwrap_or_else(|_| "-".into());
        // "git 2.53.0": the first word of `--version` that starts with a digit.
        let tool = |prog: &str| {
            let v = Command::new(prog).arg("--version").stdin(Stdio::null()).stderr(Stdio::null()).output().ok().filter(|o| o.status.success())
                .and_then(|o| String::from_utf8_lossy(&o.stdout).split_whitespace().find(|w| w.starts_with(|c: char| c.is_ascii_digit())).map(str::to_string));
            format!("{prog} {}", v.as_deref().unwrap_or("not installed"))
        };
        let inside: Vec<&str> = [("HERDR_ENV", "herdr"), ("TMUX", "tmux"), ("SSH_CONNECTION", "ssh")]
            .into_iter().filter(|(k, _)| std::env::var_os(k).is_some()).map(|(_, n)| n).collect();
        let s = &self.settings;
        let error = if cfg!(test) { None } else { last_error(&crate::data_dir(true)) };
        let icons = match s.icons { Some(i) => format!("{i:?}"), None => format!("auto ({:?})", theme::icon_set()) };
        format!(
            "termcode {}\nOS: {os}, {kernel}, {}\nTerminal: TERM={} TERM_PROGRAM={} {}\nInside: {}\n\
             Settings: icons {icons}, colors {:?}, density {}, blocks {:?}, error checking {}\nTools: {}, {}, {}, {}\n{}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::ARCH,
            env("TERM"),
            env("TERM_PROGRAM"),
            env("TERM_PROGRAM_VERSION"),
            if inside.is_empty() { "a plain terminal".to_string() } else { inside.join(", ") },
            crate::colors::depth(),
            if s.compact { "compact" } else { "comfortable" },
            s.blocks,
            if s.error_checking { "on" } else { "off" },
            tool("git"),
            tool("rg"),
            tool("shellcheck"),
            tool("clang"),
            error.map_or(String::new(), |e| format!("Last error: {e}\n")),
        )
    }

    /// Why git is not running here, for a git command asked for anyway.
    pub fn no_git_msg(&self) -> String {
        if self.untrusted.is_some() {
            "Git is off until you trust this repository (see Source Control).".into()
        } else {
            "The folder currently open doesn't have a git repository.".into()
        }
    }

    /// Trust the repository git was kept off in, then reload so git starts with it.
    pub fn trust_repo(&mut self) {
        let Some((repo, risky)) = self.untrusted.clone() else { return };
        if let Err(e) = crate::git::trust::trust(&repo, &risky) {
            self.msg = format!("could not save the trust: {e}");
        } else if self.unsaved() > 0 {
            self.msg = "Trusted. Save your files, then F1 Developer: Reload Window to turn git on.".into();
        } else {
            (self.reload, self.quit) = (true, true);
        }
    }

    /// "Preferences: Open Settings (JSON)": the file, created from a commented template.
    fn open_settings(&mut self) {
        let Some(path) = self.settings_file.clone() else {
            self.msg = "no settings file in this session".into();
            return;
        };
        if let Err(e) = settings::create(&path) {
            self.msg = format!("{}: {e}", path.display());
            return;
        }
        self.open_file(self.ag, &path.to_string_lossy(), false);
        self.focus = Focus::Editor;
    }

    pub(crate) fn run_command(&mut self, c: Cmd) {
        let on_off = |b: bool| if b { "on" } else { "off" };
        match c {
            Cmd::ShowSide(side) => self.show_side(side, side == Side::SEARCH),
            Cmd::Prog(op) => crate::programmer::command(self, op),
            Cmd::Quit => self.request_quit(),
            Cmd::Find(replace) => self.open_find(replace),
            Cmd::Keys(code, mods) => {
                self.replaying = true;
                self.on_key(KeyEvent::new(code, mods));
                self.replaying = false;
            }
            Cmd::ReportIssue => {
                let text = self.report_details();
                let how = clipboard_set(&text);
                self.msg = format!("Report details copied ({how}): paste them at {}/issues/new/choose", crate::ISSUES);
                self.clip = text;
            }
            Cmd::Fold | Cmd::Unfold | Cmd::FoldAll | Cmd::UnfoldAll => self.fold_command(c, None),
            Cmd::OpenSettings => self.open_settings(),
            Cmd::SettingsPanel => crate::settings::dialog::open(self),
            Cmd::ToggleRainbow => {
                self.toggles.rainbow = !self.toggles.rainbow;
                self.msg = format!("indent rainbow {}", on_off(self.toggles.rainbow));
            }
            Cmd::ToggleRuler => {
                self.toggles.overview_ruler = !self.toggles.overview_ruler;
                self.msg = format!("minimap ruler {}", on_off(self.toggles.overview_ruler));
            }
            Cmd::ToggleGuides => {
                self.toggles.guides = !self.toggles.guides;
                self.msg = format!("indent guides {}", on_off(self.toggles.guides));
            }
            Cmd::ToggleSidebar => {
                self.side_visible = !self.side_visible;
                if !self.side_visible && self.focus == Focus::Side {
                    self.focus = Focus::Editor;
                }
                self.save_layout();
            }
            Cmd::ToggleTerminal => self.toggle_terminal(),
            Cmd::NewTerminal => self.new_terminal(),
            Cmd::KillTerminal => self.kill_terminal(self.term_at, true),
            Cmd::NextTerminal(next) => {
                let n = self.terms.len().max(1);
                self.switch_terminal((self.term_at + if next { 1 } else { n - 1 }) % n);
            }
            Cmd::TermFind => self.term_find_open(),
            Cmd::ToggleOutline => {
                self.outline_open = !self.outline_open;
                if !self.outline_open && self.focus == Focus::Outline {
                    self.focus = Focus::Editor;
                }
            }
            Cmd::FocusOutline => (self.outline_open, self.focus) = (true, Focus::Outline),
            Cmd::ToggleMinimap => {
                self.toggles.minimap = !self.toggles.minimap;
                self.msg = format!("minimap {}", on_off(self.toggles.minimap));
            }
            Cmd::ToggleRulers => {
                self.toggles.rulers = !self.toggles.rulers;
                self.msg = format!("rulers {}", on_off(self.toggles.rulers));
            }
            Cmd::NextChange => self.peek_step(1),
            Cmd::PrevChange => self.peek_step(-1),
            Cmd::QuickOpen => self.open_quick(),
            Cmd::Save => self.save_active(),
            Cmd::Nav(a) => crate::nav::goto::command(self, a),
            Cmd::Git(g) => crate::git::actions::run_cmd(self, g),
            Cmd::GotoLine => self.open_goto(":"),
            Cmd::GotoSymbol => self.open_goto("@"),
            Cmd::ToggleComment => self.toggle_comment(),
            Cmd::ToggleHex => self.toggle_hex(),
            Cmd::ToggleWrap => {
                let on = !self.active_tab_ref().is_some_and(|t| self.wraps(&t.key));
                self.wrap_on = Some(on);
                self.msg = format!("word wrap {}", on_off(on));
                self.reveal();
            }
            Cmd::ToggleBreadcrumbs => {
                self.breadcrumbs_on = !self.breadcrumbs_on;
                self.msg = format!("breadcrumbs {}", on_off(self.breadcrumbs_on));
            }
            Cmd::MdPreview(side) => self.md_preview(side),
            Cmd::ReloadWindow => {
                if self.unsaved() > 0 {
                    self.msg = "save the unsaved files first: a reload starts without undo history".into();
                } else {
                    (self.reload, self.quit) = (true, true);
                }
            }
            Cmd::Navigate(dir) => self.navigate(dir),
            Cmd::Split(down) => self.split(self.ag, down),
            Cmd::CloseTerminal if self.terms.len() > 1 => self.kill_terminal(self.term_at, true),
            Cmd::CloseTerminal => {
                if self.term_open {
                    self.hide_terminal();
                }
            }
            Cmd::RefreshSettings => {
                let path = crate::settings::path();
                match crate::settings::dialog::refresh(&path) {
                    Ok(backup) => {
                        self.settings_stamp = None;
                        self.check_settings();
                        self.open_settings();
                        self.msg = format!("settings.json rewritten, your values kept (the old one: {})", backup.display());
                    }
                    Err(e) => self.msg = format!("settings.json left as it was: {e}"),
                }
            }
            Cmd::ReloadSettings => {
                self.settings_stamp = None;
                self.check_settings();
                if self.settings_err.is_none() {
                    self.msg = "settings reloaded".into();
                }
            }
        }
    }

    /// View: Toggle Hexdump: the active file again, as a hexdump or as text.
    fn toggle_hex(&mut self) {
        use crate::media::As;
        let Some((hex, elf, media)) = self.editor().map(|(b, _)| (b.shows == editor::Shows::Hex, b.elf_file, b.path.as_deref().and_then(crate::media::kind))) else { return };
        // Back from the hexdump: to the picture, the pages or readelf's report; else text.
        self.show_as(match () {
            _ if !hex => As::Hex,
            _ if elf || media.is_some() => As::Main,
            _ => As::Text,
        });
    }

    /// How the active file shows now (the banner's lit button).
    pub(crate) fn shown_as(b: &Buffer) -> crate::media::As {
        use crate::media::As;
        use editor::Shows;
        match b.shows {
            Shows::Hex => As::Hex,
            Shows::Size => As::Size,
            Shows::Media(_) | Shows::Elf => As::Main,
            Shows::Text | Shows::Report | Shows::PdfText => As::Text,
        }
    }

    /// The active file again, shown `how`: as it is meant to be (a picture, a PDF's pages,
    /// readelf's report), as text (a PDF: pdftotext's), as a hexdump. The banner's
    /// buttons and View: Toggle Hexdump.
    pub(crate) fn show_as(&mut self, how: crate::media::As) {
        use crate::media::As;
        let Some((b, _)) = self.editor() else { return };
        let Some(path) = b.path.clone() else { return };
        if Self::shown_as(b) == how {
            return;
        }
        if b.dirty() {
            self.msg = "save it first: a hexdump cannot hold unsaved edits".into();
            return;
        }
        let pdf = crate::media::kind(&path) == Some(crate::media::Kind::Pdf);
        let new = match how {
            As::Hex => Buffer::open_as(&path, Some(true)),
            As::Text if pdf => Buffer::pdf_text(&path, crate::media::pdf_text(self, &path)),
            As::Text => Buffer::open_as(&path, Some(false)),
            As::Main => Buffer::open_as(&path, None),
            As::Size => match Buffer::elf_size(&path) {
                Some(b) => b,
                None => {
                    self.msg = "no size without readelf (sudo apt install binutils)".into();
                    return;
                }
            },
        };
        let Some((b, tab)) = self.editor() else {
            return;
        };
        *b = new;
        tab.view = View::default();
        self.msg = match how {
            As::Hex => "shown as a hexdump".into(),
            As::Text => "shown as text".into(),
            As::Main if b.shows == editor::Shows::Elf => "shown as readelf's report".into(),
            As::Size => "shown as where its bytes go".into(),
            As::Main => "shown as it is".into(),
        };
    }

    fn unsaved(&self) -> usize {
        self.docs.values().filter(|d| matches!(d, Doc::Text(b) if b.dirty())).count()
    }

    /// A newly installed binary at `installed` (None: the running one is current): once
    /// it holds still, reload into it when nothing would be lost (no unsaved file, no
    /// dialog or git write under way); else say so once and try again later.
    fn upgrade_tick(&mut self, installed: Option<PathBuf>) {
        let Some(path) = installed else {
            self.upgrade.seen = None;
            return;
        };
        let stamp = fs::metadata(&path).ok().filter(|m| m.is_file()).map(|m| (m.modified().ok(), m.len()));
        let still = stamp.is_some() && stamp == self.upgrade.seen;
        self.upgrade.seen = stamp;
        if !still {
            return;
        }
        let busy = self.prompt.is_some() || self.quick.is_some() || self.settings_dlg.is_some() || self.gitui.dlg.is_some()
            || self.rename.is_some() || !matches!(self.drag, Drag::None) || self.gitui.writes() > 0 || self.file_job.is_some();
        // The terminals' programs go on across it (`Term::hand_over`).
        if self.unsaved() == 0 && !busy {
            (self.reload, self.quit) = (true, true);
        } else if !std::mem::replace(&mut self.upgrade.told, true) {
            self.msg = "a new termcode is installed: it reloads once every file is saved".into();
        }
    }

    /// `editor.wordWrap` for document `key`: Alt+Z's choice, else the setting, else on for
    /// Markdown only (VS Code's `[markdown]` default). Files only, not diffs.
    pub fn wraps(&self, key: &str) -> bool {
        key.starts_with("file:") && self.wrap_on.or(self.settings.word_wrap).unwrap_or_else(|| crate::symbols::is_markdown(key))
    }

    fn active_tab_ref(&self) -> Option<&Tab> {
        let grp = self.groups.get(self.ag)?;
        grp.tabs.get(grp.active)
    }

    /// Ctrl+/: the language's line comment (or block pair) on the selected lines.
    fn toggle_comment(&mut self) {
        let Some((b, tab)) = self.editor() else { return };
        let path = b.path.as_deref().and_then(Path::to_str).unwrap_or("").to_string();
        let Some(marks) = editor::comment_marks(b.syntax_name(), &path) else {
            self.msg = format!("no comment syntax for {}", b.syntax_name());
            return;
        };
        if let Some(ro) = b.readonly.clone() {
            self.msg = format!("read-only: {ro}");
            return;
        }
        let before = b.version();
        b.toggle_comment(&mut tab.view, marks);
        if b.version() != before {
            tab.preview = false;
        }
        self.reveal();
        self.find_refresh();
    }

    /// Group `g`'s Markdown tab rendered (a patch's: as a diff, `rendered`) or as its source, in place; each
    /// look keeps its view (scroll, cursor) for coming back. The preview's buttons.
    pub(crate) fn md_show(&mut self, g: usize, rendered: bool) {
        let Some(key) = self.groups.get(g).and_then(|grp| grp.tabs.get(grp.active)).map(|t| t.key.clone()) else { return };
        let Some((rel, look)) = other_look(&key).map(|(r, l)| (r.to_string(), l)) else { return };
        let to = if rendered { format!("{look}{rel}") } else { self.file_doc(&rel) };
        match look {
            "patch:" if rendered => crate::patch::ensure(self, &to, &rel),
            "usage:" if rendered => crate::size::ensure(self, &to, &rel),
            _ => {}
        }
        let grp = &mut self.groups[g];
        if key == to {
            return;
        }
        // The other look open in this group already: go to it.
        if let Some(i) = grp.tabs.iter().position(|t| t.key == to) {
            grp.active = i;
        } else {
            let tab = &mut grp.tabs[grp.active];
            let view = self.md_views.remove(&to).unwrap_or_default();
            let old = std::mem::replace(&mut tab.view, view);
            tab.key = to;
            // A log look shown nowhere now: no longer read or watched.
            if !self.groups.iter().any(|g| g.tabs.iter().any(|t| t.key == key)) {
                self.logs.forget(&key);
            }
            self.md_views.insert(key, old);
        }
        self.find_refresh();
    }

    /// Markdown: Toggle Preview: the active Markdown tab rendered read-only (following its
    /// unsaved edits) or its source again, in place. To the side: the preview in the next
    /// group, the source staying.
    fn md_preview(&mut self, side: bool) {
        let Some(key) = self.active_tab_ref().map(|t| t.key.clone()) else { return };
        let Some((_, look)) = other_look(&key) else {
            self.msg = "Markdown preview: the active editor is not a Markdown file (or a patch)".into();
            return;
        };
        let source = key.starts_with("file:");
        if !side || !source || look == "patch:" {
            return self.md_show(self.ag, source);
        }
        let Some(rel) = key.strip_prefix("file:") else { return };
        let pk = format!("preview:{rel}");
        let from = self.ag;
        // To the side: the group right of it (the one beside it most), else its right half,
        // else here.
        let (f, sp) = (self.groups[from].frac, self.groups[from].space);
        let overlap = |o: &Frac| o.y1.min(f.y1) - o.y0.max(f.y0);
        let next = (0..self.groups.len()).filter(|&i| self.groups[i].space == sp && same(self.groups[i].frac.x0, f.x1) && overlap(&self.groups[i].frac) > 1e-9).max_by(|&a, &b| overlap(&self.groups[a].frac).total_cmp(&overlap(&self.groups[b].frac)));
        let g = match next {
            _ if !side => from,
            Some(n) => n,
            None if self.can_split(from, false) => self.new_group_beside(from, Zone::Right),
            None => from,
        };
        self.show_tab(g, pk, false);
        if side && g != from {
            self.ag = from; // to the side keeps the source focused, as VS Code does
        }
        self.focus = Focus::Editor;
    }

    fn fold_command(&mut self, cmd: Cmd, line: Option<usize>) {
        let Some((b, tab)) = self.editor() else {
            return;
        };
        let v = &mut tab.view;
        b.clamp_view(v);
        let line = line.unwrap_or(v.cursor.line);
        match cmd {
            Cmd::FoldAll => v.collapsed.extend(v.fold_ends.iter().enumerate().filter_map(|(i, end)| end.map(|_| i))),
            Cmd::UnfoldAll => v.collapsed.clear(),
            _ => {
                let start = (0..=line.min(v.fold_ends.len() - 1)).rev().find(|&i| {
                    v.fold_ends[i].is_some_and(|end| line <= end)
                        && (cmd != Cmd::Unfold || v.collapsed.contains(&i))
                });
                if let Some(start) = start {
                    if cmd == Cmd::Unfold { v.collapsed.remove(&start); }
                    else { v.collapsed.insert(start); }
                }
            }
        }
        v.rebuild_folds();
        if v.hidden(v.cursor.line) {
            v.cursor = Pos::new(v.line_of(v.row_of(v.cursor.line)), 0);
            v.anchor = None;
        }
        v.scroll = v.line_of(v.row_of(v.scroll));
        self.peek = None;
        self.reveal();
    }
}

/// Tests: drain until no git job or index write and no load is in flight. Run it
/// before removing a test repo: a job still running (the startup index refresh, a
/// stage) would create index.lock in a directory being deleted.
#[cfg(test)]
pub(crate) fn wait_idle(app: &mut App) {
    let end = Instant::now() + Duration::from_secs(20);
    while app.gitui.busy() || !app.loading.is_empty() {
        assert!(Instant::now() < end, "still busy after 20 s: {} git job(s), loads {:?}", app.gitui.writes(), app.loading.keys().collect::<Vec<_>>());
        app.drain();
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Tests: remove `dirs` once `app` is idle, as its background git jobs can still write in the repo.
#[cfg(test)]
pub(crate) fn cleanup(app: &mut App, dirs: &[&Path]) {
    wait_idle(app);
    for d in dirs {
        fs::remove_dir_all(d).unwrap();
    }
}

/// Tests: the folders earlier test runs left in the temp folder (`termcode-<name>-<pid>`,
/// their process gone) removed, once per run, at its first panel. A test that never removes
/// its own (or fails first) so leaves one run's worth at most.
#[cfg(test)]
fn sweep_test_dirs() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let Ok(dir) = std::fs::read_dir(std::env::temp_dir()) else { return };
        for e in dir.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(pid) = name.strip_prefix("termcode-").and_then(|n| n.rsplit_once('-')).and_then(|(_, p)| p.parse::<u32>().ok()) else { continue };
            if e.file_type().is_ok_and(|t| t.is_dir()) && pid != std::process::id() && !crate::api::process_alive(pid) {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    });
}

/// Tests: a dropped panel (one a test lets die) finishes its git jobs first, so
/// none outlives it into a later App or the test's cleanup. Production quits as
/// it always has (with Wait / Quit Anyway for queued writes).
#[cfg(test)]
impl Drop for App {
    fn drop(&mut self) {
        let end = Instant::now() + Duration::from_secs(20);
        while (self.gitui.busy() || !self.loading.is_empty()) && Instant::now() < end {
            self.drain();
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
