//! Settings › Fonts: the terminal's font, chosen from fontconfig's monospace fonts, seen in
//! a picture drawn with it (the terminal draws text only in its own font), and set as
//! `termcode font set` sets it: the change to its config shown, written once agreed (the
//! old file kept as .bak), then Ghostty reloaded (Linux, over D-Bus) or how to reload it.
//! Nothing here prints or signals.

use crate::font::{self, Mono, Term};
use crate::settingsgraphics::{pixel, Graphics};
use crate::theme::{icons, P};
use crate::ui::kit::{self, Look};
use crate::ui::{fill, fit, popup_block};
use image::RgbaImage;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::prelude::*;
use ratatui::widgets::{Clear, Paragraph};
use std::path::PathBuf;
use unicode_width::UnicodeWidthStr;

/// The most fonts the open list shows at once (the wheel and the keys go through the rest).
const ROWS: usize = 5;

/// The preview's rows: its lines, a line a cell row, half a row above and below them.
const PREVIEW_H: u16 = 5;

/// The size's width: " − 13.5 pt + ".
const SIZE_W: u16 = 13;

/// What the preview draws: the characters that tell coding fonts apart (0O 1lI|), a
/// pangram, the operators ligatures join (fontdue draws them as single glyphs), the rest.
const SAMPLE: [&str; 4] = [
    "fn main() { println!(\"0O 1lI| {x}\"); }",
    "The quick brown fox jumps over the lazy dog",
    "-> => != === <= >= :: {} [] () /* */ //",
    "0123456789 !@#$%^&*_+-=~ ;:,.? 'single' `tick`",
];

/// The preview's graphics slot (settingsgraphics.rs).
const SLOT: usize = 14;

/// What the page reads its environment through (the terminal, its config's folder).
pub type Env = Box<dyn Fn(&str) -> Option<String>>;

/// The list while it is open: the text typed to find a font, the one chosen in it (of
/// those found), the first one in view.
struct List {
    query: String,
    /// Its caret, as chars from the end (`kit::line_caret`).
    back: usize,
    at: usize,
    off: usize,
}

/// A config file Use changes: where it is, whether it is there, the text it had when the
/// change was worked out, its new text, and its lines (each the line it replaces, none for
/// one added, and itself).
struct Change {
    path: PathBuf,
    there: bool,
    was: String,
    new: String,
    lines: Vec<(Option<String>, String)>,
}

/// The change Use asks about: the terminal, the files it changes (one, or Ghostty's two
/// when the font is set in one and the size in the other), whether the size is in it; the
/// button chosen (Cancel first).
struct Ask {
    term: Term,
    files: Vec<Change>,
    size: bool,
    button: usize,
}

/// What Use did, over the window until OK: its title (Written, Partly written, Not
/// written), each config written with what its old copy is kept as, then its lines (how to
/// reload, or why not), each wrapped whole.
struct Done {
    title: &'static str,
    written: Vec<(PathBuf, String)>,
    lines: Vec<String>,
}

#[derive(Default)]
struct Hits {
    dropdown: Rect,
    size: Rect,
    use_btn: Rect,
    list: Rect,
    done: Rect,
    rows: Vec<(Rect, usize)>,
    buttons: Vec<(Rect, usize)>,
}

pub struct FontPage {
    fonts: Vec<Mono>,
    env: Env,
    term: Result<Term, String>,
    /// The font the terminal's config sets now.
    current: Option<String>,
    /// The font chosen (shown, not yet the terminal's).
    sel: Option<usize>,
    /// The font size the terminal's config sets now (none: its default), and the one
    /// chosen, in tenths of a point.
    size_now: Option<u16>,
    size: u16,
    list: Option<List>,
    ask: Option<Ask>,
    done: Option<Done>,
    /// What Use said last: why it did not write, or that there was nothing to.
    note: String,
    /// What Use wrote last (shown while `note` is empty, a line each): each config with what
    /// its old copy is kept as. The paths are cut to the page when drawn.
    written: Option<Vec<(PathBuf, String)>>,
    /// Whether how to reload names Linux's keys (else the actions): the platform's, a test's
    /// either.
    linux: bool,
    /// Asks Ghostty to reload its config after a write (`font::reload_ghostty`; a test's own).
    reload: fn() -> bool,
    /// The chosen font's file read, by its file and face: for the preview.
    // ponytail: read on the UI thread when chosen; a large CJK font may stall a moment, a
    // worker thread if that shows.
    face: Option<(PathBuf, u32, Result<fontdue::Font, String>)>,
    hits: Hits,
}

impl FontPage {
    /// The page with fontconfig's fonts and the terminal termcode runs in (tests: made-up
    /// fonts, and Ghostty with its home in a folder of this process's under the temporary
    /// one, which the tests' sweep removes).
    pub fn load() -> Self {
        if cfg!(test) {
            let home = std::env::temp_dir().join(format!("termcode-fonts-home-{}", std::process::id()));
            let fonts = ["Alpha Mono", "Beta Mono", "Gamma Mono"].iter().enumerate().map(|(i, f)| Mono { family: f.to_string(), file: home.join(format!("{i}.ttf")), index: 0, ours: i == 1 }).collect();
            let home = home.to_string_lossy().into_owned();
            return Self::new(fonts, Box::new(move |k: &str| match k {
                "HOME" => Some(home.clone()),
                "TERM_PROGRAM" => Some("ghostty".into()),
                _ => None,
            }));
        }
        Self::new(font::parse_mono(&font::fc_mono(), &font::root()), Box::new(|k: &str| std::env::var(k).ok()))
    }

    pub(crate) fn new(fonts: Vec<Mono>, env: Env) -> Self {
        let term = font::detect(&*env);
        let mut p = Self { fonts, env, term, current: None, sel: None, size_now: None, size: 0, list: None, ask: None, done: None, note: String::new(), written: None, linux: cfg!(target_os = "linux"), reload: font::reload_ghostty, face: None, hits: Hits::default() };
        p.reread();
        p
    }

    /// The terminal's font and size read again from its config: the font chosen when
    /// fontconfig has it, the size chosen.
    fn reread(&mut self) {
        let cfgs = self.term.as_ref().ok().and_then(|t| Some((*t, font::configs(*t, &*self.env).ok()?)));
        self.current = cfgs.as_ref().and_then(|(t, c)| font::font(c, *t));
        self.size_now = cfgs.as_ref().and_then(|(t, c)| font::size(c, *t));
        self.sel = self.current.as_ref().and_then(|c| self.fonts.iter().position(|m| m.family.eq_ignore_ascii_case(c))).or(self.sel);
        self.size = self.size_was();
    }

    /// The size the terminal draws in now: its config's, else its default (no terminal
    /// known: Ghostty's, which only scales the preview by 1).
    fn size_was(&self) -> u16 {
        self.size_now.unwrap_or_else(|| self.term.as_ref().map_or(Term::Ghostty, |t| *t).default_size())
    }

    /// Its list, its question or what Use did is open: they take every key and click.
    pub fn modal(&self) -> bool {
        self.list.is_some() || self.ask.is_some() || self.done.is_some()
    }

