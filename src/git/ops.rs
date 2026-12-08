//! Git backend for the VS Code-style views: History pages (with `graph`),
//! commit details and hover, the status bar sync state, refs, stash, the
//! commit dialog, Undo Last Commit, remote and branch operations, hunk
//! staging, blame, merge conflicts and the file Timeline.
//!
//! Every call here:
//! - goes through `git::cmd()` (`git::write_cmd()` for writes), so pathspecs are
//!   literal (`*.c` is a file name);
//! - is argv only, with `--` before paths; a revision starting with `-` is refused;
//! - runs with `LC_ALL=C`, and parses `-z` or `\x1f`-separated output;
//! - caps stdout. Past the cap the pipe is closed and the child is reaped on a
//!   background thread. Nothing here ever sends a signal;
//! - can never open an editor or a terminal prompt. Read-only calls set
//!   `GIT_OPTIONAL_LOCKS=0`; network calls cannot stall forever (`Mode::Net`).
//!
//! All functions block, so call them off the UI thread. Errors are git's own
//! message (hint lines dropped), ready to show. Operations marked
//! **DESTRUCTIVE** need a confirmation in the UI first.

use crate::git;
use similar::{capture_diff_slices_deadline, Algorithm, DiffTag};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::ops::Range;
use std::os::fd::AsRawFd;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub type Res<T> = Result<T, String>;

/// History page size: VS Code shows 100 commits, then "View more".
pub const PAGE: usize = 100;
/// Largest file or blob kept, as in the editor.
const CAP: usize = 1 << 20;
/// Outputs with many records (history pages, big commits, refs).
const LIST_CAP: usize = 16 << 20;
const ERR_CAP: u64 = 64 << 10;
/// ssh for network calls when the user has not chosen one: no password or
/// host-key prompt, and a dead connection is dropped within about 30 s.
const SSH: &str = "ssh -o BatchMode=yes -o ConnectTimeout=15 -o ServerAliveInterval=15 -o ServerAliveCountMax=2";
/// One log record. `\x1e` starts it so `--name-status` fields can follow; the
/// raw message is last because it may contain anything but NUL.
const LOG_FORMAT: &str = "--format=%x1e%H%x1f%h%x1f%P%x1f%an%x1f%ae%x1f%at%x1f%ct%x1f%D%x1f%B";

// ---------------------------------------------------------------- runner

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Read-only: no optional locks, so a status refresh never fights the user's git.
    Read,
    /// Changes the index, refs or working tree.
    Write,
    /// Talks to a remote.
    Net,
}

fn git(root: &Path, mode: Mode) -> Command {
    // Reads (also on the UI thread) keep posix_spawn; writes and network calls, all on
    // the writer thread, get their own session: no tty prompt.
    let mut c = if mode == Mode::Read { git::cmd(root) } else { git::write_cmd(root) };
    // A user's color.ui=always or log.showSignature would garble parsed output.
    c.args(["-c", "color.ui=false", "-c", "log.showSignature=false"]);
    c.env("LC_ALL", "C").env("GIT_TERMINAL_PROMPT", "0").env("GIT_EDITOR", "true");
    match mode {
        Mode::Read => {
            c.env("GIT_OPTIONAL_LOCKS", "0");
        }
        Mode::Write => {}
        Mode::Net => {
            // HTTP gives up below 1 KB/s for 30 s.
            c.args(["-c", "http.lowSpeedLimit=1000", "-c", "http.lowSpeedTime=30"]);
            if !user_ssh(root) {
                c.env("GIT_SSH_COMMAND", SSH);
            }
        }
    }
    c
}

/// The user chose an ssh command (GIT_SSH_COMMAND, GIT_SSH or core.sshCommand): keep it.
fn user_ssh(root: &Path) -> bool {
    let set = |k| std::env::var_os(k).is_some_and(|v| !v.is_empty());
    set("GIT_SSH_COMMAND")
        || set("GIT_SSH")
        || read(root, &["config", "--get", "core.sshCommand"]).is_ok_and(|o| !o.text().trim().is_empty())
}

struct Out {
    stdout: Vec<u8>,
    /// stdout reached the cap and the rest was dropped.
    truncated: bool,
}

impl Out {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }
}

fn call(root: &Path, mode: Mode, args: &[&str], input: Option<Vec<u8>>, cap: usize) -> Res<Out> {
    let mut c = git(root, mode);
    c.args(args);
    if mode == Mode::Read {
        exec(c, args, input, cap)
    } else {
        exec_detached(c, args, input, cap)
    }
}

/// A write or network call: output in files (git::spawn_detached), so git survives this
/// process ending mid-call without SIGPIPE. Cancel stops waiting; git finishes (or hits
/// its timeouts) on its own and is reaped in the background.
fn exec_detached(mut c: Command, args: &[&str], input: Option<Vec<u8>>, cap: usize) -> Res<Out> {
    let start = Instant::now();
    let when = SystemTime::now().duration_since(UNIX_EPOCH).map_or((0, 0), |d| (d.as_secs() as i64, d.subsec_millis()));
    let entry = |code: Option<i32>, stderr: &[u8]| LogEntry {
        when,
        args: args.join(" "),
        code,
        ms: start.elapsed().as_millis(),
        stderr: String::from_utf8_lossy(stderr).lines().take(20).collect::<Vec<_>>().join("\n"),
    };
    let mut d = git::spawn_detached(&mut c, input).map_err(|e| format!("git: {e}"))?;
    let cancel = CANCEL.with(|c| c.borrow().clone());
    let status = loop {
        if cancel.as_ref().is_some_and(|f| f.load(Ordering::SeqCst)) {
            crate::nav::reap(d.child, None);
            log(entry(None, b"cancelled"));
            return Err("Cancelled".into());
        }
        match d.child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => {
                d.cap(cap as u64 + 1);
                thread::sleep(Duration::from_millis(20));
            }
            Err(e) => return Err(format!("git: {e}")),
        }
    };
    let (mut stdout, stderr) = d.read(cap as u64 + 1);
    let truncated = stdout.len() > cap;
    stdout.truncate(cap);
    log(entry(status.code(), &stderr));
    if status.success() {
        return Ok(Out { stdout, truncated });
    }
    Err(message(&stderr, &stdout))
}

