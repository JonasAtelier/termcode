//! C/C++: the compiler and flags a file is checked with (its `compile_commands.json` entry,
//! a built kernel's `.o.cmd`, else clang with guessed include paths; clang standing in for a
//! compiler not installed), and the compiler's messages read as problems.

use super::*;
use std::path::Component;
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

pub(super) fn check_c(path: &Path, dir: &Path, top: &Path, text: &str, lines: &[&str]) -> Found {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let header = matches!(ext, "h" | "H" | "hh" | "hpp" | "hxx" | "inl");
    let quote = ["-iquote".to_string(), dir.to_string_lossy().into_owned()];
    let db = compile_db(path, top);
    let (cc, args, cwd) = match &db {
        Some(e) => (e.cc.clone(), e.args.clone(), e.dir.clone()),
        None => {
            let inc = |p: &Path| ["-I".to_string(), p.to_string_lossy().into_owned()];
            let args = [inc(dir), inc(&top.join("include")), inc(top)].concat();
            ("clang".to_string(), args, dir.to_path_buf())
        }
    };
    let cpp = matches!(ext, "C" | "cc" | "cpp" | "cxx" | "hh" | "hpp" | "hxx" | "inl") || db.as_ref().is_some_and(|e| e.cpp);
    // gcc takes no headers on stdin; it checks one as a source file instead.
    let clang = Path::new(&cc).file_name().is_some_and(|n| n.to_string_lossy().contains("clang"));
    let lang = match (cpp, header && clang) {
        (false, false) => "c",
        (false, true) => "c-header",
        (true, false) => "c++",
        (true, true) => "c++-header",
    };
    let (cc, mut args) = stand_in(cc, args);
    args.extend(quote);
    args.extend(["-fsyntax-only", "-x", lang, "-"].map(String::from));
    // clang standing in for gcc names the gcc-only flags it refuses: drop them, again.
    for _ in 0..3 {
        let err = match exec(&cc, &args, &cwd, text) {
            Ok((_, err)) => err,
            Err(e) => return Found { diags: Vec::new(), hint: Some(format!("C/C++ problems need {cc}: {e}")) },
        };
        let refused: Vec<String> = err.lines().filter_map(|l| l.split_once("error: unknown argument: '")).map(|(_, a)| a.trim_end_matches('\'').to_string()).collect();
        if refused.is_empty() {
            return parse_compiler(&err, lines, db.is_some(), &cc);
        }
        args.retain(|a| !refused.contains(a));
    }
    Found { diags: Vec::new(), hint: Some(format!("C/C++: {cc} refuses this file's flags")) }
}

/// The compiler to run: `cc` itself when installed, else clang aimed at its target (a
/// cross gcc's name starts with the triple), without gcc's ABI and plugin flags and with
/// clang's own `stdarg.h` and friends (the kernel's `-nostdinc` hides them).
pub(super) fn stand_in(cc: String, args: Vec<String>) -> (String, Vec<String>) {
    if let Some(name) = known_compiler(&cc) {
        return (name.to_string(), args);
    }
    let name = cc.rsplit('/').next().unwrap_or(&cc);
    let triple = ["-gcc", "-cc", "-g++", "-c++", "-clang"].iter().find_map(|s| name.strip_suffix(s)).filter(|t| t.contains('-'));
    let mut out: Vec<String> = triple.map(|t| format!("--target={t}")).into_iter().collect();
    out.extend(args.into_iter().filter(|a| !a.starts_with("-mabi=") && !a.starts_with("-fplugin")));
    out.push("-Wno-unknown-warning-option".into());
    if out.iter().any(|a| a == "-nostdinc") {
        static RES: OnceLock<Option<String>> = OnceLock::new();
        let res = RES.get_or_init(|| {
            let o = Command::new("clang").arg("-print-resource-dir").output().ok()?;
            Some(String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|s| !s.is_empty())
        });
        if let Some(r) = res {
            out.extend(["-isystem".to_string(), format!("{r}/include")]);
        }
    }
    ("clang".into(), out)
}

/// The compiler a database names, when termcode may run it: a compiler's name (gcc, g++,
/// cc, c++, clang, clang++, with a target prefix or a version suffix) found on PATH by
/// that name. Never the path the database gives: that can be a program of the project's.
pub(super) fn known_compiler(cc: &str) -> Option<&str> {
    let name = cc.rsplit('/').next()?;
    let core = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '-');
    let core = core.rsplit('-').next()?;
    matches!(core, "gcc" | "g++" | "cc" | "c++" | "clang" | "clang++").then_some(name).filter(|n| on_path(n))
}

