//! Pictures and PDFs in an editor tab. A picture shows fitted to the tab or zoomed (+ and
//! -, 0 to fit, 1 for actual size; the arrows pan). A PDF reads as a document: its pages
//! one under another (drawn by poppler's pdftoppm as they come into view), a scrollbar,
//! the wheel and the keys to move through it, two side by side while whole pages fit; its
//! text selected with the mouse (the words' places from pdftotext -bbox-layout) and copied
//! with Ctrl+C; its table of contents (pdftohtml) in the Outline. The banner's buttons show
//! the file's bytes as a hexdump instead, a PDF also as its text (pdftotext). An STL file
//! is a 3D model (stl.rs), drawn shaded off the UI thread: the arrows and a drag turn it,
//! the wheel zooms. Pictures go out by the Kitty graphics protocol where the terminal has
//! it, as half-blocks elsewhere (ui::graphics).

use crate::nav::symbols::Symbol;
use crate::panel::{App, Doc, Drag, Focus, ScrollTarget};
use crate::theme::P;
use crate::ui::{fill, fit, row};
use image::{imageops, Rgba, RgbaImage};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Position, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::Frame;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use unicode_width::UnicodeWidthStr;

mod draw;
mod pdf;
pub mod stl;
pub mod thumb;
pub use draw::*;
pub use pdf::*;

/// A picture is kept at most this long on its long side (a 24-megapixel photo would take
/// ~100 MB decoded); a pane is narrower anyway.
const MAX_SIDE: u32 = 2560;
/// Rendered PDF pages kept per file.
const PAGES_KEPT: usize = 6;
/// A PDF page is drawn at most this big (pixels): its zoom stops there.
const MAX_PAGE_PX: f32 = 8.0e6;
/// A tile the terminal keeps, in cells; and how many a file keeps there.
const TILE: (u16, u16) = (64, 16);
const TILES_KEPT: usize = 48;
/// The tools' time to answer.
const WAIT: Duration = Duration::from_secs(20);
/// Between a PDF's pages, in points.
const GAP: f32 = 8.0;
/// The biggest STL file shown (its triangles take about as much again: 5 million of them).
const MAX_STL_BYTES: u64 = 256 << 20;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Image,
    Pdf,
    /// An STL 3D model.
    Stl,
}

/// What a file is shown as, when it is one of these.
pub fn kind(p: &Path) -> Option<Kind> {
    let ext = p.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" => Some(Kind::Image),
        "pdf" => Some(Kind::Pdf),
        "stl" => Some(Kind::Stl),
        _ => None,
    }
}

/// How a file is shown (the banner's buttons): as it is meant to be (a picture, a PDF's
/// pages, readelf's report), as text, as a hexdump.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum As {
    Main,
    Text,
    Hex,
    /// An ELF file's size (look/size.rs).
    Size,
}

/// The banner's buttons for a file: (label, how).
pub fn buttons(path: &Path, elf: bool) -> Vec<(&'static str, As)> {
    match kind(path) {
        Some(Kind::Image) => vec![("picture", As::Main), ("hexdump", As::Hex)],
        Some(Kind::Pdf) => vec![("pages", As::Main), ("text", As::Text), ("hexdump", As::Hex)],
        Some(Kind::Stl) => vec![("model", As::Main), ("hexdump", As::Hex)],
        None if elf => vec![("size", As::Size), ("readelf", As::Main), ("hexdump", As::Hex)],
        None => vec![("text", As::Text), ("hexdump", As::Hex)],
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    ZoomIn,
    ZoomOut,
    Fit,
    Actual,
    Prev,
    Next,
    Two,
}

/// A word on a PDF page: its line's number on the page, its box in points, its text.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    line: u32,
    b: [f32; 4],
    text: String,
}

enum Msg {
    Image(String, Result<(RgbaImage, (u32, u32)), String>),
    Info(String, Info),
    Page(String, usize, u32, Result<RgbaImage, String>),
    Words(String, usize, Result<Vec<Word>, String>),
    AllWords(String, Result<Vec<Vec<Word>>, String>),
    Toc(String, Vec<Symbol>),
    Mesh(String, Result<stl::Mesh, String>),
    /// A model's picture, by a digest of what it shows (or why not).
    Shot(String, u64, Result<RgbaImage, String>),
}

/// A picture's pixels and its own size; a PDF's pages' sizes (points); a page drawn, by
/// (page, dpi); a page's words.
type Picture = Result<(Arc<RgbaImage>, (u32, u32)), String>;
type Info = Result<Vec<(f32, f32)>, String>;
type Drawn = ((usize, u32), Result<Arc<RgbaImage>, String>);
type Words = Result<Vec<Word>, String>;
/// A place in a PDF's text: (page, word).
type At = (usize, usize);
/// A page to draw, with its drawing so far (and that drawing's pixels a point).
type Shown = (usize, Option<Arc<RgbaImage>>);
/// A page with its drawing so far (and that drawing's pixels a point).
type Source = (usize, Option<(Arc<RgbaImage>, f32)>);
/// Where the pages sit: their sizes and places (points).
type Pages<'a> = (&'a [(f32, f32)], &'a [(f32, f32)]);
/// Boxes lit on the pages (the selection, Find's matches): page, box, tint.
type Lit = (usize, [f32; 4], Rgba<u8>);

