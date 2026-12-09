//! Problems, as VS Code's squiggles: shell scripts through `shellcheck`, C/C++ through
//! the compiler and flags `compile_commands.json` (or a built kernel's `.o.cmd` files)
//! give the file, else `clang` with guessed include paths; a compiler that is not
//! installed (a cross gcc) is stood in for by `clang --target`; Rust's syntax in-process
//! (syn). Each run checks the buffer's text (unsaved edits included) in the background,
//! one run at a time, after a typing pause: a reminder while typing, no language server.
//! Results stay on their lines while other lines are edited: a problem whose line text
//! changed hides until the next check.

use crate::editor::Buffer;
use crate::nav::{self, Lang};
use crate::panel::{App, Doc};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

mod c;
mod cargo;
use c::*;
use cargo::*;

/// Typing pause before a shell script is checked again.
const SHELL_PAUSE: Duration = Duration::from_millis(500);
/// Before a C/C++ file is (a compiler run, heavier), and a Rust file's syntax.
const C_PAUSE: Duration = Duration::from_millis(800);
const RUST_PAUSE: Duration = Duration::from_millis(400);
/// A run still going after this frees the slot for other files (a cold disk, a huge
/// file); its answer is still taken when it comes, and it is not started again.
const GIVE_UP: Duration = Duration::from_secs(30);
/// How far a problem looks for its line after lines above it were added or removed.
const DRIFT: usize = 200;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Sev {
    Info,
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Diag {
    pub line: usize,
    /// Byte range in the line; empty at a line's end.
    pub start: usize,
    pub end: usize,
    pub sev: Sev,
    pub msg: String,
    /// The line as checked, to find it again after edits elsewhere.
    text: String,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tool {
    Shell,
    C,
    Rust,
}

#[derive(Default, Debug, PartialEq)]
struct Found {
    diags: Vec<Diag>,
    /// Why some or all of the file went unchecked (no shellcheck, a header not found).
    hint: Option<String>,
}

struct Checked {
    ver: u64,
    diags: Vec<Diag>,
    /// Each problem's line in the current text (`placed_ver`), None while hidden.
    placed: Vec<Option<usize>>,
    placed_ver: u64,
}

struct Job {
    key: String,
    ver: u64,
    since: Instant,
    rx: Receiver<Found>,
}

pub struct Lints {
    /// Off in unit tests unless a test turns it on (no compiler runs behind them).
    pub on: bool,
    files: HashMap<String, Checked>,
    /// The version last seen per document and when it changed (the typing pause).
    seen: HashMap<String, (u64, Instant)>,
    job: Option<Job>,
    /// A run past GIVE_UP: its answer, when it comes.
    late: Option<Job>,
    due: Option<Instant>,
    told: HashSet<String>,
    /// Marks an API client put on a document's lines (`ui.decorate`), shown as problems.
    pub marks: HashMap<String, Vec<Diag>>,
    /// What `cargo check` found after a save (types, borrows), per document, placed as
    /// the others; the run going; workspaces to check again; each Rust document's saved
    /// version seen; workspaces checked this session.
    saved: HashMap<String, Checked>,
    cargo: Option<CargoRun>,
    cargo_due: Vec<PathBuf>,
    cargo_seen: HashMap<String, u64>,
    cargo_done: HashSet<PathBuf>,
    /// Rust workspaces asked about (true: `cargo check` on save), kept in the state folder.
    cargo_ok: Option<HashMap<String, bool>>,
}

impl Default for Lints {
    fn default() -> Self {
        Lints {
            on: !cfg!(test),
            files: HashMap::new(),
            seen: HashMap::new(),
            job: None,
            late: None,
            due: None,
            told: HashSet::new(),
            marks: HashMap::new(),
            saved: HashMap::new(),
            cargo: None,
            cargo_due: Vec::new(),
            cargo_seen: HashMap::new(),
            cargo_done: HashSet::new(),
            cargo_ok: None,
        }
    }
}

impl Diag {
    /// A mark of an API client's: bytes `start..end` of `line`, its severity and note.
    pub fn mark(line: usize, start: usize, end: usize, sev: Sev, msg: String) -> Diag {
        Diag { line, start, end, sev, msg, text: String::new() }
    }
}

impl Lints {
    pub fn busy(&self) -> bool {
        self.job.is_some() || self.cargo.is_some()
    }

    pub fn due(&self) -> Option<Instant> {
        self.due
    }

    /// The problems shown in `key`'s editor: (line, start, end, severity).
    pub fn shown(&self, key: &str) -> Vec<(usize, usize, usize, Sev)> {
        self.all(key).into_iter().map(|(l, s, e, sev, _)| (l, s, e, sev)).collect()
    }

    /// Every problem shown in `key`'s editor: (line, start, end, severity, message).
    pub fn all(&self, key: &str) -> Vec<(usize, usize, usize, Sev, &str)> {
        let checked = self.files.get(key).into_iter().chain(self.saved.get(key)).flat_map(|c| c.diags.iter().zip(&c.placed)).filter_map(|(d, l)| Some(((*l)?, d.start, d.end, d.sev, d.msg.as_str())));
        let marks = self.marks.get(key).into_iter().flatten().map(|d| (d.line, d.start, d.end, d.sev, d.msg.as_str()));
        checked.chain(marks).collect()
    }

    /// The problems covering byte `col` of `line`: where the worst starts, and every
    /// message, worst first.
    pub fn at(&self, key: &str, line: usize, col: usize) -> Option<(usize, Vec<(Sev, String)>)> {
        let covers = |d: &Diag| d.start <= col && col < d.end.max(d.start + 1);
        let mut hits: Vec<&Diag> = self.files.get(key).into_iter().chain(self.saved.get(key)).flat_map(|c| c.diags.iter().zip(&c.placed))
            .filter(|(d, l)| **l == Some(line) && covers(d))
            .map(|(d, _)| d)
            .chain(self.marks.get(key).into_iter().flatten().filter(|d| d.line == line && covers(d)))
            .collect();
        hits.sort_by_key(|d| std::cmp::Reverse(d.sev));
        let first = hits.first()?;
        Some((first.start, hits.iter().map(|d| (d.sev, d.msg.clone())).collect()))
    }
}

fn tool(key: &str, b: &Buffer) -> Option<Tool> {
    let path = key.strip_prefix("file:")?;
    if b.readonly.is_some() {
        return None;
    }
    match nav::lang_for(path) {
        Lang::C => Some(Tool::C),
        Lang::Rust => Some(Tool::Rust),
        Lang::Shell if !path.ends_with(".zsh") => Some(Tool::Shell),
        Lang::Other if Path::new(path).extension().is_none() => b.lines.first().and_then(|l| shebang(l)).map(|_| Tool::Shell),
        _ => None,
    }
}

/// The shell a `#!` line names, when shellcheck knows it.
fn shebang(l: &str) -> Option<&str> {
    let mut words = l.strip_prefix("#!")?.split_whitespace();
    let mut prog = words.next()?.rsplit('/').next()?;
    if prog == "env" {
        prog = words.find(|w| !w.starts_with('-'))?;
    }
    ["sh", "bash", "dash", "ksh"].contains(&prog).then_some(prog)
}

/// Collect a finished run, then start the next one a shown editor needs. True: redraw.
pub fn tick(app: &mut App) -> bool {
    if !app.lints.on {
        return false;
    }
    let mut changed = false;
    if let Some(late) = &app.lints.late {
        match late.rx.try_recv() {
            Ok(found) => {
                let late = app.lints.late.take().unwrap();
                app.lints.files.insert(late.key, Checked { ver: late.ver, diags: found.diags, placed: Vec::new(), placed_ver: u64::MAX });
                changed = true;
            }
            Err(TryRecvError::Disconnected) => app.lints.late = None,
            Err(TryRecvError::Empty) => {}
        }
    }
    if let Some(job) = &app.lints.job {
        match job.rx.try_recv() {
            Ok(found) => {
                let job = app.lints.job.take().unwrap();
                if let Some(h) = found.hint.as_ref().filter(|h| app.lints.told.insert(h.to_string())) {
                    app.msg = h.clone();
                }
                app.lints.files.insert(job.key, Checked { ver: job.ver, diags: found.diags, placed: Vec::new(), placed_ver: u64::MAX });
                changed = true;
            }
            Err(TryRecvError::Disconnected) => app.lints.job = None,
            Err(TryRecvError::Empty) if job.since.elapsed() > GIVE_UP => {
                app.lints.late = app.lints.job.take();
                let note = "Still checking for problems after 30 s (a slow disk?): they show when it ends";
                if app.lints.told.insert(note.to_string()) {
                    app.msg = note.to_string();
                }
            }
            Err(TryRecvError::Empty) => {}
        }
    }
    let docs = &app.docs;
    app.lints.files.retain(|k, _| docs.contains_key(k));
    app.lints.seen.retain(|k, _| docs.contains_key(k));
    // Problems follow their lines through edits elsewhere.
    app.lints.saved.retain(|k, _| docs.contains_key(k));
    for (key, c) in app.lints.files.iter_mut().chain(app.lints.saved.iter_mut()) {
        let Some(Doc::Text(b)) = app.docs.get(key) else { continue };
        if c.placed_ver != b.version() {
            c.placed = c.diags.iter().map(|d| place(d, &b.lines)).collect();
            c.placed_ver = b.version();
        }
    }
    app.lints.due = None;
    let shown: Vec<String> = app.groups.iter().filter_map(|g| g.tabs.get(g.active)).map(|t| t.key.clone()).collect();
    let now = Instant::now();
    for key in shown {
        let Some(Doc::Text(b)) = app.docs.get(&key) else { continue };
        let Some(tool) = tool(&key, b) else { continue };
        let ver = b.version();
        let running = |j: &Option<Job>| j.as_ref().is_some_and(|j| j.key == key && j.ver == ver);
        if app.lints.files.get(&key).is_some_and(|c| c.ver == ver) || running(&app.lints.job) || running(&app.lints.late) {
            continue;
        }
        // First sight (opened): at once. Then the typing pause, or for C/C++ the save.
        let seen = app.lints.seen.entry(key.clone()).or_insert((ver, now - SHELL_PAUSE));
        if seen.0 != ver {
            *seen = (ver, now);
        }
        let ready = seen.1 + match tool {
            Tool::Shell => SHELL_PAUSE,
            Tool::C => C_PAUSE,
            Tool::Rust => RUST_PAUSE,
        };
        if ready > now {
            app.lints.due = Some(app.lints.due.map_or(ready, |d| d.min(ready)));
            continue;
        }
        if app.lints.job.is_some() {
            continue;
        }
        let rel = &key["file:".len()..];
        let path = app.root.join(rel);
        let top = app.git_root.clone().unwrap_or_else(|| app.root.clone());
        let text = b.lines.join("\n") + "\n";
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(run(tool, &path, &top, &text));
        });
        app.lints.job = Some(Job { key, ver, since: now, rx });
    }
    changed |= cargo_tick(app);
    changed
}

