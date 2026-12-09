//! The event loop: the terminal set up and restored around it, input waited for, and one
//! `step` a turn (timers, background results, the frame, then one event).

use super::*;

/// Set for the process a reload execs: the session comes back whatever the settings say.
const RELOAD_ENV: &str = "TERMCODE_RELOADED";

/// Changes made outside the panel (an agent, a shell) show without a focus or view
/// switch: `git status` reruns this often, or ten times as long as it last took.
const STATUS_POLL: Duration = Duration::from_secs(2);

const STATUS_POLL_MAX: Duration = Duration::from_secs(30);

/// How often a running panel looks for a newly installed binary.
const UPGRADE_CHECK: Duration = Duration::from_secs(2);

/// Wheel and motion frames come at most this often (herdr itself renders every 16 ms).
pub(super) const FRAME: Duration = Duration::from_millis(16);

/// FocusGained waits this long, so focus flicker runs one refresh.
const FOCUS_DEBOUNCE: Duration = Duration::from_millis(150);

/// Events the loop batches before one frame: wheel ticks and plain pointer motion.
fn coalescable(ev: &Event) -> bool {
    matches!(ev, Event::Mouse(m) if matches!(m.kind, MouseEventKind::ScrollUp | MouseEventKind::ScrollDown | MouseEventKind::ScrollLeft | MouseEventKind::ScrollRight | MouseEventKind::Moved))
}

/// Set by SIGHUP/SIGTERM (herdr closing the pane sends HUP, then TERM, then KILL).
pub(super) static SIGNALED: AtomicBool = AtomicBool::new(false);

pub(super) extern "C" fn on_term(_: libc::c_int) {
    SIGNALED.store(true, Ordering::SeqCst);
}