/// A PDF's text for Find: a line of words a line, and where each line's words are (its
/// page, its first word, each word's bytes in the line).
struct FindText {
    ver: u64,
    lines: Rc<[String]>,
    map: Vec<LineWords>,
}
/// A line's page, its first word, its words' bytes in the line.
type LineWords = (usize, usize, Vec<(usize, usize)>);
/// Each page's top left in the document (points), and the document's size.
type Layout = (Vec<(f32, f32)>, (f32, f32));

/// Where the last frame put things: for the mouse.
#[derive(Clone, Copy, Debug, Default)]
struct Geo {
    area: Rect,
    cell: (u16, u16),
    scale: f32,
    /// The document's point at the canvas's top left.
    left: f32,
    scroll: f32,
}

/// One file's view: its zoom and where it looks, what came of it.
#[derive(Default)]
struct View {
    /// Screen pixels per unit (a picture's pixel, a page's point); None: fitted.
    scale: Option<f32>,
    /// The view's middle, as a fraction of the picture or the page's width.
    center: (f32, f32),
    mtime: Option<SystemTime>,
    img: Option<Picture>,
    info: Option<Info>,
    /// A PDF: the view's top, in points from the first page's top.
    scroll: f32,
    pages: Vec<Drawn>,
    asked: Vec<(usize, u32)>,
    words: HashMap<usize, Words>,
    words_asked: HashSet<usize>,
    /// Bumped as words come; the whole document's asked for (Find).
    words_ver: u64,
    all_asked: bool,
    find: Option<FindText>,
    /// Find's match shown (its index in the matches).
    find_cur: Option<usize>,
    /// The selected text: from, to (in either order).
    sel: Option<(At, At)>,
    geo: Option<Geo>,
    /// Two pages side by side asked for; shown so (whole pages fit); the page in view.
    two: bool,
    spread: bool,
    now: usize,
    /// The table of contents, as the Outline's headings (line: the page).
    toc: Rc<[Symbol]>,
    /// Pages scaled to the view, by (page, its drawing, scale).
    scaled: Vec<((usize, usize, u32), Arc<RgbaImage>)>,
    /// Tiles the terminal keeps, by (column, row): their image id and what they show;
    /// what they were made for (scale, layout, cell size).
    tiles: HashMap<(i64, i64), (u32, u64)>,
    tiles_of: u64,
    /// The scale fitting the last frame (zoom steps start from it).
    fit: f32,
    /// An STL model; how far it is turned (yaw, pitch: degrees from its first angle); its
    /// last pictures, newest last (by a digest of what they show: the same model in groups
    /// of different sizes wants one each); where a drag turning it is.
    mesh: Option<Result<Arc<stl::Mesh>, String>>,
    turn: (f32, f32),
    shots: Vec<(u64, Arc<RgbaImage>)>,
    grab: Option<Position>,
}

pub struct State {
    views: HashMap<String, View>,
    gfx: Option<crate::ui::graphics::Graphics>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    hits: Vec<(Rect, Hit)>,
    /// Where pdftoppm, pdfinfo and pdftotext are (tests); else PATH.
    pub tools: Option<PathBuf>,
    /// Tiles to take out of the terminal: replaced this frame; gone next frame (by then
    /// no cell shows them).
    trash: Vec<u32>,
    trash_old: Vec<u32>,
    next_id: u32,
    /// Pictures kept in the terminal whole (a Markdown preview's, the chrome's): key ->
    /// (image id, pixels).
    kept: HashMap<u64, (u32, u32)>,
    /// Moving pictures' frames, apart (their own budget): by key, (id, pixels).
    frames: HashMap<u64, (u32, u32)>,
    /// Pictures swapped in place (a minimap): by slot, the image id shown and its pixels' digest.
    swaps: HashMap<String, (u32, u64)>,
    /// The jobs running: each reply counts one out (`tick`).
    jobs: usize,
    /// The tabs whose model is being drawn: one picture at a time each, until its reply
    /// comes (here, not in the view: a file read again or a tab closed and opened again
    /// must not start a second while the first still runs).
    drawing: HashSet<String>,
}

impl Default for State {
    fn default() -> Self {
        let (tx, rx) = channel();
        State { views: HashMap::new(), gfx: None, tx, rx, hits: Vec::new(), tools: None, trash: Vec::new(), trash_old: Vec::new(), next_id: 0, kept: HashMap::new(), frames: HashMap::new(), swaps: HashMap::new(), jobs: 0, drawing: HashSet::new() }
    }
}

impl State {
    /// A Kitty terminal with 8×16 px cells, for tests.
    #[cfg(test)]
    pub fn kitty_for_tests(&mut self) {
        self.gfx = Some(crate::ui::graphics::Graphics::kitty());
    }

    /// A Kitty terminal with `cell`-px cells (Ghostty's 8×22), for tests.
    #[cfg(test)]
    pub fn kitty_cells_for_tests(&mut self, cell: (u16, u16)) {
        let mut g = crate::ui::graphics::Graphics::kitty();
        g.set_cell_for_tests(cell);
        self.gfx = Some(g);
    }

