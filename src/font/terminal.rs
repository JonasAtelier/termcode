//! The terminal's config: which terminal draws termcode (`detect`), the font and size its
//! config files set, a change to them written with the old file kept, and how the terminal
//! reloads it. Ghostty and kitty.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// A terminal whose font termcode sets in its config.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Term {
    Ghostty,
    Kitty,
}

impl Term {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Term::Ghostty => "Ghostty",
            Term::Kitty => "kitty",
        }
    }

    /// Its font setting's key.
    fn key(self) -> &'static str {
        match self {
            Term::Ghostty => "font-family",
            Term::Kitty => "font_family",
        }
    }

    /// Its font size setting's key.
    pub(crate) fn size_key(self) -> &'static str {
        match self {
            Term::Ghostty => "font-size",
            Term::Kitty => "font_size",
        }
    }

    /// Its line setting `key` to `value`: Ghostty's `key = value`, kitty's `key value`.
    pub(crate) fn setting(self, key: &str, value: &str) -> String {
        match self {
            Term::Ghostty => format!("{key} = {value}"),
            Term::Kitty => format!("{key} {value}"),
        }
    }

    /// Its line setting the font to `family`.
    pub(crate) fn line(self, family: &str) -> String {
        self.setting(self.key(), family)
    }

    /// Its line setting the font's size to `t` tenths of a point.
    pub(crate) fn size_line(self, t: u16) -> String {
        self.setting(self.size_key(), &points(t))
    }

    /// Its font size when its config sets none, in tenths of a point.
    pub(crate) fn default_size(self) -> u16 {
        self.default_size_for(cfg!(target_os = "macos"))
    }

    /// `default_size` on macOS (`mac`) or elsewhere: each testable on any.
    pub(crate) fn default_size_for(self, mac: bool) -> u16 {
        match self {
            // ponytail: unverified (Ghostty's source has 13 on macOS, from memory); check
            // `ghostty +show-config --default` on a Mac.
            Term::Ghostty if mac => 130,
            // `ghostty +show-config --default` on Linux (Ghostty 1.4.0).
            Term::Ghostty => 120,
            // ponytail: unverified (kitty.conf's default, from memory; kitty is not installed
            // where this was written); check kitty's font_size docs.
            Term::Kitty => 110,
        }
    }
}

/// The font sizes termcode writes, in tenths of a point: 6 to 72 points.
pub(crate) const SIZES: std::ops::RangeInclusive<u16> = 60..=720;

/// Points as a config or the command line give them (`13`, `13.5`: a dot, whatever the
/// locale, as Ghostty and kitty read them) in tenths of a point; none for what is not a
/// size.
pub(crate) fn tenths(s: &str) -> Option<u16> {
    let v = s.trim().parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0)?;
    Some((v * 10.0).round().min(f64::from(u16::MAX)) as u16)
}

/// Tenths of a point as a config takes them: `13`, `13.5` (digits and a dot, nothing else).
pub(crate) fn points(t: u16) -> String {
    if t.is_multiple_of(10) {
        (t / 10).to_string()
    } else {
        format!("{}.{}", t / 10, t % 10)
    }
}

/// The terminal termcode's text is drawn in, from what it sets for its shells; else what it
/// is called (or why it cannot be known).
pub(crate) fn detect(get: &dyn Fn(&str) -> Option<String>) -> Result<Term, String> {
    let get = |k: &str| get(k).filter(|v| !v.is_empty());
    if ["SSH_CONNECTION", "SSH_CLIENT", "SSH_TTY"].iter().any(|k| get(k).is_some()) {
        return Err("over SSH, its terminal is on the other computer".into());
    }
    let program = get("TERM_PROGRAM").unwrap_or_default();
    let term = get("TERM").unwrap_or_default();
    if program == "ghostty" || term == "xterm-ghostty" {
        return Ok(Term::Ghostty);
    }
    if program == "kitty" || term == "xterm-kitty" {
        return Ok(Term::Kitty);
    }
    // A multiplexer (herdr, tmux) names itself; the terminal it runs in left its own variables.
    if program.is_empty() || matches!(program.as_str(), "herdr" | "tmux" | "zellij") {
        if get("GHOSTTY_RESOURCES_DIR").is_some() || get("GHOSTTY_BIN_DIR").is_some() {
            return Ok(Term::Ghostty);
        }
        if get("KITTY_WINDOW_ID").is_some() || get("KITTY_PID").is_some() {
            return Ok(Term::Kitty);
        }
    }
    Err(if program.is_empty() { format!("TERM={term}") } else { program })
}