    /// Its controls Tab goes through: the dropdown, and the size and Use where the terminal
    /// is known.
    pub fn controls(&self) -> usize {
        if self.term.is_ok() {
            3
        } else {
            1
        }
    }

    /// What the dropdown shows: the font chosen, else the terminal's own.
    fn label(&self) -> String {
        match (self.sel.and_then(|i| self.fonts.get(i)), &self.current, &self.term) {
            (Some(m), ..) => m.family.clone(),
            (None, Some(c), _) => c.clone(),
            (None, None, Ok(t)) => format!("{}'s default", t.name()),
            (None, None, Err(_)) => "Choose a font".into(),
        }
    }

    /// The fonts whose name holds `q` (any case), by index.
    fn found(&self, q: &str) -> Vec<usize> {
        let q = q.to_lowercase();
        (0..self.fonts.len()).filter(|&i| self.fonts[i].family.to_lowercase().contains(&q)).collect()
    }

    fn choose(&mut self, i: usize) {
        self.sel = Some(i);
        self.note.clear();
        self.written = None;
    }

    /// The font before (-1) or after (1) the one chosen, round.
    fn step(&mut self, d: i32) {
        let n = self.fonts.len();
        if n > 0 {
            self.choose(self.sel.map_or(if d > 0 { 0 } else { n - 1 }, |i| (i as i32 + d).rem_euclid(n as i32) as usize));
        }
    }

    /// The size a point smaller (-1) or bigger (1), within `font::SIZES`.
    fn step_size(&mut self, d: i32) {
        let (lo, hi) = (i32::from(*font::SIZES.start()), i32::from(*font::SIZES.end()));
        self.size = (i32::from(self.size) + d * 10).clamp(lo, hi) as u16;
        self.note.clear();
        self.written = None;
    }

    /// Control `n` clicked at `p`: the size's − (its left half) or + (its right half), else
    /// as `activate`.
    pub fn press(&mut self, n: usize, p: Position) {
        if n == 1 {
            let r = self.hits.size;
            return self.step_size(if p.x < r.x + r.width / 2 { -1 } else { 1 });
        }
        self.activate(n);
    }

    /// Control `n` used: the dropdown opens its list, Use asks about the change (the size
    /// steps with ←→, - and +).
    pub fn activate(&mut self, n: usize) {
        match n {
            1 => return,
            2 => return self.ask_use(),
            _ => {}
        }
        if self.fonts.is_empty() {
            self.note = "fontconfig lists no monospace fonts here (fc-list :spacing=mono).".into();
            return;
        }
        let at = self.sel.unwrap_or(0);
        self.list = Some(List { query: String::new(), back: 0, at, off: at.saturating_sub(ROWS - 1) });
    }

    /// Use: the change to the terminal's config worked out from it as it is now, to show
    /// before anything is written.
    fn ask_use(&mut self) {
        let Ok(&term) = self.term.as_ref() else { return };
        let family = self.sel.and_then(|i| self.fonts.get(i)).map(|m| m.family.clone());
        if family.is_none() && self.size == self.size_was() {
            self.note = "Choose a font or a size first.".into();
            return;
        }
        match font::configs(term, &*self.env) {
            Err(e) => self.not_written(format!("Cannot read the config: {e}"), Vec::new()),
            Ok(cfgs) => {
                let (files, lines) = font::changes(&cfgs, term, family.as_deref(), Some(self.size));
                if lines.is_empty() {
                    let pt = font::points(self.size);
                    self.note = match family {
                        Some(f) => format!("{f} at {pt} pt is {}'s font already.", term.name()),
                        None => format!("{pt} pt is {}'s font size already.", term.name()),
                    };
                    return;
                }
                let size = lines.iter().any(|l| l.2 == term.size_line(self.size));
                let files = files
                    .into_iter()
                    .map(|(f, new)| {
                        let (path, was) = cfgs[f].clone();
                        let lines = lines.iter().filter(|l| l.0 == f).map(|l| (l.1.clone(), l.2.clone())).collect();
                        Change { there: path.exists(), path, was, new, lines }
                    })
                    .collect();
                self.ask = Some(Ask { term, files, size, button: 0 });
            }
        }
    }

    /// Use did not write, or not all of it (Ghostty's two files): why, and what it wrote
    /// before, over the window until OK, then on the page.
    fn not_written(&mut self, why: String, written: Vec<(PathBuf, String)>) {
        self.note = why.clone();
        for (path, kept) in &written {
            self.note.push_str(&format!("\nWritten: {}{kept}.", path.display()));
        }
        let title = if written.is_empty() { "Not written" } else { "Partly written" };
        self.done = Some(Done { title, written, lines: vec![why] });
    }

    /// The change written (each old file kept as .bak), unless a file changed since it was
    /// shown; then, over the window, what was written, and Ghostty reloaded (Linux, over
    /// D-Bus) or how to reload the terminal's config (no signal).
    fn write(&mut self) {
        let Some(a) = self.ask.take() else { return };
        // Every file as it was shown, or none written.
        for c in &a.files {
            let now = match std::fs::read_to_string(&c.path) {
                Ok(t) => t,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(e) => return self.not_written(format!("Not written: {}: {e}", c.path.display()), Vec::new()),
            };
            if now != c.was {
                let name = c.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                return self.not_written(format!("Not written: {name} changed since it was shown. Use again shows the change now."), Vec::new());
            }
        }
        let mut written = Vec::new();
        for c in a.files {
            match font::apply(&c.path, &c.new) {
                Ok(bak) => {
                    let kept = bak.and_then(|b| b.file_name().map(|n| format!(" (the old one kept as {})", n.to_string_lossy()))).unwrap_or_default();
                    written.push((c.path, kept));
                }
                Err(e) => {
                    self.not_written(format!("Not written: {e}"), written);
                    return self.reread();
                }
            }
        }
        let mut lines = vec![font::after_write(a.term, self.linux, self.reload)];
        if a.size {
            lines.push(font::reload_size_for(a.term, self.linux).to_string());
        }
        self.note.clear();
        self.done = Some(Done { title: "Written", written: written.clone(), lines });
        self.written = Some(written);
        self.reread();
    }