/// One git call, for the Git Output view (VS Code's Git output channel).
#[derive(Clone, Debug)]
pub struct LogEntry {
    /// Unix seconds and milliseconds when it started.
    pub when: (i64, u32),
    /// The command after `git` and its global options.
    pub args: String,
    /// Exit code; None if it was abandoned (cancelled, or output past the cap).
    pub code: Option<i32>,
    pub ms: u128,
    pub stderr: String,
}

const LOG_MAX: usize = 2000;

/// One panel's Git Output: the git calls made under `with_log`, newest last,
/// and a generation that changes with every call. Clones share the log.
#[derive(Clone, Default)]
pub struct OutputLog(Arc<Mutex<(u64, VecDeque<LogEntry>)>>);

impl OutputLog {
    fn lock(&self) -> MutexGuard<'_, (u64, VecDeque<LogEntry>)> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn gen(&self) -> u64 {
        self.lock().0
    }

    pub fn entries(&self) -> Vec<LogEntry> {
        self.lock().1.iter().cloned().collect()
    }

    fn push(&self, e: LogEntry) {
        let mut l = self.lock();
        if l.1.len() >= LOG_MAX {
            l.1.pop_front();
        }
        l.1.push_back(e);
        l.0 += 1;
    }
}

thread_local! {
    /// Where this thread's git calls are logged (`with_log`); None: nowhere.
    static LOG: RefCell<Option<OutputLog>> = const { RefCell::new(None) };
    /// The cancel switch of the operation running on this thread (`with_cancel`).
    static CANCEL: RefCell<Option<Arc<AtomicBool>>> = const { RefCell::new(None) };
}

/// Log every git call `f` makes on this thread into `log` (the panel's Git Output).
pub fn with_log<T>(log: &OutputLog, f: impl FnOnce() -> T) -> T {
    let prev = LOG.replace(Some(log.clone()));
    let r = f();
    LOG.set(prev);
    r
}

fn log(e: LogEntry) {
    LOG.with(|l| {
        if let Some(l) = l.borrow().as_ref() {
            l.push(e);
        }
    });
}

/// Run `f` with `flag` as the cancel switch of every git call it makes on this
/// thread. Setting the flag closes the running call's pipes (git then fails its
/// next write) and makes the call return Err("Cancelled"); nothing is signalled.
pub fn with_cancel<T>(flag: Arc<AtomicBool>, f: impl FnOnce() -> T) -> T {
    let prev = CANCEL.replace(Some(flag));
    let r = f();
    CANCEL.set(prev);
    r
}

/// Run `c` with `input` on stdin; Ok(stdout up to `cap`) or Err(git's message).
/// Both pipes are polled, so a cancel is seen within 100 ms even while git is silent.
fn exec(mut c: Command, args: &[&str], input: Option<Vec<u8>>, cap: usize) -> Res<Out> {
    let start = Instant::now();
    let when = SystemTime::now().duration_since(UNIX_EPOCH).map_or((0, 0), |d| (d.as_secs() as i64, d.subsec_millis()));
    let entry = |code: Option<i32>, stderr: &[u8]| LogEntry {
        when,
        args: args.join(" "),
        code,
        ms: start.elapsed().as_millis(),
        stderr: String::from_utf8_lossy(stderr).lines().take(20).collect::<Vec<_>>().join("\n"),
    };
    c.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn().map_err(|e| format!("git: {e}"))?;
    if let (Some(mut w), Some(data)) = (child.stdin.take(), input) {
        // Its own thread: git may write output before it has read all its input.
        thread::spawn(move || {
            let _ = w.write_all(&data);
        });
    }
    let cancel = CANCEL.with(|c| c.borrow().clone());
    let (mut out, mut err) = (child.stdout.take(), child.stderr.take());
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let mut buf = vec![0u8; 64 << 10];
    let (mut truncated, mut cancelled) = (false, false);
    while out.is_some() || err.is_some() {
        if cancel.as_ref().is_some_and(|f| f.load(Ordering::SeqCst)) {
            cancelled = true;
            break;
        }
        let fds: Vec<i32> = [out.as_ref().map(|o| o.as_raw_fd()), err.as_ref().map(|e| e.as_raw_fd())].into_iter().flatten().collect();
        let mut polls: Vec<libc::pollfd> = fds.iter().map(|&fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 }).collect();
        // SAFETY: every fd belongs to a pipe end owned by `out` / `err` above.
        let n = unsafe { libc::poll(polls.as_mut_ptr(), polls.len() as libc::nfds_t, 100) };
        if n < 0 && io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            break;
        }
        for p in polls.iter().filter(|p| p.revents != 0) {
            let is_out = out.as_ref().is_some_and(|o| o.as_raw_fd() == p.fd);
            let got = if is_out { out.as_mut().map(|o| o.read(&mut buf)) } else { err.as_mut().map(|e| e.read(&mut buf)) };
            match got {
                Some(Ok(0)) | Some(Err(_)) | None => {
                    if is_out {
                        out = None;
                    } else {
                        err = None;
                    }
                }
                Some(Ok(k)) if is_out => {
                    stdout.extend_from_slice(&buf[..k]);
                    if stdout.len() > cap {
                        stdout.truncate(cap);
                        truncated = true;
                    }
                }
                // Past ERR_CAP stderr is read and dropped, so a chatty git never blocks.
                Some(Ok(k)) => stderr.extend_from_slice(&buf[..k.min((ERR_CAP as usize).saturating_sub(stderr.len()))]),
            }
        }
        if truncated {
            break;
        }
    }
    if truncated || cancelled {
        // Our pipe ends close here, so git fails its next write (EPIPE) and exits; reap it elsewhere.
        drop((out, err));
        crate::nav::reap(child, None);
        log(entry(None, if cancelled { b"cancelled" } else { b"output past the cap: abandoned" }));
        return if cancelled { Err("Cancelled".into()) } else { Ok(Out { stdout, truncated: true }) };
    }
    let status = child.wait().map_err(|e| format!("git: {e}"))?;
    log(entry(status.code(), &stderr));
    if status.success() {
        return Ok(Out { stdout, truncated: false });
    }
    Err(message(&stderr, &stdout))
}

/// git's error text for the UI: stderr, then stdout (where `commit` and
/// `merge` put "nothing to commit" and "CONFLICT"), without hint lines.
fn message(stderr: &[u8], stdout: &[u8]) -> String {
    let (e, o) = (String::from_utf8_lossy(stderr), String::from_utf8_lossy(stdout));
    let lines: Vec<&str> = e
        .lines()
        .chain(o.lines())
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty() && !l.starts_with("hint:"))
        .take(10)
        .collect();
    if lines.is_empty() {
        "git failed".into()
    } else {
        lines.join("\n")
    }
}