/// The TUI on this process's terminal for `root`, first opening `req`
/// (`open:<path>:<line>:<col>`, see `request`). `tab`: the plugin's tab pane,
/// which also takes requests from `termcode --tab FILE`; in place it does not.
/// Every exit restores the terminal, so in place the shell gets it back.
pub fn run(root: PathBuf, key: PathBuf, req: Option<String>, tab: bool) -> Result<(), String> {
    // A termcode started in another's terminal is its own: its shells get its socket.
    std::env::remove_var(crate::api::ENV);
    let _ = replaced_exe(); // macOS: remember which binary this is, before any upgrade

    let state = crate::data_dir(true);
    let mut private: Vec<PathBuf> = vec![state.clone(), crate::data_dir(false)];
    private.extend(["backup", "drafts", "sessions", "terminals"].map(|d| state.join(d)));
    crate::private_dirs(&private)?;
    let mut app = App::new(root, Some(state.join("layout.json")));
    app.tab = tab;
    app.api = crate::api::start(&crate::api::dir());
    if let Some(s) = &app.api {
        crate::api::arm(s);
    }
    app.settings_file = Some(settings::path());
    if app.untrusted.is_some() {
        app.msg = "Git is off: this repository's own settings run programs (see Source Control).".into();
    }
    if take_crash(&state) {
        app.msg = "termcode hit an error last time. Please report it: F1 Help: Report Issue copies the details.".into();
    }
    // A first start leaves a settings.json to edit, every option listed at its default.
    let _ = settings::create(&settings::path());
    app.check_settings();
    // In place and in a tab alike: the same state dir, one session per root (`key`; a
    // tab from an older launcher may name its launch folder instead).
    app.session.file = Some(crate::session::path(&state, &key));
    // A reload brings the session back whatever the settings say, and is not a new launch:
    // its FILE:L was opened already.
    let mut reloaded = std::env::var_os(RELOAD_ENV).is_some();
    std::env::remove_var(RELOAD_ENV); // not for git and rg
    // A herdr-code (termcode's old name) reloading into termcode is a reload too, and its
    // session, saved just now, is in the old folder.
    if std::env::var_os("HERDR_CODE_RELOADED").is_some() {
        std::env::remove_var("HERDR_CODE_RELOADED");
        reloaded = true;
        if let Some(new) = &app.session.file {
            let _ = fs::copy(crate::session::path(&crate::old_data_dir(true), &key), new);
        }
    }
    let wanted = (app.settings.restore_session, app.settings.restore_view_state);
    if reloaded {
        app.session.from = app.session.file.as_deref().map(crate::session::reload_file).filter(|f| f.exists());
        (app.settings.restore_session, app.settings.restore_view_state) = (true, true);
    }
    crate::session::restore(&mut app);
    crate::session::clean_stale(&state);
    (app.settings.restore_session, app.settings.restore_view_state) = wanted;
    app.upgrade.watch = true;
    if let Ok(v) = std::env::var(RELOAD_TERMS_ENV) {
        std::env::remove_var(RELOAD_TERMS_ENV); // not for the shells started later
        let dir = crate::data_dir(true).join("terminals");
        let mut parts = v.splitn(3, '|');
        let shown = parts.next();
        let open = matches!(shown, Some("1" | "2"));
        let at = parts.next().and_then(|a| a.parse().ok()).unwrap_or(0usize);
        app.terms = parts.next().unwrap_or("").split(';').filter_map(|s| crate::term::Term::adopt(s, &dir)).collect();
        app.term_at = at.min(app.terms.len().saturating_sub(1));
        app.term_open = open && !app.terms.is_empty();
        app.reap_strays();
        if app.term_open && shown == Some("2") {
            app.focus = Focus::Term;
        }
    } else if std::env::var_os(RELOAD_TERM_ENV).is_some() {
        // From a termcode before 0.3: new shells, as many.
        let n = std::env::var(RELOAD_TERM_ENV).ok().and_then(|n| n.parse().ok()).unwrap_or(1usize);
        std::env::remove_var(RELOAD_TERM_ENV); // not for the new shells
        let focus = app.focus;
        for _ in 0..n.clamp(1, 16) {
            app.new_terminal();
        }
        app.focus = focus;
    }
    app.poll_status = true;
    if reloaded {
        app.msg = "reloaded".into();
    }
    // `termcode FILE:L` opens on top of the restored tabs.
    if let Some(req) = req.filter(|_| !reloaded) {
        app.request(&req);
    }
    // herdr closes a pane with HUP, then TERM, then KILL 500 ms later: catch the
    // first two so unsaved edits are flushed to the backup directory in time.
    for sig in [libc::SIGHUP, libc::SIGTERM] {
        // SAFETY: the handler only stores to an atomic.
        unsafe {
            libc::signal(sig, on_term as extern "C" fn(libc::c_int) as libc::sighandler_t);
        }
    }
    setup().map_err(|e| e.to_string())?;
    // Written once the terminal is raw, so a request never lands in cooked mode.
    let token_file = match (std::env::var("HERDR_SOCKET_PATH"), std::env::var("HERDR_PANE_ID")) {
        (Ok(socket), Ok(pane)) if tab => Some(crate::token_path(&socket, &pane)),
        _ => None,
    };
    app.token = token_file.as_deref().and_then(|p| write_token(p).ok());
    // Only the event loop's own panic leaves the terminal (then the default hook prints it
    // on the shell's screen). A job thread's panic is logged; its Reply guard or closed
    // channel shows the failure, and the UI goes on: restoring would close the gate.
    let main = std::thread::current().id();
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let name = std::thread::current().name().unwrap_or("job").to_string();
        log_panic(&crate::data_dir(true), &format!("thread '{name}' {info}"));
        if panic_restores(main) {
            restore();
            hook(info);
            // Not eprintln!: with the terminal gone that panics inside this hook (an abort).
            let _ = writeln!(
                io::stderr(),
                "\ntermcode crashed. Unsaved files are kept and offered back when you open them again.\n\
                 Please report it: {}/issues/new/choose (F1 Help: Report Issue in termcode copies the details).",
                crate::ISSUES
            );
        } else {
            JOB_PANICKED.store(true, Ordering::SeqCst);
        }
    }));
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // One write per frame (ratatui flushes the backend after each draw): herdr then
        // gets whole frames, not ~14 line-buffered pieces.
        let out = io::BufWriter::with_capacity(1 << 16, Gate { w: io::stdout(), off: &RESTORED });
        Terminal::new(CrosstermBackend::new(out)).and_then(|mut t| {
            let r = app.event_loop(&mut t);
            // ratatui's drop shows the cursor and, failing (the terminal gone: its window
            // closed, its tmux session killed), eprintln!s that, which panics with no
            // stderr either. Shown here; failing, its drop is skipped (restore() resets).
            if t.show_cursor().is_err() {
                std::mem::forget(t);
            }
            r
        })
    }));
    // Keys typed into the terminal as it switched or reloaded, read already: to its shell,
    // not lost with this process (the next command typed right after `termcode FOLDER`).
    if app.reload && app.focus == Focus::Term && matches!(res, Ok(Ok(()))) {
        while matches!(event::poll(Duration::ZERO), Ok(true)) {
            match event::read() {
                Ok(Event::Key(k)) if k.kind != KeyEventKind::Release => app.term_key(k),
                Ok(Event::Paste(text)) => app.paste_text(&text),
                Ok(_) => {}
                Err(_) => break,
            }
        }
    }
    // The terminal first: saving backups and the session never holds the shell back.
    restore();
    finish(&mut app);
    // Extensions told to end, and gone, before this process quits or becomes another.
    crate::ext::shutdown(&mut app);
    leave(&mut app, token_file, SIGNALED.load(Ordering::SeqCst) || res.is_err());
    // A reload: this process becomes the installed binary, same arguments, same pane.
    if app.reload && matches!(res, Ok(Ok(()))) && !SIGNALED.load(Ordering::SeqCst) {
        // The shells go on running: their PTYs cross the exec, their screens a file each.
        if !app.terms.is_empty() {
            let dir = crate::data_dir(true).join("terminals");
            let _ = std::os::unix::fs::DirBuilderExt::mode(fs::DirBuilder::new().recursive(true), 0o700).create(&dir);
            let specs: Vec<String> = app.terms.iter_mut().filter_map(|t| t.hand_over(&dir).ok()).collect();
            // 1: the panel showed; 2: and the terminal had the keys (`termcode FOLDER` typed there).
            let shown = if app.term_open && app.focus == Focus::Term { 2 } else { u8::from(app.term_open) };
            std::env::set_var(RELOAD_TERMS_ENV, format!("{shown}|{}|{}", app.term_at, specs.join(";")));
        }
        // A switch to another folder: termcode as launched there (its own session), not a
        // reload of this one.
        let reroot = app.reroot.take();
        let own = if reroot.is_none() { crate::session::save_for_reload(&app) } else { None };
        let e = reexec(reroot);
        if let Some(f) = own {
            let _ = fs::remove_file(f);
        }
        return Err(format!("reload failed: {e}"));
    }
    // Quitting just ends this process: herdr then closes the tab. Nothing here
    // signals or closes anything else.
    crate::api::remove();
    match res {
        Err(panic) => std::panic::resume_unwind(panic),
        Ok(r) => r.map_err(|e| e.to_string()),
    }
}

