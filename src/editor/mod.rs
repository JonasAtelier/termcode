//! Text buffer with VS Code-style editing. The buffer (model) is shared by every
//! tab showing the file; each tab keeps its own `View` (cursor, selection, scroll).

use crate::theme;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime};

/// How far a bracket search goes from the cursor, each way.
const BRACKET_LINES: usize = 5000;
/// Typing pauses longer than this start a new undo step (VS Code-like).
const UNDO_PAUSE: Duration = Duration::from_secs(1);
const UNDO_LIMIT: usize = 1000;
use fancy_regex::Regex;
use similar::{capture_diff_slices_deadline, Algorithm, DiffTag};
use syntect::highlighting::{Color as SColor, HighlightState, Highlighter, RangedHighlightIterator, Style as SStyle};
use syntect::parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet};
use unicode_width::UnicodeWidthChar;

mod backup;
mod find;
mod highlight;
pub mod semantic;
mod text;
pub use backup::*;
pub(crate) use find::*;
pub use highlight::*;
pub use text::*;

/// The most of a file opened: past either, the rest is cut and the buffer is read-only.
/// Measured at 300,000 lines (12 MB): a key and its frame 7 ms, opening 90 ms, the
/// quick diff 31 ms.
pub const MAX_BYTES: u64 = 16 << 20;
pub const MAX_LINES: usize = 500_000;
/// Past this many lines a file is large: the minimap colours only what is already
/// highlighted instead of highlighting the whole file behind it (8 s of CPU at 100,000
/// lines, 37 s at 300,000).
pub const LARGE_LINES: usize = 50_000;
static TAB: AtomicUsize = AtomicUsize::new(4);

/// `editor.tabSize`: tab stops, the indent unit for space-indented files, guides.
pub fn tab() -> usize {
    TAB.load(Ordering::Relaxed)
}

pub fn set_tab(n: usize) {
    TAB.store(n.clamp(1, 16), Ordering::Relaxed);
}

