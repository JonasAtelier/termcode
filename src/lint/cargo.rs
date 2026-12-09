//! `cargo check` on save: a Rust file's workspace checked in the background (asked once
//! per workspace), its problems placed on the files they are in.

use super::*;

/// A `cargo check` running for a workspace.
pub(super) struct CargoRun {
    root: PathBuf,
    since: Instant,
    rx: Receiver<Result<Vec<(PathBuf, Diag)>, String>>,
}

/// `cargo check` runs only with this much memory free (it can take a lot, briefly).
const CARGO_MIN_MB: u64 = 1500;
/// A `cargo check` still going after this is let go (it ends on its own).
const CARGO_GIVE_UP: Duration = Duration::from_secs(600);

/// The Rust workspace `file` is in: the outermost Cargo.toml with `[workspace]` above it,
/// else its nearest Cargo.toml's folder.
pub fn cargo_root(file: &Path) -> Option<PathBuf> {
    let krate = file.ancestors().skip(1).find(|d| d.join("Cargo.toml").is_file())?;
    let ws = krate.ancestors().filter(|d| std::fs::read_to_string(d.join("Cargo.toml")).is_ok_and(|t| t.contains("[workspace]"))).last();
    Some(ws.unwrap_or(krate).to_path_buf())
}

fn cargo_ok_file() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join(format!("termcode-rust-check-{}.json", std::process::id()));
    }
    crate::data_dir(true).join("rust-check.json")
}

impl Lints {
    /// Whether `cargo check` may run in workspace `root` (None: not asked yet).
    pub fn cargo_allowed(&mut self, root: &Path) -> Option<bool> {
        let ok = self.cargo_ok.get_or_insert_with(|| std::fs::read(cargo_ok_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default());
        ok.get(&root.display().to_string()).copied()
    }

    /// The user's answer for `root`, kept; a yes checks it now.
    pub fn set_cargo_allowed(&mut self, root: &Path, yes: bool) {
        self.cargo_allowed(root);
        let ok = self.cargo_ok.get_or_insert_with(HashMap::new);
        ok.insert(root.display().to_string(), yes);
        let _ = serde_json::to_vec_pretty(ok).map(|j| std::fs::write(cargo_ok_file(), j));
        if yes && !self.cargo_due.contains(&root.to_path_buf()) {
            self.cargo_due.push(root.to_path_buf());
        }
    }
}

/// Free memory, MB: the share of RAM macOS counts as free (`memory_pressure`'s figure).
#[cfg(target_os = "macos")]
pub(super) fn mem_available_mb() -> Option<u64> {
    fn read<T: Default>(name: &std::ffi::CStr) -> Option<T> {
        let mut v = T::default();
        let mut len = std::mem::size_of::<T>();
        // SAFETY: v is a T-sized buffer and len says so.
        let r = unsafe { libc::sysctlbyname(name.as_ptr(), (&raw mut v).cast(), &mut len, std::ptr::null_mut(), 0) };
        (r == 0 && len == std::mem::size_of::<T>()).then_some(v)
    }
    let percent: u32 = read(c"kern.memorystatus_level")?;
    let total: u64 = read(c"hw.memsize")?;
    Some(total / 100 * u64::from(percent) / (1024 * 1024))
}

/// Free memory, MB (MemAvailable).
#[cfg(not(target_os = "macos"))]
pub(super) fn mem_available_mb() -> Option<u64> {
    let info = std::fs::read_to_string("/proc/meminfo").ok()?;
    info.lines().find_map(|l| l.strip_prefix("MemAvailable:")).and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok()).map(|kb| kb / 1024)
}