/// Exec the installed binary (the path the running one was started from) with this
/// process's arguments (a switch: `--new FOLDER`, as a launch there); returns only when
/// that fails.
fn reexec(reroot: Option<String>) -> io::Error {
    use std::os::unix::process::CommandExt;
    #[cfg(target_os = "macos")]
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => return e,
    };
    #[cfg(not(target_os = "macos"))]
    let exe = match fs::read_link("/proc/self/exe") {
        Ok(l) => replaced(&l).unwrap_or(l),
        Err(e) => return e,
    };
    let mut args = std::env::args_os();
    let arg0 = args.next().unwrap_or_else(|| exe.clone().into_os_string());
    if let Some(arg) = reroot {
        return Command::new(&exe).arg0(arg0).args(["--new".into(), arg]).exec();
    }
    Command::new(&exe).arg0(arg0).args(args).env(RELOAD_ENV, "1").exec()
}

/// Set across a reload by a termcode before 0.3 when its terminal showed: it opens again
/// (new shells).
const RELOAD_TERM_ENV: &str = "TERMCODE_RELOAD_TERMINAL";

/// Set across a reload: whether the panel showed, the one shown, and each terminal kept
/// ("fd,pid,rows,cols;…", see `Term::hand_over`).
const RELOAD_TERMS_ENV: &str = "TERMCODE_RELOAD_TERMINALS";

/// Every exit path (quit, HUP/TERM, an error, a panic) leaves the unsaved edits
/// and the session on disk.
pub(super) fn finish(app: &mut App) {
    app.sync_backups();
    crate::session::save_guarded(app);
}

