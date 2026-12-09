//! The kit's shapes in pixels where the terminal shows Kitty pictures (Ghostty, kitty):
//! a button's rounded ends, a scrollbar's slider (rounded, placed to the pixel), a
//! checkbox, an icon bigger than the font draws it, a popup's rounded frame. The kit draws its cells as ever, then asks for the shape here; once the
//! frame is drawn, `place` puts the picture over the cells that still show what the kit
//! drew (a popup drawn over them since keeps them: it is in front).

use crate::panel::App;
use crate::theme::Rgba;
use image::RgbaImage;
use ratatui::buffer::Cell;
use ratatui::prelude::*;
use std::cell::RefCell;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Shape {
    /// A filled run's left or right end (`right`), rounded: `fill` over `under`.
    Cap { right: bool, fill: Color, under: Color },
    /// A bar `filled` of `cells` cells full, rounded, in `fill` on a faint track.
    Bar { cells: u16, filled: u16, fill: Color, track: Rgba },
    /// A vertical slider `len` pixels long, `start` pixels into its cells, in `color`, on
    /// the track whose top row is `top`.
    Slider { start: f32, len: f32, color: Rgba, top: u16 },
    /// A checkbox, ticked or not, lit under the pointer; `round`: a radio button (a dot).
    Check { on: bool, fill: Color, mark: Color, under: Color, round: bool },
    /// A value's slider `cells` wide: a thin track, `fill` up to the knob in cell `pos`,
    /// `rest` after it.
    Range { pos: u16, fill: Color, rest: Color, knob: Color },
    /// A cell of a popup's frame: its `line` along the cell's outer edges `sides` (1 left,
    /// 2 top, 4 right, 8 bottom; two make a rounded corner), `fill` inside; `tee`: a line
    /// inside meets the edge there (`├`, `┤` across the cell's middle; `┬`, `┴` down it).
    Frame { sides: u8, line: Color, fill: Color, tee: bool },
    /// A Nerd Font icon in `color`, `size` of the picture's height, centred.
    Icon { glyph: char, color: Color, size: f32 },
    /// A kit button, whole (`button`): its body rounded in `fill` with room above and
    /// below, `label` in the terminal's font in `fg`; `held`: pressed, a pixel lower.
    Button { label: String, fill: Color, fg: Color, held: bool },
}

struct Ask {
    at: Rect,
    shape: Shape,
    /// The cells as the kit left them, and the background each takes under the picture.
    cells: Vec<Cell>,
    under: Vec<Color>,
    /// Overview ruler marks over a slider.
    ticks: Vec<Tick>,
}

/// An overview ruler mark: `h` pixels from `y` down, in `lane` (0: the left part, 1: the
/// right, 2: across), in `color`.
pub(crate) struct Tick {
    pub y: f32,
    pub h: f32,
    pub lane: u8,
    pub color: Rgba,
}

/// `c` as an opaque `Rgba` (grey for a named colour).
pub(crate) fn opaque(c: Color) -> Rgba {
    match c {
        Color::Rgb(r, g, b) => Rgba(r, g, b, 255),
        _ => Rgba(128, 128, 128, 255),
    }
}

thread_local! {
    /// This frame's cell size in pixels, when its shapes go out as pictures.
    static CELL: std::cell::Cell<Option<(u16, u16)>> = const { std::cell::Cell::new(None) };
    static ASKS: RefCell<Vec<Ask>> = const { RefCell::new(Vec::new()) };
    /// Popups whose frame is not the usual colour this frame: their top-left corner, colour.
    static TINTS: RefCell<Vec<(u16, u16, Color)>> = const { RefCell::new(Vec::new()) };
}

#[cfg(test)]
thread_local! {
    /// While Some: each shape placed, its cells and pixels (a test's picture of the screen).
    pub(crate) static SHOTS: RefCell<Option<Vec<(Rect, RgbaImage)>>> = const { RefCell::new(None) };
}

/// A frame starts: `cell` (`media::pixel_cell`), None where pictures do not show.
pub(crate) fn begin(cell: Option<(u16, u16)>) {
    CELL.set(cell);
    ASKS.with_borrow_mut(Vec::clear);
    TINTS.with_borrow_mut(Vec::clear);
}

/// The popup frame at `r` (a `kit::popup_block` with its border in `line`) drawn in pixels
/// in that colour too: only that one, so other boxes in that colour stay as they are.
pub(crate) fn tint(r: Rect, line: Color) {
    TINTS.with_borrow_mut(|t| t.push((r.x, r.y, line)));
}