pub(super) fn on_path(name: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(name).is_file()))
}

/// `<stdin>:LINE:COL: error|warning|note: message` from gcc or clang; notes join the
/// problem before them, problems in other files are left out. A header not found ends
/// the check (both compilers stop there): it becomes the hint instead of a problem.
pub(super) fn parse_compiler(err: &str, lines: &[&str], db: bool, cc: &str) -> Found {
    let mut found = Found::default();
    let mut driver = None;
    for l in err.lines() {
        let Some(rest) = l.strip_prefix("<stdin>:") else {
            // A header that includes one not found stops the check just the same.
            if let Some((_, m)) = l.split_once(": fatal error: ").filter(|(_, m)| m.contains("file not found") || m.ends_with("No such file or directory")) {
                found.hint = Some(missing(m, db));
                continue;
            }
            // The driver's own complaint (`clang: error: unknown argument …`), not a file's.
            let prog = l.split_once(": error: ").or_else(|| l.split_once(": fatal error: ")).map(|(p, _)| p);
            if driver.is_none() && prog.is_some_and(|p| !p.contains(':')) {
                driver = Some(l.trim().to_string());
            }
            continue;
        };
        let mut it = rest.splitn(3, ':');
        let (Some(Ok(line)), Some(Ok(col)), Some(body)) = (it.next().map(str::parse::<usize>), it.next().map(str::parse::<usize>), it.next()) else { continue };
        let body = body.trim_start();
        let (sev, msg) = if let Some(m) = body.strip_prefix("fatal error: ").or_else(|| body.strip_prefix("error: ")) {
            (Some(Severity::Error), m)
        } else if let Some(m) = body.strip_prefix("warning: ") {
            (Some(Severity::Warning), m)
        } else if let Some(m) = body.strip_prefix("note: ") {
            (None, m)
        } else {
            continue;
        };
        let Some(sev) = sev else {
            if let Some(d) = found.diags.last_mut() {
                d.msg.push_str(&format!("\nnote: {msg}"));
            }
            continue;
        };
        if msg.contains("file not found") || msg.ends_with("No such file or directory") {
            found.hint = Some(missing(msg, db));
            continue;
        }
        if msg.contains("#pragma once in main file") {
            continue;
        }
        let Some(text) = line.checked_sub(1).and_then(|i| lines.get(i)) else { continue };
        let start = col.saturating_sub(1).min(text.len());
        let word = text[start..].bytes().take_while(|c| c.is_ascii_alphanumeric() || *c == b'_').count();
        let end = start + if word > 0 { word } else { text[start..].chars().next().map_or(0, char::len_utf8) };
        let tag = Path::new(cc).file_name().map_or(cc.into(), |n| n.to_string_lossy());
        if let Some(d) = diag(lines, line - 1, start, end, sev, format!("{msg} {tag}")) {
            found.diags.push(d);
        }
    }
    if found.diags.is_empty() && found.hint.is_none() {
        found.hint = driver.map(|d| format!("C/C++: {d}"));
    }
    found
}

fn missing(msg: &str, db: bool) -> String {
    let what = msg.trim_end_matches(" file not found").split(": No such").next().unwrap_or(msg).trim_matches(['\'', '"']);
    if db {
        format!("C/C++: {what} not found, the rest of the file is unchecked")
    } else {
        format!("C/C++: {what} not found; build the project or add a compile_commands.json")
    }
}

/// What `compile_commands.json` says about a file: its compiler, flags and folder.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Entry {
    pub(super) cc: String,
    pub(super) args: Vec<String>,
    pub(super) dir: PathBuf,
    cpp: bool,
}

/// The nearest `compile_commands.json` (or `build/compile_commands.json`) from the file's
/// folder up to `top`, and its entry for the file, else for a file in the same folder
/// (a header has none of its own).
pub(super) fn compile_db(path: &Path, top: &Path) -> Option<Entry> {
    let Some(db) = path.ancestors().skip(1).take_while(|d| d.starts_with(top)).find_map(|d| {
        [d.join("compile_commands.json"), d.join("build/compile_commands.json")].into_iter().find(|p| p.is_file())
    }) else {
        return kbuild(path).or_else(|| kbuild(&built_copy(path)?));
    };
    let mtime = std::fs::metadata(&db).and_then(|m| m.modified()).ok()?;
    type Cache = Mutex<HashMap<(PathBuf, PathBuf), (SystemTime, Option<Entry>)>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let key = (db.clone(), path.to_path_buf());
    if let Some((t, e)) = cache.lock().unwrap().get(&key) {
        if *t == mtime {
            return e.clone();
        }
    }
    // ponytail: parses the whole database per file opened (a kernel's is ~30 MB, well
    // under a second); index it once if that shows up.
    let text = std::fs::read_to_string(&db).ok()?;
    let entry = find_entry(&text, path);
    cache.lock().unwrap().insert(key, (mtime, entry.clone()));
    entry
}