    pub fn clear_hits(&mut self) {
        self.hits.clear();
    }

    /// Background work is running: the event loop looks often.
    pub fn busy(&self) -> bool {
        self.jobs > 0
    }

    /// A new tile's id: termcode's own range (the process in it), then a counter.
    fn new_id(&mut self) -> u32 {
        self.next_id = (self.next_id + 1) & 0xffff;
        0x4900_0000 | ((std::process::id() & 0xff) << 16) | self.next_id
    }

    fn tool(&self, name: &str) -> PathBuf {
        self.tools.as_ref().map_or_else(|| PathBuf::from(name), |d| d.join(name))
    }
}

// ---------------------------------------------------------------- the tools

/// A picture's pixels, downscaled to MAX_SIDE, and its own size.
fn decode(path: &Path) -> Result<(RgbaImage, (u32, u32)), String> {
    let img = image::ImageReader::open(path).and_then(|r| r.with_guessed_format()).map_err(|e| e.to_string())?.decode().map_err(|e| e.to_string())?;
    let size = (img.width(), img.height());
    let img = if size.0.max(size.1) > MAX_SIDE { img.resize(MAX_SIDE, MAX_SIDE, imageops::FilterType::CatmullRom) } else { img };
    Ok((img.to_rgba8(), size))
}

/// An STL file's model; a file past MAX_STL_BYTES is refused.
fn load_stl(path: &Path) -> Result<stl::Mesh, String> {
    use std::io::Read;
    let too_big = || format!("too big to show: over {} MB", MAX_STL_BYTES >> 20);
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let len = file.metadata().map_or(0, |m| m.len());
    if len > MAX_STL_BYTES {
        return Err(too_big());
    }
    let mut b = Vec::with_capacity(len as usize);
    // Grown since: still read no further.
    file.take(MAX_STL_BYTES + 1).read_to_end(&mut b).map_err(|e| e.to_string())?;
    if b.len() as u64 > MAX_STL_BYTES {
        return Err(too_big());
    }
    stl::parse(&b)
}

// ---------------------------------------------------------------- the jobs

/// What came from the jobs (tick).
pub fn tick(app: &mut App) -> bool {
    if !app.media.views.is_empty() {
        drop_closed_views(app);
    }
    let mut changed = false;
    while let Ok(m) = app.media.rx.try_recv() {
        app.media.jobs = app.media.jobs.saturating_sub(1);
        changed = true;
        match m {
            Msg::Image(key, r) => {
                if let Some(v) = app.media.views.get_mut(&key) {
                    v.img = Some(r.map(|(i, s)| (Arc::new(i), s)));
                }
            }
            Msg::Info(key, r) => {
                if let Some(v) = app.media.views.get_mut(&key) {
                    v.info = Some(r);
                }
            }
            Msg::Page(key, page, dpi, r) => {
                if let Some(v) = app.media.views.get_mut(&key) {
                    v.asked.retain(|a| *a != (page, dpi));
                    v.pages.retain(|(k, _)| *k != (page, dpi));
                    v.pages.push(((page, dpi), r.map(Arc::new)));
                    // The pages near the view stay; the rest go.
                    let at = v.now;
                    v.pages.sort_by_key(|((p, _), _)| p.abs_diff(at));
                    v.pages.truncate(PAGES_KEPT);
                }
            }
            Msg::Toc(key, toc) => {
                if let Some(v) = app.media.views.get_mut(&key) {
                    v.toc = toc.into();
                }
            }
            Msg::Mesh(key, r) => {
                if let Some(v) = app.media.views.get_mut(&key) {
                    v.mesh = Some(r.map(Arc::new));
                }
            }
            Msg::Shot(key, k, r) => {
                app.media.drawing.remove(&key);
                // One for a view since read again shows until the next (its digest differs).
                if let Some(v) = app.media.views.get_mut(&key) {
                    match r {
                        Ok(img) => {
                            v.shots.retain(|s| s.0 != k);
                            v.shots.push((k, Arc::new(img)));
                            // ponytail: the last 4; a model shows in a group or two.
                            if v.shots.len() > 4 {
                                v.shots.remove(0);
                            }
                        }
                        // Said instead, and not tried again.
                        Err(e) => v.mesh = Some(Err(e)),
                    }
                }
            }
            Msg::Words(key, page, r) => {
                if let Some(v) = app.media.views.get_mut(&key) {
                    v.words_asked.remove(&page);
                    v.words.insert(page, r);
                    v.words_ver += 1;
                }
            }
            Msg::AllWords(key, r) => {
                if let Some(v) = app.media.views.get_mut(&key) {
                    match r {
                        Ok(pages) => {
                            for (i, w) in pages.into_iter().enumerate() {
                                v.words.insert(i, Ok(w));
                            }
                        }
                        Err(e) => app.msg = format!("Find: {e}"),
                    }
                    v.words_ver += 1;
                }
                // Find's matches, over the whole document now; typed while they came: the
                // first from the view shown.
                app.find_refresh();
                if app.focus == Focus::Find && app.find.as_ref().is_some_and(|f| f.cur.is_none()) {
                    find_step(app, 0);
                }
            }
        }
    }
    changed
}