/// Shapes go out in pixels this frame: their cell size.
pub(crate) fn cell() -> Option<(u16, u16)> {
    CELL.get()
}

/// `shape` over `at`, whose cells the kit has drawn; `under` the background each cell
/// takes under the picture (its clear pixels show it).
pub(crate) fn ask(f: &mut Frame, at: Rect, shape: Shape, under: Vec<Color>) {
    ask_ticks(f, at, shape, under, Vec::new());
}

/// `ask`, with overview ruler marks over the shape (a slider).
pub(crate) fn ask_ticks(f: &mut Frame, at: Rect, shape: Shape, under: Vec<Color>, ticks: Vec<Tick>) {
    let at = at.intersection(f.area());
    if cell().is_none() || at.is_empty() {
        return;
    }
    let buf = f.buffer_mut();
    let cells = at.positions().map(|p| buf[p].clone()).collect();
    ASKS.with_borrow_mut(|a| a.push(Ask { at, shape, cells, under, ticks }));
}

/// The font with the Nerd Font icons (any patched font has them all): the terminal's own
/// where it is one (one such font in memory, not two: each is ~50 MB parsed), else
/// fontconfig's, once.
fn icon_font() -> Option<&'static fontdue::Font> {
    static FONT: std::sync::OnceLock<Option<fontdue::Font>> = std::sync::OnceLock::new();
    text_font().filter(|f| f.lookup_glyph_index('\u{ea60}') != 0).or_else(|| FONT.get_or_init(fc_icon_font).as_ref())
}

/// fontconfig's font with the Nerd Font icons.
fn fc_icon_font() -> Option<fontdue::Font> {
    let o = std::process::Command::new("fc-match").args(["-f", "%{file}", ":charset=ea60"]).stderr(std::process::Stdio::null()).output().ok()?;
    let bytes = std::fs::read(String::from_utf8_lossy(&o.stdout).trim()).ok()?;
    fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()).ok()
}

/// The terminal's text: its font, the size its config sets (tenths of a point; the
/// terminal's default where it sets none), and how it changes the cells' height from the
/// font's line (a factor, then pixels: `font::cell_height`).
type Face = (fontdue::Font, Option<u16>, (f32, f32));

/// The terminal's own `Face`: the family its config sets (as Settings › Fonts reads it), else
/// fontconfig's monospace one (the minimap's), once.
// ponytail: read once; a font changed in Settings › Fonts reaches buttons at the next start.
fn text_face() -> Option<&'static Face> {
    static FONT: std::sync::OnceLock<Option<Face>> = std::sync::OnceLock::new();
    FONT.get_or_init(|| {
        use crate::font;
        let env = |k: &str| std::env::var(k).ok();
        let cfg = font::detect(&env).ok().and_then(|t| Some((t, font::configs(t, &env).ok()?)));
        // No size set: the terminal's default (checked against the cells as a set one is).
        let (family, size, adj) = cfg.map_or((None, None, None), |(t, c)| (font::font(&c, t), Some(font::size(&c, t).unwrap_or(t.default_size())), font::cell_height(&c, t)));
        let set = family.and_then(|fam| font::parse_mono(&font::fc_mono(), &font::root()).into_iter().find(|m| m.family.eq_ignore_ascii_case(&fam)));
        let own = set.and_then(|m| Some((font::read(&m.file, font::FONT_CAP).ok()?, m.index)));
        let (bytes, index) = own.or_else(|| Some((crate::ui::minimap::font_bytes()?, 0)))?;
        let font = fontdue::Font::from_bytes(bytes, fontdue::FontSettings { collection_index: index, ..Default::default() }).ok()?;
        Some((font, size, adj.unwrap_or((1.0, 0.0))))
    })
    .as_ref()
}

fn text_font() -> Option<&'static fontdue::Font> {
    text_face().map(|f| &f.0)
}

/// The pixel size of `pt` tenths of a point at 96 dpi, at a scale of 1 or 2: the first that
/// makes the cells `cw`×`ch` as the terminal makes them from the font's advance and line
/// (`adv`, `line`: at a pixel of size), each rounded, the line then adjusted (`adj`: a
/// factor, then pixels). None where neither does (another dpi or scale, a zoom).
fn own_px(pt: u16, (adv, line): (f32, f32), (cw, ch): (u16, u16), (k, add): (f32, f32)) -> Option<f32> {
    let makes = |px: f32| (adv * px).round() == f32::from(cw) && ((line * px).round() * k + add).round() == f32::from(ch);
    [1.0, 2.0].into_iter().map(|s| f32::from(pt) / 10.0 * 96.0 / 72.0 * s).find(|&px| makes(px))
}