    /// A key on the page: its list's or question's when open (every key theirs), else its
    /// controls' (`selected`: 0 the dropdown, 1 the size, 2 Use). False for one it leaves
    /// to the window.
    pub fn key(&mut self, k: KeyEvent, selected: &mut usize) -> bool {
        if self.done.is_some() {
            if matches!(k.code, KeyCode::Enter | KeyCode::Esc | KeyCode::Char(' ')) {
                self.done = None;
            }
            return true;
        }
        if let Some(a) = self.ask.as_mut() {
            match k.code {
                KeyCode::Esc => self.ask = None,
                KeyCode::Left | KeyCode::Right | KeyCode::Tab | KeyCode::BackTab => a.button = 1 - a.button,
                KeyCode::Enter if a.button == 1 => self.write(),
                KeyCode::Enter => self.ask = None,
                _ => {}
            }
            return true;
        }
        if let Some(q) = self.list.as_ref().map(|l| l.query.clone()) {
            let found = self.found(&q);
            let last = found.len().saturating_sub(1);
            let Some(l) = self.list.as_mut() else { return true };
            match k.code {
                KeyCode::Esc => self.list = None,
                KeyCode::Up => l.at = l.at.saturating_sub(1),
                KeyCode::Down => l.at = (l.at + 1).min(last),
                KeyCode::PageUp => l.at = l.at.saturating_sub(ROWS),
                KeyCode::PageDown => l.at = (l.at + ROWS).min(last),
                KeyCode::Enter => {
                    let pick = found.get(l.at).copied();
                    self.list = None;
                    if let Some(i) = pick {
                        self.choose(i);
                    }
                }
                // Typing finds (at the box's caret): the fonts holding the text, the first of them chosen.
                _ => {
                    if kit::line_key(&mut l.query, &mut l.back, k) == Some(true) {
                        (l.at, l.off) = (0, 0);
                    }
                }
            }
            return true;
        }
        *selected = (*selected).min(self.controls() - 1);
        match k.code {
            KeyCode::Up => *selected = 0,
            KeyCode::Down => *selected = self.controls() - 1,
            KeyCode::Left if *selected == 0 => self.step(-1),
            KeyCode::Right if *selected == 0 => self.step(1),
            KeyCode::Left | KeyCode::Char('-') if *selected == 1 => self.step_size(-1),
            KeyCode::Right | KeyCode::Char('+') if *selected == 1 => self.step_size(1),
            KeyCode::Enter | KeyCode::Char(' ') => self.activate(*selected),
            _ => return false,
        }
        true
    }

    /// The control at `p` (0 the dropdown, 1 the size, 2 Use).
    pub fn control_at(&self, p: Position) -> Option<usize> {
        [self.hits.dropdown, self.hits.size, self.hits.use_btn].iter().position(|r| r.contains(p))
    }

    /// A click while the list, the question or what Use did is open: a font chosen, a button
    /// pressed; outside the list, the list closed.
    pub fn click(&mut self, p: Position) {
        if self.done.is_some() {
            if self.hits.buttons.iter().any(|b| b.0.contains(p)) {
                self.done = None;
            }
            return;
        }
        if self.ask.is_some() {
            match self.hits.buttons.iter().find(|b| b.0.contains(p)).map(|b| b.1) {
                Some(1) => self.write(),
                Some(_) => self.ask = None,
                None => {}
            }
            return;
        }
        if let Some(&(_, i)) = self.hits.rows.iter().find(|r| r.0.contains(p)) {
            self.list = None;
            self.choose(i);
        } else if !self.hits.list.contains(p) {
            self.list = None;
        }
    }

    /// The wheel over the open list: a font a notch. False elsewhere.
    pub fn wheel(&mut self, p: Position, down: bool) -> bool {
        let Some(q) = self.list.as_ref().filter(|_| self.hits.list.contains(p)).map(|l| l.query.clone()) else { return false };
        let last = self.found(&q).len().saturating_sub(1);
        if let Some(l) = self.list.as_mut() {
            l.at = if down { (l.at + 1).min(last) } else { l.at.saturating_sub(1) };
        }
        true
    }

    /// Text pasted into the open list's box. False when it is closed.
    pub fn paste(&mut self, text: &str) -> bool {
        let Some(l) = self.list.as_mut() else { return false };
        l.query.insert_str(kit::line_caret(&l.query, l.back), &text.replace(['\r', '\n'], " "));
        (l.at, l.off) = (0, 0);
        true
    }

    /// Its list, question and what Use did closed (another category shown).
    pub fn close_popups(&mut self) {
        self.list = None;
        self.ask = None;
        self.done = None;
    }

    /// The chosen font's file read and parsed, once per file.
    fn load_face(&mut self) {
        let Some(m) = self.sel.and_then(|i| self.fonts.get(i)) else { return };
        if self.face.as_ref().is_some_and(|(f, i, _)| *f == m.file && *i == m.index) {
            return;
        }
        let settings = fontdue::FontSettings { collection_index: m.index, ..Default::default() };
        let face = font::read(&m.file, font::FONT_CAP).and_then(|b| fontdue::Font::from_bytes(b, settings).map_err(|e| format!("{}: {e}", m.file.display())));
        self.face = Some((m.file.clone(), m.index, face));
    }