/// The exit once the terminal is restored. Git writes still queued or running finish
/// before the process ends (after HUP/TERM or a panic, `hurry`: 2 s at most), everything
/// else done first: Ctrl+C in that wait ends the process (SIGINT is not caught).
pub(super) fn leave(app: &mut App, token_file: Option<PathBuf>, hurry: bool) {
    app.stop_search();
    if let Some(p) = token_file.filter(|_| app.token.is_some()) {
        let _ = fs::remove_file(p);
    }
    if app.gitui.writes() > 0 {
        crate::scm::finish_writes(app, hurry.then_some(Duration::from_secs(2)));
    }
}

pub(crate) fn setup() -> io::Result<()> {
    setup_on(&mut io::stdout(), terminal::enable_raw_mode, terminal::disable_raw_mode)?;
    // Lets Ctrl+Shift chords through where the whole chain supports it; legacy otherwise.
    if terminal::supports_keyboard_enhancement().unwrap_or(false) {
        let _ = execute!(
            io::stdout(),
            PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
        );
    }
    Ok(())
}

/// Raw mode (`raw`), then the screen modes on `w`. If writing them fails, undo
/// it all (`restore_seq`, then `cooked`) before the error goes up: a shell must
/// never be left raw. This is the only early return between setup and the loop.
pub(super) fn setup_on<W: Write>(w: &mut W, raw: fn() -> io::Result<()>, cooked: fn() -> io::Result<()>) -> io::Result<()> {
    raw()?;
    let r = execute!(w, terminal::EnterAlternateScreen, EnableMouseCapture, EnableFocusChange, EnableBracketedPaste);
    if r.is_err() {
        let _ = restore_seq(w);
        let _ = cooked();
    }
    r
}

/// Undo every mode `setup` turned on (raw mode aside), so a shell gets back
/// the terminal it had.
pub(super) fn restore_seq(w: &mut impl Write) -> io::Result<()> {
    execute!(
        w,
        PopKeyboardEnhancementFlags,
        DisableBracketedPaste,
        DisableFocusChange,
        DisableMouseCapture,
        terminal::LeaveAlternateScreen,
        cursor::Show
    )
}

/// Whether a panic on this thread tears the terminal down: only on the event loop's.
pub(super) fn panic_restores(main: std::thread::ThreadId) -> bool {
    std::thread::current().id() == main
}

/// A panic, appended to `panic.log` in `dir` with the time and version (best effort).
pub(super) fn log_panic(dir: &Path, msg: &str) {
    let _ = fs::create_dir_all(dir);
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(dir.join("panic.log")) {
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let _ = writeln!(f, "{} termcode {}: {msg}", crate::scm::local_time(now), env!("CARGO_PKG_VERSION"));
    }
}

/// A job thread panicked since the last look (the UI says so once).
static JOB_PANICKED: AtomicBool = AtomicBool::new(false);

/// At start: whether the last run left errors in `panic.log`. They move to
/// `panic-reported.log` (replacing older ones), so this is said once and the log stays small.
pub(super) fn take_crash(dir: &Path) -> bool {
    let log = dir.join("panic.log");
    let had = fs::metadata(&log).is_ok_and(|m| m.len() > 0);
    if had {
        let _ = fs::rename(&log, dir.join("panic-reported.log"));
    }
    had
}

/// The newest error in `dir`'s logs, for a bug report: where it happened and its message
/// (one line each, cut short).
pub(super) fn last_error(dir: &Path) -> Option<String> {
    let text = ["panic.log", "panic-reported.log"].iter().find_map(|f| fs::read_to_string(dir.join(f)).ok().filter(|t| !t.trim().is_empty()))?;
    let start = text.rfind(" termcode ").and_then(|i| text[..i].rfind('\n').map(|n| n + 1).or(Some(0)))?;
    let entry: Vec<&str> = text[start..].lines().take(2).collect();
    Some(entry.iter().map(|l| l.chars().take(160).collect::<String>()).collect::<Vec<_>>().join(" / "))
}

/// Set once `restore` ran: the terminal's buffered output is dropped from then on.
static RESTORED: AtomicBool = AtomicBool::new(false);

/// The terminal's stdout, closed by `restore`: a frame a panic cut short, still in the
/// `BufWriter` when it is dropped after the panic hook, never lands on the shell's screen.
pub(super) struct Gate<W> {
    pub(super) w: W,
    pub(super) off: &'static AtomicBool,
}