fn read(root: &Path, args: &[&str]) -> Res<Out> {
    call(root, Mode::Read, args, None, CAP)
}

fn list(root: &Path, args: &[&str]) -> Res<Out> {
    call(root, Mode::Read, args, None, LIST_CAP)
}

fn write(root: &Path, args: &[&str]) -> Res<()> {
    call(root, Mode::Write, args, None, CAP).map(drop)
}

fn net(root: &Path, args: &[&str]) -> Res<()> {
    call(root, Mode::Net, args, None, CAP).map(drop)
}

/// A revision or ref name from the UI; one starting with `-` would be read as an option.
fn rev(r: &str) -> Res<&str> {
    if r.is_empty() || r.starts_with('-') {
        Err(format!("invalid revision {r:?}"))
    } else {
        Ok(r)
    }
}

// ---------------------------------------------------------------- history

/// A `%D` decoration, as VS Code's graph labels it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RefLabel {
    /// `HEAD -> branch`: the checked-out branch.
    Current(String),
    /// A detached HEAD points here.
    Head,
    Branch(String),
    /// For example "origin/main". `origin/HEAD` is left out, as in VS Code.
    Remote(String),
    Tag(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Commit {
    pub hash: String,
    pub short: String,
    /// First parent first; empty for a root commit.
    pub parents: Vec<String>,
    pub author_name: String,
    pub author_email: String,
    /// Unix seconds.
    pub author_time: i64,
    pub commit_time: i64,
    /// First line of the message.
    pub subject: String,
    /// The rest of the message, without the blank line after the subject.
    pub body: String,
    pub refs: Vec<RefLabel>,
}

/// One page of a paged list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page<T> {
    pub items: Vec<T>,
    /// More follow: show "View more" and ask for `skip + items.len()` next.
    pub more: bool,
}

fn parse_refs(d: &str) -> Vec<RefLabel> {
    d.split(", ")
        .filter_map(|r| {
            if let Some(b) = r.strip_prefix("HEAD -> refs/heads/") {
                Some(RefLabel::Current(b.into()))
            } else if r == "HEAD" {
                Some(RefLabel::Head)
            } else if let Some(t) = r.strip_prefix("tag: refs/tags/") {
                Some(RefLabel::Tag(t.into()))
            } else if let Some(b) = r.strip_prefix("refs/heads/") {
                Some(RefLabel::Branch(b.into()))
            } else {
                r.strip_prefix("refs/remotes/").filter(|b| !b.ends_with("/HEAD")).map(|b| RefLabel::Remote(b.into()))
            }
        })
        .collect()
}

fn parse_commit(rec: &str) -> Option<Commit> {
    let f: Vec<&str> = rec.splitn(9, '\x1f').collect();
    let [hash, short, parents, name, email, at, ct, refs, msg] = f[..] else { return None };
    let (subject, body) = msg.trim_end().split_once('\n').unwrap_or((msg.trim_end(), ""));
    Some(Commit {
        hash: hash.into(),
        short: short.into(),
        parents: parents.split_whitespace().map(String::from).collect(),
        author_name: name.into(),
        author_email: email.into(),
        author_time: at.parse().unwrap_or(0),
        commit_time: ct.parse().unwrap_or(0),
        subject: subject.trim_end().into(),
        body: body.trim_start_matches(['\r', '\n']).into(),
        refs: parse_refs(refs),
    })
}

/// Parse `git log -z LOG_FORMAT [--name-status]`: each commit with the first
/// (status, path) of its name-status. A truncated read loses its last record.
fn parse_log(out: &Out) -> Vec<(Commit, Option<(char, String)>)> {
    let mut v: Vec<(Commit, Option<(char, String)>)> = Vec::new();
    let mut fields = out.stdout.split(|&b| b == 0).map(String::from_utf8_lossy);
    while let Some(f) = fields.next() {
        if let Some(rec) = f.strip_prefix('\x1e') {
            v.extend(parse_commit(rec).map(|c| (c, None)));
        } else if let Some(st) = f.trim_start_matches('\n').chars().next() {
            let mut path = fields.next();
            if matches!(st, 'R' | 'C') {
                path = fields.next();
            }
            if let (Some(last), Some(p)) = (v.last_mut(), path) {
                last.1.get_or_insert((st, p.into_owned()));
            }
        }
    }
    if out.truncated {
        v.pop();
    }
    v
}

/// One page of HEAD's history in `--topo-order`, newest first:
/// `log_page(repo, 0, PAGE)`, then `skip + items.len()` while `more`. Lay the
/// pages out with one `graph::Lanes`. An unborn branch has no history.
pub fn log_page(repo: &Path, skip: usize, limit: usize) -> Res<Page<Commit>> {
    let (s, n) = (format!("--skip={skip}"), format!("--max-count={}", limit + 1));
    let out = match list(repo, &["log", "-z", "--topo-order", "--decorate=full", LOG_FORMAT, &s, &n, "HEAD", "--"]) {
        Ok(o) => o,
        Err(_) if !git::has_head(repo) => return Ok(Page { items: Vec::new(), more: false }),
        Err(e) => return Err(e),
    };
    let mut items: Vec<Commit> = parse_log(&out).into_iter().map(|(c, _)| c).collect();
    let more = items.len() > limit || out.truncated;
    items.truncate(limit);
    Ok(Page { items, more })
}

/// Write git's commit-graph cache, with changed-path Bloom filters, when the repo has
/// none: `log --topo-order` then reads generation numbers instead of walking all of
/// history first (72k commits: 6 ms against 0.4-1.6 s), and file history skips trees.
/// The same file `git gc` writes; refs and objects stay untouched. At nice 19, in its
/// own session, so a long first write never competes with the user. Ok(false): one
/// already exists (a later commit only makes it partial, never wrong).
pub fn ensure_commit_graph(repo: &Path) -> Res<bool> {
    use std::os::unix::process::CommandExt;
    let paths = read(repo, &["rev-parse", "--git-path", "objects/info/commit-graph", "--git-path", "objects/info/commit-graphs/commit-graph-chain"])?;
    if paths.text().lines().any(|p| repo.join(p).exists()) {
        return Ok(false);
    }
    let args = ["commit-graph", "write", "--reachable", "--changed-paths"];
    let mut c = git(repo, Mode::Write);
    c.args(args);
    // SAFETY: nice is async-signal-safe; the closure touches nothing else.
    unsafe {
        c.pre_exec(|| {
            libc::nice(19);
            Ok(())
        });
    }
    exec_detached(c, &args, None, CAP).map(|_| true)
}

