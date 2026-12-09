//! `termcode font install|list|remove|set`: fonts for the terminal termcode is drawn in.
//! The terminal draws every glyph with its own font (no escape sequence changes it), so
//! termcode installs fonts for the user and `set` writes the terminal's config (Ghostty,
//! kitty), or prints the line for any other. Nothing here prints but the CLI.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

mod terminal;
pub(crate) use terminal::*;

const USAGE: &str = "usage: termcode font install <termcode-mono|FONT.ttf|FONT.otf|FONTS.zip|FOLDER> [-y|--yes]
       termcode font list
       termcode font remove <name> [-y|--yes]
       termcode font set [<name|family>] [--size POINTS] [--terminal ghostty|kitty] [-y|--yes]
install puts the monospace .ttf and .otf fonts of a file, a .zip or a folder you downloaded
(not .woff, .woff2, .ttc or .tar.xz) in ~/.local/share/fonts/termcode/<name>/ (macOS:
~/Library/Fonts/termcode); termcode-mono is built in. set makes one your terminal's font,
--size its size (6 to 72 points, like 13 or 13.5), or both: it shows the change to Ghostty's
or kitty's config and asks first (the old file kept as .bak), then has Ghostty reload it
(Linux, over D-Bus; -y agrees to that too) or tells you how to reload the terminal.";

/// Files by name and bytes.
type Files = &'static [(&'static str, &'static [u8])];

/// The fonts termcode carries, by name: their files, each with its license.
const BUILT_IN: &[(&str, Files)] = &[(
    "termcode-mono",
    &[
        ("TermcodeMonoDraft-Regular.ttf", include_bytes!("../../assets/fonts/TermcodeMonoDraft-Regular.ttf")),
        ("OFL.txt", include_bytes!("../../assets/fonts/OFL.txt")),
    ],
)];

/// The most one font file, one license file and all the files of one install may be.
pub(crate) const FONT_CAP: u64 = 64 << 20;
const LICENSE_CAP: u64 = 1 << 20;
const TOTAL_CAP: u64 = 512 << 20;

/// What install takes, for its errors.
const TAKES: &str = "termcode installs .ttf and .otf fonts, a .zip of them or a folder of them (not .woff, .woff2, .ttc or .tar.xz)";