/// The terminal's text size in `face`, in cells `cell` pixels: its configured size where that
/// makes these cells, else a line the cell's height (its adjustment taken off), a character
/// no wider than the cell.
fn text_px((font, pt, (k, add)): &Face, (cw, ch): (u16, u16)) -> f32 {
    let adv = font.metrics('M', 1.0).advance_width.max(0.1);
    let line = font.horizontal_line_metrics(1.0).map_or(1.0, |l| l.new_line_size).max(0.1);
    pt.and_then(|pt| own_px(pt, (adv, line), (cw, ch), (*k, *add))).unwrap_or_else(|| ((f32::from(ch) - add) / k.max(0.1) / line).min(f32::from(cw) / adv))
}

/// `label` in `font` fits a button `w` cells wide: every character in the font, a cell kept
/// each side (a character a cell, as the terminal sets them).
fn fits(font: &fontdue::Font, label: &str, w: u16) -> bool {
    label.chars().all(|c| font.lookup_glyph_index(c) != 0) && label.width() <= usize::from(w.saturating_sub(2))
}

/// A button's room above and below in a cell `ch` high whose text's line is `line` high:
/// half what the cell has beyond the line (adjust-cell-height's), 1 px at least, ch/8 at most.
fn margin(ch: f32, line: f32) -> f32 {
    ((ch - line) / 2.0).round().min((ch / 8.0).round()).max(1.0)
}

/// `margin` for a button's label in the terminal's font, in cells `cell` pixels.
fn button_margin(cell: (u16, u16)) -> f32 {
    let ch = f32::from(cell.1);
    let line = text_face().and_then(|f| f.0.horizontal_line_metrics(text_px(f, cell)));
    margin(ch, line.map_or(ch, |l| l.new_line_size))
}

/// A kit button filling `at` (one row) as one picture: `label` in `st`'s colours, `held`
/// down. None where it stays the kit's cells: no pictures, no font, a colour that is not
/// RGB, a character the font lacks, a label wider than the button.
pub(crate) fn button(at: Rect, label: &str, st: Style, held: bool) -> Option<Shape> {
    cell().filter(|_| at.height == 1)?;
    let (Some(fill @ Color::Rgb(..)), Some(fg @ Color::Rgb(..))) = (st.bg, st.fg) else { return None };
    fits(text_font()?, label, at.width).then(|| Shape::Button { label: label.into(), fill, fg, held })
}