/// Where `d`'s line is now: its own index if unchanged, else the nearest same line.
fn place(d: &Diag, lines: &[String]) -> Option<usize> {
    if lines.get(d.line) == Some(&d.text) {
        return Some(d.line);
    }
    (1..=DRIFT).find_map(|k| {
        [d.line.checked_sub(k), Some(d.line + k)].into_iter().flatten().find(|&l| lines.get(l) == Some(&d.text))
    })
}

fn run(tool: Tool, path: &Path, top: &Path, text: &str) -> Found {
    let dir = path.parent().unwrap_or(top).to_path_buf();
    let lines: Vec<&str> = text.lines().collect();
    match tool {
        Tool::Shell => {
            let mut args = vec!["-f".to_string(), "json1".into()];
            // From stdin shellcheck cannot see the name: give it the dialect the extension says.
            if let Some(ext) = path.extension().and_then(|e| e.to_str()).filter(|e| ["bash", "ksh", "dash"].contains(e)) {
                args.extend(["-s".into(), ext.into()]);
            }
            args.push("-".into());
            match exec("shellcheck", &args, &dir, text) {
                Ok((out, _)) => Found { diags: parse_shellcheck(&out, &lines), hint: None },
                Err(e) => Found { diags: Vec::new(), hint: Some(format!("Shell problems need shellcheck: {e}")) },
            }
        }
        Tool::C => check_c(path, &dir, top, text, &lines),
        Tool::Rust => rust_syntax(text, &lines),
    }
}