/// `hexdump -C`'s lines for `bytes`: the offset, 16 bytes in two groups of 8, and those
/// that are printable ASCII between bars (others as dots).
pub fn hexdump(bytes: &[u8]) -> Vec<String> {
    use std::fmt::Write as _;
    bytes
        .chunks(16)
        .enumerate()
        .map(|(i, c)| {
            let mut s = format!("{:08x} ", i * 16);
            for k in 0..16 {
                if k == 8 {
                    s.push(' ');
                }
                match c.get(k) {
                    Some(b) => {
                        let _ = write!(s, " {b:02x}");
                    }
                    None => s.push_str("   "),
                }
            }
            s.push_str("  |");
            s.extend(c.iter().map(|&b| if (0x20..0x7f).contains(&b) { b as char } else { '.' }));
            s.push('|');
            s
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub struct Pos {
    pub line: usize,
    /// Byte offset, always on a char boundary.
    pub col: usize,
}

impl Pos {
    pub fn new(line: usize, col: usize) -> Pos {
        Pos { line, col }
    }
}

#[derive(Clone, Debug, Default)]
pub struct View {
    pub cursor: Pos,
    pub anchor: Option<Pos>,
    /// More cursors (multi-cursor mode). Never alongside a selection.
    pub extra: Vec<Pos>,
    /// In a side-by-side diff: the side the cursor and selection are on (0 the
    /// original, 1 the modified); their lines are diff rows.
    pub side: u8,
    /// Sticky display column for Up/Down.
    pub want_x: Option<usize>,
    pub scroll: usize,
    pub hscroll: usize,
    pub fold_ends: Vec<Option<usize>>,
    pub collapsed: std::collections::BTreeSet<usize>,
    pub(crate) visible: Vec<usize>,
    pub(crate) fold_version: Option<(u64, usize)>,
    pub(crate) fold_ids: Vec<u64>,
    /// The first editor row the minimap shows (it stays while the view is in it).
    pub mini_start: usize,
}

impl View {
    /// ponytail: indentation fallback; a syntax provider is needed for unindented bodies.
    /// Blank lines belong to
    /// their surrounding block; a dedented closing brace stays visible.
    fn sync_folds(&mut self, lines: &[String], ids: &[u64], version: u64) {
        if self.fold_version == Some((version, tab())) && self.fold_ids.first() == ids.first() { return; }
        let keep: std::collections::BTreeSet<u64> = self.collapsed.iter().filter_map(|&i| self.fold_ids.get(i).copied()).collect();
        self.fold_version = Some((version, tab()));
        self.collapsed.clear();
        self.visible.clear();
        self.fold_ends = vec![None; lines.len()];
        let mut stack: Vec<(usize, usize)> = Vec::new();
        let mut previous = None;
        for (i, line) in lines.iter().enumerate() {
            if line.trim().is_empty() { continue; }
            let indent = line.chars().take_while(|c| c.is_whitespace()).fold(0, advance);
            while stack.last().is_some_and(|&(_, level)| indent <= level) {
                let (start, _) = stack.pop().unwrap();
                self.fold_ends[start] = Some(i - 1);
            }
            if let Some((start, level)) = previous {
                if indent > level { stack.push((start, level)); }
            }
            previous = Some((i, indent));
        }
        for (start, _) in stack { self.fold_ends[start] = Some(lines.len() - 1); }
        self.collapsed.extend(ids.iter().enumerate().filter_map(|(i, id)| (self.fold_ends[i].is_some() && keep.contains(id)).then_some(i)));
        self.fold_ids.clear();
        self.fold_ids.extend_from_slice(ids);
        self.rebuild_folds();
    }

    pub fn rebuild_folds(&mut self) {
        self.visible.clear();
        if self.collapsed.is_empty() { return; }
        let mut i = 0;
        while i < self.fold_ends.len() {
            self.visible.push(i);
            i = if self.collapsed.contains(&i) { self.fold_ends[i].unwrap_or(i) + 1 } else { i + 1 };
        }
    }

    pub fn row_of(&self, line: usize) -> usize {
        if self.visible.is_empty() { line } else { self.visible.partition_point(|&l| l <= line).saturating_sub(1) }
    }

    pub fn line_of(&self, row: usize) -> usize {
        if self.visible.is_empty() { row } else { self.visible[row.min(self.visible.len() - 1)] }
    }

    pub fn hidden(&self, line: usize) -> bool { self.line_of(self.row_of(line)) != line }

    pub fn shift_line(&self, line: usize, delta: isize) -> usize {
        self.line_of(self.row_of(line).saturating_add_signed(delta))
    }

    pub fn unfold_at(&mut self, line: usize) {
        let before = self.collapsed.len();
        self.collapsed.retain(|&start| !(start < line && self.fold_ends[start].is_some_and(|end| line <= end)));
        if self.collapsed.len() != before { self.rebuild_folds(); }
    }

    pub fn selection(&self) -> Option<(Pos, Pos)> {
        let a = self.anchor?;
        (a != self.cursor).then(|| if a < self.cursor { (a, self.cursor) } else { (self.cursor, a) })
    }
}

#[derive(Clone, Debug)]
enum Op {
    Ins(Pos, String),
    Del(Pos, String),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Kind {
    Type,
    Erase,
    Other,
}

struct Group {
    ops: Vec<Op>,
    before: (Pos, Option<Pos>),
    after: (Pos, Option<Pos>),
    ver_before: u64,
    ver_after: u64,
}

/// What a buffer shows of its file.
#[derive(Clone, Copy, PartialEq)]
pub enum Shows {
    Text,
    /// Text termcode made (a diff side, a hover): no white space marks in it.
    Report,
    /// A binary file as `hexdump -C` shows it.
    Hex,
    /// An ELF file as readelf's report.
    Elf,
    /// An ELF file as where its bytes go (look/size.rs).
    Size,
    /// A PDF as its text (pdftotext).
    PdfText,
    /// A picture, a PDF or a 3D model shown as one (media/mod.rs draws it; no lines read).
    Media(crate::media::Kind),
}

impl Shows {
    /// Built by from_lines (a diff side, a hover, a size report, a PDF's text): no indent
    /// guides, colour swatches or white space marks.
    pub fn generated(self) -> bool {
        matches!(self, Shows::Report | Shows::Size | Shows::PdfText)
    }
}

pub struct Buffer {
    pub path: Option<PathBuf>,
    pub lines: Vec<String>,
    /// Stable line identities let independent views retain their folded headers.
    line_ids: Vec<u64>,
    pub crlf: bool,
    pub final_newline: bool,
    /// Why this buffer can never be saved (truncated, not UTF-8, binary, …).
    pub readonly: Option<String>,
    pub shows: Shows,
    /// View: Toggle Hexdump's choice (None: a hexdump for binary files and .bin).
    pub hex: Option<bool>,
    /// The file is an ELF one (whichever way shown).
    pub elf_file: bool,
    pub mtime: Option<SystemTime>,
    mode: Option<u32>,
    pub indent: String,
    pub lang: String,
    /// The file changed on disk while this buffer was dirty.
    pub disk_changed: bool,
    /// Disk mtime a save was refused for; a second save overwrites only that version.
    armed_mtime: Option<SystemTime>,
    version: u64,
    saved: u64,
    ver_counter: u64,
    undo: Vec<Group>,
    redo: Vec<Group>,
    open_kind: Option<Kind>,
    /// Inside `at_cursors`: the edits share its one undo step.
    batch: bool,
    last_edit: Option<Instant>,
    /// Boxed: a far jump's state makes it big, and every `Doc::Text` carries one.
    hl: Option<Box<HighlightCache>>,
    width_cache: Option<(u64, usize, usize)>,
    /// Boxed: every `Doc::Text` carries one.
    derived: Box<Derived>,
}

/// What is worked out from the text, kept for the version it was worked out for.
#[derive(Default)]
struct Derived {
    /// Bracket nesting depth at each line's start.
    brackets: Option<(u64, std::rc::Rc<[u32]>)>,
    symbols: Option<(u64, std::rc::Rc<[crate::nav::symbols::Symbol]>)>,
}

/// The line comment of a language (`(open, "")`), or its block pair where it has none,
/// by syntax name, then by file name for plain text (Kconfig, *.conf, device trees).
pub fn comment_marks(syntax: &str, path: &str) -> Option<(&'static str, &'static str)> {
    let s = syntax.to_ascii_lowercase();
    let line = |m| Some((m, ""));
    match s.as_str() {
        "c" | "c++" | "c#" | "rust" | "go" | "java" | "javascript" | "typescript" | "typescriptreact" | "javascript (babel)"
        | "objective-c" | "objective-c++" | "scala" | "groovy" | "d" | "php" | "actionscript" | "swift" | "kotlin" | "dart" | "json" => line("//"),
        "python" | "ruby" | "perl" | "bourne again shell (bash)" | "shell-unix-generic" | "makefile" | "yaml" | "toml" | "r" | "tcl"
        | "cmake" | "dockerfile" | "nginx" | "git ignore" | "git config" | "git attributes" | "ssh config" | "diff" => line("#"),
        "lua" | "sql" | "haskell" | "ada" => line("--"),
        "lisp" | "clojure" | "ini" => line(";"),
        "latex" | "tex" | "erlang" | "matlab" => line("%"),
        "batch file" => line("@REM"),
        "html" | "xml" | "markdown" | "multimarkdown" => Some(("<!--", "-->")),
        "css" | "scss" | "less" => Some(("/*", "*/")),
        "ocaml" | "pascal" => Some(("(*", "*)")),
        _ => {
            let name = path.rsplit('/').next().unwrap_or(path);
            let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
            if name.starts_with("Kconfig") || matches!(ext, "conf" | "cfg" | "cnf" | "mk" | "service" | "env" | "properties") || name.starts_with(".env") {
                line("#")
            } else if matches!(ext, "dts" | "dtsi" | "jsonc" | "proto") {
                line("//")
            } else {
                None
            }
        }
    }
}

/// Where a position ends up after an edit elsewhere in the text.
fn through(p: Pos, op: &Op) -> Pos {
    match op {
        Op::Ins(at, s) if p >= *at => {
            let end = end_pos(*at, s);
            let col = if p.line == at.line { end.col + (p.col - at.col) } else { p.col };
            Pos::new(p.line + (end.line - at.line), col)
        }
        Op::Del(at, s) if p > *at => {
            let end = end_pos(*at, s);
            if p <= end {
                *at
            } else if p.line == end.line {
                Pos::new(at.line, at.col + (p.col - end.col))
            } else {
                Pos::new(p.line - (end.line - at.line), p.col)
            }
        }
        _ => p,
    }
}

fn end_pos(at: Pos, s: &str) -> Pos {
    match s.rfind('\n') {
        None => Pos::new(at.line, at.col + s.len()),
        Some(i) => Pos::new(at.line + s.matches('\n').count(), s.len() - i - 1),
    }
}

fn fresh_line_ids(n: usize) -> std::ops::Range<u64> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let start = NEXT.fetch_add(n as u64, Ordering::Relaxed);
    start..start + n as u64
}

impl Buffer {
    fn empty(path: Option<PathBuf>) -> Buffer {
        Buffer {
            path,
            lines: vec![String::new()],
            line_ids: fresh_line_ids(1).collect(),
            crlf: false,
            final_newline: true,
            readonly: None,
            shows: Shows::Text,
            hex: None,
            elf_file: false,
            mtime: None,
            mode: None,
            indent: " ".repeat(tab()),
            lang: "Plain Text".into(),
            disk_changed: false,
            armed_mtime: None,
            version: 0,
            saved: 0,
            ver_counter: 0,
            undo: Vec::new(),
            redo: Vec::new(),
            open_kind: None,
            batch: false,
            last_edit: None,
            hl: None,
            width_cache: None,
            derived: Box::default(),
        }
    }

    /// Read-only text (commit view, notices).
    /// Cut to `max` lines and read-only: what `open` does past MAX_BYTES or MAX_LINES.
    fn truncate_lines(&mut self, max: usize) {
        self.lines.truncate(max);
        self.line_ids.truncate(max);
        self.readonly = Some(format!("truncated to {} MB / {MAX_LINES} lines: read-only, cannot be saved", MAX_BYTES >> 20));
    }

    pub fn from_text(text: &str, syntax: &str, why: &str) -> Buffer {
        let mut b = Buffer::empty(None);
        b.set_text(text);
        b.readonly = Some(why.into());
        b.set_syntax(syntaxes().find_syntax_by_name(syntax));
        b
    }

    /// A read-only buffer of exactly `lines`, highlighted as `path`'s language (a
    /// diff side or hover signature).
    pub fn from_lines(path: &str, lines: Vec<String>, why: &str) -> Buffer {
        let mut b = Buffer::empty(None);
        if !lines.is_empty() {
            b.lines = lines;
            b.line_ids = fresh_line_ids(b.lines.len()).collect();
        }
        b.readonly = Some(why.into());
        b.shows = Shows::Report;
        let (ss, p) = (syntaxes(), Path::new(path));
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
        b.set_syntax(ss.find_syntax_by_extension(ext).or_else(|| ss.find_syntax_by_extension(name)).or_else(|| ss.find_syntax_by_first_line(&b.lines[0])));
        b
    }

    /// ELF file `path` as where its bytes go (look/size.rs); None without readelf.
    pub fn elf_size(path: &Path) -> Option<Buffer> {
        let name = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let mut b = Buffer::from_lines("size.md", crate::look::size::elf_report(path, &name)?, "ELF file: where its bytes go");
        b.path = Some(path.to_path_buf());
        b.mtime = fs::metadata(path).and_then(|m| m.modified()).ok();
        (b.elf_file, b.shows) = (true, Shows::Size);
        Some(b)
    }

    /// A PDF as its text (`lines`, from pdftotext), read-only, its pages as headings.
    pub fn pdf_text(path: &Path, lines: Vec<String>) -> Buffer {
        let mut b = Buffer::from_lines("text.md", lines, "a PDF's text (pdftotext), read-only");
        b.path = Some(path.to_path_buf());
        b.mtime = fs::metadata(path).and_then(|m| m.modified()).ok();
        b.shows = Shows::PdfText;
        b
    }

    pub fn open(path: &Path) -> Buffer {
        Buffer::open_as(path, None)
    }

    /// `open`, as a hexdump (`hex` Some(true)) or as text (Some(false)) whatever the file.
    pub fn open_as(path: &Path, hex: Option<bool>) -> Buffer {
        let mut b = Buffer::empty(Some(path.to_path_buf()));
        b.hex = hex;
        match fs::metadata(path) {
            Ok(m) if m.is_file() => {
                b.mtime = m.modified().ok();
                b.mode = Some(m.permissions().mode() & 0o7777);
            }
            Ok(_) => {
                b.readonly = Some("not a regular file".into());
                return b;
            }
            Err(e) => {
                b.readonly = Some(e.to_string());
                return b;
            }
        }
        // A picture, a PDF or a 3D model: shown as one (its bytes on asking: View: Toggle
        // Hexdump).
        if let Some(kind) = crate::media::kind(path).filter(|_| hex != Some(true)) {
            b.shows = Shows::Media(kind);
            b.readonly = Some(match kind {
                crate::media::Kind::Image => "a picture, shown as one".into(),
                crate::media::Kind::Pdf => "a PDF, its pages shown".into(),
                crate::media::Kind::Stl => "a 3D model, shown as one".into(),
            });
            return b;
        }
        let mut buf = Vec::new();
        if let Err(e) = fs::File::open(path).and_then(|f| f.take(MAX_BYTES + 1).read_to_end(&mut buf)) {
            b.readonly = Some(e.to_string());
            return b;
        }
        // An ELF file: what readelf says about it (its bytes: View: Toggle Hexdump).
        b.elf_file = crate::look::elf::is_elf(&buf);
        if b.elf_file && hex != Some(true) {
            if let Some(report) = crate::look::elf::report(path) {
                let name = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                let mut lines = crate::look::elf::view(&name, &report);
                lines.truncate(MAX_LINES);
                b.lines = lines;
                b.line_ids = fresh_line_ids(b.lines.len()).collect();
                b.shows = Shows::Elf;
                b.readonly = Some("ELF file: what readelf says about it".into());
                b.set_syntax(syntaxes().find_syntax_by_name("Markdown"));
                return b;
            }
        }
        // A binary file (a NUL early on, or a .bin) is shown as `hexdump -C` shows it.
        let nul = buf[..buf.len().min(8192)].contains(&0);
        if hex.unwrap_or(nul || path.extension().is_some_and(|e| e == "bin")) {
            let shown = buf.len().min(MAX_LINES * 16);
            b.shows = Shows::Hex;
            b.readonly = Some(if shown < buf.len() {
                format!("binary file: a hexdump of its first {} MB, cannot be edited", shown / 1_000_000)
            } else {
                "binary file: shown as a hexdump, cannot be edited".into()
            });
            if shown > 0 {
                b.lines = hexdump(&buf[..shown]);
                b.line_ids = fresh_line_ids(b.lines.len()).collect();
            }
            b.set_syntax(None);
            return b;
        }
        let capped = buf.len() as u64 > MAX_BYTES;
        buf.truncate(MAX_BYTES as usize);
        if nul {
            // Asked for as text: saving would corrupt it.
            b.readonly = Some("binary file shown as text: cannot be edited".into());
        }
        let text = match String::from_utf8(buf) {
            Ok(s) => s,
            Err(e) => {
                if !capped && b.readonly.is_none() {
                    b.readonly = Some("not valid UTF-8: read-only so saving cannot corrupt it".into());
                }
                String::from_utf8_lossy(e.as_bytes()).into_owned()
            }
        };
        b.set_text(&text);
        if capped || b.lines.len() > MAX_LINES {
            b.truncate_lines(MAX_LINES);
        }
        let ss = syntaxes();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        let syn = ss
            .find_syntax_by_extension(ext)
            .or_else(|| ss.find_syntax_by_extension(name))
            .or_else(|| ss.find_syntax_by_first_line(&b.lines[0]));
        b.set_syntax(syn);
        b
    }

    fn set_text(&mut self, text: &str) {
        (self.lines, self.crlf, self.final_newline) = split_lines(text);
        self.line_ids = fresh_line_ids(self.lines.len()).collect();
        let tabs = self.lines.iter().take(2000).filter(|l| l.starts_with('\t')).count();
        let spaces = self.lines.iter().take(2000).filter(|l| l.starts_with(' ')).count();
        self.indent = if tabs > spaces { "\t".into() } else { " ".repeat(tab()) };
    }

    /// The file content as it would be written.
    pub fn text(&self) -> String {
        let eol = if self.crlf { "\r\n" } else { "\n" };
        let mut s = self.lines.join(eol);
        if self.final_newline {
            s.push_str(eol);
        }
        s
    }

    pub fn dirty(&self) -> bool {
        self.version != self.saved
    }

    /// Changes with every edit; undo/redo restore earlier values.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Widest display line; scrolling does not rescan the file on every frame.
    pub fn max_display_width(&mut self) -> usize {
        let stamp = (self.version, tab());
        if let Some((_, _, width)) = self.width_cache.filter(|&(v, t, _)| (v, t) == stamp) {
            return width;
        }
        let width = self.lines.iter().map(|s| display_col(s, s.len())).max().unwrap_or(0);
        self.width_cache = Some((stamp.0, stamp.1, width));
        width
    }

    /// Which text this is: the buffer (its first line's id, fresh to it) and its version.
    /// Cheap, for keys of what is worked out from the text.
    pub fn identity(&self) -> (Option<u64>, u64) {
        (self.line_ids.first().copied(), self.version)
    }

    /// Bracket nesting depth at the start of each line, every kind together as VS Code's
    /// bracket pair colouring counts them. Text only, like `bracket_pair`.
    pub fn bracket_depths(&mut self) -> std::rc::Rc<[u32]> {
        if self.derived.brackets.as_ref().is_none_or(|(v, _)| *v != self.version) {
            let mut d = 0u32;
            let depths = self.lines.iter().map(|l| {
                let start = d;
                for b in l.bytes() {
                    match b {
                        b'(' | b'[' | b'{' => d += 1,
                        b')' | b']' | b'}' => d = d.saturating_sub(1),
                        _ => {}
                    }
                }
                start
            });
            self.derived.brackets = Some((self.version, depths.collect()));
        }
        self.derived.brackets.as_ref().unwrap().1.clone()
    }

    /// Go to Symbol's and the breadcrumbs' symbols, for this version.
    pub fn symbols(&mut self) -> std::rc::Rc<[crate::nav::symbols::Symbol]> {
        if self.derived.symbols.as_ref().is_none_or(|(v, _)| *v != self.version) {
            // readelf's report is Markdown: its parts are the outline.
            // readelf's report, a size report, a PDF's text: Markdown, whatever the file.
            let path = if self.shows == Shows::Elf || self.lang == "Markdown" { "report.md" } else { self.path.as_deref().and_then(Path::to_str).unwrap_or("") };
            self.derived.symbols = Some((self.version, crate::nav::symbols::symbols(path, &self.lines).into()));
        }
        self.derived.symbols.as_ref().unwrap().1.clone()
    }

    pub fn clamp(&self, p: Pos) -> Pos {
        let line = p.line.min(self.lines.len() - 1);
        let l = &self.lines[line];
        let mut col = p.col.min(l.len());
        while !l.is_char_boundary(col) {
            col -= 1;
        }
        Pos::new(line, col)
    }

    pub fn clamp_view(&self, v: &mut View) {
        v.sync_folds(&self.lines, &self.line_ids, self.version());
        v.cursor = self.clamp(v.cursor);
        v.anchor = v.anchor.map(|a| self.clamp(a));
        self.settle_cursors(v);
        v.scroll = v.line_of(v.row_of(v.scroll.min(self.lines.len() - 1)));
    }

    pub fn text_range(&self, a: Pos, b: Pos) -> String {
        if a.line == b.line {
            return self.lines[a.line][a.col..b.col].to_string();
        }
        let mut s = self.lines[a.line][a.col..].to_string();
        for l in &self.lines[a.line + 1..b.line] {
            s.push('\n');
            s.push_str(l);
        }
        s.push('\n');
        s.push_str(&self.lines[b.line][..b.col]);
        s
    }

    pub fn selected_text(&self, v: &View) -> Option<String> {
        let (a, b) = v.selection()?;
        Some(self.text_range(self.clamp(a), self.clamp(b)))
    }

    // ---- raw edits ---------------------------------------------------------

    fn ins_raw(&mut self, at: Pos, s: &str) -> Pos {
        let tail = self.lines[at.line].split_off(at.col);
        let mut parts = s.split('\n');
        self.lines[at.line].push_str(parts.next().unwrap_or(""));
        let rest: Vec<String> = parts.map(String::from).collect();
        let end = match rest.last() {
            None => Pos::new(at.line, self.lines[at.line].len()),
            Some(last) => Pos::new(at.line + rest.len(), last.len()),
        };
        self.lines.splice(at.line + 1..at.line + 1, rest);
        self.line_ids.splice(at.line + 1..at.line + 1, fresh_line_ids(end.line - at.line));
        if at.col == 0 {
            // At a line's start, its original text (and fold) moves after the insertion.
            self.line_ids.swap(at.line, end.line);
        }
        self.lines[end.line].push_str(&tail);
        self.invalidate(at.line);
        end
    }

    fn del_raw(&mut self, a: Pos, b: Pos) -> String {
        if a.line == b.line {
            let s = self.lines[a.line].drain(a.col..b.col).collect();
            self.invalidate(a.line);
            return s;
        }
        let tail = self.lines[b.line][b.col..].to_string();
        if a.col == 0 {
            self.line_ids[a.line] = if b.col == 0 { self.line_ids[b.line] } else { fresh_line_ids(1).next().unwrap() };
        }
        self.line_ids.drain(a.line + 1..=b.line);
        let mut removed = self.lines[a.line].split_off(a.col);
        let mid: Vec<String> = self.lines.drain(a.line + 1..=b.line).collect();
        let n = mid.len();
        for (k, l) in mid.into_iter().enumerate() {
            removed.push('\n');
            removed.push_str(if k + 1 == n { &l[..b.col] } else { &l });
        }
        self.lines[a.line].push_str(&tail);
        self.invalidate(a.line);
        removed
    }

    // ---- undo groups -------------------------------------------------------

    fn begin(&mut self, v: &mut View, kind: Kind) {
        if self.batch {
            return;
        }
        self.clamp_view(v);
        v.unfold_at(v.cursor.line);
        let merge = kind != Kind::Other
            && self.open_kind == Some(kind)
            && self.last_edit.is_some_and(|t| t.elapsed() < UNDO_PAUSE)
            && self.undo.last().is_some_and(|g| g.after == (v.cursor, v.anchor));
        if !merge {
            self.undo.push(Group {
                ops: Vec::new(),
                before: (v.cursor, v.anchor),
                after: (v.cursor, v.anchor),
                ver_before: self.version,
                ver_after: self.version,
            });
        }
        self.open_kind = (kind != Kind::Other).then_some(kind);
    }

    fn end(&mut self, v: &mut View) {
        if self.batch {
            return;
        }
        if self.undo.last().is_some_and(|g| g.ops.is_empty()) {
            self.undo.pop();
            return;
        }
        if let Some(g) = self.undo.last_mut() {
            g.after = (v.cursor, v.anchor);
            g.ver_after = self.version;
        }
        self.last_edit = Some(Instant::now());
        let excess = self.undo.len().saturating_sub(UNDO_LIMIT);
        self.undo.drain(..excess);
        self.redo.clear();
        self.clamp_view(v);
    }

    fn bump(&mut self) {
        self.ver_counter += 1;
        self.version = self.ver_counter;
    }

    fn do_ins(&mut self, at: Pos, s: &str) -> Pos {
        let e = self.ins_raw(at, s);
        self.bump();
        if let Some(g) = self.undo.last_mut() {
            g.ops.push(Op::Ins(at, s.to_string()));
        }
        e
    }

    fn do_del(&mut self, a: Pos, b: Pos) {
        let s = self.del_raw(a, b);
        self.bump();
        if let Some(g) = self.undo.last_mut() {
            g.ops.push(Op::Del(a, s));
        }
    }

    pub fn undo(&mut self, v: &mut View) -> bool {
        self.clamp_view(v);
        self.open_kind = None;
        let Some(g) = self.undo.pop() else { return false };
        for op in g.ops.iter().rev() {
            match op {
                Op::Ins(at, s) => {
                    self.del_raw(*at, end_pos(*at, s));
                }
                Op::Del(at, s) => {
                    self.ins_raw(*at, s);
                }
            }
        }
        self.version = g.ver_before;
        (v.cursor, v.anchor) = g.before;
        v.want_x = None;
        v.extra.clear();
        self.redo.push(g);
        self.clamp_view(v);
        true
    }

    pub fn redo(&mut self, v: &mut View) -> bool {
        self.clamp_view(v);
        self.open_kind = None;
        let Some(g) = self.redo.pop() else { return false };
        for op in &g.ops {
            match op {
                Op::Ins(at, s) => {
                    self.ins_raw(*at, s);
                }
                Op::Del(at, s) => {
                    self.del_raw(*at, end_pos(*at, s));
                }
            }
        }
        self.version = g.ver_after;
        (v.cursor, v.anchor) = g.after;
        v.extra.clear();
        v.want_x = None;
        self.undo.push(g);
        self.clamp_view(v);
        true
    }

    // ---- editing commands (no-ops on read-only buffers) --------------------

    fn delete_selection(&mut self, v: &mut View) -> bool {
        match v.selection() {
            Some((a, b)) => {
                let (a, b) = (self.clamp(a), self.clamp(b));
                self.do_del(a, b);
                v.cursor = a;
                v.anchor = None;
                true
            }
            None => {
                v.anchor = None;
                false
            }
        }
    }

    fn insert_kind(&mut self, v: &mut View, s: &str, kind: Kind) {
        if self.readonly.is_some() {
            return;
        }
        v.cursor = self.clamp(v.cursor);
        self.begin(v, kind);
        self.delete_selection(v);
        v.cursor = self.do_ins(v.cursor, s);
        v.want_x = None;
        self.end(v);
    }

    /// Each range (start, end) replaced by its text, as one undo step (an API edit). The
    /// ranges must not overlap; the last goes first, so the others' positions hold.
    pub fn replace_ranges(&mut self, v: &mut View, mut changes: Vec<(Pos, Pos, String)>) {
        if self.readonly.is_some() {
            return;
        }
        changes.sort_by_key(|c| std::cmp::Reverse(c.0));
        self.begin(v, Kind::Other);
        self.batch = true;
        for (a, b, s) in changes {
            (v.anchor, v.cursor) = (Some(self.clamp(a)), self.clamp(b));
            self.delete_selection(v);
            v.cursor = self.do_ins(v.cursor, &s.replace("\r\n", "\n").replace('\r', "\n"));
        }
        self.batch = false;
        (v.anchor, v.want_x) = (None, None);
        self.end(v);
    }

    /// Type or paste text at the cursor, replacing the selection.
    pub fn insert(&mut self, v: &mut View, s: &str) {
        let s = s.replace("\r\n", "\n").replace('\r', "\n");
        let typing = s.chars().count() == 1 && s != "\n";
        // Word boundary: a space typed after a word starts a new undo step.
        let c = self.clamp(v.cursor);
        let prev = self.lines[c.line][..c.col].chars().next_back();
        if typing && s.starts_with(char::is_whitespace) && prev.is_some_and(|p| !p.is_whitespace()) {
            self.open_kind = None;
        }
        self.insert_kind(v, &s, if typing { Kind::Type } else { Kind::Other });
    }

    /// The bracket beside `cur` (just before it first, as VS Code picks) and its partner.
    /// Text only: a bracket inside a string or a comment counts like any other.
    pub fn bracket_pair(&self, cur: Pos) -> Option<(Pos, Pos)> {
        let line = self.lines.get(cur.line)?.as_bytes();
        let beside = [cur.col.checked_sub(1), Some(cur.col)];
        let col = beside.into_iter().flatten().find(|&c| line.get(c).is_some_and(|b| b"()[]{}".contains(b)))?;
        let mine = line[col];
        let (other, down) = match mine {
            b'(' => (b')', true),
            b'[' => (b']', true),
            b'{' => (b'}', true),
            b')' => (b'(', false),
            b']' => (b'[', false),
            _ => (b'{', false),
        };
        let mut depth = 0usize;
        let mut step = |c: u8| {
            if c == mine {
                depth += 1;
            } else if c == other {
                depth -= 1;
            }
            depth == 0
        };
        if down {
            for l in cur.line..self.lines.len().min(cur.line + BRACKET_LINES) {
                let bytes = self.lines[l].as_bytes();
                let from = if l == cur.line { col } else { 0 };
                if let Some(c) = (from..bytes.len()).find(|&c| step(bytes[c])) {
                    return Some((Pos::new(cur.line, col), Pos::new(l, c)));
                }
            }
        } else {
            for l in (cur.line.saturating_sub(BRACKET_LINES)..=cur.line).rev() {
                let bytes = self.lines[l].as_bytes();
                let to = if l == cur.line { col + 1 } else { bytes.len() };
                if let Some(c) = (0..to).rev().find(|&c| step(bytes[c])) {
                    return Some((Pos::new(cur.line, col), Pos::new(l, c)));
                }
            }
        }
        None
    }

    /// Ctrl+Shift+Up/Down: one more cursor past the outermost one, at the same column.
    /// It becomes the main cursor, so the view follows it.
    pub fn add_cursor(&mut self, v: &mut View, down: bool) {
        self.clamp_view(v);
        let lines = v.extra.iter().chain([&v.cursor]).map(|p| p.line);
        let edge = if down { lines.max() } else { lines.min() }.unwrap_or(v.cursor.line);
        let next = v.shift_line(edge, if down { 1 } else { -1 }).min(self.lines.len() - 1);
        if next == edge {
            return;
        }
        let x = v.want_x.unwrap_or_else(|| display_col(&self.lines[v.cursor.line], v.cursor.col));
        v.extra.push(v.cursor);
        v.anchor = None;
        v.cursor = Pos::new(next, byte_at_display(&self.lines[next], x));
        v.want_x = Some(x);
        self.settle_cursors(v);
    }

    /// Extra cursors in order, inside the text, none on another.
    fn settle_cursors(&self, v: &mut View) {
        if v.extra.is_empty() {
            return;
        }
        let main = self.clamp(v.cursor);
        let mut extra: Vec<Pos> = v.extra.iter().map(|p| self.clamp(*p)).filter(|p| *p != main).collect();
        extra.sort();
        extra.dedup();
        v.extra = extra;
    }

    /// Run an edit at every cursor, as one undo step. Each edit moves the text under the
    /// other cursors, so they follow the operations it recorded.
    pub(crate) fn at_cursors(&mut self, v: &mut View, kind: Kind, mut edit: impl FnMut(&mut Buffer, &mut View)) {
        if v.extra.is_empty() {
            return edit(self, v);
        }
        self.begin(v, kind);
        let mut cursors: Vec<Pos> = std::iter::once(v.cursor).chain(v.extra.drain(..)).collect();
        self.batch = true;
        for i in 0..cursors.len() {
            (v.cursor, v.anchor, v.want_x) = (cursors[i], None, None);
            let done = self.undo.last().map_or(0, |g| g.ops.len());
            edit(self, v);
            cursors[i] = v.cursor;
            let ops = self.undo.last().map_or(Vec::new(), |g| g.ops[done..].to_vec());
            for (_, c) in cursors.iter_mut().enumerate().filter(|(j, _)| *j != i) {
                *c = ops.iter().fold(*c, through);
            }
        }
        self.batch = false;
        v.cursor = cursors[0];
        v.extra = cursors[1..].to_vec();
        self.settle_cursors(v);
        self.end(v);
    }

    /// Move every cursor the same way; cursors that meet become one.
    pub fn move_cursors(&mut self, v: &mut View, mut step: impl FnMut(&mut Buffer, &mut View)) {
        if v.extra.is_empty() {
            return step(self, v);
        }
        let extras = std::mem::take(&mut v.extra);
        step(self, v);
        let (main, want) = (v.cursor, v.want_x);
        let mut moved = Vec::with_capacity(extras.len());
        for p in extras {
            (v.cursor, v.anchor, v.want_x) = (p, None, None);
            step(self, v);
            moved.push(v.cursor);
        }
        (v.cursor, v.anchor, v.want_x) = (main, None, want);
        v.extra = moved;
        self.settle_cursors(v);
    }

    /// The lines an edit of whole lines acts on: the selection's, without a last line it
    /// only touches at column 0, or the cursor's.
    fn line_span(&self, v: &View) -> (usize, usize) {
        match v.selection() {
            Some((a, e)) if e.col == 0 && e.line > a.line => (a.line, e.line - 1),
            Some((a, e)) => (a.line, e.line),
            None => (self.clamp(v.cursor).line, self.clamp(v.cursor).line),
        }
    }

    fn shift_view(v: &mut View, down: bool, by: usize) {
        let line = |p: Pos| if down { p.line + by } else { p.line - by };
        v.cursor = Pos::new(line(v.cursor), v.cursor.col);
        v.anchor = v.anchor.map(|a| Pos::new(line(a), a.col));
        v.want_x = None;
    }

    /// Alt+Up/Down: the current lines swap with the line above or below. One undo step.
    pub fn move_lines(&mut self, v: &mut View, down: bool) {
        let (start, end) = self.line_span(v);
        let n = self.lines.len();
        if self.readonly.is_some() || if down { end + 1 >= n } else { start == 0 } {
            return;
        }
        self.begin(v, Kind::Other);
        if down {
            let below = self.lines[end + 1].clone();
            if end + 2 < n {
                self.do_del(Pos::new(end + 1, 0), Pos::new(end + 2, 0));
            } else {
                self.do_del(Pos::new(end, self.lines[end].len()), Pos::new(end + 1, below.len()));
            }
            self.do_ins(Pos::new(start, 0), &format!("{below}\n"));
        } else {
            let above = self.lines[start - 1].clone();
            self.do_del(Pos::new(start - 1, 0), Pos::new(start, 0));
            if end < self.lines.len() {
                self.do_ins(Pos::new(end, 0), &format!("{above}\n"));
            } else {
                self.do_ins(Pos::new(end - 1, self.lines[end - 1].len()), &format!("\n{above}"));
            }
        }
        Self::shift_view(v, down, 1);
        self.end(v);
    }

    /// Shift+Alt+Down: the current lines again below themselves, the cursor on the copy.
    pub fn duplicate_lines(&mut self, v: &mut View) {
        let (start, end) = self.line_span(v);
        if self.readonly.is_some() {
            return;
        }
        let block = self.lines[start..=end].join("\n");
        self.begin(v, Kind::Other);
        if end + 1 < self.lines.len() {
            self.do_ins(Pos::new(end + 1, 0), &format!("{block}\n"));
        } else {
            self.do_ins(Pos::new(end, self.lines[end].len()), &format!("\n{block}"));
        }
        Self::shift_view(v, true, end - start + 1);
        self.end(v);
    }

    /// A character typed in the editor, closing brackets and quotes: a selection is wrapped,
    /// a closer already there is stepped over, and a pair opens only where nothing would be
    /// swallowed by it. A quote after a word or a backslash stays single.
    pub fn type_char(&mut self, v: &mut View, c: char, brackets: bool, quotes: bool) {
        let is_quote = matches!(c, '"' | '\'' | '`');
        let close = match c {
            '(' if brackets => Some(')'),
            '[' if brackets => Some(']'),
            '{' if brackets => Some('}'),
            _ if quotes && is_quote => Some(c),
            _ => None,
        };
        let cur = self.clamp(v.cursor);
        let line = &self.lines[cur.line];
        let (before, after) = (line[..cur.col].chars().next_back(), line[cur.col..].chars().next());
        let closer = (brackets && matches!(c, ')' | ']' | '}')) || (quotes && is_quote);
        if self.readonly.is_some() {
            return self.insert(v, &c.to_string());
        }
        if let (Some(close), Some((a, e))) = (close, v.selection()) {
            self.begin(v, Kind::Other);
            self.do_ins(e, &close.to_string());
            self.do_ins(a, &c.to_string());
            let inside = |p: Pos| if p.line == a.line { Pos::new(p.line, p.col + c.len_utf8()) } else { p };
            (v.anchor, v.cursor) = (Some(inside(a)), inside(e));
            v.want_x = None;
            return self.end(v);
        }
        if closer && after == Some(c) && v.selection().is_none() {
            v.cursor = Pos::new(cur.line, cur.col + c.len_utf8());
            v.want_x = None;
            return;
        }
        let room = after.is_none_or(|a| a.is_whitespace() || ")]}>,;:.".contains(a));
        let single = is_quote && before.is_some_and(|b| b.is_alphanumeric() || b == '_' || b == '\\');
        match close.filter(|_| room && !single && v.selection().is_none()) {
            Some(close) => {
                self.begin(v, Kind::Type);
                self.do_ins(cur, &format!("{c}{close}"));
                v.cursor = Pos::new(cur.line, cur.col + c.len_utf8());
                v.want_x = None;
                self.end(v);
            }
            None => self.insert(v, &c.to_string()),
        }
    }

    /// Backspace in the editor: inside an empty pair both halves go.
    pub fn backspace_pair(&mut self, v: &mut View, brackets: bool, quotes: bool) {
        let c = self.clamp(v.cursor);
        let line = &self.lines[c.line];
        let pair = match (line[..c.col].chars().next_back(), line[c.col..].chars().next()) {
            (Some('('), Some(')')) | (Some('['), Some(']')) | (Some('{'), Some('}')) => brackets,
            (Some(a @ ('"' | '\'' | '`')), Some(b)) if a == b => quotes,
            _ => false,
        };
        if !pair || self.readonly.is_some() || v.selection().is_some() {
            return self.backspace(v);
        }
        self.begin(v, Kind::Erase);
        self.do_del(Pos::new(c.line, c.col - 1), Pos::new(c.line, c.col + 1));
        v.cursor = Pos::new(c.line, c.col - 1);
        v.want_x = None;
        self.end(v);
    }

    /// Enter: new line keeping the current line's indentation.
    pub fn newline(&mut self, v: &mut View) {
        let c = self.clamp(v.cursor);
        let indent: String = self.lines[c.line][..c.col].chars().take_while(|c| *c == ' ' || *c == '\t').collect();
        self.insert_kind(v, &format!("\n{indent}"), Kind::Other);
    }

    pub fn backspace(&mut self, v: &mut View) {
        if self.readonly.is_some() {
            return;
        }
        v.cursor = self.clamp(v.cursor);
        self.begin(v, Kind::Erase);
        if !self.delete_selection(v) {
            let c = v.cursor;
            let a = if c.col > 0 {
                Pos::new(c.line, prev_boundary(&self.lines[c.line], c.col))
            } else if c.line > 0 {
                Pos::new(c.line - 1, self.lines[c.line - 1].len())
            } else {
                c
            };
            if a != c {
                self.do_del(a, c);
                v.cursor = a;
            }
        }
        v.want_x = None;
        self.end(v);
    }

    pub fn delete(&mut self, v: &mut View) {
        if self.readonly.is_some() {
            return;
        }
        v.cursor = self.clamp(v.cursor);
        self.begin(v, Kind::Other);
        if !self.delete_selection(v) {
            let c = v.cursor;
            let l = &self.lines[c.line];
            let b = if c.col < l.len() {
                Pos::new(c.line, next_boundary(l, c.col))
            } else if c.line + 1 < self.lines.len() {
                Pos::new(c.line + 1, 0)
            } else {
                c
            };
            if b != c {
                self.do_del(c, b);
            }
        }
        self.end(v);
    }

    /// Ctrl+/: comment the selected lines (the cursor's without a selection) at their least
    /// indent, or uncomment them when every non-blank one already is. One undo step; the
    /// cursor and selection stay on their text.
    pub fn toggle_comment(&mut self, v: &mut View, (open, close): (&str, &str)) {
        if self.readonly.is_some() {
            return;
        }
        let c = self.clamp(v.cursor);
        let (first, last) = self.sel_lines(v).unwrap_or((c.line, c.line));
        let blank = |l: &str| l.trim().is_empty();
        let lead = |l: &str| l.len() - l.trim_start_matches([' ', '\t']).len();
        let lines = &self.lines[first..=last];
        let commented = |l: &str| {
            let t = l.trim_start_matches([' ', '\t']).trim_end();
            t.starts_with(open) && t.ends_with(close) && t.len() >= open.len() + close.len()
        };
        if lines.iter().all(|l| blank(l)) {
            return;
        }
        let remove = lines.iter().filter(|l| !blank(l)).all(|l| commented(l));
        let indent = lines.iter().filter(|l| !blank(l)).map(|l| lead(l)).min().unwrap_or(0);
        v.extra.clear();
        self.begin(v, Kind::Other);
        for l in first..=last {
            let text = self.lines[l].clone();
            if blank(&text) {
                continue;
            }
            // (byte where the edit is, bytes removed there) for each end of the line.
            let mut edits: Vec<(usize, isize)> = Vec::new();
            if remove {
                let at = lead(&text);
                let after = &text[at + open.len()..];
                let n = open.len() + usize::from(after.starts_with(' '));
                if !close.is_empty() {
                    let end = text.trim_end().len();
                    let body = &text[..end - close.len()];
                    let m = close.len() + usize::from(body.ends_with(' ') && body.len() > at + n);
                    self.do_del(Pos::new(l, end - m), Pos::new(l, end));
                    edits.push((end - m, -(m as isize)));
                }
                self.do_del(Pos::new(l, at), Pos::new(l, at + n));
                edits.push((at, -(n as isize)));
            } else {
                if !close.is_empty() {
                    let end = text.trim_end().len();
                    self.do_ins(Pos::new(l, end), &format!(" {close}"));
                    edits.push((end, close.len() as isize + 1));
                }
                self.do_ins(Pos::new(l, indent), &format!("{open} "));
                edits.push((indent, open.len() as isize + 1));
            }
            for p in std::iter::once(&mut v.cursor).chain(v.anchor.as_mut()).filter(|p| p.line == l) {
                for &(at, d) in &edits {
                    if p.col > at || (d > 0 && p.col == at && at > 0) {
                        p.col = p.col.saturating_add_signed(d).max(at);
                    }
                }
            }
        }
        self.end(v);
    }

    /// Lines touched by the selection (a selection ending at column 0 excludes that line).
    fn sel_lines(&self, v: &View) -> Option<(usize, usize)> {
        let (a, b) = v.selection()?;
        let last = if b.col == 0 && b.line > a.line { b.line - 1 } else { b.line };
        (last > a.line || a.line != b.line).then_some((a.line, last))
    }

    /// Tab: indent selected lines, or insert indentation at the cursor.
    pub fn indent(&mut self, v: &mut View) {
        if self.readonly.is_some() {
            return;
        }
        let Some((first, last)) = self.sel_lines(v) else {
            let c = self.clamp(v.cursor);
            let unit = if self.indent == "\t" {
                "\t".to_string()
            } else {
                " ".repeat(tab() - display_col(&self.lines[c.line], c.col) % tab())
            };
            return self.insert_kind(v, &unit, Kind::Other);
        };
        self.begin(v, Kind::Other);
        let unit = self.indent.clone();
        for l in first..=last {
            self.do_ins(Pos::new(l, 0), &unit);
        }
        for p in std::iter::once(&mut v.cursor).chain(v.anchor.as_mut()) {
            if (first..=last).contains(&p.line) && p.col > 0 {
                p.col += unit.len();
            }
        }
        self.end(v);
    }

    /// Shift+Tab: remove one indentation level from the selected or current lines.
    pub fn outdent(&mut self, v: &mut View) {
        if self.readonly.is_some() {
            return;
        }
        let (first, last) = self.sel_lines(v).unwrap_or((v.cursor.line, v.cursor.line));
        self.begin(v, Kind::Other);
        for l in first..=last.min(self.lines.len() - 1) {
            let line = &self.lines[l];
            let n = if line.starts_with('\t') { 1 } else { line.bytes().take(tab()).take_while(|b| *b == b' ').count() };
            if n > 0 {
                self.do_del(Pos::new(l, 0), Pos::new(l, n));
                for p in std::iter::once(&mut v.cursor).chain(v.anchor.as_mut()) {
                    if p.line == l {
                        p.col = p.col.saturating_sub(n);
                    }
                }
            }
        }
        self.end(v);
    }

    /// Replace lines `start..end` with `with` (a quick-diff Revert): one undo
    /// step, the cursor at the start of the range. `start == end` inserts.
    pub fn replace_lines(&mut self, v: &mut View, start: usize, end: usize, with: &[String]) -> bool {
        let n = self.lines.len();
        if self.readonly.is_some() || start > end || end > n {
            return false;
        }
        let eol = |l: usize| Pos::new(l, self.lines[l].len());
        // Keep the line break structure: a range that reaches the end of the
        // buffer takes the break before it instead of the one after it.
        let (a, b, text) = if end < n {
            (Pos::new(start, 0), Pos::new(end, 0), with.iter().map(|l| format!("{l}\n")).collect::<String>())
        } else if start > 0 {
            (eol(start - 1), eol(n - 1), with.iter().map(|l| format!("\n{l}")).collect::<String>())
        } else {
            (Pos::new(0, 0), eol(n - 1), with.join("\n"))
        };
        self.begin(v, Kind::Other);
        if a != b {
            self.do_del(a, b);
        }
        if !text.is_empty() {
            self.do_ins(a, &text);
        }
        v.anchor = None;
        v.cursor = self.clamp(Pos::new(start, 0));
        self.end(v);
        true
    }

    /// Before a save: trailing whitespace goes from the lines edited since the file on disk
    /// (every line of a new file), so a save never adds noise to a diff, and the file ends
    /// with a newline. Markdown and patches keep theirs, where it can mean something.
    pub fn tidy(&mut self, v: &mut View, trim: bool, final_newline: bool) {
        if self.readonly.is_some() {
            return;
        }
        let extension = self.path.as_ref().and_then(|p| p.extension()).and_then(|e| e.to_str()).unwrap_or("");
        if trim && !matches!(extension.to_ascii_lowercase().as_str(), "md" | "markdown" | "mdx" | "patch" | "diff") {
            let bare = |l: &String| l.trim_end_matches([' ', '\t']).len();
            let spans: Vec<(usize, usize)> = self.edited_lines().into_iter().map(|l| (l, bare(&self.lines[l]))).filter(|&(l, keep)| keep < self.lines[l].len()).collect();
            if !spans.is_empty() {
                self.begin(v, Kind::Other);
                for &(line, keep) in spans.iter().rev() {
                    let end = self.lines[line].len();
                    self.do_del(Pos::new(line, keep), Pos::new(line, end));
                }
                v.cursor = self.clamp(v.cursor);
                v.anchor = v.anchor.map(|a| self.clamp(a));
                self.end(v);
            }
        }
        if final_newline && self.lines.iter().any(|l| !l.is_empty()) {
            self.final_newline = true;
        }
    }

    /// The lines that differ from the file on disk, or all of them without one.
    fn edited_lines(&self) -> Vec<usize> {
        let Some(disk) = self.path.as_ref().and_then(|p| fs::read_to_string(p).ok()) else {
            return (0..self.lines.len()).collect();
        };
        let (old, ..) = split_lines(&disk);
        let a: Vec<&str> = old.iter().map(String::as_str).collect();
        let b: Vec<&str> = self.lines.iter().map(String::as_str).collect();
        capture_diff_slices_deadline(Algorithm::Myers, &a, &b, Some(Instant::now() + Duration::from_millis(100)))
            .into_iter()
            .flat_map(|op| {
                let (tag, _, new) = op.as_tag_tuple();
                if matches!(tag, DiffTag::Insert | DiffTag::Replace) { new } else { 0..0 }
            })
            .collect()
    }

    /// Replace every match with its own text (back to front so earlier positions stay valid). One undo step.
    pub fn replace_each(&mut self, v: &mut View, matches: &[(Pos, Pos, String)]) -> usize {
        if self.readonly.is_some() || matches.is_empty() {
            return 0;
        }
        self.begin(v, Kind::Other);
        for (a, b, with) in matches.iter().rev() {
            self.do_del(*a, *b);
            self.do_ins(*a, with);
        }
        v.anchor = None;
        v.cursor = self.clamp(v.cursor);
        self.end(v);
        matches.len()
    }

    // ---- movement ----------------------------------------------------------

    pub fn move_to(&mut self, v: &mut View, p: Pos, extend: bool) {
        v.extra.clear();
        v.unfold_at(p.line);
        if extend {
            v.anchor.get_or_insert(v.cursor);
        } else {
            v.anchor = None;
        }
        v.cursor = self.clamp(p);
        self.open_kind = None;
    }

    fn word_left(&self, c: Pos) -> Pos {
        if c.col == 0 {
            return if c.line > 0 { Pos::new(c.line - 1, self.lines[c.line - 1].len()) } else { c };
        }
        let l = &self.lines[c.line];
        let mut it = l[..c.col].char_indices().rev().skip_while(|(_, ch)| class(*ch) == 0).peekable();
        let Some(&(_, first)) = it.peek() else { return Pos::new(c.line, 0) };
        let k = class(first);
        let mut col = 0;
        for (i, ch) in it {
            if class(ch) != k {
                col = i + ch.len_utf8();
                break;
            }
        }
        Pos::new(c.line, col)
    }

    fn word_right(&self, c: Pos) -> Pos {
        let l = &self.lines[c.line];
        if c.col >= l.len() {
            return if c.line + 1 < self.lines.len() { Pos::new(c.line + 1, 0) } else { c };
        }
        let mut it = l[c.col..].char_indices().skip_while(|(_, ch)| class(*ch) == 0).peekable();
        let Some(&(_, first)) = it.peek() else { return Pos::new(c.line, l.len()) };
        let k = class(first);
        for (i, ch) in it {
            if class(ch) != k {
                return Pos::new(c.line, c.col + i);
            }
        }
        Pos::new(c.line, l.len())
    }

    pub fn left(&mut self, v: &mut View, extend: bool, word: bool) {
        if !extend && !word {
            if let Some((a, _)) = v.selection() {
                return self.move_to(v, a, false);
            }
        }
        let c = self.clamp(v.cursor);
        let p = if word {
            self.word_left(c)
        } else if c.col > 0 {
            Pos::new(c.line, prev_boundary(&self.lines[c.line], c.col))
        } else if c.line > 0 {
            Pos::new(c.line - 1, self.lines[c.line - 1].len())
        } else {
            c
        };
        self.move_to(v, p, extend);
        v.want_x = None;
    }

    pub fn right(&mut self, v: &mut View, extend: bool, word: bool) {
        if !extend && !word {
            if let Some((_, b)) = v.selection() {
                return self.move_to(v, b, false);
            }
        }
        let c = self.clamp(v.cursor);
        let l = &self.lines[c.line];
        let p = if word {
            self.word_right(c)
        } else if c.col < l.len() {
            Pos::new(c.line, next_boundary(l, c.col))
        } else if c.line + 1 < self.lines.len() {
            Pos::new(c.line + 1, 0)
        } else {
            c
        };
        self.move_to(v, p, extend);
        v.want_x = None;
    }

    pub fn vertical(&mut self, v: &mut View, delta: isize, extend: bool) {
        let c = self.clamp(v.cursor);
        let x = v.want_x.unwrap_or_else(|| display_col(&self.lines[c.line], c.col));
        let target = if v.visible.is_empty() { c.line as isize + delta } else { v.shift_line(c.line, delta) as isize };
        let p = if target < 0 {
            Pos::new(0, 0)
        } else if target as usize >= self.lines.len() {
            let last = self.lines.len() - 1;
            Pos::new(last, self.lines[last].len())
        } else {
            let line = target as usize;
            Pos::new(line, byte_at_display(&self.lines[line], x))
        };
        self.move_to(v, p, extend);
        v.want_x = Some(x);
    }

    /// Up/Down by `delta` screen rows of lines wrapped at `w` cells, keeping the column
    /// within the row (`want_x` is that, not the line's column, while wrapped).
    pub fn vertical_wrapped(&mut self, v: &mut View, delta: isize, extend: bool, w: usize) {
        let c = self.clamp(v.cursor);
        let (mut l, mut starts) = (c.line, wrap_starts(&self.lines[c.line], w));
        let dc = display_col(&self.lines[l], c.col);
        let mut row = wrap_row(&starts, dc);
        let mut x = v.want_x.unwrap_or(dc - starts[row]);
        let mut left = delta;
        while left != 0 {
            let next = if left > 0 { v.shift_line(l, 1) } else { v.shift_line(l, -1) };
            if left > 0 && row + 1 < starts.len() {
                row += 1;
            } else if left < 0 && row > 0 {
                row -= 1;
            } else if next != l && next < self.lines.len() {
                l = next;
                starts = wrap_starts(&self.lines[l], w);
                row = if left > 0 { 0 } else { starts.len() - 1 };
            } else {
                // Past the first or last row: the start or end of the line, as VS Code.
                x = if left > 0 { usize::MAX / 2 } else { 0 };
                row = if left > 0 { starts.len() - 1 } else { 0 };
                break;
            }
            left -= left.signum();
        }
        let end = starts.get(row + 1).map_or(usize::MAX, |&n| n.saturating_sub(1));
        let p = Pos::new(l, byte_at_display(&self.lines[l], (starts[row] + x.min(usize::MAX / 2)).min(end)));
        self.move_to(v, p, extend);
        v.want_x = Some(x.min(w));
    }

    /// Home: first non-blank, or column 0 when already there.
    pub fn home(&mut self, v: &mut View, extend: bool) {
        let c = self.clamp(v.cursor);
        let l = &self.lines[c.line];
        let first = l.len() - l.trim_start().len();
        self.move_to(v, Pos::new(c.line, if c.col == first { 0 } else { first }), extend);
        v.want_x = None;
    }

    pub fn end_of_line(&mut self, v: &mut View, extend: bool) {
        let c = self.clamp(v.cursor);
        self.move_to(v, Pos::new(c.line, self.lines[c.line].len()), extend);
        v.want_x = None;
    }

    pub fn select_all(&mut self, v: &mut View) {
        let last = self.lines.len() - 1;
        v.anchor = Some(Pos::new(0, 0));
        v.cursor = Pos::new(last, self.lines[last].len());
        self.open_kind = None;
    }

    /// Select the word under `p` (double-click).
    pub fn select_word(&mut self, v: &mut View, p: Pos) {
        let p = self.clamp(p);
        let Some((start, end)) = word_at(&self.lines[p.line], p.col) else { return self.move_to(v, p, false) };
        v.anchor = Some(Pos::new(p.line, start));
        v.cursor = Pos::new(p.line, end);
        self.open_kind = None;
    }

    // ---- disk ------------------------------------------------------------------

    /// Save. Normally atomic: temp file in the same directory (created with the
    /// file's mode, never wider), fsync, rename over the target (a symlink's
    /// target, not the link). A hard-linked file, or one in a directory we cannot
    /// create files in, is rewritten in place instead so links, owner and xattrs
    /// survive; callers write a hot-exit backup first.
    pub fn save(&mut self) -> Result<(), String> {
        if let Some(r) = &self.readonly {
            return Err(format!("read-only: {r}"));
        }
        let path = self.path.clone().ok_or("no file")?;
        let target = fs::canonicalize(&path).unwrap_or(path);
        let meta = fs::metadata(&target).ok();
        let now = meta.as_ref().and_then(|m| m.modified().ok());
        if self.mtime.is_some() && now != self.mtime && self.armed_mtime != now {
            self.armed_mtime = now;
            return Err("file changed on disk since it was loaded; Ctrl+S again overwrites it".into());
        }
        let data = self.text();
        let in_place = |why: &str| -> Result<(), String> {
            let mut f = fs::OpenOptions::new()
                .write(true)
                .truncate(true)
                .open(&target)
                .map_err(|e| format!("save failed ({why}): {e}"))?;
            #[cfg(test)]
            if FAIL_IN_PLACE.with(|c| c.replace(false)) {
                return Err(format!("save failed ({why}): injected: no space left on device"));
            }
            f.write_all(data.as_bytes()).and_then(|_| f.sync_all()).map_err(|e| format!("save failed ({why}): {e}"))
        };
        if meta.as_ref().is_some_and(|m| m.nlink() > 1) {
            in_place("hard link")?;
        } else {
            let dir = target.parent().ok_or("no parent directory")?;
            let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let tmp = dir.join(format!(".{name}.termcode.{}.tmp", std::process::id()));
            let _ = fs::remove_file(&tmp);
            let mode = self.mode.unwrap_or(0o644);
            match fs::OpenOptions::new().write(true).create_new(true).mode(mode & 0o777).open(&tmp) {
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => in_place("read-only directory")?,
                Err(e) => return Err(format!("save failed: {e}")),
                Ok(mut f) => {
                    let mut write = || -> std::io::Result<()> {
                        f.write_all(data.as_bytes())?;
                        // umask may have narrowed the create mode; restore the exact bits.
                        f.set_permissions(fs::Permissions::from_mode(mode))?;
                        f.sync_all()?;
                        fs::rename(&tmp, &target)?;
                        if let Ok(d) = fs::File::open(dir) {
                            let _ = d.sync_all();
                        }
                        Ok(())
                    };
                    if let Err(e) = write() {
                        let _ = fs::remove_file(&tmp);
                        return Err(format!("save failed: {e}"));
                    }
                }
            }
        }
        self.saved = self.version;
        self.armed_mtime = None;
        self.disk_changed = false;
        self.mtime = fs::metadata(&target).and_then(|m| m.modified()).ok();
        Ok(())
    }

    /// Compare with the disk: reload a clean buffer, flag a dirty one.
    /// Returns Some(true) when reloaded, Some(false) when a dirty buffer went stale.
    pub fn check_disk(&mut self) -> Option<bool> {
        let path = self.path.clone()?;
        let now = fs::metadata(&path).and_then(|m| m.modified()).ok();
        if now == self.mtime || self.disk_changed {
            return None;
        }
        if self.dirty() {
            self.disk_changed = true;
            return Some(false);
        }
        let fresh = Buffer::open_as(&path, self.hex);
        *self = fresh;
        Some(true)
    }
}

#[cfg(test)]
thread_local! {
    /// Test seam: make the next in-place write fail after truncating, like ENOSPC.
    pub static FAIL_IN_PLACE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
mod tests;
