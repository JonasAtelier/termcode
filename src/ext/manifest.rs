//! An extension's manifest (`termcode-extension.json` in its folder): what it is, runs,
//! may do, offers (commands, API methods) and shows as its icon; read and checked before
//! anything runs. Where extensions are installed, and the ones that are.

use super::clean;
use crate::api::Tier;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// An extension's manifest, in its folder's root.
pub const MANIFEST: &str = "termcode-extension.json";

/// What an extension is: `termcode-extension.json`.
#[derive(Clone, Debug, PartialEq)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub icon: Icon,
    /// The command: a program on PATH or a path inside the extension's folder, then its arguments.
    pub run: Vec<String>,
    /// Asked at install: changing files and showing things (`edit`), running (`run`).
    pub permissions: Vec<Tier>,
    /// Its commands in F1 (id, title), there before it starts; and what builds it at install.
    pub commands: Vec<(String, String)>,
    pub build: Vec<String>,
    /// API methods it serves for other clients (`serial.ports`), each with what calling
    /// it may do (asked of the caller as termcode's own are).
    pub api: Vec<(String, Tier)>,
    pub dir: PathBuf,
}

impl Manifest {
    pub fn read(dir: &Path) -> Result<Manifest, String> {
        let path = dir.join(MANIFEST);
        let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let v: Value = serde_json::from_str(&text).map_err(|e| format!("{MANIFEST}: {e}"))?;
        let s = |k: &str| v[k].as_str().unwrap_or_default().trim().to_string();
        let id = s("id");
        let good = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        if id.is_empty() || id.len() > 40 || id.starts_with('-') || !id.chars().all(good) {
            return Err(format!("{MANIFEST}: \"id\" is 1 to 40 of a-z, 0-9 and -, got {id:?}"));
        }
        let run: Vec<String> = v["run"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
        if run.first().is_none_or(|r| r.is_empty()) {
            return Err(format!("{MANIFEST}: \"run\" is its command, e.g. [\"python3\", \"main.py\"]"));
        }
        let mut permissions = Vec::new();
        for p in v["permissions"].as_array().into_iter().flatten() {
            permissions.push(match p.as_str() {
                Some("edit") => Tier::Edit,
                Some("run") => Tier::Run,
                _ => return Err(format!("{MANIFEST}: permission {p}: \"edit\" or \"run\"")),
            });
        }
        let name = Some(s("name")).filter(|n| !n.is_empty()).unwrap_or_else(|| id.clone());
        let mut commands = Vec::new();
        for c in v["commands"].as_array().into_iter().flatten().take(50) {
            match (c["id"].as_str(), c["title"].as_str()) {
                (Some(i), Some(t)) if !i.is_empty() && !t.trim().is_empty() => commands.push((i.to_string(), clean(t.trim()))),
                _ => return Err(format!("{MANIFEST}: a command is {{\"id\": …, \"title\": …}}, got {c}")),
            }
        }
        let build: Vec<String> = v["build"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
        let mut api = Vec::new();
        let name_ok = |n: &str| !n.is_empty() && n.len() <= 32 && n.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        for (ns, methods) in v["api"].as_object().into_iter().flatten() {
            if !name_ok(ns) || CORE.contains(&ns.as_str()) {
                return Err(format!("{MANIFEST}: api namespace {ns:?}: a-z, 0-9, _, not one of termcode's ({})", CORE.join(", ")));
            }
            for (m, t) in methods.as_object().into_iter().flatten() {
                let tier = match t.as_str() {
                    Some("read") => Tier::Read,
                    Some("edit") => Tier::Edit,
                    Some("run") => Tier::Run,
                    _ => return Err(format!("{MANIFEST}: api {ns}.{m}: \"read\", \"edit\" or \"run\"")),
                };
                if !name_ok(m) {
                    return Err(format!("{MANIFEST}: api method {m:?}: a-z, 0-9, _"));
                }
                api.push((format!("{ns}.{m}"), tier));
            }
        }
        let icon = Icon::read(&v["icon"], &name);
        Ok(Manifest { version: s("version"), description: s("description"), icon, name, id, run, permissions, commands, build, api, dir: dir.to_path_buf() })
    }
}

/// An extension's activity bar icon in each of termcode's icon sets (`termcode.icons`):
/// a Nerd Font glyph, a Unicode symbol, an ASCII letter.
#[derive(Clone, Debug, PartialEq)]
pub struct Icon {
    nerd: String,
    unicode: String,
    ascii: String,
}

impl Icon {
    /// `"⇄"` for every set (ASCII: its name's first letter unless it is ASCII), or
    /// `{"nerd", "unicode", "ascii"}`, each falling back to the plainer one.
    fn read(v: &Value, name: &str) -> Icon {
        let one = |k: &str| v[k].as_str().or(v.as_str()).and_then(|s| s.chars().next()).map(String::from);
        let letter = name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
        let ascii = one("ascii").filter(|c| c.is_ascii() && !c.trim().is_empty()).unwrap_or(letter);
        let unicode = one("unicode").filter(|c| !is_private(c)).unwrap_or_else(|| ascii.clone());
        let nerd = one("nerd").unwrap_or_else(|| unicode.clone());
        Icon { nerd, unicode, ascii }
    }

    #[cfg(test)]
    pub fn plain(c: &str) -> Icon {
        Icon { nerd: c.into(), unicode: c.into(), ascii: c.into() }
    }

    /// The one for the icon set in use.
    pub fn get(&self) -> &str {
        match (crate::theme::nerd(), crate::theme::ascii()) {
            (true, _) => &self.nerd,
            (_, true) => &self.ascii,
            _ => &self.unicode,
        }
    }
}

/// A Nerd Font glyph (Unicode's private use area): drawn only with the Nerd Font set.
fn is_private(c: &str) -> bool {
    c.chars().any(|c| matches!(c as u32, 0xE000..=0xF8FF | 0xF0000..=0x10FFFD))
}

/// termcode's own API namespaces: no extension serves methods in them.
const CORE: &[&str] = &["hello", "command", "editor", "state", "buffer", "terminal", "events", "ui", "view", "api"];

/// Where extensions are installed ($TERMCODE_EXTENSIONS, else termcode's data folder).
pub fn root() -> PathBuf {
    std::env::var_os("TERMCODE_EXTENSIONS").map(PathBuf::from).unwrap_or_else(|| crate::data_dir(false).join("extensions"))
}

/// The installed extensions, by id; and the folders that are not one, why.
pub fn installed(root: &Path) -> (Vec<Manifest>, Vec<String>) {
    let (mut ok, mut bad) = (Vec::new(), Vec::new());
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(root).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    dirs.sort();
    for d in dirs {
        if d.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')) {
            continue;
        }
        match Manifest::read(&d) {
            Ok(m) => ok.push(m),
            Err(e) => bad.push(format!("{}: {e}", d.display())),
        }
    }
    (ok, bad)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_icon_has_a_glyph_for_each_icon_set() {
        // A manifest's "icon" as one string: its first character, ASCII its name's first letter.
        let d = std::env::temp_dir().join(format!("termcode-ext-icon-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(MANIFEST), json!({"id": "hello", "run": ["python3", "main.py"], "permissions": ["edit"], "icon": "◆x"}).to_string()).unwrap();
        let m = Manifest::read(&d).unwrap();
        assert_eq!(
            (&m.icon.unicode, &m.icon.ascii),
            (&"◆".to_string(), &"H".to_string())
        );
        std::fs::remove_dir_all(&d).unwrap();
        // One per icon set: a Nerd Font plug, ⇄, S; a private-use glyph never stands for Unicode.
        let i = Icon::read(
            &json!({"nerd": "\u{f1e6}", "unicode": "⇄", "ascii": "S"}),
            "Serial",
        );
        assert_eq!(
            (i.nerd.as_str(), i.unicode.as_str(), i.ascii.as_str()),
            ("\u{f1e6}", "⇄", "S")
        );
        let i = Icon::read(&json!({"nerd": "\u{f1e6}"}), "serial");
        assert_eq!(
            (i.nerd.as_str(), i.unicode.as_str(), i.ascii.as_str()),
            ("\u{f1e6}", "S", "S")
        );
    }
}