/// The view of file tab `key` (its file `path`), started (and started again when the
/// file changed).
fn view<'a>(app: &'a mut App, key: &str, path: &Path, kind: Kind) -> &'a mut View {
    let mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    let tx = app.media.tx.clone();
    let (info_tool, toc_tool) = (app.media.tool("pdfinfo"), app.media.tool("pdftohtml"));
    let v = app.media.views.entry(key.to_string()).or_insert_with(|| View { center: (0.5, 0.5), ..Default::default() });
    if v.mtime != mtime || (v.img.is_none() && v.info.is_none() && v.mesh.is_none()) {
        let keep = (v.scale, v.center, v.scroll, v.two, v.turn);
        *v = View { mtime, scale: keep.0, center: keep.1, scroll: keep.2, two: keep.3, turn: keep.4, ..Default::default() };
        let (k, p) = (key.to_string(), path.to_path_buf());
        match kind {
            Kind::Image => {
                v.img = Some(Err("Loading…".into()));
                app.media.jobs += 1;
                std::thread::spawn(move || {
                    let _ = tx.send(Msg::Image(k, decode(&p)));
                });
            }
            Kind::Pdf => {
                v.info = Some(Err("Loading…".into()));
                let (k2, p2, tx2) = (k.clone(), p.clone(), tx.clone());
                app.media.jobs += 2;
                std::thread::spawn(move || {
                    let _ = tx.send(Msg::Info(k, pdf_info(&info_tool, &p)));
                });
                std::thread::spawn(move || {
                    let _ = tx2.send(Msg::Toc(k2, pdf_toc(&toc_tool, &p2)));
                });
            }
            Kind::Stl => {
                v.mesh = Some(Err("Loading…".into()));
                app.media.jobs += 1;
                std::thread::spawn(move || {
                    // A panic answers too (else the tab would wait for ever).
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| load_stl(&p))).unwrap_or_else(|_| Err("could not read it (a bug in termcode)".into()));
                    let _ = tx.send(Msg::Mesh(k, r));
                });
            }
        }
    }
    v
}

/// Page `page` asked for at `dpi` (unless drawn or coming), its words too; the nearest
/// drawing of it so far, meanwhile.
fn want_page(app: &mut App, key: &str, path: &Path, page: usize, dpi: u32) -> Option<(Arc<RgbaImage>, f32)> {
    let (render, text, tx) = (app.media.tool("pdftoppm"), app.media.tool("pdftotext"), app.media.tx.clone());
    let v = app.media.views.get_mut(key)?;
    if !v.pages.iter().any(|(k, _)| *k == (page, dpi)) && !v.asked.contains(&(page, dpi)) {
        v.asked.push((page, dpi));
        let (k, p, tx) = (key.to_string(), path.to_path_buf(), tx.clone());
        app.media.jobs += 1;
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Page(k, page, dpi, render_page(&render, &p, page, dpi)));
        });
    }
    if !v.words.contains_key(&page) && v.words_asked.insert(page) {
        let (k, p) = (key.to_string(), path.to_path_buf());
        app.media.jobs += 1;
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Words(k, page, page_words(&text, &p, page)));
        });
    }
    let best = v.pages.iter().filter(|((p, _), r)| *p == page && r.is_ok()).min_by_key(|((_, d), _)| d.abs_diff(dpi))?;
    match best {
        ((_, d), Ok(img)) => Some((img.clone(), *d as f32 / 72.0)),
        _ => None,
    }
}

/// Page `i`'s drawing `src` (its pixels a point) at `scale`, made once and kept.
fn scaled(v: &mut View, i: usize, (src, ppu): &(Arc<RgbaImage>, f32), size: (f32, f32), scale: f32) -> Arc<RgbaImage> {
    let k = (i, Arc::as_ptr(src) as usize, scale.to_bits());
    if let Some((_, img)) = v.scaled.iter().find(|(kk, _)| *kk == k) {
        return img.clone();
    }
    let (w, h) = (((size.0 * scale).round() as u32).max(1), ((size.1 * scale).round() as u32).max(1));
    // Enlarged a lot: crisp pixels; otherwise a sharp filter (text stays legible).
    let filter = if scale > ppu * 2.0 { imageops::FilterType::Nearest } else { imageops::FilterType::CatmullRom };
    let img = Arc::new(imageops::resize(&**src, w, h, filter));
    v.scaled.retain(|((p, ..), _)| *p != i);
    v.scaled.push((k, img.clone()));
    // ponytail: the 8 latest; a view shows a few pages at most.
    if v.scaled.len() > 8 {
        v.scaled.remove(0);
    }
    img
}

// ---------------------------------------------------------------- input

/// The active tab's media view: its key and file, when the tab shows one.
fn active(app: &App) -> Option<(String, PathBuf, Kind)> {
    let g = app.groups.get(app.ag)?;
    let key = g.tabs.get(g.active)?.key.clone();
    match app.docs.get(&key)? {
        Doc::Text(b) => match b.shows {
            crate::editor::Shows::Media(kind) => Some((key, b.path.clone()?, kind)),
            _ => None,
        },
        Doc::Diff(_) => None,
    }
}