    /// The page in `area`: the setting (its name, what it does, the dropdown and Use, the
    /// keyboard's on `focus`), what Use did, the preview (a picture where `g` shows them and
    /// `pictures`), the font's file, and where fonts are installed.
    pub fn draw(&mut self, f: &mut Frame, area: Rect, focus: Option<usize>, g: &mut Graphics, pictures: bool) {
        self.hits = Hits::default();
        if area.is_empty() {
            return;
        }
        let focus = focus.map(|s| s.min(self.controls() - 1));
        let st = Style::new().fg(P.widget_fg).bg(P.widget_bg);
        let dim = st.fg(P.dim);
        let line = |f: &mut Frame, y: u16, s: &str, style: Style| {
            if y < area.bottom() {
                text(f, Rect::new(area.x, y, area.width, 1), s, style);
            }
        };
        let use_label = self.term.as_ref().ok().map(|t| format!("Use in {}", t.name()));
        let bw = use_label.as_deref().map_or(0, |l| kit::button_w(l) + 2);
        // The size beside the dropdown (a known terminal's): " − 13.5 pt + "; on a row of its
        // own under it where the row has no room for it, the dropdown and Use.
        let sw = if use_label.is_some() { SIZE_W + 2 } else { 0 };
        let wrap = sw > 0 && area.width < 16 + sw + bw;
        // The setting, as the window shows one: its block lit while it has the keys.
        let block = Rect::new(area.x.saturating_sub(1), area.y, area.width + 1, (3 + u16::from(wrap)).min(area.height));
        let bg = if focus.is_some() { P.list_inactive_bg } else { P.widget_bg };
        fill(f, block, bg);
        let row_st = st.bg(bg);
        line(f, area.y, "Terminal font", row_st.add_modifier(Modifier::BOLD).fg(if focus.is_some() { P.focus_border } else { P.widget_fg }));
        let what = match &self.term {
            Ok(t) => format!("{} draws termcode's text in it: Use writes `{}` and `{}`.", t.name(), t.line("…"), t.setting(t.size_key(), "…")),
            Err(why) => format!("termcode cannot tell which terminal this is ({why}): add the line below to its config."),
        };
        line(f, area.y + 1, &what, row_st.fg(P.dim));
        let y = area.y + 2;
        if y < area.bottom() {
            let label = self.label();
            let longest = self.fonts.iter().map(|m| m.family.width()).max().unwrap_or(0).max(label.width());
            let dw = (longest as u16 + 5).clamp(16, 44).min(area.width.saturating_sub(bw + if wrap { 0 } else { sw })).max(6);
            let dd = Rect::new(area.x, y, dw, 1);
            let inside = usize::from(dw - 5);
            let input = Style::new().fg(P.input_fg).bg(P.input_bg);
            text(f, dd, &format!(" {:<inside$} {} ", fit(&label, inside), icons().chev_down), input);
            crate::ui::pixels::round_box(f, dd, bg);
            self.hits.dropdown = dd;
            let mut x = dd.right();
            let s = if wrap { Rect::new(area.x, y + 1, SIZE_W, 1) } else { Rect::new(x + 2, y, SIZE_W, 1) };
            if sw > 0 && s.right() <= area.right() && s.y < area.bottom() {
                let (minus, plus) = if crate::theme::ascii() { ("-", "+") } else { ("−", "+") };
                text(f, s, &format!(" {minus} {:>4} pt {plus} ", font::points(self.size)), input);
                if focus == Some(1) {
                    let lit = input.fg(P.focus_border).add_modifier(Modifier::BOLD);
                    text(f, Rect::new(s.x + 1, s.y, 1, 1), minus, lit);
                    text(f, Rect::new(s.right() - 2, s.y, 1, 1), plus, lit);
                }
                crate::ui::pixels::round_box(f, s, bg);
                self.hits.size = s;
                if !wrap {
                    x = s.right();
                }
            }
            if let Some(l) = use_label {
                let b = Rect::new(x + 2, y, bw - 2, 1);
                if b.right() <= area.right() {
                    kit::button(f, b, &l, Look::Primary, bg, focus == Some(2));
                    self.hits.use_btn = b;
                }
            }
        }
        if focus.is_some() {
            crate::ui::pixels::round_box(f, block, P.widget_bg);
        }
        // What Use did, or (no terminal known) the lines to add for the font chosen.
        let mut y = block.bottom();
        let said: Vec<String> = match (&self.term, self.sel.and_then(|i| self.fonts.get(i)), &self.written) {
            (Err(_), Some(m), _) => font::hint(Some(&m.family), Some(&m.family), None, &*self.env).into_iter().map(|l| hint_row(l.split(" (or: ").next().unwrap_or_default(), usize::from(area.width))).collect(),
            // What was written, a line each (how to reload was its popup's).
            (.., Some(files)) if self.note.is_empty() => files.iter().map(|(path, kept)| written_line(path, kept, usize::from(area.width))).collect(),
            _ => self.note.lines().map(str::to_string).collect(),
        };
        // Each wrapped to the page, none of it cut (what follows moves down).
        for l in said.iter().flat_map(|l| wrapped(l, usize::from(area.width))) {
            line(f, y, &l, st.fg(P.focus_border));
            y += 1;
        }
        y += 1;
        let rows = PREVIEW_H.min(area.bottom().saturating_sub(y + 1));
        // The size chosen, by the one the terminal draws in now; drawn at most at the size
        // whose line its rows hold (`line_px`).
        // ponytail: "now" is the config's size; a window zoomed by hand (ctrl+=) draws the
        // preview off by its zoom. The terminal's real size would need its pixel font size.
        let (now, want) = (u32::from(self.size_was()), u32::from(self.size));
        let title = match &self.term {
            Err(_) => "Preview, at this size".to_string(),
            Ok(_) if rows > 0 && want * 2 > now * u32::from(rows) => {
                format!("Preview, at {} pt (drawn at {} pt, the most its rows hold)", font::points(want as u16), font::points((now * u32::from(rows) / 2) as u16))
            }
            Ok(t) if self.size_now.is_none() && want == now => format!("Preview, at {} pt ({}'s default)", font::points(want as u16), t.name()),
            Ok(t) if want != now => format!("Preview, at {} pt ({}'s is {} pt)", font::points(want as u16), t.name(), font::points(now as u16)),
            Ok(_) => format!("Preview, at {} pt", font::points(want as u16)),
        };
        line(f, y, &title, dim);
        y += 1;
        let pic = Rect::new(area.x, y, area.width.min(60), rows);
        self.load_face();
        let face = self.sel.and(self.face.as_ref()).map(|(file, i, r)| (file, *i, r.as_ref()));
        match face {
            _ if rows == 0 || !pictures || self.modal() => {}
            None => line(f, y, "Choose a font to see it here.", dim),
            // Kitty's placeholder cells carry the picture's id as their 24-bit colour.
            _ if !g.tiles() => line(f, y, "Preview: a picture, shown in Ghostty and kitty in 24-bit colour (not here).", dim),
            Some((_, _, Err(e))) => line(f, y, &format!("No preview: {e}"), dim),
            Some((file, index, Ok(font))) => {
                use std::hash::{Hash, Hasher};
                let mut h = std::hash::DefaultHasher::new();
                (file, index, P.editor_fg, P.editor_bg, want, now).hash(&mut h);
                let rows = u32::from(pic.height);
                g.raw(f, pic, SLOT, h.finish(), |w, h| sample(font, w, h, line_px(h / rows, h, want, now), P.editor_fg, P.editor_bg));
            }
        }
        y += rows.max(1);
        // The font's file, whose it is, and whether it has the icons termcode's Nerd Font
        // icons need.
        if let Some((m, face)) = self.sel.and_then(|i| self.fonts.get(i)).zip(self.face.as_ref()) {
            let mut tail = String::new();
            if m.ours {
                tail.push_str(" · installed by termcode");
            }
            if let Ok(font) = &face.2 {
                tail.push_str(if font.lookup_glyph_index('\u{ea60}') != 0 { " · Nerd Font icons: yes" } else { " · Nerd Font icons: no" });
            }
            // Its path cut from the left (its name in view) to leave what follows it in view.
            let room = usize::from(area.width).saturating_sub(tail.width()).max(20);
            line(f, y, &format!("{}{tail}", crate::ui::fit_left(&m.file.display().to_string(), room)), dim);
        }
        line(f, y + 2, "Install: termcode font install FILE · Remove: termcode font remove NAME", dim);
    }