pub(super) fn find_entry(json: &str, path: &Path) -> Option<Entry> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let want = clean(path);
    let mut same_dir = None;
    for e in v.as_array()? {
        let dir = PathBuf::from(e["directory"].as_str().unwrap_or("/"));
        let Some(file) = e["file"].as_str() else { continue };
        let file = clean(&dir.join(file));
        let exact = file == want;
        if !exact && (same_dir.is_some() || file.parent() != want.parent()) {
            continue;
        }
        let args: Vec<String> = match (e["arguments"].as_array(), e["command"].as_str()) {
            (Some(a), _) => a.iter().filter_map(|s| s.as_str().map(String::from)).collect(),
            (None, Some(c)) => split_command(c),
            _ => continue,
        };
        let Some((cc, args)) = compile_args(&args, &file, &dir) else { continue };
        let cpp = file.extension().is_some_and(|x| ["C", "cc", "cpp", "cxx"].contains(&x.to_string_lossy().as_ref()));
        let entry = Entry { cc, args, dir, cpp };
        if exact {
            return Some(entry);
        }
        same_dir = Some(entry);
    }
    same_dir
}

/// A built kernel's flags for the file: Kbuild leaves `dir/.name.o.cmd` (`cmd_<object> :=
/// <command>`, run from the tree's top) beside each object. A header, or a file not built
/// in this configuration, borrows the nearest object's (the include paths are the tree's).
pub(super) fn kbuild(path: &Path) -> Option<Entry> {
    let own = path.parent()?.join(format!(".{}.o.cmd", path.file_stem()?.to_string_lossy()));
    let compile = |cmd: &Path| -> Option<(PathBuf, String, String)> {
        let first = std::fs::read_to_string(cmd).ok()?.lines().next()?.to_string();
        let (obj, command) = first.strip_prefix("savedcmd_").or_else(|| first.strip_prefix("cmd_"))?.split_once(" := ")?;
        (command.contains(" -c ")).then(|| (cmd.parent().unwrap().to_path_buf(), obj.to_string(), command.to_string()))
    };
    let near = || path.ancestors().skip(1).take(8).find_map(|dir| {
        let mut cmds: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path())
            .filter(|p| p.file_name().is_some_and(|n| { let n = n.to_string_lossy(); n.starts_with('.') && n.ends_with(".o.cmd") && !n.ends_with(".mod.o.cmd") }))
            .collect();
        cmds.sort();
        cmds.iter().find_map(|c| compile(c))
    });
    let (dir, obj, command) = compile(&own).or_else(near)?;
    let depth = Path::new(&obj).parent()?.components().count();
    let top = dir.ancestors().nth(depth)?.to_path_buf();
    let (cc, args) = compile_args(&split_command(&command), path, &top)?;
    let cpp = matches!(path.extension().and_then(|e| e.to_str()), Some("cc" | "cpp" | "cxx"));
    Some(Entry { cc, args, dir: top, cpp })
}

/// The same file in a built copy of its kernel tree, when the tree itself is not built
/// (a firmware build's `fetched/linux_5_10` inside the source it copies): the first
/// folder one or two levels in with a `.config` and `include/generated`.
fn built_copy(path: &Path) -> Option<PathBuf> {
    let kernel = |d: &Path| d.join("Kbuild").is_file() && d.join("arch").is_dir() && d.join("include/linux").is_dir();
    let top = path.ancestors().skip(1).find(|d| kernel(d))?;
    // Found once (not found: looked for again, it may be built since).
    static FOUND: OnceLock<Mutex<HashMap<PathBuf, PathBuf>>> = OnceLock::new();
    let found = FOUND.get_or_init(Default::default);
    let known = found.lock().unwrap_or_else(|e| e.into_inner()).get(top).cloned();
    let copy = match known {
        Some(c) => c,
        None => {
            let dirs = |d: &Path| -> Vec<PathBuf> {
                let mut v: Vec<PathBuf> = std::fs::read_dir(d).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()).collect();
                v.sort();
                v
            };
            let built = |d: &PathBuf| d.join(".config").is_file() && d.join("include/generated").is_dir();
            let c = dirs(top).into_iter().flat_map(|d| std::iter::once(d.clone()).chain(dirs(&d))).find(built)?;
            found.lock().unwrap_or_else(|e| e.into_inner()).insert(top.to_path_buf(), c.clone());
            c
        }
    };
    Some(copy.join(path.strip_prefix(top).ok()?))
}