/// The key of the media view group `g` shows.
fn of_group(app: &App, g: usize) -> Option<String> {
    let grp = app.groups.get(g)?;
    let key = grp.tabs.get(grp.active)?.key.clone();
    app.media.views.contains_key(&key).then_some(key)
}

/// The PDF scrollbar's position (points) and its drag.
pub fn scroll_of(app: &App, g: usize) -> usize {
    of_group(app, g).and_then(|k| app.media.views.get(&k)).map_or(0, |v| v.scroll as usize)
}

pub fn set_scroll(app: &mut App, g: usize, off: usize) {
    if let Some(v) = of_group(app, g).and_then(|k| app.media.views.get_mut(&k)) {
        v.scroll = off as f32; // the frame clamps it
    }
}

/// Where the pages of a PDF sit as last drawn, and the view's height in points.
fn doc(v: &View) -> Option<(Vec<(f32, f32)>, f32)> {
    let sizes = v.info.as_ref()?.as_ref().ok()?;
    let geo = v.geo?;
    Some((layout(sizes, v.spread).0, f32::from(geo.area.height) * f32::from(geo.cell.1) / geo.scale))
}

/// The table of contents of the PDF in tab `key` (the Outline shows it).
pub fn toc(state: &State, key: &str) -> Option<Rc<[Symbol]>> {
    state.views.get(key).map(|v| v.toc.clone())
}

/// The page in view in tab `key`.
pub fn page_now(state: &State, key: &str) -> usize {
    state.views.get(key).map_or(0, |v| v.now)
}

/// The active PDF at page `page` (the Outline's rows go there); false: not a PDF.
pub fn goto_page(app: &mut App, page: usize) -> bool {
    let Some((key, _, Kind::Pdf)) = active(app) else { return false };
    let Some(v) = app.media.views.get_mut(&key) else { return false };
    if let Some((pos, _)) = doc(v).filter(|(pos, _)| page < pos.len()) {
        v.scroll = pos[page].1;
    }
    true
}

/// Zoomed by `by`; a PDF keeps the point under `at` (the mouse; else the view's middle)
/// where it is.
fn zoom(app: &mut App, by: f32, at: Option<Position>) {
    let Some((key, _, kind)) = active(app) else { return };
    let Some(v) = app.media.views.get_mut(&key) else { return };
    let sizes = v.info.as_ref().and_then(|i| i.as_ref().ok()).cloned();
    let max = match &sizes {
        Some(s) if kind == Kind::Pdf => max_scale(s).max(v.fit),
        _ => v.fit.max(1.0) * 16.0,
    };
    // Each way stops at its end (a step never jumps across the other end).
    let cur = v.scale.unwrap_or(v.fit);
    let new = if by > 1.0 { (cur * by).min(max.max(cur)) } else { (cur * by).max((v.fit * 0.1).min(cur)) };
    let (Some(geo), Some(sizes), Kind::Pdf) = (v.geo, sizes, kind) else {
        v.scale = Some(new);
        return;
    };
    let (cw, ch) = (f32::from(geo.cell.0), f32::from(geo.cell.1));
    let p = at.filter(|p| geo.area.contains(*p)).unwrap_or(Position::new(geo.area.x + geo.area.width / 2, geo.area.y + geo.area.height / 2));
    let (px, py) = (f32::from(p.x - geo.area.x) * cw + cw / 2.0, f32::from(p.y - geo.area.y) * ch + ch / 2.0);
    let (x, y) = (geo.left + px / geo.scale, geo.scroll + py / geo.scale);
    // The page under it and the point on that page, found again in the new layout (two
    // pages a row may come or go).
    let (pos, _) = layout(&sizes, v.spread);
    let gap = |lo: f32, hi: f32, at: f32| (lo - at).max(at - hi).max(0.0);
    let i = (0..pos.len()).min_by(|&a, &b| {
        let d = |i: usize| gap(pos[i].0, pos[i].0 + sizes[i].0, x) + gap(pos[i].1, pos[i].1 + sizes[i].1, y);
        d(a).total_cmp(&d(b))
    });
    let Some(i) = i else { return };
    let (xu, yu) = (x - pos[i].0, y - pos[i].1);
    let canvas = (u32::from(geo.area.width) * u32::from(geo.cell.0), u32::from(geo.area.height) * u32::from(geo.cell.1));
    let spread = spread_state(v.two, &sizes, canvas, Some(new)).1;
    let (pos, (doc_w, _)) = layout(&sizes, spread);
    (v.scale, v.spread) = (Some(new), spread);
    v.scroll = pos[i].1 + yu - py / new;
    let view_w = canvas.0 as f32 / new;
    if doc_w > view_w {
        v.center.0 = ((pos[i].0 + xu - px / new) / (doc_w - view_w)).clamp(0.0, 1.0);
    }
}