/// A Timeline entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileCommit {
    pub commit: Commit,
    /// The file's path in this commit; before a rename it is the old name.
    pub path: String,
    /// A M D R C T, or ' ' when git listed no change (a merge).
    pub status: char,
}

/// Timeline: the commits that touched `path`, following renames, newest first.
pub fn file_history(repo: &Path, path: &str, skip: usize, limit: usize) -> Res<Page<FileCommit>> {
    // No --skip: it skips the rename commit too, and then --follow never
    // switches to the old name. Read the skipped part and drop it here.
    // ponytail: page N re-reads pages 0..N; fine for a file's history.
    let n = format!("--max-count={}", skip + limit + 1);
    let args = ["log", "-z", "--follow", "--name-status", "--decorate=full", LOG_FORMAT, &n, "HEAD", "--", path];
    let out = match list(repo, &args) {
        Ok(o) => o,
        Err(_) if !git::has_head(repo) => return Ok(Page { items: Vec::new(), more: false }),
        Err(e) => return Err(e),
    };
    let mut last = path.to_string();
    let mut items: Vec<FileCommit> = parse_log(&out)
        .into_iter()
        .map(|(commit, f)| {
            let (status, p) = f.unwrap_or((' ', last.clone()));
            last.clone_from(&p);
            FileCommit { commit, path: p, status }
        })
        .collect();
    items.drain(..skip.min(items.len()));
    let more = items.len() > limit || out.truncated;
    items.truncate(limit);
    Ok(Page { items, more })
}

// ---------------------------------------------------------------- commit details

/// A file row in commit details.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChange {
    /// A M D R T (C only if git reports a copy).
    pub status: char,
    pub path: String,
    /// The source of a rename or copy.
    pub orig_path: Option<String>,
    /// Lines added and deleted; None for a binary file.
    pub additions: Option<u64>,
    pub deletions: Option<u64>,
}

fn parents(repo: &Path, r: &str) -> Res<Vec<String>> {
    let t = read(repo, &["rev-list", "--parents", "-n1", rev(r)?, "--"])?.text();
    let mut it = t.split_whitespace();
    it.next().ok_or("no such commit")?;
    Ok(it.map(String::from).collect())
}

/// The files `hash` changed against its first parent (VS Code shows a merge
/// that way too); a root commit lists every file as added.
pub fn commit_files(repo: &Path, hash: &str) -> Res<Vec<FileChange>> {
    let p = parents(repo, hash)?;
    diff_files(repo, hash, p.first().map(String::as_str))
}

fn diff_files(repo: &Path, hash: &str, parent: Option<&str>) -> Res<Vec<FileChange>> {
    let mut args = vec!["diff-tree", "-r", "-z", "-M", "--raw", "--numstat", "--no-commit-id"];
    match parent {
        Some(p) => args.extend([p, hash]),
        None => args.extend(["--root", hash]),
    }
    args.push("--");
    Ok(parse_raw_numstat(&list(repo, &args)?.stdout))
}

/// `diff-tree -z --raw --numstat`: all raw records (`:modes shas STATUS\0path\0`,
/// two paths for R/C), then numstat records in the same order
/// (`add\tdel\tpath\0`, or `add\tdel\t\0from\0to\0` for a rename).
fn parse_raw_numstat(out: &[u8]) -> Vec<FileChange> {
    let mut fields = out.split(|&b| b == 0).map(|f| String::from_utf8_lossy(f).into_owned()).peekable();
    let mut files = Vec::new();
    while let Some(head) = fields.next_if(|f| f.starts_with(':')) {
        let status = head.rsplit(' ').next().and_then(|s| s.chars().next()).unwrap_or('M');
        let a = fields.next().unwrap_or_default();
        let (path, orig_path) = if matches!(status, 'R' | 'C') { (fields.next().unwrap_or_default(), Some(a)) } else { (a, None) };
        files.push(FileChange { status, path, orig_path, additions: None, deletions: None });
    }
    for f in &mut files {
        let Some(n) = fields.next() else { break };
        let mut it = n.splitn(3, '\t');
        f.additions = it.next().and_then(|s| s.parse().ok());
        f.deletions = it.next().and_then(|s| s.parse().ok());
        if it.next() == Some("") {
            fields.next();
            fields.next();
        }
    }
    files
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Blob {
    pub bytes: Vec<u8>,
    /// A NUL in the first 8000 bytes (git's own test).
    pub binary: bool,
    /// Over 1 MB: only the first 1 MB is in `bytes`.
    pub truncated: bool,
}

impl Blob {
    fn new(bytes: Vec<u8>, truncated: bool) -> Blob {
        let binary = bytes[..bytes.len().min(8000)].contains(&0);
        Blob { bytes, binary, truncated }
    }
}

/// `path` as of `rev`. A path that does not exist there is an empty Blob; an
/// unknown `rev` is an error. For a commit's parent side use `commit_sides`.
pub fn file_at(repo: &Path, r: &str, path: &str) -> Res<Blob> {
    let t = read(repo, &["ls-tree", "-z", rev(r)?, "--", path])?.text();
    let Some((meta, _)) = t.split('\0').filter_map(|e| e.split_once('\t')).find(|(_, p)| *p == path) else {
        return Ok(Blob::default());
    };
    let f: Vec<&str> = meta.split(' ').collect();
    match f[..] {
        [_, "blob", sha] => {
            let o = read(repo, &["cat-file", "blob", sha])?;
            Ok(Blob::new(o.stdout, o.truncated))
        }
        [_, "commit", sha] => Ok(Blob::new(format!("Subproject commit {sha}\n").into_bytes(), false)),
        _ => Err(format!("{path} is not a file in {r}")),
    }
}

/// The two sides of a file opened from commit details: the first parent
/// (empty for a root commit or an added file) and the commit (empty for a
/// deleted file). A rename's left side is read from `orig_path`.
pub fn commit_sides(repo: &Path, hash: &str, f: &FileChange) -> Res<(Blob, Blob)> {
    let old = match parents(repo, hash)?.first() {
        Some(p) => file_at(repo, p, f.orig_path.as_deref().unwrap_or(&f.path))?,
        None => Blob::default(),
    };
    Ok((old, file_at(repo, hash, &f.path)?))
}

/// The commit hover card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hover {
    /// Author, dates, full message (subject + body) and refs.
    pub commit: Commit,
    pub files: usize,
    pub insertions: u64,
    pub deletions: u64,
}