/// `ask` for spans the caller draws later at `at` (a tool button inside a line of text):
/// the cells they make there, so `place` finds them (and leaves them where they went
/// elsewhere or were drawn over).
pub(crate) fn ask_spans(at: Rect, shape: Shape, spans: &[Span<'_>], under: Vec<Color>) {
    if cell().is_none() || at.is_empty() {
        return;
    }
    let mut b = Buffer::empty(at);
    Line::from(spans.to_vec()).render(at, &mut b);
    ASKS.with_borrow_mut(|a| a.push(Ask { at, shape, cells: b.content, under, ticks: Vec::new() }));
}

/// Whether `c` can go out as a picture: the icon font has it (fc-match finds some font
/// anywhere, one without the icons where no Nerd Font is installed, as on CI).
pub(crate) fn has_icon(c: char) -> bool {
    icon_font().is_some_and(|font| font.lookup_glyph_index(c) != 0)
}

/// `glyph` (a Nerd Font icon the kit drew in `at`) again in pixels, `size` of `at`'s
/// height: bigger than the font draws it. Other icon sets, and a font without it: text.
pub(crate) fn icon(f: &mut Frame, at: Rect, glyph: &str, color: Color, size: f32) {
    let mut cs = glyph.chars();
    let (Some(c), None) = (cs.next(), cs.next()) else { return };
    if cell().is_none() || !crate::theme::nerd() || !has_icon(c) {
        return;
    }
    let at = at.intersection(f.area());
    let under = at.positions().map(|p| f.buffer_mut()[p].bg).collect();
    ask(f, at, Shape::Icon { glyph: c, color, size }, under);
}

/// `r` (a filled box: a field, a selected row) with rounded corners where pictures show:
/// each corner cell still blank (padding) takes the corner, in its own background, `under`
/// round it. A focus mark there (`▎`) becomes the corner's line in its colour.
pub(crate) fn round_box(f: &mut Frame, r: Rect, under: Color) {
    let r = r.intersection(f.area());
    if cell().is_none() || r.width < 2 {
        return;
    }
    let (x1, y1) = (r.right() - 1, r.bottom() - 1);
    let mut corners = vec![(r.x, r.y), (x1, r.y), (r.x, y1), (x1, y1)];
    corners.sort_unstable();
    corners.dedup();
    for (x, y) in corners {
        let c = f.buffer_mut()[(x, y)].clone();
        let line = match c.symbol() {
            " " => c.bg,
            "▎" | "▏" => c.fg,
            _ => continue,
        };
        if !matches!((c.bg, line), (Color::Rgb(..), Color::Rgb(..))) {
            continue;
        }
        let sides = u8::from(x == r.x) | u8::from(y == r.y) << 1 | u8::from(x == x1) << 2 | u8::from(y == y1) << 3;
        ask(f, Rect::new(x, y, 1, 1), Shape::Frame { sides, line, fill: c.bg, tee: false }, vec![under]);
    }
}

/// The frame's caps and bars as the kit's text draws them, found in its cells: a cap's
/// glyph (a button's, a badge's: `kit::CAP_L`, `CAP_R`) and a bar of `█` then `░` 10
/// (progress), 20 (a part's size) or 24 cells long (a memory region: green, then amber
/// past 75%, red past 90%).
// ponytail: found by their text, not told by the kit (badges are spans placed later);
// a file showing exactly such a run gets a bar too.
fn found(f: &mut Frame) -> Vec<Ask> {
    let buf = f.buffer_mut();
    let area = buf.area;
    let rgb = |c: Color| matches!(c, Color::Rgb(..));
    let mut out = Vec::new();
    for y in area.top()..area.bottom() {
        let mut x = area.left();
        while x < area.right() {
            let c = &buf[(x, y)];
            let right = c.symbol() == super::kit::CAP_R;
            if (right || c.symbol() == super::kit::CAP_L) && rgb(c.fg) && rgb(c.bg) {
                out.push(Ask { at: Rect::new(x, y, 1, 1), shape: Shape::Cap { right, fill: c.fg, under: c.bg }, cells: vec![c.clone()], under: vec![c.bg], ticks: Vec::new() });
                x += 1;
                continue;
            }
            let run = (x..area.right()).take_while(|&k| matches!(buf[(k, y)].symbol(), "█" | "░")).count() as u16;
            if run == 0 {
                x += 1;
                continue;
            }
            let filled = (x..x + run).take_while(|&k| buf[(k, y)].symbol() == "█").count() as u16;
            let ordered = (x + filled..x + run).all(|k| buf[(k, y)].symbol() == "░");
            if ordered && matches!(run, 10 | 20 | 24) {
                let share = f64::from(filled) / f64::from(run);
                let fill = match run {
                    24 if share > 0.9 => crate::theme::P.error_fg,
                    24 if share > 0.75 => crate::theme::P.git_modified,
                    24 => crate::theme::P.git_added,
                    _ => crate::theme::P.button_bg,
                };
                let Color::Rgb(r, g, b) = super::kit::lit_fg() else { unreachable!() };
                let at = Rect::new(x, y, run, 1);
                let cells: Vec<Cell> = at.positions().map(|p| buf[p].clone()).collect();
                let under = cells.iter().map(|c| c.bg).collect();
                out.push(Ask { at, shape: Shape::Bar { cells: run, filled, fill, track: Rgba(r, g, b, 36) }, cells, under, ticks: Vec::new() });
            }
            x += run;
        }
    }
    frames(buf, &mut out);
    out
}

/// The popups' frames (`kit::popup_block`'s rounded borders): each cell of a whole box
/// (its four corners found) in pixels, the line at the box's outer edge, the corners clear
/// outside so what is next to the popup shows there. Titles in a border stay text.
fn frames(buf: &ratatui::buffer::Buffer, out: &mut Vec<Ask>) {
    let area = buf.area;
    let tints = TINTS.with_borrow(Clone::clone);
    for y0 in area.top()..area.bottom() {
        for x0 in area.left()..area.right() {
            // The usual border colour, or the one this popup asked for (`tint`).
            let line = tints.iter().find(|t| (t.0, t.1) == (x0, y0)).map_or(crate::theme::P.widget_border, |t| t.2);
            let is = |x: u16, y: u16, s: &str| buf[(x, y)].symbol() == s && buf[(x, y)].fg == line && matches!(buf[(x, y)].bg, Color::Rgb(..));
            if !is(x0, y0, "╭") {
                continue;
            }
            let Some(x1) = (x0 + 1..area.right()).find(|&x| is(x, y0, "╮")) else { continue };
            let Some(y1) = (y0 + 1..area.bottom()).find(|&y| is(x0, y, "╰")) else { continue };
            if !is(x1, y1, "╯") {
                continue;
            }
            // Inside: the frame's own background (a popup's border is drawn on it).
            let fill = buf[(x0, y0)].bg;
            let beside = |x: Option<u16>, y: u16| x.filter(|x| area.left() <= *x && *x < area.right()).map_or(fill, |x| buf[(x, y)].bg);
            let mut put = |x: u16, y: u16, sides: u8, under: Color| {
                let c = buf[(x, y)].clone();
                let tee = !matches!(c.symbol(), "─" | "│" | "╭" | "╮" | "╰" | "╯");
                out.push(Ask { at: Rect::new(x, y, 1, 1), shape: Shape::Frame { sides, line, fill, tee }, cells: vec![c], under: vec![under], ticks: Vec::new() });
            };
            put(x0, y0, 3, beside(x0.checked_sub(1), y0));
            put(x1, y0, 6, beside(x1.checked_add(1), y0));
            put(x0, y1, 9, beside(x0.checked_sub(1), y1));
            put(x1, y1, 12, beside(x1.checked_add(1), y1));
            for x in x0 + 1..x1 {
                for (y, sides, tee) in [(y0, 2, "┬"), (y1, 8, "┴")] {
                    if is(x, y, "─") || is(x, y, tee) {
                        put(x, y, sides, fill);
                    }
                }
            }
            for y in y0 + 1..y1 {
                for (x, sides, tee) in [(x0, 1, "├"), (x1, 4, "┤")] {
                    if is(x, y, "│") || is(x, y, tee) {
                        put(x, y, sides, fill);
                    }
                }
            }
        }
    }
}

/// The frame drawn: each shape asked for over its cells, where they are still the kit's;
/// then the caps and bars its text has (`found`).
pub(crate) fn place(app: &mut App, f: &mut Frame) {
    let mut asks = ASKS.take();
    let Some((cw, ch)) = cell() else { return };
    asks.extend(found(f));
    for a in asks {
        let buf = f.buffer_mut();
        // (Spans' cells, `ask_spans`, are not cut to the frame.)
        if a.at.intersection(buf.area) != a.at || !a.at.positions().zip(&a.cells).all(|(p, c)| buf[p] == *c) {
            continue;
        }
        let (w, h) = (u32::from(a.at.width) * u32::from(cw), u32::from(a.at.height) * u32::from(ch));
        let make = || paint(a.shape.clone(), w, h, (cw, ch));
        let id_seq = match a.shape {
            // A slider moves with every scroll: one picture a scrollbar, swapped.
            // (by its track: two lists can share a column).
            Shape::Slider { top, .. } => {
                let slot = format!("slider:{}:{top}", a.at.x);
                let under = a.under.clone();
                let mut img = make();
                draw_ticks(&mut img, &a.ticks);
                #[cfg(test)]
                SHOTS.with_borrow_mut(|s| s.as_mut().map(|v| v.push((a.at, img.clone()))));
                crate::media::show_pixels(app, f, &slot, a.at, &img, &|y| under.get(usize::from(y)).copied().unwrap_or(Color::Reset));
                continue;
            }
            _ => {
                #[cfg(test)]
                SHOTS.with_borrow_mut(|s| s.as_mut().map(|v| v.push((a.at, make()))));
                let mut hk = std::collections::hash_map::DefaultHasher::new();
                std::hash::Hash::hash(&(format!("{:?}", a.shape), a.at.width, a.at.height, cw, ch), &mut hk);
                crate::media::kept(app, std::hash::Hasher::finish(&hk), (a.at.width, a.at.height), |_| Some(make()))
            }
        };
        let Some((id, seq)) = id_seq else { continue };
        let buf = f.buffer_mut();
        for (i, p) in a.at.positions().enumerate() {
            let (sym, fg) = crate::ui::graphics::placeholder(id, p.y - a.at.y, p.x - a.at.x);
            let sym = if i == 0 { format!("{seq}{sym}") } else { sym };
            buf[p].set_symbol(&sym).set_fg(fg).set_bg(a.under.get(i).copied().unwrap_or(Color::Reset));
        }
        crate::ui::graphics::mark_drawn(a.at);
    }
}

/// `shape` in a `w`×`h` picture of cells `cell` pixels, anti-aliased, clear around it.
pub(crate) fn paint(shape: Shape, w: u32, h: u32, (cw, ch): (u16, u16)) -> RgbaImage {
    if let Shape::Icon { glyph, color, size } = shape {
        return icon_image(icon_font(), glyph, color, w, h, size);
    }
    let cell = (cw, ch);
    let bm = if matches!(shape, Shape::Button { .. }) { button_margin(cell) } else { 0.0 };
    let (cw, ch) = (f32::from(cw), f32::from(ch));
    let mut img = RgbaImage::new(w, h);
    let rgb = |c: Color| match c {
        Color::Rgb(r, g, b) => [r, g, b, 255],
        _ => [128, 128, 128, 255],
    };
    // How much of the pixel at (x, y) a rounded box covers: the box from (x0, y0) to (x1,
    // y1), its corners `r` round.
    let rbox = |x: f32, y: f32, (x0, y0, x1, y1): (f32, f32, f32, f32), r: f32| {
        let (qx, qy) = ((x0 + r - x).max(x - (x1 - r)).max(0.0), (y0 + r - y).max(y - (y1 - r)).max(0.0));
        let outside = (qx * qx + qy * qy).sqrt() - r;
        let edge = (x0 - x).max(x - x1).max(y0 - y).max(y - y1);
        (0.5 - outside.max(edge)).clamp(0.0, 1.0)
    };
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let (color, a) = match shape {
                Shape::Cap { right, fill, .. } => {
                    // The button's box goes on past the cell: only its rounded end shows.
                    let r = (ch * 0.36).min(cw);
                    let b = if right { (-cw, 0.0, w as f32, h as f32) } else { (0.0, 0.0, w as f32 + cw, h as f32) };
                    (rgb(fill), rbox(fx, fy, b, r))
                }
                Shape::Bar { cells, filled, fill, track } => {
                    // A rounded bar across the cells' middle; its full part over the track.
                    let th = (ch * 0.42).round();
                    let (y0, x1) = (((h as f32 - th) / 2.0).round(), w as f32 - 1.0);
                    let edge = (1.0, y0, x1, y0 + th);
                    let full = (1.0, y0, 1.0 + (x1 - 1.0) * f32::from(filled) / f32::from(cells.max(1)), y0 + th);
                    let on = if filled > 0 { rbox(fx, fy, full, th / 2.0) } else { 0.0 };
                    if on > 0.0 {
                        (rgb(fill), on.max(rbox(fx, fy, edge, th / 2.0) * f32::from(track.3) / 255.0))
                    } else {
                        ([track.0, track.1, track.2, 255], rbox(fx, fy, edge, th / 2.0) * f32::from(track.3) / 255.0)
                    }
                }
                Shape::Slider { start, len, color, .. } => {
                    let inset = (cw * 0.15).max(1.0);
                    let r = (cw / 2.0 - inset).max(1.0);
                    ([color.0, color.1, color.2, 255], rbox(fx, fy, (inset, start, w as f32 - inset, start + len), r) * f32::from(color.3) / 255.0)
                }
                Shape::Range { pos, fill, rest, knob } => {
                    let (th, yc) = ((ch * 0.16).max(2.0), h as f32 / 2.0);
                    let kx = (f32::from(pos) + 0.5) * cw;
                    let track = rbox(fx, fy, (cw * 0.3, yc - th / 2.0, w as f32 - cw * 0.3, yc + th / 2.0), th / 2.0);
                    let k = (ch * 0.26 + 0.5 - ((fx - kx).powi(2) + (fy - yc).powi(2)).sqrt()).clamp(0.0, 1.0);
                    if k > 0.0 {
                        let (a, b) = (rgb(knob), rgb(if fx < kx { fill } else { rest }));
                        let mix = |i: usize| (f32::from(a[i]) * k + f32::from(b[i]) * track * (1.0 - k)).round() as u8;
                        let alpha = k + track * (1.0 - k);
                        let unmix = |i: usize| (f32::from(mix(i)) / alpha.max(1e-6)).round().min(255.0) as u8;
                        ([unmix(0), unmix(1), unmix(2), 255], alpha)
                    } else {
                        (rgb(if fx < kx { fill } else { rest }), track)
                    }
                }
                Shape::Check { on, fill, mark, round, .. } => {
                    let s = (w as f32).min(h as f32) * 0.78;
                    let (x0, y0) = ((w as f32 - s) / 2.0, (h as f32 - s) / 2.0);
                    let b = rbox(fx, fy, (x0, y0, x0 + s, y0 + s), if round { s / 2.0 } else { s * 0.22 });
                    // An empty radio button: its ring in `mark`.
                    if round && !on {
                        let inner = rbox(fx, fy, (x0 + 1.0, y0 + 1.0, x0 + s - 1.0, y0 + s - 1.0), s / 2.0 - 1.0);
                        let (m, f) = (rgb(mark), rgb(fill));
                        let mix = |i: usize| ((f32::from(m[i]) * (b - inner) + f32::from(f[i]) * inner) / b.max(1e-6)).round() as u8;
                        img.put_pixel(x, y, image::Rgba([mix(0), mix(1), mix(2), (b * 255.0).round() as u8]));
                        continue;
                    }
                    // The tick: two strokes, from the left middle down, then up to the right.
                    let t = s * 0.11;
                    let pts = [(x0 + s * 0.24, y0 + s * 0.52), (x0 + s * 0.43, y0 + s * 0.7), (x0 + s * 0.77, y0 + s * 0.31)];
                    let tick = match (on, round) {
                        (false, _) => 0.0,
                        // A radio button's dot.
                        (true, true) => (s * 0.2 + 0.5 - ((fx - x0 - s / 2.0).powi(2) + (fy - y0 - s / 2.0).powi(2)).sqrt()).clamp(0.0, 1.0),
                        (true, false) => pts.windows(2).map(|p| (t - dist(fx, fy, p[0], p[1])).clamp(0.0, 1.0)).fold(0.0, f32::max),
                    };
                    if tick > 0.0 && b > 0.0 {
                        let (m, f) = (rgb(mark), rgb(fill));
                        let mix = |i: usize| (f32::from(m[i]) * tick + f32::from(f[i]) * (1.0 - tick)).round() as u8;
                        ([mix(0), mix(1), mix(2), 255], b)
                    } else {
                        (rgb(fill), b)
                    }
                }
                Shape::Frame { sides, line, fill, tee } => {
                    // The popup's box runs on past this cell where it has no edge.
                    let (big, wf, hf) = (1e4, w as f32, h as f32);
                    let b = (
                        if sides & 1 != 0 { 0.0 } else { -big },
                        if sides & 2 != 0 { 0.0 } else { -big },
                        if sides & 4 != 0 { wf } else { wf + big },
                        if sides & 8 != 0 { hf } else { hf + big },
                    );
                    let r = (cw * 0.7).min(ch * 0.5);
                    let t = (ch / 20.0).round().max(1.0);
                    let outer = rbox(fx, fy, b, r);
                    let mut inner = rbox(fx, fy, (b.0 + t, b.1 + t, b.2 - t, b.3 - t), (r - t).max(0.0));
                    if tee {
                        // The inner line from the edge on, through the cell's middle.
                        let across = if sides & 5 != 0 { (fy - hf / 2.0).abs() } else { (fx - wf / 2.0).abs() };
                        inner = inner.min((across + 0.5 - t / 2.0).clamp(0.0, 1.0));
                    }
                    let (l, f) = (rgb(line), rgb(fill));
                    let mix = |i: usize| ((f32::from(l[i]) * (outer - inner) + f32::from(f[i]) * inner) / outer.max(1e-6)).round() as u8;
                    ([mix(0), mix(1), mix(2), 255], outer)
                }
                Shape::Button { fill, held, .. } => {
                    // Room above and below (`margin`); held, the body a pixel lower.
                    let (m, dy) = (bm, f32::from(u8::from(held)));
                    let r = ((h as f32 - 2.0 * m) * 0.36).min(cw);
                    (rgb(fill), rbox(fx, fy, (0.0, m + dy, w as f32, h as f32 - m + dy), r))
                }
                Shape::Icon { .. } => unreachable!("drawn by icon_image"),
            };
            if a > 0.0 {
                img.put_pixel(x, y, image::Rgba([color[0], color[1], color[2], (a * 255.0).round() as u8]));
            }
        }
    }
    if let (Shape::Button { label, fg, held, .. }, Some(face)) = (&shape, text_face()) {
        draw_label(&mut img, face, label, *fg, *held, cell);
    }
    img
}