    /// The open list (under the dropdown, or over it when the window has no room below) or
    /// the question, over the window `dlg`.
    pub fn draw_popups(&mut self, f: &mut Frame, dlg: Rect) {
        let st = Style::new().fg(P.widget_fg).bg(P.widget_bg);
        if let Some(q) = self.list.as_ref().map(|l| l.query.clone()) {
            let found = self.found(&q);
            let dd = self.hits.dropdown;
            let (below, above) = (dlg.bottom().saturating_sub(1).saturating_sub(dd.bottom()), dd.y.saturating_sub(dlg.y + 1));
            // Its frame, the box to type in, then the fonts.
            let want = ROWS as u16 + 3;
            let (y, h) = if below >= want || below >= above { (dd.bottom(), want.min(below)) } else { (dd.y - want.min(above), want.min(above)) };
            let w = dd.width.max(40).min(dlg.width.saturating_sub(2));
            let x = dd.x.min(dlg.right().saturating_sub(w + 1)).max(dlg.x + 1);
            let panel = Rect::new(x, y, w, h);
            f.render_widget(Clear, panel);
            let block = popup_block(P.widget_bg, P.widget_fg, (1, 0));
            let inner = block.inner(panel);
            f.render_widget(block, panel);
            self.hits.list = panel;
            if inner.height < 2 || inner.width < 8 {
                return;
            }
            let Some(l) = self.list.as_mut() else { return };
            let count = format!("{} of {} ", found.len(), self.fonts.len());
            let caret = kit::search_input(f, Rect::new(inner.x, inner.y, inner.width, 1), &l.query, "Type to find a font", true, &count, P.dim, kit::line_caret(&l.query, l.back));
            crate::ui::caret((caret, inner.y));
            let view = usize::from(inner.height - 1).min(ROWS);
            l.at = l.at.min(found.len().saturating_sub(1));
            if l.at < l.off {
                l.off = l.at;
            } else if l.at >= l.off + view {
                l.off = l.at + 1 - view;
            }
            l.off = l.off.min(found.len().saturating_sub(view));
            for (k, &i) in found.iter().enumerate().skip(l.off).take(view) {
                let row = Rect::new(inner.x, inner.y + 1 + (k - l.off) as u16, inner.width, 1);
                let style = if k == l.at { kit::style(Look::Primary, false, false) } else { st };
                fill(f, row, style.bg.unwrap_or(P.widget_bg));
                let m = &self.fonts[i];
                let mark = if self.current.as_deref().is_some_and(|c| c.eq_ignore_ascii_case(&m.family)) { "● " } else { "  " };
                let tag = if m.ours { "termcode " } else { "" };
                let room = usize::from(row.width).saturating_sub(tag.width() + 2);
                text(f, row, &format!("{mark}{}", fit(&m.family, room)), style);
                let tw = tag.width() as u16;
                text(f, Rect::new(row.right().saturating_sub(tw), row.y, tw, 1), tag, if k == l.at { style } else { style.fg(P.dim) });
                self.hits.rows.push((row, i));
            }
            kit::slider(f, Rect::new(panel.right() - 1, inner.y + 1, 1, view as u16), found.len(), view, l.off);
        }
        if let Some(a) = &self.ask {
            // What it sets, then each file: its path, the lines replaced and their new ones;
            // what is kept.
            let what = match (a.size, a.files.iter().map(|c| c.lines.len()).sum::<usize>()) {
                (true, 1) => "font size",
                (true, _) => "font and size",
                _ => "font",
            };
            let room = usize::from(dlg.width.saturating_sub(4).min(76).saturating_sub(4));
            let mut lines = vec![(format!("Set {}'s {what}", a.term.name()), st.add_modifier(Modifier::BOLD))];
            // That Write changes Ghostty now (it reloads): under the title, wrapped, so the
            // last of the question a short window cuts.
            let notice = font::will_reload(a.term, self.linux).map_or_else(Vec::new, |l| wrapped(l, room));
            let told = notice.len() as u16;
            lines.extend(notice.into_iter().map(|l| (l, st)));
            for c in &a.files {
                lines.push((crate::ui::fit_left(&c.path.display().to_string(), room), st.fg(P.dim)));
                for (old, new) in &c.lines {
                    if let Some(o) = old {
                        lines.push((format!("- {o}"), st.fg(P.gutter_deleted)));
                    }
                    lines.push((format!("+ {new}{}", if old.is_none() { "   (added at the end)" } else { "" }), st.fg(P.gutter_added)));
                }
            }
            let kept: Vec<String> = a.files.iter().filter(|c| c.there).map(|c| format!("{}.bak", c.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())).collect();
            let keep = match (kept.len(), a.files.len()) {
                (0, 1) => "A new file.".to_string(),
                (0, _) => "New files.".to_string(),
                (_, 1) => format!("The file as it is is kept beside it, as {}.", kept[0]),
                _ => format!("What is there is kept beside it, as {}.", kept.join(", ")),
            };
            lines.push((keep, st));
            // Its lines, a blank one, the buttons; its frame.
            let (w, h) = (dlg.width.saturating_sub(4).min(76), (lines.len() as u16 + 4).min(dlg.height.saturating_sub(2)));
            let pop = Rect::new(dlg.x + (dlg.width - w) / 2, dlg.y + (dlg.height - h) / 2, w, h);
            f.render_widget(Clear, pop);
            let block = popup_block(P.widget_bg, P.widget_fg, (1, 0));
            let inner = block.inner(pop);
            f.render_widget(block, pop);
            // No room for the title, what Write does to Ghostty and the buttons: no Write.
            if inner.height < 2 + told || inner.width < 22 {
                return;
            }
            let by = inner.bottom() - 1;
            for (i, (s, style)) in lines.iter().enumerate() {
                let y = inner.y + i as u16;
                if y < by {
                    text(f, Rect::new(inner.x, y, inner.width, 1), s, *style);
                }
            }
            for (i, label) in ["Cancel", "Write"].into_iter().enumerate() {
                let b = Rect::new(inner.right() - 21 + i as u16 * 11, by, 10, 1);
                kit::button(f, b, label, if i == a.button { Look::Primary } else { Look::Secondary }, P.widget_bg, false);
                self.hits.buttons.push((b, i));
            }
        }
        if let Some(d) = &self.done {
            // As the question: its title, then what was written and its lines, each wrapped
            // to it whole; a blank line, OK; its frame, over the window.
            let w = dlg.width.saturating_sub(4).min(76);
            let room = usize::from(w.saturating_sub(4));
            let rows: Vec<String> = d.written.iter().map(|(path, kept)| written_line(path, kept, room)).chain(d.lines.iter().cloned()).flat_map(|l| wrapped(&l, room)).collect();
            let h = (rows.len() as u16 + 5).min(dlg.height.saturating_sub(2));
            let pop = Rect::new(dlg.x + (dlg.width - w) / 2, dlg.y + (dlg.height - h) / 2, w, h);
            f.render_widget(Clear, pop);
            let block = popup_block(P.widget_bg, P.widget_fg, (1, 0));
            let inner = block.inner(pop);
            f.render_widget(block, pop);
            self.hits.done = pop;
            if inner.height < 2 || inner.width < 12 {
                return;
            }
            let by = inner.bottom() - 1;
            text(f, Rect::new(inner.x, inner.y, inner.width, 1), d.title, st.add_modifier(Modifier::BOLD));
            for (i, s) in rows.iter().enumerate() {
                let y = inner.y + 1 + i as u16;
                if y < by {
                    text(f, Rect::new(inner.x, y, inner.width, 1), s, st);
                }
            }
            let b = Rect::new(inner.right() - 10, by, 10, 1);
            kit::button(f, b, "OK", Look::Primary, P.widget_bg, false);
            self.hits.buttons.push((b, 0));
        }
    }

    /// The footer's keys for the page.
    pub fn keys_hint(&self) -> &'static str {
        if self.done.is_some() {
            "Enter or Esc closes"
        } else if self.ask.is_some() {
            "←→ choose · Enter · Esc cancels"
        } else if self.list.is_some() {
            "Type to find · ↑↓ choose · Enter takes it · Esc back"
        } else {
            "Tab moves · ←→ change the font or the size · Enter opens the list · Esc closes"
        }
    }

    /// Where it drew what takes clicks, by kind.
    #[cfg(test)]
    pub(crate) fn rects(&self) -> Vec<(&'static str, Rect)> {
        let h = &self.hits;
        let mut v = vec![("dropdown", h.dropdown), ("size", h.size), ("use", h.use_btn), ("list", h.list), ("done", h.done)];
        v.extend(h.rows.iter().map(|r| ("font", r.0)));
        v.extend(h.buttons.iter().map(|b| ("button", b.0)));
        v.retain(|r| !r.1.is_empty());
        v
    }

    /// How to reload in Linux's words (`linux`) or another platform's, wherever it runs.
    #[cfg(test)]
    pub(crate) fn set_linux_for_tests(&mut self, linux: bool) {
        self.linux = linux;
    }

    /// What asks Ghostty to reload: a test's, never the bus.
    #[cfg(test)]
    pub(crate) fn set_reload_for_tests(&mut self, reload: fn() -> bool) {
        self.reload = reload;
    }
}