/// `term`'s config files in the order it reads them, each with its text ("" for one not
/// there): Ghostty's `config` then `config.ghostty` (both read), kitty's `kitty.conf`.
// Known limit: files they include (Ghostty's config-file, kitty's include) are not read.
pub(crate) fn configs(term: Term, get: &dyn Fn(&str) -> Option<String>) -> Result<Vec<(PathBuf, String)>, String> {
    let base = crate::xdg_base(false, get);
    let paths = match term {
        Term::Ghostty => vec![base.join("ghostty/config"), base.join("ghostty/config.ghostty")],
        Term::Kitty => vec![get("KITTY_CONFIG_DIRECTORY").filter(|d| Path::new(d).is_absolute()).map_or_else(|| base.join("kitty"), PathBuf::from).join("kitty.conf")],
    };
    paths
        .into_iter()
        .map(|p| match std::fs::read_to_string(&p) {
            Ok(t) => Ok((p, t)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((p, String::new())),
            Err(e) => Err(format!("{}: {e}", p.display())),
        })
        .collect()
}

/// The font `cfgs` (a terminal's configs, in its order) set.
pub(crate) fn font(cfgs: &[(PathBuf, String)], term: Term) -> Option<String> {
    let texts: Vec<&str> = cfgs.iter().map(|c| c.1.as_str()).collect();
    font_line(&texts, term).map(|(_, _, v)| v.to_string())
}

/// The font size `cfgs` (a terminal's configs, in its order) set, in tenths of a point:
/// none where they set none (the terminal's default) or what is not a size.
pub(crate) fn size(cfgs: &[(PathBuf, String)], term: Term) -> Option<u16> {
    let texts: Vec<&str> = cfgs.iter().map(|c| c.1.as_str()).collect();
    line_of(&texts, term.size_key(), false).and_then(|(_, _, v)| tenths(v))
}

/// How `cfgs` (a terminal's configs, in its order) change its cells' height from the font's
/// line (Ghostty's `adjust-cell-height`, kitty's `modify_font cell_height`): a factor, then
/// pixels. None where they do not, or not readably.
pub(crate) fn cell_height(cfgs: &[(PathBuf, String)], term: Term) -> Option<(f32, f32)> {
    let texts: Vec<&str> = cfgs.iter().map(|c| c.1.as_str()).collect();
    let v = match term {
        Term::Ghostty => line_of(&texts, "adjust-cell-height", false).map(|(_, _, v)| v),
        Term::Kitty => texts.iter().flat_map(|t| t.lines()).filter_map(|l| value(l, "modify_font")?.strip_prefix("cell_height ")).next_back(),
    };
    cell_adj(term, v?)
}

/// A cell height adjustment as `term`'s config writes it: Ghostty's `20%` (20% more) or `2`
/// (2 px more); kitty's `110%` (of the height), `2px`, or `2` and `2pt` (points, at 96 dpi).
// ponytail: kitty's forms from its docs as remembered, not tried (no kitty here); one read
// wrong only makes buttons' labels take their size from the cells instead.
pub(super) fn cell_adj(term: Term, v: &str) -> Option<(f32, f32)> {
    let num = |s: &str| s.trim().parse::<f32>().ok().filter(|n| n.is_finite());
    let v = v.trim();
    if let Some(p) = v.strip_suffix('%') {
        return Some(((if term == Term::Ghostty { 100.0 } else { 0.0 } + num(p)?) / 100.0, 0.0));
    }
    match term {
        // Whole pixels only, as Ghostty reads it (it refuses "2.5").
        Term::Ghostty => Some((1.0, v.parse::<i32>().ok()? as f32)),
        Term::Kitty => match v.strip_suffix("px") {
            Some(px) => Some((1.0, num(px)?)),
            None => Some((1.0, num(v.strip_suffix("pt").unwrap_or(v))? * 96.0 / 72.0)),
        },
    }
}

/// What `changes` changes: each file (by its index in the configs) with its new text, and
/// each line with its file, the line it replaces (none: added at the end) and itself.
pub(crate) type Changes = (Vec<(usize, String)>, Vec<(usize, Option<String>, String)>);

/// What `set` changes in `cfgs` to make `family` the font and `size` (tenths of a point)
/// its size, each in the file holding its line now (none: the last of them there, else the
/// first). Nothing for what is so already: the same family, the same size however written
/// (none set: the terminal's default).
pub(crate) fn changes(cfgs: &[(PathBuf, String)], term: Term, family: Option<&str>, size: Option<u16>) -> Changes {
    let mut texts: Vec<String> = cfgs.iter().map(|c| c.1.clone()).collect();
    let (mut files, mut lines): Changes = Default::default();
    // Each setting's key, whether its first line counts (Ghostty's font-family; else the
    // last), and its new line; the font first, the size then in the text it left.
    for (key, first, new) in [(term.key(), term == Term::Ghostty, family.map(|f| term.line(f))), (term.size_key(), false, size.map(|t| term.size_line(t)))] {
        let Some(new) = new else { continue };
        let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
        let at = line_of(&refs, key, first);
        let now = at.map(|a| a.2);
        let same = if key == term.key() { now == family } else { now.map_or(Some(term.default_size()), tenths) == size };
        if same {
            continue;
        }
        let f = at.map_or_else(|| cfgs.iter().rposition(|c| c.0.exists()).unwrap_or(0), |a| a.0);
        let (text, old) = put(&texts[f], at.map(|a| a.1), &new);
        texts[f] = text;
        if !files.iter().any(|(g, _)| *g == f) {
            files.push((f, String::new()));
        }
        lines.push((f, old, new));
    }
    for (f, text) in files.iter_mut() {
        *text = std::mem::take(&mut texts[*f]);
    }
    (files, lines)
}

/// The fonts the terminal's configs set now: its own, or (no terminal known) Ghostty's and
/// kitty's both.
pub(super) fn in_use(term: &Result<Term, String>, env: &dyn Fn(&str) -> Option<String>) -> Vec<(Term, String)> {
    let terms = match term {
        Ok(t) => vec![*t],
        Err(_) => vec![Term::Ghostty, Term::Kitty],
    };
    terms.into_iter().filter_map(|t| Some((t, font(&configs(t, env).ok()?, t)?))).collect()
}

/// What a config line sets `key` to (Ghostty `key = value`, kitty `key value`), unquoted;
/// none for a comment or another key (font-family-bold).
// Known limit: kitty's `font_family family="…" …` form is read as all of that text.
fn value<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let rest = line.trim().strip_prefix(key)?;
    if !rest.starts_with(|c: char| c == '=' || c.is_whitespace()) {
        return None;
    }
    let rest = rest.trim_start();
    Some(rest.strip_prefix('=').unwrap_or(rest).trim().trim_matches('"'))
}