/// `label` in `face` at the terminal's text size (`text_px`) over `img` (a button's body) in
/// `fg`, set as the terminal sets text: a character a cell (two a wide one), each centred in
/// its cells; the whole centred to the pixel, on the terminal's baseline (its line's middle
/// on the picture's); `held`, a pixel lower.
fn draw_label(img: &mut RgbaImage, face: &Face, label: &str, fg: Color, held: bool, cell: (u16, u16)) {
    let (font, px, cw) = (&face.0, text_px(face, cell), f32::from(cell.0));
    let Some(lm) = font.horizontal_line_metrics(px) else { return };
    let Rgba(r, g, b, _) = opaque(fg);
    let (w, h) = (img.width(), img.height());
    let mut pen = ((w as f32 - cw * label.width() as f32) / 2.0).round();
    let base = ((h as f32 - (lm.ascent - lm.descent)) / 2.0 + lm.ascent).round() as i64 + i64::from(held);
    for c in label.chars() {
        let room = cw * c.width().unwrap_or(0) as f32;
        let (m, cover) = font.rasterize(c, px);
        let (x0, y0) = ((pen + (room - m.advance_width) / 2.0).round() as i64 + i64::from(m.xmin), base - i64::from(m.ymin) - m.height as i64);
        for (i, &a) in cover.iter().enumerate().filter(|(_, a)| **a > 0) {
            let (x, y) = (x0 + (i % m.width) as i64, y0 + (i / m.width) as i64);
            if !(0..i64::from(w)).contains(&x) || !(0..i64::from(h)).contains(&y) {
                continue;
            }
            // Over the body (a descender past it, over the clear margin: still read whole).
            let d = img.get_pixel(x as u32, y as u32).0;
            let (k, da) = (f32::from(a) / 255.0, f32::from(d[3]) / 255.0);
            let oa = k + da * (1.0 - k);
            let mix = |s: u8, d: u8| ((f32::from(s) * k + f32::from(d) * da * (1.0 - k)) / oa.max(1e-6)).round() as u8;
            img.put_pixel(x as u32, y as u32, image::Rgba([mix(r, d[0]), mix(g, d[1]), mix(b, d[2]), (oa * 255.0).round() as u8]));
        }
        pen += room;
    }
}