pub fn cli(args: &[String]) -> Result<(), String> {
    let (mut words, mut yes, mut terminal, mut size) = (Vec::new(), false, None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match crate::parse::long_opt(a, &["--yes", "--terminal", "--size", "--help"])?.unwrap_or(a) {
            "--yes" | "-y" => yes = true,
            "--terminal" => terminal = Some(it.next().ok_or(USAGE)?.as_str()),
            "--size" => {
                let v = it.next().ok_or(USAGE)?;
                size = Some(tenths(v).filter(|t| SIZES.contains(t)).ok_or_else(|| format!("--size {v}: a size in points from 6 to 72, like 13 or 13.5"))?);
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            s if s.starts_with('-') => return Err(format!("unknown option {s:?}\n{USAGE}")),
            s => words.push(s),
        }
    }
    let env = |k: &str| std::env::var(k).ok();
    let term = match terminal {
        Some("ghostty") => Ok(Term::Ghostty),
        Some("kitty") => Ok(Term::Kitty),
        Some(t) => return Err(format!("--terminal {t}: ghostty or kitty")),
        None => detect(&env),
    };
    let root = root();
    match words.as_slice() {
        ["install", src] => install(&root, src, yes),
        ["list"] => list(&root, &term, &env),
        ["remove", name] => remove(&root, name, &term, &env, yes),
        ["set", what @ ..] if !what.is_empty() || size.is_some() => set(&root, (!what.is_empty()).then(|| what.join(" ")).as_deref(), size, term, &env, yes),
        [] => {
            println!("{USAGE}");
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

/// termcode's own folder among the user's fonts.
pub(crate) fn root() -> PathBuf {
    if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map_or_else(std::env::temp_dir, PathBuf::from).join("Library/Fonts/termcode")
    } else {
        crate::data_home().join("fonts/termcode")
    }
}

/// `src` checked, shown, and (once agreed) installed as `root/<its name>`.
fn install(root: &Path, src: &str, yes: bool) -> Result<(), String> {
    let (name, pack) = gather(src)?;
    let families = pack.families();
    let n = pack.fonts.len();
    println!("{name}: {n} font{}, {}", if n == 1 { "" } else { "s" }, families.join(", "));
    if let Some(first) = pack.skipped.first() {
        println!("Skipped {}, first {first}", pack.skipped.len());
    }
    match pack.licenses.iter().map(|l| l.0.as_str()).collect::<Vec<_>>().join(", ") {
        l if l.is_empty() => println!("No license file (LICENSE, OFL, COPYING) came with it: check the font's license before you share it."),
        l => println!("License: {l} (installed beside it)"),
    }
    let dest = root.join(&name);
    let q = if dest.exists() { format!("Replace {}?", dest.display()) } else { format!("Install into {}?", dest.display()) };
    if !crate::ext::confirm(&q, yes) {
        return Err("not installed".into());
    }
    let dest = place(root, &name, &pack)?;
    fc_cache(&dest);
    let how = if families.len() == 1 { name } else { "\"<family>\" (one of those above)".into() };
    println!("Installed in {}. To make it your terminal's font: termcode font set {how}", dest.display());
    Ok(())
}

/// What one install takes: fonts (file name, bytes, family), license texts (file name,
/// bytes), what it left out and why, and how much it has read.
#[derive(Default)]
struct Pack {
    fonts: Vec<(String, Vec<u8>, String)>,
    licenses: Vec<(String, Vec<u8>)>,
    skipped: Vec<String>,
    total: u64,
}

impl Pack {
    /// A file taken in: a font if it checks out (else skipped), a license as it is; a
    /// second file of a name already taken skipped. What is kept counts towards TOTAL_CAP,
    /// what is skipped does not (a family's other faces).
    fn take(&mut self, name: String, bytes: Vec<u8>) -> Result<(), String> {
        let kept = if self.fonts.iter().any(|f| f.0 == name) || self.licenses.iter().any(|l| l.0 == name) {
            Err("a second file of that name".to_string())
        } else if is_font(&name) {
            check(&bytes).map(Some)
        } else {
            Ok(None)
        };
        let family = match kept {
            Ok(family) => family,
            Err(why) => {
                self.skipped.push(format!("{name}: {why}"));
                return Ok(());
            }
        };
        self.total += bytes.len() as u64;
        if self.total > TOTAL_CAP {
            return Err(format!("more than {} MiB of fonts in all: install fewer at a time", TOTAL_CAP >> 20));
        }
        match family {
            Some(f) => self.fonts.push((name, bytes, f)),
            None => self.licenses.push((name, bytes)),
        }
        Ok(())
    }

    /// Its fonts' families, each once.
    fn families(&self) -> Vec<String> {
        let mut f: Vec<String> = self.fonts.iter().map(|f| f.2.clone()).collect();
        f.sort();
        f.dedup();
        f
    }
}

/// `src` read: a built-in font's name, a font file, a .zip or a folder (its subfolders
/// too). Its name and pack; an error if no monospace font is in it.
fn gather(src: &str) -> Result<(String, Pack), String> {
    let mut pack = Pack::default();
    let name = if let Some((name, files)) = BUILT_IN.iter().find(|(n, _)| *n == src) {
        for (f, b) in files.iter() {
            pack.take(f.to_string(), b.to_vec())?;
        }
        name.to_string()
    } else {
        let path = std::fs::canonicalize(src).map_err(|e| format!("{src}: {e}"))?;
        let name = slug(&path).ok_or_else(|| format!("{src}: no name to install it under"))?;
        if path.is_dir() {
            walk(&path, &mut pack)?;
        } else if !std::fs::metadata(&path).is_ok_and(|m| m.is_file()) {
            return Err(format!("{src}: not a regular file"));
        } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) {
            unzip(&path, &mut pack)?;
        } else if let Some((file, cap)) = member(&path.to_string_lossy()).filter(|(f, _)| is_font(f)) {
            pack.take(file, read(&path, cap)?)?;
        } else {
            return Err(format!("{src}: {TAKES}"));
        }
        name
    };
    if pack.fonts.is_empty() {
        let why = pack.skipped.first().map(|s| format!(" (skipped {}, first {s})", pack.skipped.len())).unwrap_or_default();
        return Err(format!("{src}: no monospace .ttf or .otf font in it{why}; {TAKES}"));
    }
    Ok((name, pack))
}

/// Whether a file of `len` bytes is within its `cap`.
fn fits(what: &str, len: u64, cap: u64) -> Result<(), String> {
    if len > cap {
        return Err(format!("{what}: bigger than the {} MiB a file may be", cap >> 20));
    }
    Ok(())
}

/// A regular file's bytes (not a FIFO's, which would never end), read once its size
/// (metadata) is within `cap`.
pub(crate) fn read(path: &Path, cap: u64) -> Result<Vec<u8>, String> {
    let err = |e: std::io::Error| format!("{}: {e}", path.display());
    let meta = std::fs::metadata(path).map_err(err)?;
    if !meta.is_file() {
        return Err(format!("{}: not a regular file", path.display()));
    }
    fits(&path.display().to_string(), meta.len(), cap)?;
    std::fs::read(path).map_err(err)
}

/// A folder's fonts and license texts, its subfolders' too (links, FIFOs and other files
/// that are not regular passed over).
fn walk(dir: &Path, pack: &mut Pack) -> Result<(), String> {
    let mut entries: Vec<_> = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let Ok(t) = e.file_type() else { continue };
        if t.is_dir() {
            walk(&e.path(), pack)?;
        } else if let Some((name, cap)) = t.is_file().then(|| member(&e.file_name().to_string_lossy())).flatten() {
            pack.take(name, read(&e.path(), cap)?)?;
        }
    }
    Ok(())
}

/// A .zip's fonts and license texts, each read by itself (`unzip -p`) into memory up to its
/// cap: nothing is unpacked where the zip says, so no name in it reaches outside.
fn unzip(zip: &Path, pack: &mut Pack) -> Result<(), String> {
    // unzip reads the zip's own path as a pattern too: Font[1].zip would open Font1.zip.
    if zip.to_string_lossy().contains(['*', '?', '[', ']', '\\']) {
        return Err(format!("{}: unzip would read the * ? [ ] or \\ in its path as a pattern; rename or move it", zip.display()));
    }
    let list = Command::new("unzip").arg("-Z1").arg(zip).stdin(Stdio::null()).stderr(Stdio::null()).output().map_err(|e| format!("unzip: {e} (install unzip to take a .zip)"))?;
    if !list.status.success() {
        return Err(format!("{}: not a zip unzip can read", zip.display()));
    }
    for entry in String::from_utf8_lossy(&list.stdout).lines() {
        match (member(entry), zip_member(entry)) {
            (None, _) => {}
            (Some(_), None) => pack.skipped.push(format!("{entry}: a name unzip reads as a pattern or an option")),
            (_, Some((name, cap))) => {
                let bytes = capped(Command::new("unzip").arg("-p").arg(zip).arg(entry), cap).map_err(|e| format!("{entry}: {e}"))?;
                pack.take(name, bytes)?;
            }
        }
    }
    Ok(())
}

/// What `cmd` prints, read up to `cap` bytes: more is an error (its pipe closed then, so
/// it ends on its next write).
fn capped(cmd: &mut Command, cap: u64) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    if let Some(out) = child.stdout.take() {
        let _ = out.take(cap + 1).read_to_end(&mut buf);
    }
    let ok = child.wait().is_ok_and(|s| s.success());
    if buf.len() as u64 > cap {
        return Err(format!("bigger than the {} MiB a file may be", cap >> 20));
    }
    if !ok {
        return Err("could not be read".into());
    }
    Ok(buf)
}

