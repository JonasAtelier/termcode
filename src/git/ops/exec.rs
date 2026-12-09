//! How ops runs git: each call in its mode (a read takes no optional locks; writes and network
//! calls run in their own session, network calls with timeouts), its stdout capped, git's
//! message as the error, logged for the Git Output view (`with_log`) and given up on when its
//! cancel switch is set (`with_cancel`). `rev` refuses a revision that would read as an option.

use super::*;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

/// Outputs with many records (history pages, big commits, refs).
const LIST_CAP: usize = 16 << 20;
const ERR_CAP: u64 = 64 << 10;

// ---------------------------------------------------------------- runner

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    /// Read-only: no optional locks, so a status refresh never fights the user's git.
    Read,
    /// Changes the index, refs or working tree.
    Write,
    /// Talks to a remote.
    Net,
}

pub(super) fn git(root: &Path, mode: Mode) -> Command {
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

pub(super) struct Out {
    pub(super) stdout: Vec<u8>,
    /// stdout reached the cap and the rest was dropped.
    pub(super) truncated: bool,
}

impl Out {
    pub(super) fn text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }
}

pub(super) fn call(
    root: &Path,
    mode: Mode,
    args: &[&str],
    input: Option<Vec<u8>>,
    cap: usize,
) -> Res<Out> {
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
pub(super) fn exec_detached(
    mut c: Command,
    args: &[&str],
    input: Option<Vec<u8>>,
    cap: usize,
) -> Res<Out> {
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

pub(super) fn read(root: &Path, args: &[&str]) -> Res<Out> {
    call(root, Mode::Read, args, None, CAP)
}

pub(super) fn list(root: &Path, args: &[&str]) -> Res<Out> {
    call(root, Mode::Read, args, None, LIST_CAP)
}

pub(super) fn write(root: &Path, args: &[&str]) -> Res<()> {
    call(root, Mode::Write, args, None, CAP).map(drop)
}

pub(super) fn net(root: &Path, args: &[&str]) -> Res<()> {
    call(root, Mode::Net, args, None, CAP).map(drop)
}

/// A revision or ref name from the UI; one starting with `-` would be read as an option.
pub(super) fn rev(r: &str) -> Res<&str> {
    if r.is_empty() || r.starts_with('-') {
        Err(format!("invalid revision {r:?}"))
    } else {
        Ok(r)
    }
}