impl<W: Write> Write for Gate<W> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        if self.off.load(Ordering::SeqCst) {
            return Ok(b.len());
        }
        self.w.write(b)
    }
    fn flush(&mut self) -> io::Result<()> {
        if self.off.load(Ordering::SeqCst) {
            return Ok(());
        }
        self.w.flush()
    }
}

pub(crate) fn restore() {
    RESTORED.store(true, Ordering::SeqCst);
    let _ = restore_seq(&mut io::stdout());
    let _ = terminal::disable_raw_mode();
}

/// What a wait on the terminal's input found. `Shell`: no input, but the integrated
/// terminal's shell wrote (or closed it).
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Input {
    Ready,
    Idle,
    Gone,
    Shell,
}

/// termcode with no terminal (`--headless`): the same App and event loop, its frames
/// drawn offscreen (120 × 40: `/ui/screen` reads them), driven through the API alone: its
/// socket, and (`stdio`) JSON-RPC on stdin and stdout. Ends on File: Quit
/// (`command.run file.quit`), stdin closed (with `stdio`), a hang-up or TERM.
pub fn run_headless(root: PathBuf, stdio: bool) -> Result<(), String> {
    HEADLESS.store(true, Ordering::SeqCst);
    std::env::remove_var(crate::api::ENV);
    let state = crate::data_dir(true);
    let mut private: Vec<PathBuf> = vec![state.clone(), crate::data_dir(false)];
    private.extend(["backup", "drafts", "sessions", "terminals"].map(|d| state.join(d)));
    crate::private_dirs(&private)?;
    let mut app = App::new(root, None);
    app.api = crate::api::start(&crate::api::dir());
    let Some(srv) = &app.api else { return Err("the API's socket could not be made".into()) };
    crate::api::arm(srv);
    if stdio {
        crate::api::serve_stdio(srv);
    }
    // (stderr: stdout is the API's, with stdio.)
    let _ = writeln!(io::stderr(), "termcode headless: pid {} on {} (termcode api --to {} …)", std::process::id(), app.root.display(), std::process::id());
    app.settings_file = Some(settings::path());
    app.check_settings();
    app.poll_status = true;
    for sig in [libc::SIGHUP, libc::SIGTERM] {
        // SAFETY: the handler only stores to an atomic.
        unsafe {
            libc::signal(sig, on_term as extern "C" fn(libc::c_int) as libc::sighandler_t);
        }
    }
    let mut t = Terminal::new(ratatui::backend::TestBackend::new(120, 40)).map_err(|e| e.to_string())?;
    let mut dirty = true;
    while !app.quit && !SIGNALED.load(Ordering::SeqCst) && !crate::api::END.load(Ordering::SeqCst) {
        app.step(&mut t, &mut dirty, |wait| {
            wait_fds(wait);
            Ok(None)
        })
        .map_err(|e| e.to_string())?;
    }
    finish(&mut app);
    crate::ext::shutdown(&mut app);
    crate::api::remove();
    Ok(())
}

/// No terminal here (`--headless`): nothing may be written to stdout but the API's
/// replies (no terminal escapes, no clipboard by OSC 52), and no one answers windows.
pub static HEADLESS: AtomicBool = AtomicBool::new(false);

/// Headless's wait: for a terminal's or a port's output, a request, or `wait`.
fn wait_fds(wait: Duration) {
    let mut polls: Vec<libc::pollfd> = crate::term::fds().into_iter().chain(crate::ext::fds()).chain(crate::api::wake_fd()).map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 }).collect();
    let ms = wait.as_micros().div_ceil(1000).min(i32::MAX as u128) as i32;
    // SAFETY: valid pollfds, as many as given.
    unsafe { libc::poll(polls.as_mut_ptr(), polls.len() as libc::nfds_t, ms) };
}