/// A font file's name (.ttf, .otf).
fn is_font(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l.ends_with(".ttf") || l.ends_with(".otf")
}

/// A file install takes, by its name (or path): a font or a license text, named by its
/// last part in safe characters; and the most it may be.
fn member(path: &str) -> Option<(String, u64)> {
    let base = path.rsplit('/').next().unwrap_or_default();
    let lower = base.to_ascii_lowercase();
    let cap = if is_font(base) {
        FONT_CAP
    } else if ["license", "licence", "ofl", "copying"].iter().any(|p| lower.starts_with(p)) {
        LICENSE_CAP
    } else {
        return None;
    };
    let clean = base.chars().enumerate().map(|(i, c)| if c.is_ascii_alphanumeric() || (i > 0 && matches!(c, '.' | '-' | '_')) { c } else { '_' }).collect();
    Some((clean, cap))
}

/// A zip entry install takes: as `member`, but not one unzip would read as a pattern
/// (`*?[]\`) or an option (`-…`).
// Known limit: so a variable font's `Name[wght].ttf` in a zip is skipped (it says so).
fn zip_member(entry: &str) -> Option<(String, u64)> {
    member(entry).filter(|_| !entry.starts_with('-') && !entry.contains(['*', '?', '[', ']', '\\']))
}