/// Rust files saved (or first opened): their workspace checked with `cargo check` in the
/// background, one run at a time; its problems put on the files they are in. Asked once
/// per workspace (it runs the project's build scripts and macros); never in an untrusted
/// repository, with error checking off, or with less than CARGO_MIN_MB free.
pub(super) fn cargo_tick(app: &mut App) -> bool {
    let mut changed = false;
    if let Some(run) = &app.lints.cargo {
        match run.rx.try_recv() {
            Ok(res) => {
                let run = app.lints.cargo.take().unwrap();
                changed = true;
                match res {
                    Ok(found) => {
                        let root = std::fs::canonicalize(&app.root).unwrap_or_else(|_| app.root.clone());
                        // This workspace's files: their old results go, the new ones come.
                        app.lints.saved.retain(|k, _| !app.root.join(&k["file:".len()..]).starts_with(&run.root));
                        let mut by: HashMap<String, Vec<Diag>> = HashMap::new();
                        for (path, d) in found {
                            let Ok(rel) = std::fs::canonicalize(&path).unwrap_or(path).strip_prefix(&root).map(|r| r.display().to_string()) else { continue };
                            by.entry(format!("file:{rel}")).or_default().push(d);
                        }
                        for (key, diags) in by {
                            let ver = match app.docs.get(&key) {
                                Some(Doc::Text(b)) => b.version(),
                                _ => continue,
                            };
                            app.lints.saved.insert(key, Checked { ver, diags, placed: Vec::new(), placed_ver: u64::MAX });
                        }
                    }
                    Err(e) => {
                        if app.lints.told.insert(e.clone()) {
                            app.msg = e;
                        }
                    }
                }
            }
            Err(TryRecvError::Disconnected) => app.lints.cargo = None,
            Err(TryRecvError::Empty) if run.since.elapsed() > CARGO_GIVE_UP => app.lints.cargo = None,
            Err(TryRecvError::Empty) => {}
        }
    }
    // Saves (and first sights) since: their workspaces due.
    let rust: Vec<(String, u64)> = app.docs.iter().filter(|(k, _)| k.ends_with(".rs") && k.starts_with("file:")).filter_map(|(k, d)| match d {
        Doc::Text(b) if !b.dirty() && b.readonly.is_none() => Some((k.clone(), b.version())),
        _ => None,
    }).collect();
    app.lints.cargo_seen.retain(|k, _| app.docs.contains_key(k));
    for (key, ver) in rust {
        let prev = app.lints.cargo_seen.insert(key.clone(), ver);
        if prev == Some(ver) {
            continue;
        }
        let Some(root) = cargo_root(&app.root.join(&key["file:".len()..])) else { continue };
        if (prev.is_some() || !app.lints.cargo_done.contains(&root)) && !app.lints.cargo_due.contains(&root) {
            app.lints.cargo_due.push(root);
        }
    }
    if app.lints.cargo.is_some() || app.lints.cargo_due.is_empty() || !app.settings.error_checking || app.untrusted.is_some() {
        return changed;
    }
    let root = app.lints.cargo_due[0].clone();
    match app.lints.cargo_allowed(&root) {
        Some(false) => {
            app.lints.cargo_due.remove(0);
            return changed;
        }
        None => {
            // Asked once, when no other window is up.
            if app.prompt.is_none() {
                let name = root.file_name().map_or_else(|| root.display().to_string(), |n| n.to_string_lossy().into_owned());
                app.prompt = Some(crate::panel::Prompt {
                    text: vec![format!("Check {name} with cargo on save?"), "It builds the project: its build scripts and macros run.".into()],
                    buttons: vec![("Check on save".into(), crate::panel::PromptAction::RustCheck(root.clone(), true)), ("Syntax only".into(), crate::panel::PromptAction::RustCheck(root, false))],
                    sel: 1,
                });
                changed = true;
            }
            return changed;
        }
        Some(true) => {}
    }
    if mem_available_mb().is_some_and(|mb| mb < CARGO_MIN_MB) {
        let note = format!("Rust check skipped: under {CARGO_MIN_MB} MB of memory free");
        if app.lints.told.insert(note.clone()) {
            app.msg = note;
        }
        return changed;
    }
    app.lints.cargo_due.remove(0);
    app.lints.cargo_done.insert(root.clone());
    let (tx, rx) = mpsc::channel();
    let at = root.clone();
    std::thread::spawn(move || {
        let _ = tx.send(cargo_check(&at));
    });
    app.lints.cargo = Some(CargoRun { root, since: Instant::now(), rx });
    changed
}

/// `cargo check` in `root` (two jobs at most): each compiler message's main place, as a
/// problem on that file's line.
fn cargo_check(root: &Path) -> Result<Vec<(PathBuf, Diag)>, String> {
    let out = Command::new("cargo")
        .args(["check", "--message-format=json", "--quiet", "-j2"])
        .current_dir(root)
        .env("CARGO_TERM_COLOR", "never")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| format!("Rust problems need cargo: {e}"))?;
    Ok(parse_cargo(root, &String::from_utf8_lossy(&out.stdout)))
}

/// `cargo check --message-format=json`'s compiler messages: (file, problem) each.
pub(super) fn parse_cargo(root: &Path, out: &str) -> Vec<(PathBuf, Diag)> {
    let mut found = Vec::new();
    let mut texts: HashMap<PathBuf, Vec<String>> = HashMap::new();
    for line in out.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        if v["reason"] != "compiler-message" {
            continue;
        }
        let m = &v["message"];
        let sev = match m["level"].as_str() {
            Some("error") => Severity::Error,
            Some("warning") => Severity::Warning,
            _ => continue,
        };
        let Some(span) = m["spans"].as_array().into_iter().flatten().find(|s| s["is_primary"] == true) else { continue };
        let Some(file) = span["file_name"].as_str() else { continue };
        let path = root.join(file);
        let lines = texts.entry(path.clone()).or_insert_with(|| std::fs::read_to_string(&path).map(|t| t.lines().map(str::to_string).collect()).unwrap_or_default());
        let line = span["line_start"].as_u64().unwrap_or(1).saturating_sub(1) as usize;
        let text = lines.get(line).cloned().unwrap_or_default();
        let byte = |col: u64| text.char_indices().nth(col.saturating_sub(1) as usize).map_or(text.len(), |(i, _)| i);
        let start = byte(span["column_start"].as_u64().unwrap_or(1));
        let end = if span["line_end"] == span["line_start"] { byte(span["column_end"].as_u64().unwrap_or(1)) } else { text.len() };
        let mut msg = m["message"].as_str().unwrap_or_default().to_string();
        if let Some(label) = span["label"].as_str().filter(|l| !l.is_empty()) {
            msg = format!("{msg}: {label}");
        }
        found.push((path, Diag { line, start, end: end.max(start + 1), sev, msg, text }));
    }
    found
}