/// Wait up to `wait` for input on `fd`, or for the integrated terminal's shell. A signal
/// ends the wait early, as `Idle`.
pub(super) fn wait_input(fd: libc::c_int, wait: Duration) -> Input {
    // The input, then every terminal's PTY.
    // (The socket's wake-up pipe counts as a shell's output: the loop turns at once.)
    let mut polls: Vec<libc::pollfd> = std::iter::once(fd).chain(crate::term::fds()).chain(crate::ext::fds()).chain(crate::api::wake_fd()).map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 }).collect();
    let ms = wait.as_micros().div_ceil(1000).min(i32::MAX as u128) as i32;
    // SAFETY: valid pollfds, as many as given.
    if unsafe { libc::poll(polls.as_mut_ptr(), polls.len() as libc::nfds_t, ms) } <= 0 {
        return Input::Idle;
    }
    let shell = polls[1..].iter().any(|p| p.revents != 0);
    match polls[0].revents {
        r if r & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0 => Input::Gone,
        0 if shell => Input::Shell,
        0 => Input::Idle,
        _ => Input::Ready,
    }
}

/// The next input event, waiting up to `wait`. crossterm is only ever asked without
/// waiting, after a look at the terminal: once the terminal is gone its read loop never
/// returns. A vanished terminal ends the event loop the way HUP does.
fn next_event(wait: Duration) -> io::Result<Option<Event>> {
    for wait in [Duration::ZERO, wait] {
        let got = wait_input(libc::STDIN_FILENO, wait);
        if got == Input::Gone {
            SIGNALED.store(true, Ordering::SeqCst);
            return Ok(None);
        }
        if event::poll(Duration::ZERO)? {
            return event::read().map(Some);
        }
        // The shell's output: the loop reads and draws it, then waits again.
        if got == Input::Shell {
            return Ok(None);
        }
    }
    Ok(None)
}

/// A fresh random token in `path` (0600, written whole by a rename).
fn write_token(path: &Path) -> io::Result<String> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut b = [0u8; 16];
    fs::File::open("/dev/urandom")?.read_exact(&mut b)?;
    let token: String = b.iter().map(|x| format!("{x:02x}")).collect();
    if let Some(d) = path.parent() {
        fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension("tmp");
    let _ = fs::remove_file(&tmp);
    fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?.write_all(token.as_bytes())?;
    fs::rename(&tmp, path)?;
    Ok(token)
}

impl App {
    pub(super) fn event_loop<B: Backend>(&mut self, t: &mut Terminal<B>) -> io::Result<()> {
        let mut dirty = true;
        while !self.quit {
            if SIGNALED.load(Ordering::SeqCst) {
                return Ok(()); // run() flushes the backups
            }
            self.step(t, &mut dirty, next_event)?;
        }
        Ok(())
    }