/// The name a file or folder installs under: its name (a file's without its extension) in
/// lowercase letters, digits and dashes.
fn slug(path: &Path) -> Option<String> {
    let stem = if path.is_dir() { path.file_name() } else { path.file_stem() }?;
    let s: String = stem.to_string_lossy().to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let s = s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    (!s.is_empty()).then(|| s.chars().take(64).collect::<String>().trim_end_matches('-').to_string())
}

/// A name install gives (`slug`): nothing that leaves termcode's font folder.
fn named(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// A font file checked: one TrueType or OpenType font marked fixed-pitch whose printable
/// ASCII characters are all there and all as wide (a coding font). Its family, safe for a
/// config line.
fn check(bytes: &[u8]) -> Result<String, String> {
    if bytes.starts_with(b"ttcf") {
        return Err("a font collection (.ttc): not taken".into());
    }
    if bytes.starts_with(b"wOFF") || bytes.starts_with(b"wOF2") {
        return Err("a web font (.woff, .woff2): not taken".into());
    }
    let face = ttf_parser::Face::parse(bytes, 0).map_err(|_| "not a TrueType or OpenType font".to_string())?;
    // post.isFixedPitch: a Nerd Font's Propo and non-Mono faces have monospace ASCII but
    // wider icons, and are not marked (their panose says monospace all the same).
    if !face.is_monospaced() {
        return Err("not marked fixed-pitch (post table)".into());
    }
    mono(|c| face.glyph_index(c).and_then(|g| face.glyph_hor_advance(g)))?;
    let family = family(&face).ok_or("no family name in it")?;
    safe(&family).map(str::to_string)
}

/// Every printable ASCII character drawn, all one non-zero width (`advance` of each).
fn mono(advance: impl Fn(char) -> Option<u16>) -> Result<(), String> {
    let mut width = None;
    for c in ' '..='~' {
        let a = advance(c).filter(|a| *a > 0).ok_or_else(|| format!("no {c:?} in it"))?;
        let w = *width.get_or_insert(a);
        if a != w {
            return Err(format!("not monospace ({c:?} is {a} wide, ' ' {w})"));
        }
    }
    Ok(())
}

/// Its family: the typographic family (name ID 16) the terminals look up, else the family
/// (ID 1); in English where there is a choice.
fn family(face: &ttf_parser::Face) -> Option<String> {
    let names: Vec<_> = face.names().into_iter().filter(|n| n.is_unicode()).collect();
    [16, 1].into_iter().find_map(|id| {
        let of: Vec<_> = names.iter().filter(|n| n.name_id == id).collect();
        let n = of.iter().find(|n| n.language_id == 0x409).or(of.first())?;
        let s: String = char::decode_utf16(n.name.chunks_exact(2).map(|b| u16::from_be_bytes([b[0], b[1]]))).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect();
        (!s.trim().is_empty()).then_some(s)
    })
}

/// `family` as it goes into a terminal's config line: no line break or other control
/// character (a font named "X\ncommand = …" would add a line), no quote or backslash, not
/// padded, 64 characters at most.
pub(crate) fn safe(family: &str) -> Result<&str, String> {
    let bad = |c: char| c.is_control() || matches!(c, '"' | '\\' | '\u{2028}' | '\u{2029}');
    if family.is_empty() || family.trim() != family || family.chars().count() > 64 || family.chars().any(bad) {
        return Err(format!("{family:?} is not a family name termcode writes into a config"));
    }
    Ok(family)
}

/// `pack` installed as `root/name`: written beside it first, then swapped in, so a write
/// that fails (a full disk) leaves what was there. Its folder.
fn place(root: &Path, name: &str, pack: &Pack) -> Result<PathBuf, String> {
    let dest = root.join(name);
    let new = root.join(format!(".{name}.new-{}", std::process::id()));
    let old = root.join(format!(".{name}.old-{}", std::process::id()));
    let at = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    sweep(root, name);
    let mut files = pack.fonts.iter().map(|(f, b, _)| (f, b)).chain(pack.licenses.iter().map(|(f, b)| (f, b)));
    if let Err(e) = std::fs::create_dir_all(&new).and_then(|()| files.try_for_each(|(f, b)| std::fs::write(new.join(f), b))) {
        let _ = std::fs::remove_dir_all(&new);
        return Err(at(&new, e));
    }
    let had = std::fs::symlink_metadata(&dest).is_ok();
    if let Err(e) = if had { std::fs::rename(&dest, &old) } else { Ok(()) }.and_then(|()| std::fs::rename(&new, &dest)) {
        // What was there put back, if it was moved.
        if had && std::fs::symlink_metadata(&dest).is_err() {
            let _ = std::fs::rename(&old, &dest);
        }
        let _ = std::fs::remove_dir_all(&new);
        return Err(at(&dest, e));
    }
    if had {
        let _ = if std::fs::symlink_metadata(&old).is_ok_and(|m| m.is_dir()) { std::fs::remove_dir_all(&old) } else { std::fs::remove_file(&old) };
    }
    Ok(dest)
}

/// What an install of `name` cut short left beside it (`.<name>.new-*`, `.<name>.old-*`)
/// removed: fontconfig lists it, but `list` and `remove` would never show it.
fn sweep(root: &Path, name: &str) {
    if !named(name) {
        return;
    }
    let (new, old) = (format!(".{name}.new-"), format!(".{name}.old-"));
    for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if n.starts_with(&new) || n.starts_with(&old) {
            let _ = if e.file_type().is_ok_and(|t| t.is_dir()) { std::fs::remove_dir_all(e.path()) } else { std::fs::remove_file(e.path()) };
        }
    }
}