/// The line that sets the font in `texts` (config files in the order they are read): its
/// file, line and value. Ghostty's first `font-family` (the next ones are fallbacks, an
/// empty one empties the list), kitty's last `font_family`.
pub(super) fn font_line<'a>(texts: &[&'a str], term: Term) -> Option<(usize, usize, &'a str)> {
    line_of(texts, term.key(), term == Term::Ghostty)
}

/// The line that sets `key` in `texts` (config files in the order they are read): its file,
/// line and value; the first one when `first`, else the last. An empty one resets it.
fn line_of<'a>(texts: &[&'a str], key: &str, first: bool) -> Option<(usize, usize, &'a str)> {
    let mut at = None;
    for (f, &text) in texts.iter().enumerate() {
        for (i, l) in text.split_inclusive('\n').enumerate() {
            match value(l, key) {
                Some("") => at = None,
                Some(v) if !first || at.is_none() => at = Some((f, i, v)),
                _ => {}
            }
        }
    }
    at
}

/// `text` with its line `at` replaced by `new` (none: `new` added at the end), and the line
/// it replaced.
pub(super) fn put(text: &str, at: Option<usize>, new: &str) -> (String, Option<String>) {
    let Some(i) = at else {
        let gap = if text.is_empty() || text.ends_with('\n') { "" } else { "\n" };
        return (format!("{text}{gap}{new}\n"), None);
    };
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let ending = &lines[i][lines[i].trim_end_matches(['\r', '\n']).len()..];
    (format!("{}{new}{ending}{}", lines[..i].concat(), lines[i + 1..].concat()), Some(lines[i].trim().to_string()))
}