fn act(app: &mut App, hit: Hit) {
    match hit {
        Hit::ZoomIn => return zoom(app, 1.25, None),
        Hit::ZoomOut => return zoom(app, 1.0 / 1.25, None),
        _ => {}
    }
    let Some((key, _, kind)) = active(app) else { return };
    let Some(v) = app.media.views.get_mut(&key) else { return };
    match hit {
        Hit::ZoomIn | Hit::ZoomOut => {}
        Hit::Fit => (v.scale, v.center, v.turn) = (None, (0.5, 0.5), (0.0, 0.0)),
        Hit::Actual => v.scale = Some(if kind == Kind::Pdf { 96.0 / 72.0 } else { 1.0 }),
        Hit::Two => v.two = !v.two,
        Hit::Prev | Hit::Next => {
            // A row's top: the next, or this one's (the one before when at it).
            let Some((pos, view_h)) = doc(v) else { return };
            let at = pos[page_at(&pos, v.scroll + view_h * 0.3)].1;
            let to = if hit == Hit::Next {
                pos.iter().map(|p| p.1).find(|&y| y > at + 0.5)
            } else if v.scroll > at + 1.0 {
                Some(at)
            } else {
                pos.iter().map(|p| p.1).rfind(|&y| y < at - 0.5)
            };
            if let Some(y) = to {
                v.scroll = y;
            }
        }
    }
}

/// Moves the view: a PDF up and down by `dy` (a share of the view's height); a zoomed
/// picture or a page wider than the view by a share of it.
fn pan(app: &mut App, dx: f32, dy: f32) -> bool {
    let Some((key, _, kind)) = active(app) else { return false };
    let Some(v) = app.media.views.get_mut(&key) else { return false };
    let zoomed = v.scale.is_some_and(|s| s > v.fit * 1.001);
    if kind == Kind::Pdf {
        if let Some((_, view_h)) = doc(v) {
            v.scroll += dy * view_h;
        }
        if zoomed {
            v.center.0 = (v.center.0 + dx).clamp(0.0, 1.0);
        }
        return true;
    }
    if !zoomed {
        return false;
    }
    let share = v.fit / v.scale.unwrap_or(v.fit);
    v.center = ((v.center.0 + dx * share).clamp(0.0, 1.0), (v.center.1 + dy * share).clamp(0.0, 1.0));
    true
}

// ---------------------------------------------------------------- Find

/// The PDF in the active tab, for Find: its key, its text's version and its lines (a line
/// of words a line). The first time, the whole document's words are asked for.
pub fn find_source(app: &mut App) -> Option<(String, u64, Rc<[String]>)> {
    let Some((key, path, Kind::Pdf)) = active(app) else { return None };
    let (tool, tx) = (app.media.tool("pdftotext"), app.media.tx.clone());
    let v = app.media.views.get_mut(&key)?;
    if !v.all_asked {
        v.all_asked = true;
        let k = key.clone();
        app.media.jobs += 1;
        std::thread::spawn(move || {
            let _ = tx.send(Msg::AllWords(k, all_words(&tool, &path)));
        });
    }
    if v.find.as_ref().is_none_or(|t| t.ver != v.words_ver) {
        let mut pages: Vec<&usize> = v.words.keys().collect();
        pages.sort();
        let (mut lines, mut map) = (Vec::new(), Vec::new());
        for &page in pages {
            let Some(Ok(words)) = v.words.get(&page) else { continue };
            let mut i = 0;
            while i < words.len() {
                let (first, mut text, mut spans) = (i, String::new(), Vec::new());
                while i < words.len() && words[i].line == words[first].line {
                    if !text.is_empty() {
                        text.push(' ');
                    }
                    spans.push((text.len(), text.len() + words[i].text.len()));
                    text.push_str(&words[i].text);
                    i += 1;
                }
                lines.push(text);
                map.push((page, first, spans));
            }
        }
        v.find = Some(FindText { ver: v.words_ver, lines: lines.into(), map });
    }
    v.find.as_ref().map(|t| (key, t.ver, t.lines.clone()))
}

pub fn find_cur(app: &App, key: &str) -> Option<usize> {
    app.media.views.get(key)?.find_cur
}

pub fn set_find_cur(app: &mut App, key: &str, cur: Option<usize>) {
    if let Some(v) = app.media.views.get_mut(key) {
        v.find_cur = cur;
    }
}

/// The words a match covers: (page, word).
fn match_words(t: &FindText, (a, e): (crate::editor::Pos, crate::editor::Pos)) -> Vec<At> {
    let Some((page, first, spans)) = t.map.get(a.line) else { return Vec::new() };
    let to = if e.line == a.line { e.col } else { usize::MAX };
    spans.iter().enumerate().filter(|(_, (s, end))| *s < to && *end > a.col).map(|(j, _)| (*page, first + j)).collect()
}

/// Find's matches on the PDF of group `g` (when Find is on it): page, box, tint (the one
/// shown brighter).
fn find_hits(app: &App, g: usize, key: &str) -> Vec<Lit> {
    let (Some(f), Some(v)) = (app.find.as_ref(), app.media.views.get(key)) else { return Vec::new() };
    let Some(t) = v.find.as_ref().filter(|t| g == app.ag && f.matched_doc() == (key, t.ver)) else { return Vec::new() };
    let (cur, other) = (crate::ui::graphics::pixel(P.find_match), crate::ui::graphics::pixel(P.find_other));
    let mut out = Vec::new();
    for (n, m) in f.matches.iter().enumerate() {
        let tint = if f.cur == Some(n) { cur } else { other };
        for (page, w) in match_words(t, *m) {
            if let Some(word) = v.words.get(&page).and_then(|w| w.as_ref().ok()).and_then(|ws| ws.get(w)) {
                out.push((page, word.b, tint));
            }
        }
    }
    out
}