/// fontconfig told of the fonts in `dir` now (Linux; macOS finds them itself).
fn fc_cache(dir: &Path) {
    if !cfg!(target_os = "linux") {
        return;
    }
    let why = match Command::new("fc-cache").arg("-f").arg(dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status() {
        Ok(s) if s.success() => return,
        Ok(s) => format!("fc-cache -f {} failed ({s})", dir.display()),
        Err(e) => format!("fc-cache did not run ({e})"),
    };
    println!("{why}: terminals may not see the change until fontconfig rescans.");
}

/// The fonts termcode installed: name, families, font files.
fn installed(root: &Path) -> Vec<(String, Vec<String>, usize)> {
    let mut v: Vec<_> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().to_str().filter(|n| named(n)).map(str::to_string))
        .map(|n| {
            let (f, c) = families(&root.join(&n));
            (n, f, c)
        })
        .collect();
    v.sort();
    v
}

/// A folder's fonts that check out: their families (each once), and how many fonts.
fn families(dir: &Path) -> (Vec<String>, usize) {
    let mut fams = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let ok = is_font(&e.file_name().to_string_lossy()) && e.metadata().is_ok_and(|m| m.is_file() && m.len() <= FONT_CAP);
        if let Some(f) = ok.then(|| std::fs::read(e.path()).ok()).flatten().and_then(|b| check(&b).ok()) {
            fams.push(f);
        }
    }
    let n = fams.len();
    fams.sort();
    fams.dedup();
    (fams, n)
}