/// "Written: <path><kept>." for rows `w` cells wide: the path cut from the left (its name in
/// view), on one row with what is kept while the path keeps 20 cells there (a config's
/// folder and name), else on a row to itself (what is kept wrapped after it).
fn written_line(path: &std::path::Path, kept: &str, w: usize) -> String {
    let w = w.saturating_sub("Written: .".len());
    let room = Some(w.saturating_sub(kept.width())).filter(|r| *r >= 20).unwrap_or(w);
    format!("Written: {}{kept}.", crate::ui::fit_left(&path.display().to_string(), room))
}

/// A line to add (`font::hint`'s, before its "(or: …)"), on one row `w` cells wide: the
/// config's path it ends with cut from the left (its name in view) while 20 cells of it
/// show, as "Written:" does, so a long home takes no more rows; else as it is (wrapped
/// whole when drawn), as an error in it is.
fn hint_row(l: &str, w: usize) -> String {
    match l.rsplit_once(" in ").filter(|(_, path)| path.starts_with('/')) {
        Some((head, path)) if w.saturating_sub(head.width() + " in ".len()) >= 20 => format!("{head} in {}", crate::ui::fit_left(path, w - head.width() - " in ".len())),
        _ => l.to_string(),
    }
}

/// `s` in rows of at most `w` cells, broken where the editor wraps a line (after a blank,
/// else mid-word): none of it cut.
fn wrapped(s: &str, w: usize) -> Vec<String> {
    let starts = crate::editor::wrap_starts(s, w);
    let mut rows = vec![String::new(); starts.len()];
    let mut x = 0;
    for c in s.chars() {
        rows[crate::editor::wrap_row(&starts, x)].push(c);
        x = crate::editor::advance(x, c);
    }
    rows
}

fn text(f: &mut Frame, r: Rect, s: &str, style: Style) {
    if r.width > 0 && r.height > 0 {
        f.render_widget(Paragraph::new(fit(s, r.width as usize)).style(style), r);
    }
}

/// A line's pixels in a picture `h` pixels high for the size `want`, from a cell row's
/// (`cell`) at the size `now` (as the terminal sizes its cells to its font): at most half
/// the picture, a line with half a line above and below it. Past that the line is cut on
/// the right as a terminal that wide would cut it.
fn line_px(cell: u32, h: u32, want: u32, now: u32) -> u32 {
    (cell * want / now.max(1)).min(h / 2).max(1)
}