/// Find's next (`dir` 1), previous (-1) or first from the view (0, as the query is typed)
/// match on the active PDF, scrolled into view; false: the active tab is no PDF.
pub fn find_step(app: &mut App, dir: isize) -> bool {
    let Some((key, _, Kind::Pdf)) = active(app) else { return false };
    app.find_refresh();
    let Some(f) = app.find.as_ref() else { return true };
    if f.matches.is_empty() {
        if dir != 0 && !f.query.is_empty() {
            app.msg = "No results".into();
        }
        return true;
    }
    let (matches, cur, n) = (f.matches.clone(), f.cur, f.matches.len());
    let Some(v) = app.media.views.get_mut(&key) else { return true };
    let Some(t) = v.find.as_ref() else { return true };
    let page = |m: &(crate::editor::Pos, crate::editor::Pos)| t.map.get(m.0.line).map_or(0, |l| l.0);
    let i = match (cur, dir) {
        (Some(i), 1..) => (i + 1) % n,
        (Some(i), ..0) => (i + n - 1) % n,
        (Some(i), 0) => i,
        (None, d) if d >= 0 => matches.iter().position(|m| page(m) >= v.now).unwrap_or(0),
        (None, _) => matches.iter().rposition(|m| page(m) <= v.now).unwrap_or(n - 1),
    };
    // Into view when out of it: near the view's top.
    let words = match_words(t, matches[i]);
    if let (Some(&(page, w)), Some((pos, view_h))) = (words.first(), doc(v)) {
        if let Some(b) = v.words.get(&page).and_then(|ws| ws.as_ref().ok()).and_then(|ws| ws.get(w)).map(|w| w.b) {
            let (top, bottom) = (pos[page].1 + b[1], pos[page].1 + b[3]);
            if top < v.scroll || bottom > v.scroll + view_h {
                v.scroll = top - view_h / 10.0;
            }
        }
    }
    v.find_cur = Some(i);
    app.find_refresh();
    true
}

/// The selected text, one line of it (Find starts from it).
pub fn selected_line(app: &App) -> Option<String> {
    let (key, _, Kind::Pdf) = active(app)? else { return None };
    let text = selected_text(app.media.views.get(&key)?);
    (!text.is_empty() && !text.contains('\n')).then_some(text)
}

fn copy(app: &mut App, key: &str) {
    let Some(v) = app.media.views.get(key) else { return };
    let text = selected_text(v);
    if text.is_empty() {
        app.msg = "nothing selected: drag over the text first".into();
        return;
    }
    app.msg = format!("copied {} words via {}", text.split_whitespace().count(), crate::panel::clipboard_set(&text));
    app.clip = text;
}

/// Keys on a picture, a PDF or a model; false: not ours.
pub fn key(app: &mut App, k: KeyEvent) -> bool {
    let Some((key, _, kind)) = active(app) else { return false };
    let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
    if ctrl && kind == Kind::Pdf {
        match k.code {
            KeyCode::Char('c') => copy(app, &key),
            KeyCode::Char('a') => {
                // The page in view, all of it.
                let Some(v) = app.media.views.get_mut(&key) else { return false };
                let page = v.now;
                let n = v.words.get(&page).and_then(|w| w.as_ref().ok()).map_or(0, Vec::len);
                v.sel = (n > 0).then_some(((page, 0), (page, n - 1)));
            }
            KeyCode::Char('v' | 'x') => app.msg = "a PDF is read-only".into(),
            _ => return false,
        }
        return true;
    }
    if k.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) {
        return false;
    }
    let (pdf, stl) = (kind == Kind::Pdf, kind == Kind::Stl);
    match k.code {
        KeyCode::Char('+' | '=') => act(app, Hit::ZoomIn),
        KeyCode::Char('-') => act(app, Hit::ZoomOut),
        KeyCode::Char('0') => act(app, Hit::Fit),
        KeyCode::Char('1') if !stl => act(app, Hit::Actual),
        // A model turns 15° a press.
        KeyCode::Left | KeyCode::Right | KeyCode::Up | KeyCode::Down if stl => {
            let by = match k.code {
                KeyCode::Left => (-15.0, 0.0),
                KeyCode::Right => (15.0, 0.0),
                KeyCode::Up => (0.0, -15.0),
                _ => (0.0, 15.0),
            };
            turn(app, &key, by);
        }
        KeyCode::Esc if pdf => {
            if let Some(v) = app.media.views.get_mut(&key) {
                v.sel = None;
            }
        }
        KeyCode::PageDown | KeyCode::Char(' ') if pdf => return pan(app, 0.0, 0.9),
        KeyCode::PageUp if pdf => return pan(app, 0.0, -0.9),
        KeyCode::Home | KeyCode::End if pdf => {
            if let Some(v) = app.media.views.get_mut(&key) {
                v.scroll = if k.code == KeyCode::Home { 0.0 } else { f32::MAX / 4.0 }; // the frame clamps it
            }
        }
        KeyCode::Left => return pan(app, -0.2, 0.0),
        KeyCode::Right => return pan(app, 0.2, 0.0),
        KeyCode::Up => return pan(app, 0.0, if pdf { -0.1 } else { -0.2 }),
        KeyCode::Down => return pan(app, 0.0, if pdf { 0.1 } else { 0.2 }),
        _ => return false,
    }
    true
}