/// `what` as a family: an installed font's (it must have one), else `what` itself.
fn resolve(root: &Path, what: &str) -> Result<String, String> {
    if named(what) && root.join(what).is_dir() {
        return match families(&root.join(what)).0.as_slice() {
            [one] => Ok(one.clone()),
            [] => Err(format!("{what}: no font in {}", root.join(what).display())),
            many => Err(format!("{what} has {} families, set one: {}", many.len(), many.iter().map(|f| format!("termcode font set {f:?}")).collect::<Vec<_>>().join(", "))),
        };
    }
    if BUILT_IN.iter().any(|(n, _)| *n == what) {
        return Err(format!("{what} is not installed: termcode font install {what}"));
    }
    Ok(what.to_string())
}

/// Font `name`'s folder under `root`, unless it holds a terminal's font (`now`).
fn removable(root: &Path, name: &str, now: &[(Term, String)]) -> Result<PathBuf, String> {
    let dir = root.join(name);
    if !named(name) || !std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
        return Err(format!("no font {name:?} installed by termcode (termcode font list)"));
    }
    let families = families(&dir).0;
    if let Some((term, family)) = now.iter().find(|(_, f)| families.iter().any(|x| x.eq_ignore_ascii_case(f))) {
        return Err(format!("{family:?} is {}'s font: set another first (termcode font set <name|family>)", term.name()));
    }
    Ok(dir)
}

/// The fonts termcode installed, a terminal's own marked; the built-in ones not installed.
fn list(root: &Path, term: &Result<Term, String>, env: &dyn Fn(&str) -> Option<String>) -> Result<(), String> {
    let now = in_use(term, env);
    let fonts = installed(root);
    if fonts.is_empty() {
        println!("No fonts installed by termcode in {}.", root.display());
    }
    for (name, families, n) in &fonts {
        let of: Vec<&str> = now.iter().filter(|(_, f)| families.iter().any(|x| x.eq_ignore_ascii_case(f))).map(|(t, _)| t.name()).collect();
        let mark = if of.is_empty() { String::new() } else { format!("  * {}'s font", of.join("'s and ")) };
        println!("{name}  {}  ({n} font{}){mark}", families.join(", "), if *n == 1 { "" } else { "s" });
    }
    let more: Vec<&str> = BUILT_IN.iter().map(|b| b.0).filter(|b| !fonts.iter().any(|f| f.0 == *b)).collect();
    if !more.is_empty() {
        println!("Built in, to install: {}", more.join(", "));
    }
    Ok(())
}

/// Font `name` removed (once agreed), unless it is the terminal's font (or, no terminal
/// known, Ghostty's or kitty's).
fn remove(root: &Path, name: &str, term: &Result<Term, String>, env: &dyn Fn(&str) -> Option<String>, yes: bool) -> Result<(), String> {
    sweep(root, name);
    let dir = removable(root, name, &in_use(term, env))?;
    if let Err(why) = term {
        println!("termcode cannot tell which terminal this is ({why}): it checked Ghostty's and kitty's fonts only.");
    }
    if !crate::ext::confirm(&format!("Remove {}?", dir.display()), yes) {
        return Err("not removed".into());
    }
    std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    fc_cache(root);
    println!("Removed {name}.");
    Ok(())
}

/// The font `family` and the size `size` (tenths of a point) as words: `"X" at 13.5 pt`.
fn described(family: Option<&str>, size: Option<u16>) -> String {
    match (family, size) {
        (Some(f), Some(t)) => format!("{f:?} at {} pt", points(t)),
        (Some(f), None) => format!("{f:?}"),
        (None, Some(t)) => format!("{} pt", points(t)),
        (None, None) => String::new(),
    }
}