/// A Rust file's syntax errors (syn: the first it finds), as rustc would place them.
fn rust_syntax(text: &str, lines: &[&str]) -> Found {
    let Err(err) = syn::parse_file(text) else { return Found::default() };
    let byte = |line: &str, col: usize| line.char_indices().nth(col).map_or(line.len(), |(i, _)| i);
    let diags = err
        .into_iter()
        .map(|e| {
            let (a, z) = (e.span().start(), e.span().end());
            let line = a.line.saturating_sub(1).min(lines.len().saturating_sub(1));
            let l = lines.get(line).copied().unwrap_or("");
            let start = byte(l, a.column);
            let end = if z.line == a.line { byte(l, z.column) } else { l.len() };
            Diag { line, start, end: end.max(start + 1), sev: Sev::Error, msg: e.to_string(), text: l.to_string() }
        })
        .collect();
    Found { diags, hint: None }
}

/// Runs `prog args` in `dir` with `input` on stdin, at a low priority: (stdout, stderr).
fn exec(prog: &str, args: &[String], dir: &Path, input: &str) -> Result<(String, String), String> {
    let mut cmd = Command::new(prog);
    cmd.args(args).current_dir(dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    // SAFETY: nice(2) and setrlimit(2) are async-signal-safe. The limits keep a checker
    // fed a bottomless input (`-include /dev/zero`) from taking the machine with it.
    unsafe {
        cmd.pre_exec(|| {
            libc::nice(10);
            let cpu = libc::rlimit { rlim_cur: 30, rlim_max: 30 };
            let mem = libc::rlimit { rlim_cur: 4 << 30, rlim_max: 4 << 30 };
            libc::setrlimit(libc::RLIMIT_CPU, &cpu);
            libc::setrlimit(libc::RLIMIT_AS, &mem);
            Ok(())
        });
    }
    let mut child = cmd.spawn().map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { "not installed".into() } else { e.to_string() })?;
    let mut stdin = child.stdin.take().unwrap();
    let input = input.to_string();
    // A writer thread: a big file never deadlocks against a full stderr pipe.
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(input.as_bytes());
    });
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let _ = writer.join();
    Ok((String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned()))
}