/// `SAMPLE` drawn with `font` into `w`×`h` pixels, `fg` on `bg`: a line each `line_h`
/// pixels (the font at the size whose line fills it), as many as fit with half a line above
/// and below them, in the middle.
fn sample(font: &fontdue::Font, w: u32, h: u32, line_h: u32, fg: Color, bg: Color) -> RgbaImage {
    let (fgp, bgp) = (pixel(fg), pixel(bg));
    let mut img = RgbaImage::from_pixel(w, h, bgp);
    let Some(lm) = font.horizontal_line_metrics(1.0) else { return img };
    let line_h = line_h.max(1);
    let px = line_h as f32 / lm.new_line_size.max(0.1);
    let lines = (h / line_h).saturating_sub(1).clamp(1, SAMPLE.len() as u32);
    let top = h.saturating_sub(lines * line_h) / 2;
    for (n, s) in SAMPLE.iter().take(lines as usize).enumerate() {
        let base = (top + n as u32 * line_h) as f32 + lm.ascent * px;
        let mut x = line_h as f32 / 2.0;
        for c in s.chars() {
            let (m, cover) = font.rasterize(c, px);
            let (gx, gy) = ((x + m.xmin as f32).round() as i64, (base - m.ymin as f32 - m.height as f32).round() as i64);
            for (i, &a) in cover.iter().enumerate().filter(|(_, a)| **a > 0) {
                let (cx, cy) = (gx + (i % m.width) as i64, gy + (i / m.width) as i64);
                if (0..i64::from(w)).contains(&cx) && (0..i64::from(h)).contains(&cy) {
                    let p = img.get_pixel_mut(cx as u32, cy as u32);
                    for ch in 0..3 {
                        p.0[ch] = ((u16::from(fgp.0[ch]) * u16::from(a) + u16::from(bgp.0[ch]) * (255 - u16::from(a))) / 255) as u8;
                    }
                }
            }
            x += m.advance_width;
        }
    }
    img
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{KeyCode, KeyModifiers};

    const MONO: &[u8] = include_bytes!("../assets/fonts/TermcodeMonoDraft-Regular.ttf");

    /// The page's cells as drawn into `w`×`h` with `g`, the dropdown focused (the frame's
    /// own: a picture's first cell carries its escape, which the backend's copy skips past).
    fn drawn(p: &mut FontPage, g: &mut Graphics, w: u16, h: u16) -> ratatui::buffer::Buffer {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        let mut b = None;
        t.draw(|f| {
            p.draw(f, Rect::new(0, 0, w, h), Some(0), g, true);
            b = Some(f.buffer_mut().clone());
        })
        .unwrap();
        b.unwrap()
    }

    #[test]
    fn the_preview_is_a_picture_drawn_with_the_font_in_cells_of_its_own_else_a_line() {
        // Its home (whose configs the lines to add name) under a folder long enough to push
        // their paths past the page, as macOS's temporary folder does: so on any machine.
        let root = std::env::temp_dir().join(format!("termcode-settingsfont-{}", std::process::id()));
        let dir = root.join("a-folder-name-long-enough-to-push-the-config-s-path-past-the-page-s-width");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("mono.ttf"), MONO).unwrap();
        let fonts = vec![
            Mono { family: "Termcode Mono Draft".into(), file: dir.join("mono.ttf"), index: 0, ours: true },
            Mono { family: "Gone Mono".into(), file: dir.join("gone.ttf"), index: 0, ours: false },
        ];
        let home = dir.to_string_lossy().into_owned();
        let mut p = FontPage::new(fonts, Box::new(move |k: &str| (k == "HOME").then(|| home.clone())));
        let mut sel = 0;
        p.key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE), &mut sel);
        // Ghostty or kitty: a block of placeholder cells (the picture), no text among them.
        let mut kitty = Graphics::kitty();
        let b = drawn(&mut p, &mut kitty, 90, 16);
        // (The first cell carries the picture's escape before its placeholder.)
        let pic: Vec<Position> = b.area.positions().filter(|q| b[*q].symbol().contains('\u{10EEEE}')).collect();
        let lines = |b: &ratatui::buffer::Buffer| (0..b.area.height).map(|y| (0..b.area.width).map(|x| b[(x, y)].symbol()).collect::<String>()).collect::<Vec<_>>().join("\n");
        // No terminal known: the lines to add, a row each, each config's path cut from the
        // left (its name kept), however long it is.
        let s = lines(&b);
        for end in ["/.config/ghostty/config", "/.config/kitty/kitty.conf"] {
            assert!(s.lines().any(|l| l.contains(" in …") && l.trim_end().ends_with(end)), "{end}\n{s}");
        }
        // The font's file, its path cut from the left too: what follows it in view.
        assert!(s.lines().any(|l| l.starts_with('…') && l.contains("/mono.ttf · installed by termcode · Nerd Font icons: ")), "{s}");
        assert!(!pic.is_empty(), "a picture\n{s}");
        let (x0, x1) = (pic.iter().map(|q| q.x).min().unwrap(), pic.iter().map(|q| q.x).max().unwrap());
        let (y0, y1) = (pic.iter().map(|q| q.y).min().unwrap(), pic.iter().map(|q| q.y).max().unwrap());
        assert_eq!(pic.len(), usize::from(x1 - x0 + 1) * usize::from(y1 - y0 + 1), "its cells all its own");
        assert_eq!((y1 - y0 + 1, x1 - x0 + 1 >= 40), (5, true), "five rows, wide enough for the sample");
        // Its pixels: the sample's lines in the font, the editor's colours.
        let (fg, bg) = (Color::Rgb(220, 220, 220), Color::Rgb(30, 30, 30));
        let font = fontdue::Font::from_bytes(MONO, fontdue::FontSettings::default()).unwrap();
        let img = sample(&font, 480, 5 * 16, 16, fg, bg);
        assert_eq!(*img.get_pixel(0, 0), crate::settingsgraphics::pixel(bg), "the background");
        let inked = |y: std::ops::Range<u32>| y.flat_map(|y| (0..480).map(move |x| (x, y))).filter(|&(x, y)| img.get_pixel(x, y).0[0] > 150).count();
        assert!((0..4).all(|l| inked(8 + l * 16..8 + (l + 1) * 16) > 100), "four lines of text, a line a cell row");
        assert_eq!(inked(0..4) + inked(76..80), 0, "padded above and below");
        // Kitty's pictures without 24-bit colour (termcode.colors 256 or 16): a line, not a
        // blank where the placeholder cells' colours lost the picture's id.
        let mut no_truecolor = Graphics::kitty();
        no_truecolor.set_truecolor_for_tests(false);
        let b = drawn(&mut p, &mut no_truecolor, 90, 16);
        let s = lines(&b);
        assert!(s.contains("shown in Ghostty and kitty") && !s.contains('\u{10EEEE}'), "{s}");
        // A font that cannot be read: said so, no picture.
        p.key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE), &mut sel);
        let b = drawn(&mut p, &mut kitty, 90, 16);
        let s: String = b.content().iter().map(|c| c.symbol()).collect();
        assert!(s.contains("No preview") && !s.contains('\u{10EEEE}'), "{s}");
        // No pictures here (half-blocks, text): a line saying where they show.
        p.key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE), &mut sel);
        let b = drawn(&mut p, &mut Graphics::new(), 90, 16);
        let s: String = b.content().iter().map(|c| c.symbol()).collect();
        assert!(s.contains("shown in Ghostty and kitty") && !s.contains('\u{10EEEE}'), "{s}");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_question_keeps_the_config_s_name_in_view_when_its_path_is_long() {
        // Never made: nothing is written.
        let home = std::env::temp_dir().join(format!("termcode-fonts-long-{}", std::process::id())).join("a-folder-name-long-enough-to-push-the-path-past-the-question-s-width");
        let h = home.to_string_lossy().into_owned();
        let fonts = vec![Mono { family: "Alpha Mono".into(), file: home.join("a.ttf"), index: 0, ours: false }];
        let mut p = FontPage::new(fonts, Box::new(move |k: &str| match k {
            "HOME" => Some(h.clone()),
            "TERM_PROGRAM" => Some("ghostty".into()),
            _ => None,
        }));
        let mut sel = 0;
        p.key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE), &mut sel);
        p.activate(2);
        let mut t = Terminal::new(TestBackend::new(60, 16)).unwrap();
        t.draw(|f| p.draw_popups(f, Rect::new(0, 0, 60, 16))).unwrap();
        let b = t.backend().buffer().clone();
        let s = (0..b.area.height).map(|y| (0..b.area.width).map(|x| b[(x, y)].symbol()).collect::<String>()).collect::<Vec<_>>().join("\n");
        assert!(s.lines().any(|l| l.contains("…") && l.contains("/.config/ghostty/config")), "cut from the left, the file's name kept\n{s}");
        // That Write reloads Ghostty (Linux; nothing on it elsewhere): whole however narrow
        // or short the window (Settings in an 80x17 or a 50x16 terminal: 74x13, 44x12), the
        // size changed too for a longer question; else no Write offered.
        let notice = font::will_reload(Term::Ghostty, true).unwrap();
        p.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &mut 2);
        p.key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE), &mut 1);
        p.activate(2);
        for linux in [true, false] {
            p.set_linux_for_tests(linux);
            let s = popups(&mut p, 60, 16);
            assert_eq!(squeeze(&s).contains(&squeeze(notice)), linux, "linux {linux}\n{s}");
        }
        p.set_linux_for_tests(true);
        for (w, h) in [(74, 13), (44, 12), (44, 6)] {
            let s = popups(&mut p, w, h);
            // (Its button's label: the notice says "Writing".)
            let write = s.contains("Write");
            assert!(squeeze(&s).contains(&squeeze(notice)) == (h > 6) && write == (h > 6), "[{w}x{h}] whole, else no Write\n{s}");
        }
        assert!(!home.exists());
    }

    /// What `draw_popups` draws over a window `w`×`h`, by rows.
    fn popups(p: &mut FontPage, w: u16, h: u16) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| p.draw_popups(f, Rect::new(0, 0, w, h))).unwrap();
        let b = t.backend().buffer().clone();
        (0..b.area.height).map(|y| (0..b.area.width).map(|x| b[(x, y)].symbol()).collect::<String>()).collect::<Vec<_>>().join("\n")
    }

    /// `s` without its blanks and frames' sides: a line wrapped over a popup's rows is still
    /// whole in it.
    fn squeeze(s: &str) -> String {
        s.chars().filter(|c| !c.is_whitespace() && *c != '│').collect()
    }

    #[test]
    fn what_use_wrote_shows_in_a_popup_then_stays_a_line_on_the_page() {
        let root = std::env::temp_dir().join(format!("termcode-fonts-written-{}", std::process::id()));
        let home = root.join("a-folder-name-long-enough-to-push-the-path-past-the-page-s-width");
        let h = home.to_string_lossy().into_owned();
        let fonts = vec![Mono { family: "Alpha Mono".into(), file: home.join("a.ttf"), index: 0, ours: false }];
        let mut p = FontPage::new(fonts, Box::new(move |k: &str| match k {
            "HOME" => Some(h.clone()),
            "TERM_PROGRAM" => Some("ghostty".into()),
            _ => None,
        }));
        let mut sel = 0;
        p.key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE), &mut sel);
        p.activate(2);
        for k in [KeyCode::Right, KeyCode::Enter] {
            p.key(KeyEvent::new(k, KeyModifiers::NONE), &mut sel);
        }
        assert_eq!(std::fs::read_to_string(home.join(".config/ghostty/config")).unwrap(), "font-family = Alpha Mono\n");
        // Over the window: the config cut from the left, its name kept; how to reload,
        // whole; nothing on a size (none written).
        assert!(p.modal());
        let s = popups(&mut p, 60, 16);
        assert!(s.contains("Written") && s.lines().any(|l| l.contains("Written: …") && l.contains("/.config/ghostty/config")), "cut from the left, its name kept\n{s}");
        assert!(squeeze(&s).contains(&squeeze(font::reload_for(Term::Ghostty, cfg!(target_os = "linux")))), "how to reload, whole\n{s}");
        assert!(!squeeze(&s).contains(&squeeze(font::reload_size(Term::Ghostty))), "no size written, nothing on it\n{s}");
        // OK (Enter) closes it; the page keeps what was written, a line, not how to reload.
        p.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &mut sel);
        assert!(!p.modal());
        let b = drawn(&mut p, &mut Graphics::new(), 80, 16);
        let s = (0..b.area.height).map(|y| (0..b.area.width).map(|x| b[(x, y)].symbol()).collect::<String>()).collect::<Vec<_>>().join("\n");
        assert!(s.lines().any(|l| l.contains("Written: …") && l.contains("/.config/ghostty/config")), "{s}");
        assert!(!squeeze(&s).contains(&squeeze(font::reload_for(Term::Ghostty, cfg!(target_os = "linux")))), "{s}");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_write_that_fails_part_way_says_what_it_wrote_in_its_popup() {
        // Ghostty's font in config, its size in config.ghostty, whose backup cannot be made
        // (a folder where its .bak goes).
        let home = std::env::temp_dir().join(format!("termcode-fonts-partway-{}", std::process::id()));
        let dir = home.join(".config/ghostty");
        std::fs::create_dir_all(dir.join("config.ghostty.bak")).unwrap();
        std::fs::write(dir.join("config"), "font-family = Alpha Mono\n").unwrap();
        std::fs::write(dir.join("config.ghostty"), "font-size = 11\n").unwrap();
        let fonts = ["Alpha Mono", "Beta Mono"].map(|f| Mono { family: f.into(), file: home.join("a.ttf"), index: 0, ours: false }).to_vec();
        let h = home.to_string_lossy().into_owned();
        let mut p = FontPage::new(fonts, Box::new(move |k: &str| match k {
            "HOME" => Some(h.clone()),
            "TERM_PROGRAM" => Some("ghostty".into()),
            _ => None,
        }));
        // Beta Mono at 12 pt: Use, Write.
        for (mut sel, k) in [(0, KeyCode::Right), (1, KeyCode::Right)] {
            p.key(KeyEvent::new(k, KeyModifiers::NONE), &mut sel);
        }
        p.activate(2);
        let mut sel = 2;
        for k in [KeyCode::Right, KeyCode::Enter] {
            p.key(KeyEvent::new(k, KeyModifiers::NONE), &mut sel);
        }
        assert_eq!(std::fs::read_to_string(dir.join("config")).unwrap(), "font-family = Beta Mono\n");
        assert_eq!(std::fs::read_to_string(dir.join("config.ghostty")).unwrap(), "font-size = 11\n");
        // Its popup: what was written, and why the rest was not, whole.
        let s = popups(&mut p, 76, 20);
        assert!(s.contains("Partly written"), "{s}");
        assert!(squeeze(&s).contains(&squeeze("ghostty/config (the old one kept as config.bak).")), "{s}");
        assert!(squeeze(&s).contains(&squeeze(&format!("Not written: {}: ", dir.join("config.ghostty").display()))), "{s}");
        // Closed, the page says so too.
        p.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &mut sel);
        assert!(!p.modal() && p.note.starts_with("Not written: "), "{}", p.note);
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn the_preview_draws_the_size_chosen_up_to_one_line_in_its_rows() {
        // A line's pixels: a cell row at the size now, scaled to the one chosen, at most half
        // the picture (a line, half a line above and below).
        assert_eq!([line_px(16, 80, 120, 120), line_px(16, 80, 240, 120), line_px(16, 80, 60, 120)], [16, 32, 8]);
        assert_eq!(line_px(16, 80, 720, 120), 40, "capped");
        let font = fontdue::Font::from_bytes(MONO, fontdue::FontSettings::default()).unwrap();
        let (fg, bg) = (Color::Rgb(220, 220, 220), Color::Rgb(30, 30, 30));
        let inked = |img: &RgbaImage, y: std::ops::Range<u32>| y.flat_map(|y| (0..480).map(move |x| (x, y))).filter(|&(x, y)| img.get_pixel(x, y).0[0] > 150).count();
        // Twice the size: one line, centred; smaller: the four lines, centred too.
        for line_h in [32, 8] {
            let img = sample(&font, 480, 80, line_h, fg, bg);
            assert!(inked(&img, 24..56) > 100, "{line_h}: the text in the middle");
            assert_eq!(inked(&img, 0..20) + inked(&img, 60..80), 0, "{line_h}: none above or below it");
        }
    }

    #[test]
    fn a_test_s_page_has_its_home_in_the_temporary_folder() {
        // Were a click to reach Write (tests run as root), it would write there, not at /.
        let mut p = FontPage::load();
        let mut sel = 0;
        p.key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE), &mut sel);
        p.activate(2);
        let a = p.ask.as_ref().expect("Use asks");
        assert!(a.files[0].path.starts_with(std::env::temp_dir().join(format!("termcode-fonts-home-{}", std::process::id()))), "{}", a.files[0].path.display());
        assert!(p.fonts.iter().all(|m| m.file.starts_with(std::env::temp_dir())));
    }

    #[test]
    fn the_font_lists_box_moves_its_caret() {
        let fonts = (0..3).map(|i| Mono { family: format!("Font {i}"), file: format!("/nonexistent/{i}.ttf").into(), index: 0, ours: false }).collect();
        let mut p = FontPage::new(fonts, Box::new(|_: &str| None));
        let mut sel = 0;
        let mut key = |p: &mut FontPage, code, m| {
            p.key(KeyEvent::new(code, m), &mut sel);
        };
        key(&mut p, KeyCode::Enter, KeyModifiers::NONE);
        for (code, m) in [(KeyCode::Char('a'), KeyModifiers::NONE), (KeyCode::Char('b'), KeyModifiers::NONE), (KeyCode::Left, KeyModifiers::NONE), (KeyCode::Char('x'), KeyModifiers::NONE), (KeyCode::Home, KeyModifiers::NONE), (KeyCode::Char('y'), KeyModifiers::NONE), (KeyCode::End, KeyModifiers::NONE), (KeyCode::Left, KeyModifiers::CONTROL), (KeyCode::Char('z'), KeyModifiers::NONE)] {
            key(&mut p, code, m);
        }
        assert_eq!(p.list.as_ref().map(|l| l.query.as_str()), Some("zyaxb"));
        p.paste("Q");
        assert_eq!(p.list.as_ref().map(|l| l.query.as_str()), Some("zQyaxb"), "a paste at the caret");
    }
}