/// For a terminal termcode cannot tell: the lines to add for Ghostty and for kitty, and
/// where (a config that cannot be read said so, the other still told), then for any other.
/// `what` is the font as `set` was given it.
pub(crate) fn hint(what: Option<&str>, family: Option<&str>, size: Option<u16>, env: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    let mut lines: Vec<String> = [Term::Ghostty, Term::Kitty]
        .into_iter()
        .map(|t| {
            let args: Vec<String> = what.map(|w| format!("{w:?}")).into_iter().chain(size.map(|s| format!("--size {}", points(s)))).collect();
            let or = format!("(or: termcode font set {} --terminal {})", args.join(" "), t.name().to_lowercase());
            match configs(t, env) {
                Ok(cfgs) => {
                    let set: Vec<String> = changes(&cfgs, t, family, size).1.iter().map(|(f, _, l)| format!("`{l}` in {}", cfgs[*f].0.display())).collect();
                    let set = if set.is_empty() { "(so already)".to_string() } else { set.join(", ") };
                    format!("  {}: {set} {or}", t.name())
                }
                Err(e) => {
                    let set: Vec<String> = family.map(|f| t.line(f)).into_iter().chain(size.map(|s| t.size_line(s))).map(|l| format!("`{l}`")).collect();
                    format!("  {}: {}; its config cannot be read ({e}) {or}", t.name(), set.join(", "))
                }
            }
        })
        .collect();
    lines.push(format!("  another terminal: pick {} in its font settings.", described(family, size)));
    lines
}

/// `what` (an installed font's name, or a family) made the terminal's font and `size`
/// (tenths of a point) its size, either or both: the change to its config shown, then
/// written once agreed, each old file kept; for a terminal termcode does not know, the
/// lines to add.
fn set(root: &Path, what: Option<&str>, size: Option<u16>, term: Result<Term, String>, env: &dyn Fn(&str) -> Option<String>, yes: bool) -> Result<(), String> {
    let family = match what {
        Some(w) => {
            let family = safe(&resolve(root, w)?)?.to_string();
            if !known(&family) {
                return Err(format!("no font of family {family:?} here (termcode font list; fc-list : family)"));
            }
            Some(family)
        }
        None => None,
    };
    let family = family.as_deref();
    let term = match term {
        Ok(t) => t,
        Err(why) => {
            println!("termcode cannot tell which terminal this is ({why}). To make {} its font:", described(family, size));
            for l in hint(what, family, size, env) {
                println!("{l}");
            }
            return Ok(());
        }
    };
    let cfgs = configs(term, env)?;
    let (files, lines) = changes(&cfgs, term, family, size);
    if lines.is_empty() {
        println!("{} is {}'s font already.", described(family, size), term.name());
        return Ok(());
    }
    for (f, _) in &files {
        println!("{}", cfgs[*f].0.display());
        for (_, old, new) in lines.iter().filter(|l| l.0 == *f) {
            match old {
                Some(o) => println!("- {o}\n+ {new}"),
                None => println!("+ {new}   (added at the end)"),
            }
        }
    }
    let baks: Vec<String> = files.iter().map(|(f, _)| &cfgs[*f].0).filter(|p| p.exists()).map(|p| format!("{}.bak", p.display())).collect();
    let keep = if baks.is_empty() { String::new() } else { format!(" (what is there kept as {})", baks.join(", ")) };
    let linux = cfg!(target_os = "linux");
    if let Some(l) = will_reload(term, linux) {
        println!("{l}");
    }
    if !crate::ext::confirm(&format!("Write it{keep}?"), yes) {
        return Err("not set".into());
    }
    let (written, done) = apply_all(&cfgs, &files);
    if done.is_err() {
        for w in &written {
            println!("{w}");
        }
    }
    done?;
    println!("{}", after_write(term, linux, reload_ghostty));
    if size.is_some_and(|s| lines.iter().any(|l| l.2 == term.size_line(s))) {
        println!("{}", reload_size(term));
    }
    Ok(())
}