fn diag(lines: &[&str], line: usize, start: usize, end: usize, sev: Sev, msg: String) -> Option<Diag> {
    let text = *lines.get(line)?;
    let fix = |b: usize| {
        let mut b = b.min(text.len());
        while !text.is_char_boundary(b) {
            b -= 1;
        }
        b
    };
    let (start, end) = (fix(start), fix(end));
    Some(Diag { line, start, end: end.max(start), sev, msg, text: text.to_string() })
}

/// Byte offset of 1-based character column `col` (shellcheck counts a tab as one).
fn char_byte(line: &str, col: usize) -> usize {
    line.char_indices().nth(col.saturating_sub(1)).map_or(line.len(), |(i, _)| i)
}

fn parse_shellcheck(json: &str, lines: &[&str]) -> Vec<Diag> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return Vec::new() };
    let num = |c: &serde_json::Value, k: &str| c[k].as_u64().unwrap_or(1) as usize;
    v["comments"].as_array().into_iter().flatten().filter_map(|c| {
        let line = num(c, "line").checked_sub(1)?;
        let text = lines.get(line)?;
        let start = char_byte(text, num(c, "column"));
        let end = if num(c, "endLine") - 1 == line { char_byte(text, num(c, "endColumn")) } else { text.len() };
        let sev = match c["level"].as_str() {
            Some("error") => Sev::Error,
            Some("warning") => Sev::Warning,
            _ => Sev::Info,
        };
        let msg = format!("{} shellcheck(SC{})", c["message"].as_str().unwrap_or(""), num(c, "code"));
        diag(lines, line, start, end, sev, msg)
    }).collect()
}

#[cfg(test)]
mod tests;