/// The model in tab `key` turned by (yaw, pitch) degrees.
fn turn(app: &mut App, key: &str, (yaw, pitch): (f32, f32)) {
    if let Some(v) = app.media.views.get_mut(key) {
        v.turn = ((v.turn.0 + yaw).rem_euclid(360.0), (v.turn.1 + pitch).rem_euclid(360.0));
    }
}

/// A click: the bar's buttons; on a PDF's pages, the start of a selection; on a model, the
/// start of a drag turning it.
pub fn click(app: &mut App, p: Position) -> bool {
    if let Some(h) = app.media.hits.iter().find(|(r, _)| r.contains(p)).map(|(_, h)| *h) {
        act(app, h);
        return true;
    }
    let Some(g) = app.ui.groups.iter().position(|gh| gh.text.contains(p)) else { return false };
    let Some(key) = of_group(app, g) else { return false };
    let Some(v) = app.media.views.get_mut(&key) else { return false };
    if v.mesh.as_ref().is_some_and(Result::is_ok) && v.geo.is_some_and(|geo| geo.area.contains(p)) {
        v.grab = Some(p);
        (app.ag, app.focus, app.drag) = (g, Focus::Editor, Drag::Media);
        return true;
    }
    if !v.geo.is_some_and(|geo| geo.area.contains(p)) || !v.info.as_ref().is_some_and(Result::is_ok) {
        return false;
    }
    v.sel = word_at(v, p).map(|w| (w, w));
    (app.ag, app.focus, app.drag) = (g, Focus::Editor, Drag::Media);
    true
}

/// The selection dragged to `p`; a model turned half a degree a pixel moved.
pub fn drag_to(app: &mut App, p: Position) {
    let Some((key, _, kind)) = active(app) else { return };
    let Some(v) = app.media.views.get_mut(&key) else { return };
    if kind == Kind::Stl {
        if let (Some(from), Some(geo)) = (v.grab, v.geo) {
            let by = |a: u16, b: u16, cell: u16| (f32::from(b) - f32::from(a)) * f32::from(cell) * 0.5;
            v.grab = Some(p);
            turn(app, &key, (by(from.x, p.x, geo.cell.0), by(from.y, p.y, geo.cell.1)));
        }
        return;
    }
    // Past the top or the bottom, the pages scroll along.
    if let Some(geo) = v.geo {
        if p.y < geo.area.y {
            v.scroll -= f32::from(geo.cell.1) * 2.0 / geo.scale;
        } else if p.y >= geo.area.bottom() {
            v.scroll += f32::from(geo.cell.1) * 2.0 / geo.scale;
        }
    }
    let at = Position::new(p.x, p.y.clamp(v.geo.map_or(0, |g| g.area.y), v.geo.map_or(0, |g| g.area.bottom().saturating_sub(1))));
    if let (Some(w), Some((from, _))) = (word_at(v, at), v.sel) {
        v.sel = Some((from, w));
    }
}

/// The wheel over a picture, a PDF or a model: a PDF scrolls; a zoomed picture pans; with
/// Ctrl, both zoom; a model zooms.
pub fn wheel(app: &mut App, p: Position, d: isize, ctrl: bool) -> bool {
    let Some(g) = app.ui.groups.iter().position(|gh| gh.text.contains(p)) else { return false };
    let Some((_, _, kind)) = active(app).filter(|_| g == app.ag) else { return false };
    if ctrl || kind == Kind::Stl {
        zoom(app, if d < 0 { 1.1 } else { 1.0 / 1.1 }, Some(p));
        return true;
    }
    // A PDF by rows of cells (as text scrolls); a picture by a share of the view.
    if let Some(v) = active(app).filter(|a| a.2 == Kind::Pdf).and_then(|a| app.media.views.get_mut(&a.0)) {
        if let Some(geo) = v.geo {
            v.scroll += d as f32 * f32::from(geo.cell.1) / geo.scale;
        }
        return true;
    }
    pan(app, 0.0, d as f32 * 0.06);
    true
}

/// The views of tabs no longer open go (their pixels with them).
pub fn drop_closed_views(app: &mut App) {
    let open: Vec<String> = app.groups.iter().flat_map(|g| g.tabs.iter().map(|t| t.key.clone())).collect();
    let trash = &mut app.media.trash;
    app.media.views.retain(|k, v| {
        let keep = open.contains(k);
        if !keep {
            trash.extend(v.tiles.values().map(|t| t.0));
        }
        keep
    });
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod app_tests;