/// `.` and `..` resolved without touching the disk.
fn clean(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

/// A compile command's words, POSIX shell quoting.
pub(super) fn split_command(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut any) = (Vec::new(), String::new(), false);
    let mut it = s.chars();
    while let Some(c) = it.next() {
        match c {
            '\'' => {
                any = true;
                cur.extend(it.by_ref().take_while(|&c| c != '\''));
            }
            '"' => {
                any = true;
                while let Some(c) = it.next() {
                    match c {
                        '"' => break,
                        '\\' => match it.next() {
                            Some(n @ ('"' | '\\' | '$' | '`')) => cur.push(n),
                            Some(n) => cur.extend(['\\', n]),
                            None => {}
                        },
                        c => cur.push(c),
                    }
                }
            }
            '\\' => {
                any = true;
                cur.extend(it.next());
            }
            c if c.is_whitespace() => {
                if any || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                any = false;
            }
            // The compile ends here (Kbuild chains objtool and friends after it).
            ';' => break,
            c => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The compiler and the flags that matter for a syntax check: no output, no dependency
/// files (a kernel's `-Wp,-MMD,…` would write one), no source file (the buffer comes on
/// stdin; a header borrowing a neighbour's command drops the neighbour too).
///
/// The database comes with the project, so only flags that shape how the code parses are
/// kept: include paths, defines, the language standard, the target, -f/-m/-W/-O. Anything
/// that loads or runs a program (-fplugin, -B, -wrapper, -specs, -Xclang, -mllvm, @file)
/// or writes a file (-o, dependency files, -aux-info, dumps, -save-temps) is left out, and
/// so is every input file.
pub(super) fn compile_args(
    args: &[String],
    _file: &Path,
    _dir: &Path,
) -> Option<(String, Vec<String>)> {
    let mut it = args.iter();
    let mut cc = it.next()?;
    if ["ccache", "sccache", "distcc"].contains(&cc.rsplit('/').next().unwrap_or(cc)) {
        cc = it.next()?;
    }
    const SEPARATE: [&str; 11] = ["-I", "-D", "-U", "-include", "-imacros", "-isystem", "-iquote", "-idirafter", "-isysroot", "--sysroot", "-target"];
    let mut out = Vec::new();
    while let Some(a) = it.next() {
        if SEPARATE.contains(&a.as_str()) {
            if let Some(v) = it.next() {
                out.extend([a.clone(), v.clone()]);
            }
        } else if parses(a) {
            out.push(a.clone());
        }
        // Anything else is dropped; a dropped flag's own value goes with it, as an input.
    }
    Some((cc.clone(), out))
}

/// A flag that only changes how the code is read (see `compile_args`).
fn parses(a: &str) -> bool {
    const JOINED: [&str; 12] = ["-I", "-D", "-U", "-isystem", "-iquote", "-idirafter", "-std=", "--std=", "--target=", "--sysroot=", "-isysroot", "-O"];
    const EXACT: [&str; 8] = ["-nostdinc", "-nostdinc++", "-ansi", "-pedantic", "-pedantic-errors", "-w", "-undef", "-pthread"];
    // -f options that load plugins or write files (profiles, dumps, traces, stack usage).
    const BAD_F: [&str; 11] =
        ["plugin", "pass-plugin", "dump", "profile", "stack-usage", "callgraph-info", "opt-info", "save-optimization-record", "crash-diagnostics", "time-trace", "coverage"];
    if let Some(f) = a.strip_prefix("-f") {
        let f = f.strip_prefix("no-").unwrap_or(f);
        return !f.is_empty() && !BAD_F.iter().any(|b| f.starts_with(b));
    }
    if let Some(w) = a.strip_prefix("-W") {
        return !w.is_empty() && !["l,", "a,", "p,"].iter().any(|p| w.starts_with(p));
    }
    if let Some(m) = a.strip_prefix("-m") {
        return !m.is_empty() && m != "llvm";
    }
    EXACT.contains(&a) || JOINED.iter().any(|j| a.starts_with(j) && a.len() > j.len())
}