pub fn commit_hover(repo: &Path, hash: &str) -> Res<Hover> {
    let out = read(repo, &["log", "-1", "-z", "--decorate=full", LOG_FORMAT, rev(hash)?, "--"])?;
    let commit = parse_log(&out).into_iter().next().ok_or("no such commit")?.0;
    let files = diff_files(repo, &commit.hash, commit.parents.first().map(String::as_str))?;
    Ok(Hover {
        files: files.len(),
        insertions: files.iter().filter_map(|f| f.additions).sum(),
        deletions: files.iter().filter_map(|f| f.deletions).sum(),
        commit,
    })
}

// ---------------------------------------------------------------- status bar, refs

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Head {
    Branch(String),
    /// Full hash.
    Detached(String),
    /// A branch with no commits yet.
    Unborn(String),
}

pub fn head(repo: &Path) -> Res<Head> {
    let line = |args: &[&str]| read(repo, args).ok().map(|o| o.text().trim_end().to_string());
    let short = |r: String| r.strip_prefix("refs/heads/").map(String::from).unwrap_or(r);
    match (line(&["symbolic-ref", "-q", "HEAD"]), line(&["rev-parse", "--verify", "-q", "HEAD"])) {
        (Some(r), Some(_)) => Ok(Head::Branch(short(r))),
        (Some(r), None) => Ok(Head::Unborn(short(r))),
        (None, Some(h)) => Ok(Head::Detached(h)),
        (None, None) => Err("not a git repository".into()),
    }
}

/// The status bar's branch item and sync button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncStatus {
    pub head: Head,
    /// For example "origin/main". None on a branch: the UI shows "Publish Branch".
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    /// A digest of HEAD's commit and every ref: it changes with a commit, checkout,
    /// branch, tag, fetch, push or stash, whoever ran it.
    pub refs: u64,
}