/// `files` (each by its index in `cfgs`, with its new text) written in turn, each old one
/// kept (`apply`), up to the first that fails: a line for each written, as Settings › Fonts
/// says it, and that failure.
fn apply_all(cfgs: &[(PathBuf, String)], files: &[(usize, String)]) -> (Vec<String>, Result<(), String>) {
    let mut written = Vec::new();
    for (f, text) in files {
        let path = &cfgs[*f].0;
        match apply(path, text) {
            Ok(bak) => {
                let kept = bak.and_then(|b| b.file_name().map(|n| format!(" (the old one kept as {})", n.to_string_lossy()))).unwrap_or_default();
                written.push(format!("Written: {}{kept}.", path.display()));
            }
            Err(e) => return (written, Err(e)),
        }
    }
    (written, Ok(()))
}

/// Whether fontconfig has a font of `family`: true where there is no fontconfig to ask.
fn known(family: &str) -> bool {
    if !cfg!(target_os = "linux") {
        return true;
    }
    // fontconfig's pattern syntax: `-`, `:`, `,` and `\` escaped.
    let escaped: String = family.chars().flat_map(|c| matches!(c, '-' | ':' | ',' | '\\').then_some('\\').into_iter().chain([c])).collect();
    Command::new("fc-list")
        .arg(format!(":family={escaped}"))
        .arg("family")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_or(true, |o| !o.status.success() || !o.stdout.trim_ascii().is_empty())
}

/// fc-list's arguments for the monospace fonts a terminal can use (`fc_mono`): one line
/// each, family, style, index and file. Scalable ones (no bitmap fonts) for Latin text
/// (not Noto Color Emoji or Noto Sans SignWriting, which also say they are monospace).
const FC_MONO: [&str; 3] = ["-f", "%{family[0]}\t%{style[0]}\t%{index}\t%{file}\n", ":spacing=mono:scalable=true:lang=en"];

/// A monospace family fontconfig has: the file (and face in it) its regular style is in,
/// and whether termcode installed it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Mono {
    pub family: String,
    pub file: PathBuf,
    pub index: u32,
    pub ours: bool,
}

/// fontconfig's monospace fonts, as fc-list lists them (`FC_MONO`); "" where it cannot be asked.
pub(crate) fn fc_mono() -> String {
    Command::new("fc-list").args(FC_MONO).stdin(Stdio::null()).stderr(Stdio::null()).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}

/// `fc_mono`'s lines as families, by name: each once, from its regular face where it has
/// one, termcode's own (a file under `root`) marked. A family no config line takes (`safe`)
/// is left out.
pub(crate) fn parse_mono(text: &str, root: &Path) -> Vec<Mono> {
    // Each family with whether its file is the regular face.
    let mut fams: Vec<(Mono, bool)> = Vec::new();
    for l in text.lines() {
        let mut it = l.splitn(4, '\t');
        let (Some(family), Some(style), Some(index), Some(file)) = (it.next(), it.next(), it.next(), it.next()) else { continue };
        if safe(family).is_err() || file.is_empty() {
            continue;
        }
        // A variable font's named instance is (instance << 16) | face.
        let m = Mono { family: family.into(), file: file.into(), index: index.parse::<u32>().unwrap_or(0) & 0xffff, ours: Path::new(file).starts_with(root) };
        let regular = matches!(style, "Regular" | "Book" | "Roman" | "Normal");
        match fams.iter_mut().find(|(f, _)| f.family.eq_ignore_ascii_case(family)) {
            Some((f, was)) => {
                let ours = f.ours || m.ours;
                if regular && !*was {
                    (*f, *was) = (m, true);
                }
                f.ours = ours;
            }
            None => fams.push((m, regular)),
        }
    }
    let mut v: Vec<Mono> = fams.into_iter().map(|f| f.0).collect();
    v.sort_by_key(|m| m.family.to_lowercase());
    v
}

#[cfg(test)]
mod tests;