/// `glyph` in `font` (`icon_font`) in `color`, as big as fits `size` × `h` high (and `w`
/// wide), centred.
fn icon_image(font: Option<&fontdue::Font>, glyph: char, color: Color, w: u32, h: u32, size: f32) -> RgbaImage {
    let mut img = RgbaImage::new(w, h);
    let Some(font) = font else { return img };
    let Color::Rgb(r, g, b) = color else { return img };
    let m = font.metrics(glyph, 100.0);
    let (bw, bh) = ((w as f32 * 0.95).min(size * h as f32), size * h as f32);
    let px = 100.0 * (bw / m.width.max(1) as f32).min(bh / m.height.max(1) as f32);
    let (m, cover) = font.rasterize(glyph, px);
    let (x0, y0) = ((i64::from(w) - m.width as i64) / 2, (i64::from(h) - m.height as i64) / 2);
    for (i, &a) in cover.iter().enumerate().filter(|(_, a)| **a > 0) {
        let (x, y) = (x0 + (i % m.width) as i64, y0 + (i / m.width) as i64);
        if (0..i64::from(w)).contains(&x) && (0..i64::from(h)).contains(&y) {
            img.put_pixel(x as u32, y as u32, image::Rgba([r, g, b, a]));
        }
    }
    img
}