    /// One turn of the event loop: timers, background results, then the frame (so what
    /// `drain` brought is on screen before the wait), then at most one input event from
    /// `next`, given how long it may wait. `dirty` carries a redraw the event asked for.
    /// Returns that wait.
    pub(crate) fn step<B: Backend>(
        &mut self,
        t: &mut Terminal<B>,
        dirty: &mut bool,
        mut next: impl FnMut(Duration) -> io::Result<Option<Event>>,
    ) -> io::Result<Duration> {
        if self.backup.due.is_some_and(|t| Instant::now() >= t) {
            self.sync_backups();
        }
        if self.qdiff_due.is_some_and(|t| Instant::now() >= t) {
            self.update_qdiff();
            *dirty = true;
        }
        if self.search.due.is_some_and(|t| Instant::now() >= t) {
            self.search.due = None;
            self.start_search();
            *dirty = true;
        }
        if self.refresh_due.is_some_and(|t| Instant::now() >= t) {
            self.refresh_due = None;
            self.refresh();
            *dirty = true;
        }
        // A moving picture's next frame.
        if self.anim_due.is_some_and(|t| Instant::now() >= t) {
            self.anim_due = None;
            *dirty = true;
        }
        // Source Control timers: the resting-pointer card, the blame delay, the op spinner.
        if self.poll_status && self.status_poll_due.is_none_or(|t| Instant::now() >= t) {
            if !self.loading.contains_key(STATUS_KEY) {
                self.status_polled = true;
                self.refresh_status();
            }
            self.status_poll_due = Some(Instant::now() + (self.status_took * 10).clamp(STATUS_POLL, STATUS_POLL_MAX));
        }
        if self.upgrade.watch && self.upgrade.next.is_none_or(|t| Instant::now() >= t) {
            self.upgrade.next = Some(Instant::now() + UPGRADE_CHECK);
            let installed = replaced_exe();
            let told = self.upgrade.told;
            self.upgrade_tick(installed);
            *dirty |= self.upgrade.told != told;
        }
        if let Some(t) = self.tip.as_mut().filter(|t| !t.shown && t.since.elapsed() >= TIP_DELAY) {
            t.show(&self.root);
            *dirty = true;
        }
        *dirty |= self.tip.as_mut().is_some_and(Tip::tick);
        if JOB_PANICKED.swap(false, Ordering::SeqCst) {
            self.msg = "A background task failed. Please report it: F1 Help: Report Issue copies the details.".into();
            *dirty = true;
        }
        *dirty |= crate::scm::tick(self);
        *dirty |= crate::lint::tick(self);
        *dirty |= crate::session::tick(self);
        *dirty |= self.drain();
        *dirty |= self.term_pump();
        // Every view's driver (ext/mod.rs): GitHub, the Programmer, the + view, extensions.
        *dirty |= crate::ext::tick(self);
        *dirty |= self.auto_reveal();
        *dirty |= crate::media::tick(self);
        *dirty |= crate::look::log::tick(self);
        *dirty |= self.minimap_auto();
        *dirty |= crate::api::tick(self);
        *dirty |= self.file_job_tick();
        if let Some((path, _)) = self.tree_spring.take_if(|(_, t)| Instant::now() >= *t) {
            if matches!(self.drag, Drag::File { active: true, .. }) {
                if let Some(i) = self.tree.iter().position(|n| n.path == path && n.dir && !n.open) {
                    self.toggle(i);
                    *dirty = true;
                }
            }
        }
        if std::mem::take(dirty) {
            // The terminal shows the frame whole (synchronized output), not half drawn.
            let sync = |on: bool| {
                if !cfg!(test) && !HEADLESS.load(Ordering::SeqCst) {
                    let mut out = io::stdout();
                    let _ = out.write_all(if on { b"\x1b[?2026h" } else { b"\x1b[?2026l" }).and_then(|()| out.flush());
                }
            };
            sync(true);
            let drawn = t.draw(|f| crate::ui::draw(self, f));
            sync(false);
            let frame = drawn.map_err(|e| io::Error::other(e.to_string()))?;
            crate::api::drawn(self, frame.buffer);
            self.last_draw = Some(Instant::now());
            if matches!(self.drag, Drag::ClosePending) {
                self.drag = Drag::None;
                if self.prompt.is_none() && self.hover.is_some_and(|p| self.ui.close.contains(p)) {
                    self.request_quit();
                    *dirty = true;
                    return Ok(Duration::ZERO);
                }
            }
        }
        // Wake often only while rg/git output streams in or a backup is pending,
        // so a HUP is noticed within 100 ms whenever there is something to save.
        let busy = self.search.child.is_some()
            || crate::api::waiting(self)
            || self.search.queued.is_some()
            || !self.loading.is_empty()
            || self.backup.due.is_some()
            || self.nav.busy()
            || self.gitui.busy()
            || self.gitui.refs.busy()
            || self.lints.busy()
            || self.gh.busy()
            || self.media.busy()
            || self.file_job.is_some()
            || self.prog.busy()
            || self.logs.busy()
            || self.exts.busy()
            || self.tip.as_ref().is_some_and(|t| t.md5_rx.is_some());
        let mut wait = if busy { Duration::from_millis(100) } else { Duration::from_secs(5) };
        // A minimap slider held at its edge: the editor stepping on.
        if self.mini_auto.is_some() {
            wait = wait.min(super::mouse::MINI_STEP);
        }
        // A log in a tab: its file looked at for new lines twice a second.
        if self.logs.watching() {
            wait = wait.min(Duration::from_millis(500));
        }
        let tip_due = self.tip.as_ref().filter(|t| !t.shown).map(|t| t.since + TIP_DELAY);
        let upgrade_due = self.upgrade.next.filter(|_| self.upgrade.watch);
        let poll_due = self.status_poll_due.filter(|_| self.poll_status);
        for t in [self.tree_spring.as_ref().map(|s| s.1), self.anim_due, self.qdiff_due, self.gitui.due(), self.refresh_due, self.session.due, self.nav.hover.due, tip_due, upgrade_due, self.search.due, poll_due, self.lints.due()].into_iter().flatten() {
            wait = wait.min(t.saturating_duration_since(Instant::now()));
        }
        // A far jump's first highlighting catches up one budgeted slice per frame
        // (editor::FrameBudget): draw again soon, input still comes first.
        if self.hl_pending() {
            *dirty = true;
            wait = wait.min(Duration::from_millis(2));
        }
        // A key or click held back by the last batch runs now, after that batch's frame.
        let ev = match self.pending_ev.take() {
            Some(ev) => Some(ev),
            None => match next(wait) {
                Ok(ev) => ev,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => return Ok(wait),
                Err(e) => return Err(e),
            },
        };
        let Some(ev) = ev else { return Ok(wait) };
        let batch = coalescable(&ev);
        *dirty |= self.handle_event(ev);
        if batch {
            // Wheel and plain motion come in bursts: take every one queued, and those that
            // arrive until a frame is due (FRAME after the last), then draw once. A key or
            // click ends the batch and waits for that frame: clicks hit-test the drawn
            // layout, and keys are never held for the cap.
            let start = Instant::now();
            let due = self.last_draw.map_or(start, |d| (d + FRAME).max(start));
            loop {
                let now = Instant::now();
                // A stream that never pauses still gets a frame every FRAME of handling.
                if now >= due.max(start) + FRAME {
                    break;
                }
                match next(due.saturating_duration_since(now)) {
                    Ok(Some(e)) if coalescable(&e) => *dirty |= self.handle_event(e),
                    Ok(Some(e)) => {
                        self.pending_ev = Some(e);
                        break;
                    }
                    Ok(None) => break,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => break,
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(if self.pending_ev.is_some() { Duration::ZERO } else { wait })
    }

    pub(super) fn handle_event(&mut self, ev: Event) -> bool {
        let redraw = match ev {
            Event::Key(k) if k.kind != KeyEventKind::Release => {
                self.tip = None;
                crate::nav::goto::on_key(self, k);
                self.schedule_backup();
                crate::session::touch(self);
                true
            }
            Event::Mouse(mut m) => {
                let mut tip = false;
                if m.kind != MouseEventKind::Moved {
                    crate::session::touch(self); // clicks, drags, wheel: tabs, cursors, scroll
                    let button = matches!(m.kind, MouseEventKind::Down(MouseButton::Left) | MouseEventKind::Up(MouseButton::Left) | MouseEventKind::Drag(MouseButton::Left));
                    let p = Position::new(m.column, m.row);
                    // The MD5 line's Copy button copies; elsewhere a click goes to the row under
                    // the line (the tooltip closes), as if it were not there.
                    if button && self.tip.as_ref().is_some_and(|t| t.shown) && self.ui.tip_copy.contains(p) {
                        if matches!(m.kind, MouseEventKind::Down(MouseButton::Left)) {
                            self.copy_md5();
                        }
                        return true;
                    }
                    match self.tip.as_ref().filter(|t| t.shown && button && self.ui.tip_ext.contains(p)) {
                        // The grown name is its row: a click there selects, opens or renames it.
                        Some(t) => (m.column, m.row) = (t.x, t.rect.y),
                        None => tip = self.tip.take().is_some_and(|t| t.shown),
                    }
                }
                crate::nav::goto::on_mouse(self, m) || tip
            }
            Event::Paste(s) => {
                crate::nav::hover::dismiss(self);
                self.on_paste(&s);
                self.schedule_backup();
                crate::session::touch(self);
                true
            }
            // Debounced: focus flickers between windows run one refresh.
            Event::FocusGained => {
                self.refresh_due.get_or_insert(Instant::now() + FOCUS_DEBOUNCE);
                false
            }
            Event::FocusLost => {
                let pressed = matches!(self.drag, Drag::Close | Drag::ClosePending);
                if pressed { self.drag = Drag::None; }
                crate::nav::hover::dismiss(self) || pressed
            }
            Event::Resize(..) => {
                if matches!(self.drag, Drag::Close | Drag::ClosePending) { self.drag = Drag::None; }
                crate::nav::hover::dismiss(self);
                true
            }
            _ => false,
        };
        // Any edit (keys, paste, a Replace All click) re-diffs the gutter shortly after.
        self.schedule_qdiff();
        redraw
    }
}