pub fn sync_status(repo: &Path) -> Res<SyncStatus> {
    let head = head(repo)?;
    let upstream = match head {
        Head::Branch(_) => read(repo, &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"])
            .ok()
            .map(|o| o.text().trim_end().to_string()),
        _ => None,
    };
    let (mut ahead, mut behind) = (0, 0);
    if upstream.is_some() {
        let t = read(repo, &["rev-list", "--left-right", "--count", "@{u}...HEAD", "--"])?.text();
        let mut n = t.split_whitespace().map(|s| s.parse().unwrap_or(0));
        behind = n.next().unwrap_or(0);
        ahead = n.next().unwrap_or(0);
    }
    // No refs yet (a new repository) fails: digest nothing.
    let refs = read(repo, &["show-ref", "--head"]).map_or(0, |o| {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        o.stdout.hash(&mut h);
        h.finish()
    });
    Ok(SyncStatus { head, upstream, ahead, behind, refs })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefKind {
    Branch,
    Remote,
    Tag,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefInfo {
    pub kind: RefKind,
    /// "main", "origin/main", "v1.0".
    pub name: String,
    /// The commit it points at (annotated tags are peeled).
    pub hash: String,
    /// A local branch's upstream, for example "origin/main".
    pub upstream: Option<String>,
    /// The checked-out branch.
    pub current: bool,
}

/// Local branches, remote branches and tags, each sorted by name.
pub fn refs(repo: &Path) -> Res<Vec<RefInfo>> {
    let fmt = "--format=%(refname)%1f%(objectname)%1f%(*objectname)%1f%(HEAD)%1f%(upstream:short)%1f%(symref)";
    let t = list(repo, &["for-each-ref", fmt, "refs/heads", "refs/remotes", "refs/tags"])?.text();
    Ok(t.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\x1f').collect();
            let [full, obj, peeled, head, up, symref] = f[..] else { return None };
            if !symref.is_empty() {
                return None; // origin/HEAD
            }
            let (kind, name) = if let Some(n) = full.strip_prefix("refs/heads/") {
                (RefKind::Branch, n)
            } else if let Some(n) = full.strip_prefix("refs/remotes/") {
                (RefKind::Remote, n)
            } else {
                (RefKind::Tag, full.strip_prefix("refs/tags/")?)
            };
            Some(RefInfo {
                kind,
                name: name.into(),
                hash: (if peeled.is_empty() { obj } else { peeled }).into(),
                upstream: (!up.is_empty()).then(|| up.into()),
                current: head == "*",
            })
        })
        .collect())
}

// ---------------------------------------------------------------- stash

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stash {
    /// N of `stash@{N}`, the argument to apply/pop/drop.
    pub index: usize,
    pub hash: String,
    pub time: i64,
    /// "On main: msg", or "WIP on main: abc1234 subject".
    pub message: String,
}

pub fn stash_list(repo: &Path) -> Res<Vec<Stash>> {
    let t = list(repo, &["stash", "list", "-z", "--format=%H%x1f%ct%x1f%gs"])?.text();
    Ok(t.split('\0')
        .filter(|r| !r.is_empty())
        .enumerate()
        .filter_map(|(index, r)| {
            let mut f = r.splitn(3, '\x1f');
            Some(Stash { index, hash: f.next()?.into(), time: f.next()?.parse().ok()?, message: f.next()?.into() })
        })
        .collect())
}

#[derive(Clone, Copy, Debug, Default)]
pub struct StashOpts {
    /// Stash untracked files too (`-u`).
    pub include_untracked: bool,
    /// Stash only what is staged (`--staged`).
    pub staged_only: bool,
}

/// Stash the changes. An empty `message` lets git write "WIP on <branch>: ...".
pub fn stash_push(repo: &Path, message: &str, o: StashOpts) -> Res<()> {
    let msg = format!("--message={message}");
    let mut args = vec!["stash", "push"];
    if o.include_untracked {
        args.push("--include-untracked");
    }
    if o.staged_only {
        args.push("--staged");
    }
    if !message.is_empty() {
        args.push(&msg);
    }
    // An explicit pathspec: without one, `stash -u` cleans untracked files with
    // `:/`, which --literal-pathspecs turns into a file name, so they would stay.
    args.extend(["--", "."]);
    if call(repo, Mode::Write, &args, None, CAP)?.text().contains("No local changes to save") {
        return Err("No local changes to stash".into());
    }
    Ok(())
}

pub fn stash_apply(repo: &Path, index: usize) -> Res<()> {
    write(repo, &["stash", "apply", "-q", &format!("stash@{{{index}}}")])
}

/// Apply, then drop unless the apply conflicted (git keeps the stash then).
pub fn stash_pop(repo: &Path, index: usize) -> Res<()> {
    write(repo, &["stash", "pop", "-q", &format!("stash@{{{index}}}")])
}

/// **DESTRUCTIVE**: the stash is gone.
pub fn stash_drop(repo: &Path, index: usize) -> Res<()> {
    write(repo, &["stash", "drop", "-q", &format!("stash@{{{index}}}")])
}

// ---------------------------------------------------------------- commit dialog

#[derive(Clone, Copy, Debug, Default)]
pub struct CommitOpts {
    /// Replace HEAD (`--amend`); prefill the dialog with `last_commit_message`.
    pub amend: bool,
    /// Add a `Signed-off-by:` trailer from user.name and user.email.
    pub signoff: bool,
    /// Commit every tracked change, staged or not (`-a`).
    pub all: bool,
}

/// Commit with `message`, passed on stdin (`-F -`) so no text is ever read
/// as an option. An empty message is refused, and so is a commit with nothing
/// staged ("Nothing staged to commit").
pub fn commit(repo: &Path, message: &str, o: CommitOpts) -> Res<()> {
    if message.trim().is_empty() {
        return Err("Empty commit message".into());
    }
    let mut args = vec!["commit", "-q", "-F", "-"];
    for (on, flag) in [(o.amend, "--amend"), (o.signoff, "--signoff"), (o.all, "--all")] {
        if on {
            args.push(flag);
        }
    }
    call(repo, Mode::Write, &args, Some(message.as_bytes().to_vec()), CAP).map(drop).map_err(|e| {
        let nothing = ["nothing to commit", "nothing added to commit", "no changes added to commit"];
        if nothing.iter().any(|s| e.contains(s)) {
            "Nothing staged to commit".into()
        } else {
            e
        }
    })
}

/// Write refreshed stat info into the index (status runs without optional locks,
/// so it never does). It takes index.lock: call it only right after a write op, in
/// the same job, where no other write runs. Failures are harmless and ignored.
pub fn refresh_index(repo: &Path) {
    let _ = write(repo, &["update-index", "-q", "--refresh"]);
}

/// git-gui's Sign Off line, from the committer identity (user.name / user.email).
pub fn signoff_trailer(repo: &Path) -> Res<String> {
    let id = read(repo, &["var", "GIT_COMMITTER_IDENT"])?.text();
    // "Name <email> 1700000000 +0800"
    let end = id.rfind('>').ok_or("no committer identity: set user.name and user.email")?;
    Ok(format!("Signed-off-by: {}", &id[..=end]))
}

pub fn last_commit_message(repo: &Path) -> Res<String> {
    Ok(read(repo, &["log", "-1", "--format=%B", "HEAD", "--"])?.text().trim_end().to_string())
}

/// Undo Last Commit: `reset --soft` to HEAD's first parent, so its changes
/// stay staged. Refuses the initial commit, and a merge unless `allow_merge`
/// (the other parents are dropped; confirm that in the UI).
pub fn undo_last_commit(repo: &Path, allow_merge: bool) -> Res<()> {
    let p = parents(repo, "HEAD")?;
    match p.len() {
        0 => Err("Can't undo the initial commit".into()),
        n if n > 1 && !allow_merge => Err("HEAD is a merge commit".into()),
        _ => write(repo, &["reset", "-q", "--soft", &p[0], "--"]),
    }
}

// ---------------------------------------------------------------- remotes

pub fn fetch(repo: &Path, prune: bool) -> Res<()> {
    net(repo, if prune { &["fetch", "--prune"][..] } else { &["fetch"] })
}

/// `git pull`: merges or rebases as the user's pull.rebase / pull.ff config says.
pub fn pull(repo: &Path) -> Res<()> {
    net(repo, &["pull"])
}

/// Push the current branch to its upstream, never forced: an explicit
/// `refs/heads/<b>:<upstream ref>` to the upstream's remote, so neither a `+`
/// refspec in `remote.*.push` nor push.default can widen or force it. Without
/// an upstream it refuses; the UI offers `publish` instead.
pub fn push(repo: &Path) -> Res<()> {
    let Head::Branch(b) = head(repo)? else { return Err("Not on a branch".into()) };
    let fmt = "--format=%(upstream:remotename)%1f%(upstream:remoteref)";
    let t = read(repo, &["for-each-ref", fmt, &format!("refs/heads/{b}")])?.text();
    let (remote, up) = t.trim_end().split_once('\x1f').unwrap_or(("", ""));
    if remote.is_empty() || up.is_empty() {
        return Err("The branch has no upstream branch; publish it first".into());
    }
    net(repo, &["push", "--", remote, &format!("refs/heads/{b}:{up}")])
}

/// The remote Publish Branch offers first: `origin`, else the only remote.
pub fn default_remote(repo: &Path) -> Option<String> {
    let t = read(repo, &["remote"]).ok()?.text();
    let all: Vec<&str> = t.lines().filter(|l| !l.is_empty()).collect();
    match all[..] {
        _ if all.contains(&"origin") => Some("origin".into()),
        [only] => Some(only.into()),
        _ => None,
    }
}

/// Publish Branch: `push -u <remote> <branch>`, only on the user's request.
pub fn publish(repo: &Path, remote: &str) -> Res<()> {
    let Head::Branch(b) = head(repo)? else { return Err("Not on a branch".into()) };
    net(repo, &["push", "-u", "--", rev(remote)?, &format!("refs/heads/{b}:refs/heads/{b}")])
}

/// Sync: pull, then push.
pub fn sync(repo: &Path) -> Res<()> {
    pull(repo)?;
    push(repo)
}

// ---------------------------------------------------------------- branches

/// Check out a local branch, a tag or a commit; a tag or commit gives a
/// detached HEAD, as in VS Code. git refuses if local changes would be lost.
pub fn checkout(repo: &Path, target: &str) -> Res<()> {
    write(repo, &["checkout", "-q", rev(target)?, "--"])
}

/// Check out a remote branch ("origin/x") as a new local branch tracking it.
pub fn checkout_remote(repo: &Path, remote_branch: &str) -> Res<()> {
    write(repo, &["checkout", "-q", "--track", rev(remote_branch)?, "--"])
}

/// Create `name` from HEAD or `from` and check it out (VS Code's Create Branch).
/// A name git accepts for a new branch (`check-ref-format --branch`); a
/// leading `-` is refused first, since git would read it as an option.
pub fn valid_branch_name(repo: &Path, name: &str) -> Res<()> {
    if name.is_empty() || name.starts_with('-') || read(repo, &["check-ref-format", "--branch", name]).is_err() {
        return Err(format!("'{name}' is not a valid branch name"));
    }
    Ok(())
}

pub fn create_branch(repo: &Path, name: &str, from: Option<&str>) -> Res<()> {
    let mut args = vec!["checkout", "-q", "-b", rev(name)?];
    if let Some(f) = from {
        args.push(rev(f)?);
    }
    args.push("--");
    write(repo, &args)
}

/// Delete a local branch. Without `force`, git refuses a branch that is not
/// merged. With `force` (`-D`) it is **DESTRUCTIVE**: its commits may be lost.
pub fn delete_branch(repo: &Path, name: &str, force: bool) -> Res<()> {
    write(repo, &["branch", if force { "-D" } else { "-d" }, "--", rev(name)?])
}

/// Merge `r` into the current branch. A conflict is an Err; then see `conflicts`.
pub fn merge(repo: &Path, r: &str) -> Res<()> {
    write(repo, &["merge", "--no-edit", "--", rev(r)?])
}

/// **DESTRUCTIVE**: rebase the current branch onto `onto`, rewriting its commits.
pub fn rebase(repo: &Path, onto: &str) -> Res<()> {
    write(repo, &["rebase", "--", rev(onto)?])
}

/// After the conflicts are resolved and staged.
pub fn rebase_continue(repo: &Path) -> Res<()> {
    write(repo, &["rebase", "--continue"])
}

/// **DESTRUCTIVE**: conflict resolutions made so far are lost.
pub fn rebase_abort(repo: &Path) -> Res<()> {
    write(repo, &["rebase", "--abort"])
}

/// **DESTRUCTIVE**: conflict resolutions made so far are lost.
pub fn merge_abort(repo: &Path) -> Res<()> {
    write(repo, &["merge", "--abort"])
}

// ---------------------------------------------------------------- hunks

/// One changed region, in 0-based lines. A line keeps its `\n` (and `\r`); a
/// last line without `\n` is still a line. To revert it in an editor buffer,
/// replace new lines `new_start..new_start + new_len` with old lines
/// `old_start..old_start + old_len`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub old_start: usize,
    pub old_len: usize,
    pub new_start: usize,
    pub new_len: usize,
}