/// The marks over `img` (a scrollbar's), each over what is under it.
fn draw_ticks(img: &mut RgbaImage, ticks: &[Tick]) {
    let (w, h) = (img.width(), img.height());
    for t in ticks {
        let (x0, x1) = match t.lane {
            0 => (0, w * 2 / 5),
            1 => (w - w * 2 / 5, w),
            _ => (0, w),
        };
        let y0 = (t.y.round().max(0.0) as u32).min(h.saturating_sub(1));
        let y1 = ((t.y + t.h).round() as u32).clamp(y0 + 1, h);
        let a = f32::from(t.color.3) / 255.0;
        for y in y0..y1 {
            for x in x0..x1 {
                let d = img.get_pixel(x, y).0;
                let da = f32::from(d[3]) / 255.0;
                let oa = a + da * (1.0 - a);
                let mix = |s: u8, d: u8| ((f32::from(s) * a + f32::from(d) * da * (1.0 - a)) / oa.max(1e-6)).round() as u8;
                img.put_pixel(x, y, image::Rgba([mix(t.color.0, d[0]), mix(t.color.1, d[1]), mix(t.color.2, d[2]), (oa * 255.0).round() as u8]));
            }
        }
    }
}

/// From (`x`, `y`) to the segment `a`–`b`.
fn dist(x: f32, y: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let u = (((x - a.0) * dx + (y - a.1) * dy) / (dx * dx + dy * dy).max(1e-6)).clamp(0.0, 1.0);
    ((x - a.0 - u * dx).powi(2) + (y - a.1 - u * dy).powi(2)).sqrt()
}

#[cfg(test)]
#[path = "pixels_tests.rs"]
mod tests;
