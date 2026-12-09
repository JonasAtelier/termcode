//! `termcode font install|list|remove|set`: fonts for the terminal termcode is drawn in.
//! The terminal draws every glyph with its own font (no escape sequence changes it), so
//! termcode installs fonts for the user and `set` writes the terminal's config (Ghostty,
//! kitty), or prints the line for any other. Nothing here prints but the CLI.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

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
fn cell_adj(term: Term, v: &str) -> Option<(f32, f32)> {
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
fn in_use(term: &Result<Term, String>, env: &dyn Fn(&str) -> Option<String>) -> Vec<(Term, String)> {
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
fn font_line<'a>(texts: &[&'a str], term: Term) -> Option<(usize, usize, &'a str)> {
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
fn put(text: &str, at: Option<usize>, new: &str) -> (String, Option<String>) {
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

#[cfg(test)]
mod tests {
    use super::*;

    const MONO: &[u8] = include_bytes!("../../assets/fonts/TermcodeMonoDraft-Regular.ttf");

    #[test]
    fn font_options_abbreviate() {
        let a = |v: &[&str]| cli(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(a(&["--he"]), Ok(()), "the usage");
        assert_eq!(a(&["set", "x", "--term", "foot"]), Err("--terminal foot: ghostty or kitty".into()));
        assert_eq!(a(&["set", "x", "--te", "--y"]), Err("--terminal --y: ghostty or kitty".into()), "a value is never expanded");
        assert!(a(&["--bogus"]).unwrap_err().starts_with("unknown option \"--bogus\""));
        // --size: checked before any config is read; a dot, whatever the locale; 6 to 72.
        let bad = |v: &str| Err(format!("--size {v}: a size in points from 6 to 72, like 13 or 13.5"));
        assert_eq!(a(&["set", "--si", "13,5"]), bad("13,5"));
        assert_eq!(a(&["set", "x", "--s", "73"]), bad("73"));
        assert_eq!(a(&["set", "--size", "--y"]), bad("--y"), "a value is never expanded");
        assert_eq!(a(&["set"]), Err(USAGE.into()), "a font, a size or both");
    }

    /// `edit` as `set` makes it for the font alone: `text` with its font line set to `family`.
    fn edit(text: &str, term: Term, family: &str) -> (String, Option<String>) {
        put(text, font_line(&[text], term).map(|l| l.1), &term.line(family))
    }

    #[test]
    fn a_cell_heights_adjustment_reads_as_each_terminal_writes_it() {
        let cfg = |t: &str| vec![(PathBuf::from("c"), t.to_string())];
        let g = cfg("font-size = 10.5\nadjust-cell-height = 10%\nadjust-cell-height = 20%\n");
        assert_eq!(cell_height(&g, Term::Ghostty), Some((1.2, 0.0)), "the last one");
        assert_eq!(cell_height(&cfg("adjust-cell-height = 2\nadjust-cell-height =\n"), Term::Ghostty), None, "an empty one resets it");
        assert_eq!((cell_adj(Term::Ghostty, "-3"), cell_adj(Term::Ghostty, "2.5")), (Some((1.0, -3.0)), None), "whole pixels, as Ghostty takes them");
        let k = cfg("modify_font underline_position 2\nmodify_font cell_height 110%\n");
        assert_eq!(cell_height(&k, Term::Kitty), Some((1.1, 0.0)), "of the height, the cell_height one");
        assert_eq!([cell_adj(Term::Kitty, "2px"), cell_adj(Term::Kitty, "3pt"), cell_adj(Term::Kitty, "3")], [Some((1.0, 2.0)), Some((1.0, 4.0)), Some((1.0, 4.0))]);
        assert_eq!([cell_height(&cfg("font-size = 12\n"), Term::Ghostty), cell_adj(Term::Ghostty, "x%")], [None, None]);
    }

    #[test]
    fn sizes_are_tenths_of_a_point_written_with_a_dot() {
        assert_eq!([tenths("13"), tenths("13.5"), tenths(" 12.0 "), tenths("10.25"), tenths("1e1")], [Some(130), Some(135), Some(120), Some(103), Some(100)]);
        for bad in ["13,5", "abc", "", "NaN", "inf", "-5", "0"] {
            assert_eq!(tenths(bad), None, "{bad:?}");
        }
        assert_eq!((points(130), points(135), points(60)), ("13".to_string(), "13.5".to_string(), "6".to_string()));
        assert_eq!((Term::Ghostty.size_line(135), Term::Kitty.size_line(120)), ("font-size = 13.5".to_string(), "font_size 12".to_string()));
        // Each platform's, tested on any (Ghostty's on Linux from `ghostty +show-config
        // --default`, 1.4.0; on macOS unverified); the platform's own is one of them.
        assert_eq!([Term::Ghostty, Term::Kitty].map(|t| [t.default_size_for(false), t.default_size_for(true)]), [[120, 130], [110, 110]]);
        assert_eq!(Term::Ghostty.default_size(), Term::Ghostty.default_size_for(cfg!(target_os = "macos")));
    }

    #[test]
    fn the_size_is_changed_where_it_counts_with_the_font_in_one_go() {
        // Ghostty's two configs, in its order (none there: the first takes what is added).
        let cfgs = |a: &str, b: &str| vec![(PathBuf::from("/nonexistent-termcode-test/config"), a.to_string()), (PathBuf::from("/nonexistent-termcode-test/config.ghostty"), b.to_string())];
        let g = Term::Ghostty;
        // The last font-size counts (the first font-family): each changed where it is.
        let c = cfgs("font-family = A\nfont-size = 10\n", "font-size = 11\n");
        assert_eq!(size(&c, g), Some(110));
        let (files, lines) = changes(&c, g, Some("B"), Some(140));
        assert_eq!(files, [(0, "font-family = B\nfont-size = 10\n".to_string()), (1, "font-size = 14\n".to_string())]);
        assert_eq!(lines, [(0, Some("font-family = A".to_string()), "font-family = B".to_string()), (1, Some("font-size = 11".to_string()), "font-size = 14".to_string())]);
        // In one file: one new text with both.
        let (files, lines) = changes(&cfgs("font-family = A\nfont-size = 10.5\n", ""), g, Some("B"), Some(140));
        assert_eq!((files, lines.len()), (vec![(0, "font-family = B\nfont-size = 14\n".to_string())], 2));
        // The same size written otherwise, or the font already: nothing.
        assert_eq!(changes(&cfgs("font-family = A\nfont-size = 14.0\n", ""), g, Some("A"), Some(140)), (vec![], vec![]));
        // Unset: the terminal's default, which is nothing to write; another size is added.
        let c = cfgs("font-family = A\n", "");
        assert_eq!(size(&c, g), None);
        assert!(changes(&c, g, None, Some(g.default_size())).1.is_empty());
        let other = if g.default_size() == 140 { 150 } else { 140 };
        assert_eq!(changes(&c, g, None, Some(other)), (vec![(0, format!("font-family = A\n{}\n", g.size_line(other)))], vec![(0, None, g.size_line(other))]));
        // An empty one resets it; what is not a number is no size.
        assert_eq!(size(&cfgs("font-size = 10\n", "font-size =\n"), g), None);
        assert_eq!(size(&cfgs("font-size = big\n", ""), g), None);
        // kitty: its own syntax, the last one counts.
        let k = vec![(PathBuf::from("/nonexistent-termcode-test/kitty.conf"), "font_size 11.0\nfont_family X\nfont_size 10\n".to_string())];
        assert_eq!(size(&k, Term::Kitty), Some(100));
        assert_eq!(changes(&k, Term::Kitty, None, Some(135)).0, [(0, "font_size 11.0\nfont_family X\nfont_size 13.5\n".to_string())]);
    }

    #[test]
    fn set_writes_a_size_alone_keeping_the_old_config() {
        let home = tmp("setsize");
        let v = vars(&[("HOME", home.to_str().unwrap())]);
        let conf = home.join(".config/kitty/kitty.conf");
        std::fs::create_dir_all(conf.parent().unwrap()).unwrap();
        std::fs::write(&conf, "font_family X\nfont_size 11.0\n").unwrap();
        assert_eq!(set(&home.join("fonts"), None, Some(135), Ok(Term::Kitty), &v, true), Ok(()));
        assert_eq!(std::fs::read_to_string(&conf).unwrap(), "font_family X\nfont_size 13.5\n");
        assert_eq!(std::fs::read_to_string(home.join(".config/kitty/kitty.conf.bak")).unwrap(), "font_family X\nfont_size 11.0\n");
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn a_write_that_fails_part_way_says_what_it_wrote_before_it() {
        // Ghostty's font in config, its size in config.ghostty, whose backup cannot be made
        // (a folder where its .bak goes): config is written, then config.ghostty fails.
        let d = tmp("partway");
        let cfgs = vec![(d.join("config"), "font-family = A\n".to_string()), (d.join("config.ghostty"), "font-size = 11\n".to_string())];
        for (p, t) in &cfgs {
            std::fs::write(p, t).unwrap();
        }
        std::fs::create_dir(d.join("config.ghostty.bak")).unwrap();
        let (files, _) = changes(&cfgs, Term::Ghostty, Some("B"), Some(140));
        let (written, done) = apply_all(&cfgs, &files);
        let e = done.unwrap_err();
        assert!(e.starts_with(&format!("{}: ", d.join("config.ghostty").display())), "{e}");
        assert_eq!(written, [format!("Written: {} (the old one kept as config.bak).", d.join("config").display())], "as Settings › Fonts says it");
        assert_eq!(std::fs::read_to_string(d.join("config")).unwrap(), "font-family = B\n");
        assert_eq!(std::fs::read_to_string(d.join("config.ghostty")).unwrap(), "font-size = 11\n");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn how_to_see_a_new_size_is_the_platform_s() {
        // Both platforms' text, tested on any: Linux's key, elsewhere the action named.
        assert!(reload_size_for(Term::Ghostty, true).contains("ctrl+0"));
        assert!(reload_size_for(Term::Ghostty, false).contains("Ghostty's reset_font_size action"));
        assert!([true, false].iter().all(|&l| reload_size_for(Term::Kitty, l).contains("kitty's change_font_size all 0 action")));
        for t in [Term::Ghostty, Term::Kitty] {
            assert_eq!(reload_size(t), reload_size_for(t, cfg!(target_os = "linux")), "the platform's own");
        }
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("termcode-font-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn vars(v: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let m: std::collections::HashMap<String, String> = v.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        move |k: &str| m.get(k).cloned()
    }

    #[test]
    fn a_font_is_checked_for_its_kind_its_widths_and_its_family() {
        assert_eq!(check(MONO), Ok("Termcode Mono Draft".to_string()));
        assert!(check(b"not a font at all").unwrap_err().contains("not a TrueType or OpenType font"));
        assert!(check(b"ttcf\0\x01\0\0").unwrap_err().contains(".ttc"));
        assert!(check(b"wOF2\0\x01\0\0").unwrap_err().contains(".woff"));
        // Not marked fixed-pitch (post.isFixedPitch 0): a Nerd Font's Propo or non-Mono face,
        // whose ASCII is monospace but whose icons are wider.
        let mut propo = MONO.to_vec();
        let tables = usize::from(u16::from_be_bytes([propo[4], propo[5]]));
        let post = (0..tables).map(|i| 12 + 16 * i).find(|&r| &propo[r..r + 4] == b"post").map(|r| u32::from_be_bytes(propo[r + 8..r + 12].try_into().unwrap()) as usize).unwrap();
        propo[post + 12..post + 16].fill(0);
        assert!(check(&propo).unwrap_err().contains("fixed-pitch"));
        assert_eq!(mono(|_| Some(600)), Ok(()));
        assert!(mono(|c| Some(if c == 'i' { 300 } else { 600 })).unwrap_err().contains("not monospace"));
        assert!(mono(|c| (c != '~').then_some(600)).unwrap_err().contains("'~'"));
        assert!(mono(|_| Some(0)).is_err(), "no width is no glyph");
    }

    #[test]
    fn fontconfig_s_monospace_fonts_are_one_entry_a_family_from_its_regular_face() {
        // Latin text only: without :lang=en, Noto Color Emoji and Noto Sans SignWriting list too.
        assert!(FC_MONO.contains(&":spacing=mono:scalable=true:lang=en"), "{FC_MONO:?}");
        let root = Path::new("/home/u/.local/share/fonts/termcode");
        let jb = |f: &str| format!("{}/jetbrainsmono/{f}", root.display());
        let out = [
            "DejaVu Sans Mono\tBold\t0\t/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf".to_string(),
            "DejaVu Sans Mono\tBook\t0\t/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf".into(),
            "Courier 10 Pitch\tRegular\t0\t/usr/share/fonts/X11/Type1/c0419bt_.pfb".into(),
            "JetBrains Mono\tItalic\t0\t/usr/share/fonts/truetype/jetbrains-mono/JetBrainsMono-Italic.ttf".into(),
            "JetBrains Mono\tRegular\t0\t/usr/share/fonts/truetype/jetbrains-mono/JetBrainsMono-Regular.ttf".into(),
            format!("JetBrainsMono Nerd Font\tBold\t0\t{}", jb("JetBrainsMonoNerdFont-Bold.ttf")),
            format!("JetBrainsMono Nerd Font\tRegular\t0\t{}", jb("JetBrainsMonoNerdFont-Regular.ttf")),
            format!("JetBrainsMono Nerd Font Mono\tRegular\t0\t{}", jb("JetBrainsMonoNerdFontMono-Regular.ttf")),
            format!("JetBrainsMonoNL Nerd Font\tRegular\t0\t{}", jb("JetBrainsMonoNLNerdFont-Regular.ttf")),
            format!("JetBrainsMonoNL Nerd Font Mono\tRegular\t0\t{}", jb("JetBrainsMonoNLNerdFontMono-Regular.ttf")),
            "Liberation Mono\tRegular\t0\t/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf".into(),
            "Nimbus Mono PS\tRegular\t0\t/usr/share/fonts/opentype/urw-base35/NimbusMonoPS-Regular.otf".into(),
            "Noto Mono\tRegular\t0\t/usr/share/fonts/truetype/noto/NotoMono-Regular.ttf".into(),
            "Ubuntu Mono\tRegular\t0\t/usr/share/fonts/truetype/ubuntu/UbuntuMono-R.ttf".into(),
            // A variable font's named instance: its face is the index's low 16 bits.
            "Ubuntu Sans Mono\tRegular\t196608\t/usr/share/fonts/truetype/ubuntu/UbuntuSansMono[wght].ttf".into(),
            // A family no config line takes, and a line that is not fc-list's.
            "Quote\"d Mono\tRegular\t0\t/x.ttf".into(),
            "garbage".into(),
        ]
        .join("\n");
        let got = parse_mono(&out, root);
        let names: Vec<&str> = got.iter().map(|m| m.family.as_str()).collect();
        assert_eq!(names, ["Courier 10 Pitch", "DejaVu Sans Mono", "JetBrains Mono", "JetBrainsMono Nerd Font", "JetBrainsMono Nerd Font Mono", "JetBrainsMonoNL Nerd Font", "JetBrainsMonoNL Nerd Font Mono", "Liberation Mono", "Nimbus Mono PS", "Noto Mono", "Ubuntu Mono", "Ubuntu Sans Mono"]);
        let of = |n: &str| got.iter().find(|m| m.family == n).unwrap();
        assert_eq!(of("DejaVu Sans Mono").file, Path::new("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"), "Book is its regular face");
        assert!(of("JetBrains Mono").file.ends_with("JetBrainsMono-Regular.ttf"), "not the italic listed first");
        assert_eq!((of("Ubuntu Sans Mono").index, of("Ubuntu Mono").index), (0, 0));
        let ours: Vec<&str> = got.iter().filter(|m| m.ours).map(|m| m.family.as_str()).collect();
        assert_eq!(ours, ["JetBrainsMono Nerd Font", "JetBrainsMono Nerd Font Mono", "JetBrainsMonoNL Nerd Font", "JetBrainsMonoNL Nerd Font Mono"], "installed by termcode");
        assert!(parse_mono("", root).is_empty(), "no fontconfig: none");
    }

    #[test]
    fn how_to_reload_is_the_platform_s() {
        // Both platforms' text, tested on any: Linux's keys, elsewhere the actions named.
        assert!(reload_for(Term::Ghostty, true).contains("ctrl+shift+,") && reload_for(Term::Kitty, true).contains("ctrl+shift+F5"));
        assert!(reload_for(Term::Ghostty, false).contains("Ghostty's reload_config action") && reload_for(Term::Kitty, false).contains("kitty's reload_config_file action"));
    }

    #[test]
    fn ghostty_on_linux_reloads_after_a_write_else_how_to_is_said() {
        // Said before the write: Ghostty on Linux only.
        assert!(will_reload(Term::Ghostty, true).is_some_and(|l| l.contains("Ghostty reload its config now")));
        assert_eq!([will_reload(Term::Ghostty, false), will_reload(Term::Kitty, true), will_reload(Term::Kitty, false)], [None; 3]);
        // After it: reloaded, or not (how to, as before).
        assert_eq!(after_write(Term::Ghostty, true, || true), "Ghostty reloaded its config: the change shows now.");
        let failed = after_write(Term::Ghostty, true, || false);
        assert!(failed.starts_with("Ghostty did not reload") && failed.ends_with(reload_for(Term::Ghostty, true)), "{failed}");
        // Elsewhere: how to, never asked.
        for (t, linux) in [(Term::Ghostty, false), (Term::Kitty, true), (Term::Kitty, false)] {
            assert_eq!(after_write(t, linux, || unreachable!("{t:?} {linux}: asked")), reload_for(t, linux));
        }
        // A test never reaches the bus.
        assert!(!reload_ghostty());
    }

    #[test]
    fn a_family_that_could_add_a_config_line_is_refused() {
        assert_eq!(safe("JetBrainsMono Nerd Font Mono"), Ok("JetBrainsMono Nerd Font Mono"));
        let long = "x".repeat(65);
        for bad in ["", " Padded", "Two\nlines", "X\rcommand = sh", "Quote\"d", "Back\\slash", "Tab\tbed", "Line\u{2028}sep", long.as_str()] {
            assert!(safe(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn names_are_made_safe_before_they_reach_the_disk() {
        assert_eq!(slug(Path::new("/d/JetBrainsMono.zip")), Some("jetbrainsmono".into()));
        assert_eq!(slug(Path::new("/d/Fira Code_v6.2.zip")), Some("fira-code-v6-2".into()));
        assert_eq!(slug(Path::new("/d/....zip")), None);
        assert!(named("termcode-mono") && !named("..") && !named("a/b") && !named("") && !named("Upper"));
        // Fonts and licenses, by their name's last part in safe characters; nothing else.
        assert_eq!(member("fonts/ttf/A-Regular.ttf"), Some(("A-Regular.ttf".into(), FONT_CAP)));
        assert_eq!(member("../../evil.OTF"), Some(("evil.OTF".into(), FONT_CAP)));
        assert_eq!(member("x/a b$.ttf"), Some(("a_b_.ttf".into(), FONT_CAP)));
        assert_eq!(member(".hidden.ttf"), Some(("_hidden.ttf".into(), FONT_CAP)));
        assert_eq!(member("LICENSE"), Some(("LICENSE".into(), LICENSE_CAP)));
        assert_eq!(member("OFL.txt"), Some(("OFL.txt".into(), LICENSE_CAP)));
        for none in ["README.md", "fonts/", "a.woff2", "a.ttc", "a.tar.xz"] {
            assert_eq!(member(none), None, "{none}");
        }
        // What unzip would read as a pattern or an option is left out of a zip.
        assert_eq!(zip_member("fonts/A.ttf"), Some(("A.ttf".into(), FONT_CAP)));
        for none in ["-d.ttf", "x[wght].ttf", "a*.ttf", "a?.ttf", "a\\b.ttf"] {
            assert_eq!(zip_member(none), None, "{none}");
        }
    }

    #[test]
    fn what_is_read_stays_within_its_caps() {
        let head = |n: &str, cap| capped(Command::new("head").args(["-c", n, "/dev/zero"]), cap);
        assert_eq!(head("100", 100).map(|b| b.len()), Ok(100));
        assert!(head("100", 10).unwrap_err().contains("bigger"));
        assert!(capped(&mut Command::new("false"), 10).is_err());
        assert!(fits("big.ttf", FONT_CAP + 1, FONT_CAP).is_err() && fits("ok.ttf", FONT_CAP, FONT_CAP).is_ok());
        // What is kept counts towards all of it, not what is skipped (a family's other faces).
        let mut p = Pack { total: TOTAL_CAP - 10, ..Pack::default() };
        assert_eq!(p.take("Junk.ttf".into(), vec![0; 100]), Ok(()), "skipped, so not counted");
        assert!(p.take("Mono.ttf".into(), MONO.to_vec()).unwrap_err().contains("in all"));
    }

    #[test]
    fn install_takes_a_folder_s_monospace_fonts_and_licenses_and_remove_takes_them_away() {
        let (root, src) = (tmp("root"), tmp("src"));
        std::fs::create_dir_all(src.join("ttf")).unwrap();
        std::fs::write(src.join("ttf/Mono-Regular.ttf"), MONO).unwrap();
        std::fs::write(src.join("Junk.ttf"), b"not a font").unwrap();
        std::fs::write(src.join("OFL.txt"), b"license").unwrap();
        std::fs::write(src.join("README.md"), b"readme").unwrap();
        // Not a regular file (a FIFO would never end): passed over in a folder, refused alone.
        assert!(Command::new("mkfifo").arg(src.join("Pipe.ttf")).status().unwrap().success());
        assert!(gather(src.join("Pipe.ttf").to_str().unwrap()).err().unwrap_or_default().contains("not a regular file"));
        let (name, pack) = gather(src.to_str().unwrap()).unwrap();
        assert_eq!(name, format!("termcode-font-src-{}", std::process::id()));
        assert_eq!(pack.fonts.iter().map(|f| (f.0.as_str(), f.2.as_str())).collect::<Vec<_>>(), [("Mono-Regular.ttf", "Termcode Mono Draft")]);
        assert_eq!(pack.licenses.iter().map(|l| l.0.as_str()).collect::<Vec<_>>(), ["OFL.txt"]);
        assert_eq!(pack.skipped.len(), 1, "{:?}", pack.skipped);
        assert!(pack.skipped[0].starts_with("Junk.ttf: not a TrueType"), "{:?}", pack.skipped);
        let dest = place(&root, "mine", &pack).unwrap();
        assert!(dest.join("Mono-Regular.ttf").is_file() && dest.join("OFL.txt").is_file() && !dest.join("Junk.ttf").exists());
        assert_eq!(installed(&root), [("mine".to_string(), vec!["Termcode Mono Draft".to_string()], 1)]);
        assert_eq!(resolve(&root, "mine"), Ok("Termcode Mono Draft".into()));
        assert_eq!(resolve(&root, "Some Family"), Ok("Some Family".into()), "else a family's name");
        assert!(resolve(&root, "termcode-mono").unwrap_err().contains("not installed"));
        // Not the terminal's font, nothing outside the root.
        let now = [(Term::Kitty, "Other Mono".to_string()), (Term::Ghostty, "termcode mono draft".to_string())];
        assert!(removable(&root, "mine", &now).unwrap_err().contains("Ghostty's font"));
        assert!(removable(&root, "..", &[]).is_err() && removable(&root, "other", &[]).is_err());
        assert_eq!(removable(&root, "mine", &now[..1]), Ok(dest));
        // No monospace font in it, or a kind of file not taken: an error.
        std::fs::remove_file(src.join("ttf/Mono-Regular.ttf")).unwrap();
        assert!(gather(src.to_str().unwrap()).err().unwrap_or_default().contains("no monospace"));
        for f in ["a.woff2", "a.ttc", "a.tar.xz"] {
            std::fs::write(src.join(f), b"x").unwrap();
            assert!(gather(src.join(f).to_str().unwrap()).err().unwrap_or_default().contains(".woff2, .ttc or .tar.xz"), "{f}");
        }
        // Built in: the font and its license, from termcode itself.
        let (name, pack) = gather("termcode-mono").unwrap();
        assert_eq!((name.as_str(), pack.fonts.len(), pack.licenses[0].0.as_str()), ("termcode-mono", 1, "OFL.txt"));
        for d in [root, src] {
            std::fs::remove_dir_all(d).unwrap();
        }
    }

    #[test]
    fn the_terminal_is_found_through_herdr_but_not_over_ssh() {
        let d = |v: &[(&str, &str)]| detect(&vars(v));
        assert_eq!(d(&[("TERM_PROGRAM", "ghostty")]), Ok(Term::Ghostty));
        assert_eq!(d(&[("TERM", "xterm-ghostty")]), Ok(Term::Ghostty));
        assert_eq!(d(&[("TERM", "xterm-kitty"), ("KITTY_WINDOW_ID", "1")]), Ok(Term::Kitty));
        // herdr (as on the machine termcode is made on) and tmux: the terminal's variables.
        let herdr = [("TERM_PROGRAM", "herdr"), ("TERM", "xterm-256color"), ("HERDR_ENV", "1"), ("GHOSTTY_RESOURCES_DIR", "/snap/ghostty/current/share/ghostty")];
        assert_eq!(d(&herdr), Ok(Term::Ghostty));
        assert_eq!(d(&[("TERM_PROGRAM", "tmux"), ("KITTY_PID", "7")]), Ok(Term::Kitty));
        // Another terminal started from a Ghostty shell keeps Ghostty's variables.
        assert_eq!(d(&[("TERM_PROGRAM", "WezTerm"), ("GHOSTTY_BIN_DIR", "/x")]), Err("WezTerm".into()));
        assert_eq!(d(&[("TERM_PROGRAM", "termcode")]), Err("termcode".into()), "termcode's terminal hides the outer one's");
        assert!(d(&[("TERM_PROGRAM", "ghostty"), ("SSH_CONNECTION", "a b c d")]).unwrap_err().contains("SSH"));
        assert!(d(&[]).is_err());
    }

    #[test]
    fn configs_are_found_where_the_terminals_read_them() {
        let p = |t, v: &[(&str, &str)]| configs(t, &vars(v)).unwrap().into_iter().map(|c| c.0).collect::<Vec<_>>();
        let none = "/nonexistent-termcode-test";
        assert_eq!(p(Term::Ghostty, &[("HOME", none)]), [Path::new(none).join(".config/ghostty/config"), Path::new(none).join(".config/ghostty/config.ghostty")], "in Ghostty's order");
        assert_eq!(p(Term::Kitty, &[("HOME", none), ("XDG_CONFIG_HOME", "/nonexistent-x")]), [Path::new("/nonexistent-x/kitty/kitty.conf")]);
        assert_eq!(p(Term::Kitty, &[("HOME", none), ("KITTY_CONFIG_DIRECTORY", "/nonexistent-k")]), [Path::new("/nonexistent-k/kitty.conf")]);
    }

    #[test]
    fn ghostty_s_two_configs_are_read_in_its_order_and_the_font_changed_where_it_is_set() {
        let home = tmp("both");
        let v = vars(&[("HOME", home.to_str().unwrap())]);
        let dir = home.join(".config/ghostty");
        std::fs::create_dir_all(&dir).unwrap();
        // The font now, the file set changes and its new text, the line it replaces.
        let case = |config: Option<&str>, ghostty: Option<&str>| {
            for (f, t) in [("config", config), ("config.ghostty", ghostty)] {
                match t {
                    Some(t) => std::fs::write(dir.join(f), t).unwrap(),
                    None => {
                        let _ = std::fs::remove_file(dir.join(f));
                    }
                }
            }
            let cfgs = configs(Term::Ghostty, &v).unwrap();
            let (files, lines) = changes(&cfgs, Term::Ghostty, Some("Gamma Mono"), None);
            let ((f, new), old) = (files[0].clone(), lines[0].1.clone());
            (font(&cfgs, Term::Ghostty), cfgs[f].0.file_name().unwrap().to_string_lossy().into_owned(), new, old)
        };
        // Ghostty reads config, then config.ghostty: the first font-family is the font.
        let (now, file, new, old) = case(Some("font-family = Alpha Mono\n"), Some("font-family = Beta Mono\n"));
        assert_eq!((now.as_deref(), file.as_str(), new.as_str(), old.as_deref()), (Some("Alpha Mono"), "config", "font-family = Gamma Mono\n", Some("font-family = Alpha Mono")));
        let (now, file, ..) = case(Some("font-family = Alpha Mono\n"), Some("font-size = 10\n"));
        assert_eq!((now.as_deref(), file.as_str()), (Some("Alpha Mono"), "config"));
        let (now, file, ..) = case(Some("font-size = 10\n"), Some("font-family = Beta Mono\n"));
        assert_eq!((now.as_deref(), file.as_str()), (Some("Beta Mono"), "config.ghostty"));
        // An empty one in the second empties the list: the one after it is the font.
        let (now, file, ..) = case(Some("font-family = Alpha Mono\n"), Some("font-family = \"\"\nfont-family = Beta Mono\n"));
        assert_eq!((now.as_deref(), file.as_str()), (Some("Beta Mono"), "config.ghostty"));
        // In neither: added to config.ghostty if it is there, else to config (made if need be).
        assert_eq!(case(Some(""), Some("")).1, "config.ghostty");
        assert_eq!(case(Some(""), None).1, "config");
        let (now, file, new, _) = case(None, None);
        assert_eq!((now, file.as_str(), new.as_str()), (None, "config", "font-family = Gamma Mono\n"));
        // The font already: nothing to change.
        std::fs::write(dir.join("config"), "font-family = Gamma Mono\n").unwrap();
        assert!(changes(&configs(Term::Ghostty, &v).unwrap(), Term::Ghostty, Some("Gamma Mono"), None).1.is_empty());
        // No terminal known (as in termcode's own terminal): Ghostty's and kitty's fonts both count.
        std::fs::create_dir_all(home.join(".config/kitty")).unwrap();
        std::fs::write(home.join(".config/kitty/kitty.conf"), "font_family Delta Mono\n").unwrap();
        let both = [(Term::Ghostty, "Gamma Mono".to_string()), (Term::Kitty, "Delta Mono".to_string())];
        assert_eq!(in_use(&Err("termcode".into()), &v), both);
        assert_eq!(in_use(&Ok(Term::Kitty), &v), both[1..]);
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn set_changes_the_font_line_and_nothing_else() {
        let ghostty = "# font-family = Commented\nfont-size = 10.5\nfont-family = JetBrainsMono Nerd Font\nfont-family-bold = X Bold\nfont-family = Noto Color Emoji\n";
        let (new, old) = edit(ghostty, Term::Ghostty, "Termcode Mono Draft");
        assert_eq!(new, ghostty.replace("font-family = JetBrainsMono Nerd Font\n", "font-family = Termcode Mono Draft\n"));
        assert_eq!(old.as_deref(), Some("font-family = JetBrainsMono Nerd Font"));
        assert_eq!(font_line(&[&new], Term::Ghostty).map(|l| l.2), Some("Termcode Mono Draft"), "the first one is the font, the rest fallbacks");
        // Ghostty's reset (an empty value) is not the font; quotes are not part of it.
        let quoted = "font-family = \"\"\nfont-family=\"A B\"\r\n";
        assert_eq!(font_line(&[quoted], Term::Ghostty).map(|l| l.2), Some("A B"));
        assert_eq!(edit(quoted, Term::Ghostty, "C").0, "font-family = \"\"\nfont-family = C\r\n");
        // None: added at the end, after the newline the file lacked.
        assert_eq!(edit("font-size = 12", Term::Ghostty, "C"), ("font-size = 12\nfont-family = C\n".into(), None));
        assert_eq!(edit("", Term::Kitty, "C"), ("font_family C\n".into(), None));
        // kitty: the last one counts.
        let (new, old) = edit("font_family A\nbold_font auto\n  font_family   B  \nfont_size 11\n", Term::Kitty, "C");
        assert_eq!(new, "font_family A\nbold_font auto\nfont_family C\nfont_size 11\n");
        assert_eq!(old.as_deref(), Some("font_family   B"));
    }

    #[test]
    fn the_config_is_written_in_place_its_old_text_kept_beside_it() {
        let d = tmp("cfg");
        let (real, link) = (d.join("dotfiles-config"), d.join("config"));
        std::fs::write(&real, "font-family = A\n").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert_eq!(apply(&link, "font-family = B\n"), Ok(Some(d.join("config.bak"))));
        assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink(), "a dotfiles link stays a link");
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "font-family = B\n");
        assert_eq!(std::fs::read_to_string(d.join("config.bak")).unwrap(), "font-family = A\n");
        // No file yet: made, with its folder; nothing to keep.
        assert_eq!(apply(&d.join("new/kitty.conf"), "font_family C\n"), Ok(None));
        assert_eq!(std::fs::read_to_string(d.join("new/kitty.conf")).unwrap(), "font_family C\n");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn the_old_copy_of_a_read_only_config_does_not_stop_the_next_one() {
        use std::os::unix::fs::PermissionsExt;
        let d = tmp("readonly");
        let (cfg, bak) = (d.join("config"), d.join("config.bak"));
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        // A read-only config: its old copy is the owner's to write (not read-only as it is).
        std::fs::write(&cfg, "font-family = A\n").unwrap();
        std::fs::set_permissions(&cfg, std::fs::Permissions::from_mode(0o444)).unwrap();
        let _ = apply(&cfg, "font-family = B\n");
        assert_eq!((std::fs::read_to_string(&bak).unwrap().as_str(), mode(&bak) & 0o200), ("font-family = A\n", 0o200));
        // An old copy left read-only (as `font set` made them until now) is replaced all the
        // same, once the config may be written.
        std::fs::set_permissions(&bak, std::fs::Permissions::from_mode(0o444)).unwrap();
        std::fs::set_permissions(&cfg, std::fs::Permissions::from_mode(0o644)).unwrap();
        std::fs::write(&cfg, "font-family = C\n").unwrap();
        assert_eq!(apply(&cfg, "font-family = D\n"), Ok(Some(bak.clone())));
        assert_eq!(std::fs::read_to_string(&bak).unwrap(), "font-family = C\n");
        // A private config's copy stays private.
        std::fs::set_permissions(&cfg, std::fs::Permissions::from_mode(0o600)).unwrap();
        apply(&cfg, "font-family = E\n").unwrap();
        assert_eq!(mode(&bak), 0o600);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_zip_whose_path_unzip_would_read_as_a_pattern_is_refused() {
        let d = tmp("zipname");
        // unzip would open Font1.zip for Font[1].zip.
        std::fs::write(d.join("Font[1].zip"), b"PK").unwrap();
        std::fs::write(d.join("Font1.zip"), b"PK").unwrap();
        let e = gather(d.join("Font[1].zip").to_str().unwrap()).err().unwrap_or_default();
        assert!(e.contains("pattern"), "{e}");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_failed_install_leaves_the_installed_font_as_it_was() {
        let root = tmp("place");
        let (_, pack) = gather("termcode-mono").unwrap();
        let dest = place(&root, "mine", &pack).unwrap();
        // The new copy is written beside it first: a file that cannot be written fails it.
        let (_, mut bad) = gather("termcode-mono").unwrap();
        bad.licenses.push(("no-such-folder/OFL.txt".into(), Vec::new()));
        assert!(place(&root, "mine", &bad).is_err());
        assert!(dest.join("TermcodeMonoDraft-Regular.ttf").is_file(), "the old copy is still there");
        place(&root, "mine", &pack).unwrap();
        assert!(dest.join("OFL.txt").is_file());
        let names = |root: &Path| {
            let mut n: Vec<String> = std::fs::read_dir(root).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            n.sort();
            n
        };
        assert_eq!(names(&root), ["mine"], "no temporary folder left");
        // Left by an install cut short (fontconfig lists them): gone with its next install,
        // even an .old of this same process; another font's are not touched.
        std::fs::create_dir_all(root.join(".mine.new-1/x")).unwrap();
        std::fs::create_dir_all(root.join(format!(".mine.old-{}", std::process::id()))).unwrap();
        std::fs::write(root.join(format!(".mine.old-{}/a.ttf", std::process::id())), b"x").unwrap();
        std::fs::create_dir_all(root.join(".other.new-1")).unwrap();
        place(&root, "mine", &pack).unwrap();
        assert_eq!(names(&root), [".other.new-1", "mine"]);
        // And with its removal, even when it never got installed.
        std::fs::create_dir_all(root.join(".gone.old-7")).unwrap();
        let none = vars(&[("HOME", "/nonexistent-termcode-test")]);
        assert!(remove(&root, "gone", &Ok(Term::Kitty), &none, true).is_err(), "not installed");
        assert_eq!(names(&root), [".other.new-1", "mine"]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn an_unreadable_config_leaves_the_other_terminal_s_hint() {
        let home = tmp("hint");
        std::fs::create_dir_all(home.join(".config/kitty")).unwrap();
        std::fs::write(home.join(".config/kitty/kitty.conf"), b"font_family \xff\xfe\n").unwrap();
        let v = vars(&[("HOME", home.to_str().unwrap())]);
        let h = hint(Some("termcode-mono"), Some("Termcode Mono Draft"), None, &v);
        assert_eq!(h.len(), 3, "{h:?}");
        assert!(h[0].starts_with("  Ghostty: `font-family = Termcode Mono Draft` in ") && h[0].ends_with("--terminal ghostty)"), "{h:?}");
        assert!(h[1].contains("kitty.conf") && h[1].contains("cannot be read"), "{h:?}");
        // A size alone: its line, and the command with --size.
        let h = hint(None, None, Some(140), &v);
        assert!(h[0].starts_with("  Ghostty: `font-size = 14` in ") && h[0].ends_with("(or: termcode font set --size 14 --terminal ghostty)"), "{h:?}");
        assert!(h[1].contains("`font_size 14`") && h[1].contains("cannot be read"), "{h:?}");
        assert_eq!(h[2], "  another terminal: pick 14 pt in its font settings.");
        std::fs::remove_dir_all(home).unwrap();
    }
}