fn split_lines(b: &[u8]) -> Vec<&[u8]> {
    b.split_inclusive(|&c| c == b'\n').collect()
}

/// The hunks between two versions, compared byte for byte.
pub fn hunks(old: &[u8], new: &[u8]) -> Vec<Hunk> {
    let (a, b) = (split_lines(old), split_lines(new));
    let ops = capture_diff_slices_deadline(Algorithm::Myers, &a, &b, Some(Instant::now() + Duration::from_secs(2)));
    let mut out: Vec<Hunk> = Vec::new();
    let mut open = false;
    for op in ops {
        let (tag, ra, rb) = op.as_tag_tuple();
        if tag == DiffTag::Equal {
            open = false;
            continue;
        }
        match out.last_mut() {
            Some(h) if open => {
                h.old_len = ra.end - h.old_start;
                h.new_len = rb.end - h.new_start;
            }
            _ => out.push(Hunk { old_start: ra.start, old_len: ra.len(), new_start: rb.start, new_len: rb.len() }),
        }
        open = true;
    }
    out
}

/// The two sides a hunk is staged between: the index blob and the working file
/// as git would stage it (clean filters, eol, ident applied). Compute the
/// peek's hunks from these (`hunks(&index, &work)`) so they match `stage_hunk`.
pub fn stage_sides(repo: &Path, path: &str) -> Res<(Vec<u8>, Vec<u8>)> {
    Ok((index_file(repo, path)?, worktree_file(repo, path)?))
}

/// Stage one hunk of `hunks(stage_sides)` for `path`. Fails if either side
/// changed since the hunks were computed.
pub fn stage_hunk(repo: &Path, path: &str, h: &Hunk) -> Res<()> {
    let (index, work) = stage_sides(repo, path)?;
    apply_hunk(repo, path, &index, &work, h)
}

/// Replace the hunk's lines in the index with the working file's. The context
/// comes from the index, the side being patched, so a nearby hunk never breaks
/// the patch.
fn apply_hunk(repo: &Path, path: &str, old: &[u8], new: &[u8], h: &Hunk) -> Res<()> {
    if !hunks(old, new).contains(h) {
        return Err("The file changed; refresh and try again".into());
    }
    let (o, n) = (h.old_start..h.old_start + h.old_len, h.new_start..h.new_start + h.new_len);
    let p = patch(path, old, o, new, n);
    call(repo, Mode::Write, &["apply", "--cached", "--whitespace=nowarn", "-"], Some(p), CAP).map(drop)
}

/// A one-hunk patch replacing `target[t]` with `src[s]`, with up to 3 lines of
/// context from `target`. Lines keep their bytes; the path is C-quoted.
fn patch(path: &str, target: &[u8], t: Range<usize>, src: &[u8], s: Range<usize>) -> Vec<u8> {
    const CTX: usize = 3;
    let (tl, sl) = (split_lines(target), split_lines(src));
    let (pre, post) = (t.start.saturating_sub(CTX), (t.end + CTX).min(tl.len()));
    let old_len = post - pre;
    let new_len = old_len - t.len() + s.len();
    // An empty side is numbered from the line before it: 0 for an empty file.
    let start = |len: usize| if len == 0 { pre } else { pre + 1 };
    let (a, b) = (quote(&format!("a/{path}")), quote(&format!("b/{path}")));
    let mut p = format!("diff --git {a} {b}\n--- {a}\n+++ {b}\n@@ -{},{old_len} +{},{new_len} @@\n", start(old_len), start(new_len))
        .into_bytes();
    for (sign, lines) in [(b' ', &tl[pre..t.start]), (b'-', &tl[t.clone()]), (b'+', &sl[s]), (b' ', &tl[t.end..post])] {
        for l in lines {
            p.push(sign);
            p.extend_from_slice(l);
            if !l.ends_with(b"\n") {
                p.extend_from_slice(b"\n\\ No newline at end of file\n");
            }
        }
    }
    p
}