/// `text` written to the config at `path` in place (a link into a dotfiles repository stays
/// one), what it held kept first as `<path>.bak`: that copy, if there was a file.
// Known limit: one .bak, the file as it was before this set; a second set overwrites it.
pub(crate) fn apply(path: &Path, text: &str) -> Result<Option<PathBuf>, String> {
    let err = |e: std::io::Error| format!("{}: {e}", path.display());
    let bak = path.exists().then(|| {
        let mut b = path.as_os_str().to_owned();
        b.push(".bak");
        PathBuf::from(b)
    });
    if let Some(b) = &bak {
        // A new file, the config's mode with the owner's write: a read-only config's copy
        // (as fs::copy made it) stopped the next one; a private config's stays private.
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mode = (std::fs::metadata(path).map_err(err)?.permissions().mode() & 0o777) | 0o200;
        let _ = std::fs::remove_file(b);
        std::fs::OpenOptions::new().write(true).create_new(true).mode(mode).open(b).and_then(|mut f| f.write_all(&std::fs::read(path)?)).map_err(err)?;
    } else if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(err)?;
    }
    std::fs::write(path, text).map_err(err)?;
    Ok(bak)
}

/// Ghostty on Linux asked to read its config again: its GTK app's `reload-config` action
/// over the session bus (D-Bus, not a signal: main.rs, no_code_sends_signals). Whether it
/// took it. Never started for it (`--auto-start=no`): a Ghostty not on the bus fails, as no
/// bus or no busctl does. Tests never ask: false.
// ponytail: runs on the UI thread from Settings; --timeout=2 caps a hung bus at 2 s.
pub(crate) fn reload_ghostty() -> bool {
    if cfg!(test) || !cfg!(target_os = "linux") {
        return false;
    }
    Command::new("busctl")
        .args(["--user", "--auto-start=no", "--timeout=2", "call", "com.mitchellh.ghostty", "/com/mitchellh/ghostty", "org.gtk.Actions", "Activate", "sava{sv}", "reload-config", "0", "0"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// What the question says before a write that `after_write` follows with a reload (Ghostty
/// on Linux, `linux`); none where it only tells how.
pub(crate) fn will_reload(term: Term, linux: bool) -> Option<&'static str> {
    (term == Term::Ghostty && linux).then_some("Writing it has Ghostty reload its config now: every Ghostty window changes.")
}

/// After a write: Ghostty on Linux asked to reload (`ask`, `reload_ghostty` but in tests,
/// asked nowhere else), and whether it did; elsewhere, or when it could not be asked, how
/// to reload (`reload_for`).
pub(crate) fn after_write(term: Term, linux: bool, ask: impl FnOnce() -> bool) -> String {
    match term {
        Term::Ghostty if linux && ask() => "Ghostty reloaded its config: the change shows now.".into(),
        Term::Ghostty if linux => format!("Ghostty did not reload (busctl could not reach it). {}", reload_for(term, true)),
        _ => reload_for(term, linux).into(),
    }
}

/// How to make the terminal read its config again, the user's to do, on Linux (`linux`: its
/// keys) or elsewhere (the actions named): each testable on any. Ghostty's key is its Linux
/// default for reload_config (`ghostty +list-keybinds --default`).
pub(crate) fn reload_for(term: Term, linux: bool) -> &'static str {
    match term {
        Term::Ghostty if linux => "To see it, reload Ghostty's config: ctrl+shift+, (its reload_config).",
        Term::Ghostty => "To see it, run Ghostty's reload_config action (or restart Ghostty).",
        Term::Kitty if linux => "To see it, reload kitty's config: ctrl+shift+F5 (its reload_config_file).",
        Term::Kitty => "To see it, run kitty's reload_config_file action (or restart kitty).",
    }
}

/// How a window whose font size was changed by hand takes a new size from the config
/// (Ghostty's reload changes the others'): the user's to do, as `reload_for`.
pub(crate) fn reload_size(term: Term) -> &'static str {
    reload_size_for(term, cfg!(target_os = "linux"))
}

/// `reload_size` on Linux (`linux`) or elsewhere, as `reload_for`.
pub(crate) fn reload_size_for(term: Term, linux: bool) -> &'static str {
    match term {
        // `ghostty +list-keybinds --default` on Linux (Ghostty 1.4.0): ctrl+0=reset_font_size.
        Term::Ghostty if linux => "A window whose size you changed by hand: ctrl+0 resets it to the new size.",
        Term::Ghostty => "A window whose size you changed by hand: Ghostty's reset_font_size action resets it to the new size.",
        // ponytail: unverified (kitty's action from memory, kitty not installed where this was
        // written); check kitty's docs for change_font_size and what reload_config_file does
        // to font_size.
        Term::Kitty => "A window whose size you changed by hand: kitty's change_font_size all 0 action resets it to the new size.",
    }
}