/// git's C-style quoting, which `git apply` reads back for any file name.
fn quote(s: &str) -> String {
    let mut q = String::from("\"");
    for b in s.bytes() {
        match b {
            b'"' | b'\\' => {
                q.push('\\');
                q.push(b as char);
            }
            b'\t' => q.push_str("\\t"),
            b'\n' => q.push_str("\\n"),
            0x20..=0x7e => q.push(b as char),
            _ => q.push_str(&format!("\\{b:03o}")),
        }
    }
    q.push('"');
    q
}

fn text_only(b: Blob, path: &str) -> Res<Vec<u8>> {
    if b.binary || b.truncated {
        Err(format!("{path} is binary or over 1 MB; stage the whole file"))
    } else {
        Ok(b.bytes)
    }
}

/// The stage-0 index blob of a regular file.
fn index_file(repo: &Path, path: &str) -> Res<Vec<u8>> {
    let t = read(repo, &["ls-files", "-s", "-z", "--", path])?.text();
    let (meta, _) = t
        .split('\0')
        .filter_map(|e| e.split_once('\t'))
        .find(|(_, p)| *p == path)
        .ok_or_else(|| format!("{path} is not tracked; stage the whole file"))?;
    match meta.split(' ').collect::<Vec<_>>()[..] {
        ["100644" | "100755", sha, "0"] => {
            let o = read(repo, &["cat-file", "blob", sha])?;
            text_only(Blob::new(o.stdout, o.truncated), path)
        }
        [_, _, "0"] => Err(format!("{path} is not a regular file")),
        _ => Err(format!("{path} has conflicts")),
    }
}

fn worktree_file(repo: &Path, path: &str) -> Res<Vec<u8>> {
    let p = repo.join(path);
    // Regular files only: a FIFO would block, a symlink's index blob is its target.
    if !std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_file()) {
        return Err(format!("{path} is not a regular file"));
    }
    let mut buf = Vec::new();
    std::fs::File::open(&p).and_then(|f| f.take(CAP as u64 + 1).read_to_end(&mut buf)).map_err(|e| format!("{path}: {e}"))?;
    if buf.len() > CAP {
        return text_only(Blob::new(buf, true), path);
    }
    // As git would stage it: core.autocrlf, eol/text attributes, ident and clean
    // filters (LFS) apply. hash-object stores that blob; cat-file reads it back.
    let at = format!("--path={path}");
    let oid = call(repo, Mode::Write, &["hash-object", "-w", "--stdin", &at], Some(buf), CAP)?.text();
    let o = read(repo, &["cat-file", "blob", oid.trim()])?;
    text_only(Blob::new(o.stdout, o.truncated), path)
}

// ---------------------------------------------------------------- blame

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BlameLine {
    /// None: the line is not committed yet (VS Code: "You, not committed yet").
    pub hash: Option<String>,
    pub author: String,
    pub author_email: String,
    /// Unix seconds.
    pub author_time: i64,
    pub summary: String,
}

/// Blame 0-based `line` of the editor buffer `contents`, which may be unsaved.
pub fn blame_line(repo: &Path, path: &str, line: usize, contents: &[u8]) -> Res<BlameLine> {
    let l = format!("{0},{0}", line + 1);
    let args = ["blame", "--porcelain", "-L", &l, "--contents", "-", "--", path];
    let t = call(repo, Mode::Read, &args, Some(contents.to_vec()), CAP)?.text();
    let mut lines = t.lines();
    let hash = lines.next().and_then(|l| l.split(' ').next()).ok_or("no blame output")?;
    let mut b = BlameLine { hash: (!hash.bytes().all(|c| c == b'0')).then(|| hash.into()), ..Default::default() };
    for l in lines.take_while(|l| !l.starts_with('\t')) {
        let (k, v) = l.split_once(' ').unwrap_or((l, ""));
        match k {
            "author" => b.author = v.into(),
            "author-mail" => b.author_email = v.trim_matches(['<', '>']).into(),
            "author-time" => b.author_time = v.parse().unwrap_or(0),
            "summary" => b.summary = v.into(),
            _ => {}
        }
    }
    Ok(b)
}

// ---------------------------------------------------------------- conflicts

/// One `<<<<<<<` ... `>>>>>>>` block, in 0-based lines of the text.
/// Accept Current / Incoming / Both = replace lines `start..=end` with the
/// `current` lines, the `incoming` lines, or current then incoming.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictRegion {
    /// The `<<<<<<<` line.
    pub start: usize,
    /// The `>>>>>>>` line.
    pub end: usize,
    pub current: Range<usize>,
    /// The `|||||||` section of the diff3 / zdiff3 style.
    pub base: Option<Range<usize>>,
    pub incoming: Range<usize>,
    pub current_label: String,
    pub incoming_label: String,
}

/// Complete conflict blocks in `text`; a block left open or broken is skipped.
pub fn parse_conflict_markers(text: &str) -> Vec<ConflictRegion> {
    fn marker<'a>(line: &'a str, m: &str) -> Option<&'a str> {
        let rest = line.strip_prefix(m)?;
        if rest.is_empty() {
            Some("")
        } else {
            rest.strip_prefix(' ')
        }
    }
    let mut out = Vec::new();
    // The open block and its section: 0 current, 1 base, 2 incoming.
    let mut open: Option<(ConflictRegion, u8)> = None;
    for (i, l) in text.lines().enumerate() {
        if let Some(label) = marker(l, "<<<<<<<") {
            let r = i + 1..i + 1;
            let region = ConflictRegion {
                start: i,
                end: i,
                current: r.clone(),
                base: None,
                incoming: r,
                current_label: label.into(),
                incoming_label: String::new(),
            };
            open = Some((region, 0));
            continue;
        }
        let Some((r, section)) = open.as_mut() else { continue };
        let mut done = false;
        if *section < 2 && marker(l, "=======").is_some() {
            match r.base.as_mut() {
                Some(b) => b.end = i,
                None => r.current.end = i,
            }
            r.incoming = i + 1..i + 1;
            *section = 2;
        } else if *section == 0 && marker(l, "|||||||").is_some() {
            r.current.end = i;
            r.base = Some(i + 1..i + 1);
            *section = 1;
        } else if *section == 2 {
            if let Some(label) = marker(l, ">>>>>>>") {
                r.incoming.end = i;
                r.end = i;
                r.incoming_label = label.into();
                done = true;
            }
        }
        if done {
            out.extend(open.take().map(|o| o.0));
        }
    }
    out
}

#[cfg(test)]
#[path = "ops_tests.rs"]
mod tests;
