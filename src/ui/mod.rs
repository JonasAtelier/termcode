//! Drawing, VS Code layout: title bar, activity bar, resizable sidebar, editor
//! groups (tabs, text or side-by-side diff, find widget), status bar, popups.
//! Every clickable area is recorded in `app.ui` from the rect actually drawn,
//! so mouse targets stay exact in both densities.

use decor::{Guides, Hunk, Mark, Paint, Rainbow, ScrollGeo};
use minimap::Mini;
use crate::diff::Kind;
use crate::editor::{self, Buffer, Shows, View};
use crate::git::Section;
use crate::theme::file_icons::{file_icon, folder_icon};
use crate::settings::Spacing;
use crate::panel::{
    base, App, DiffDoc, DiffId, Doc, Drag, Find, FindBtn, Focus, GroupHit, SearchRow, Hits, MiniHit, PeekBtn, ScmAct, ScrollHit,
    ScrollTarget, Side, ScmRow, Zone, COMMANDS,
};
use crate::ui::blocks::BlockStyle;
use crate::theme::{git_color, icons, Rgba, P};
use ratatui::prelude::*;
use ratatui::widgets::{Block, BorderType, Clear, Padding, Paragraph};
use syntect::highlighting::{FontStyle, Style as SStyle};
use unicode_width::UnicodeWidthStr;

#[cfg(test)]
mod visual_tests {
    use ratatui::layout::Rect;

    #[test]
    fn control_characters_go_but_a_pictures_escapes_stay() {
        let mut b = ratatui::buffer::Buffer::empty(Rect::new(0, 0, 6, 2));
        b[(1, 0)].set_symbol("\t");
        b[(2, 0)].set_symbol("\x1b[31m");
        b[(4, 1)].set_symbol("\x1b_Gq=2;\x1b\\");
        super::scrub(&mut b, &[Rect::new(3, 1, 3, 1)]);
        assert_eq!((b[(1, 0)].symbol(), b[(2, 0)].symbol()), (" ", " "));
        assert_eq!(b[(4, 1)].symbol(), "\x1b_Gq=2;\x1b\\", "a picture's cell is left as it is");
    }

    #[test]
    fn word_span_is_bounded_and_utf8_safe() {
        let (old, new) = super::diff_word_spans("same old 中 end", "same new 文 end");
        assert_eq!(old, Some(5..12));
        assert_eq!(new, Some(5..12));
        assert!(super::diff_word_spans(&"x".repeat(2049), "new").0.is_none());
        assert!(super::diff_word_spans("same", "same").1.is_none());
    }
}

pub(crate) mod blocks;
pub(crate) mod decor;
mod diffs;
pub(crate) mod graphics;
pub(crate) mod kit;
pub(crate) mod minimap;
pub(crate) mod panels;
pub(crate) mod pixels;
mod popups;
mod sidebar;
mod text;

pub(crate) use kit::{section_head, popup_block, sash, scrollbar, slider_color, paint_slider, pill, round_ends, badge, select_all, input_marked};
pub(crate) use diffs::*;
use panels::*;
pub(crate) use popups::centered;
use popups::*;
use sidebar::*;
pub(crate) use sidebar::{list_side, match_spans, rename_field, scm_row, sticky_rows};
use text::*;

/// `workbench.density` plus `termcode.spacing`: comfortable (default) frames
/// popups and pads the gutter; compact is the original tight layout.
#[derive(Clone, Copy)]
struct Lay {
    comfy: bool,
    s: Spacing,
    /// Inner horizontal padding of sidebar rows and inputs.
    pad: u16,
}

fn lay(app: &App) -> Lay {
    let s = app.settings.spacing;
    Lay { comfy: !app.settings.compact, s, pad: s.sidebar_padding }
}

/// Truncate to `w` display cells with an ellipsis (none in 0 cells; no blank before it).
pub(crate) fn fit(s: &str, w: usize) -> String {
    if s.width() <= w {
        return s.to_string();
    }
    if w == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 0;
    for c in s.chars() {
        let cw = unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
        if used + cw + 1 > w {
            break;
        }
        out.push(c);
        used += cw;
    }
    out.truncate(out.trim_end().len());
    out.push('…');
    out
}

/// A row's text in `room` cells: `main` cut with one "…", then `extra` (the dim author or
/// folder, with its leading blank) only while `main` is whole and a few cells of it fit.
/// Never "name… …" or "subject……".
pub(crate) fn fit_pair(main: &str, extra: &str, room: usize) -> (String, String) {
    let m = fit(main, room);
    let left = room.saturating_sub(m.width());
    let x = if m == main && left >= 4 { fit(extra, left) } else { String::new() };
    (m, x)
}

/// Cells a row's text keeps in `w` left of its right-aligned `meta` (time, badges, +N):
/// two blank cells between them at least. The meta's own leading blanks count, a
/// badge's padding (it has a background) does not.
pub(crate) fn room_before(meta: &[Span], w: usize) -> usize {
    let mut blank = 0;
    for s in meta {
        let t = s.content.as_ref();
        let lead = if s.style.bg.is_some() { 0 } else { t.len() - t.trim_start().len() };
        blank += lead;
        if lead < t.len() {
            break;
        }
    }
    let gap = if meta.is_empty() { 0 } else { 2usize.saturating_sub(blank) };
    w.saturating_sub(width(meta) as usize + gap)
}

pub(crate) fn fill(f: &mut Frame, r: Rect, bg: Color) {
    f.buffer_mut().set_style(r, Style::new().bg(bg));
}

/// Draw `spans` left-aligned in a one-row rect over `bg`.
pub(crate) fn row(f: &mut Frame, r: Rect, bg: Color, spans: Vec<Span<'static>>) {
    fill(f, r, bg);
    f.render_widget(Line::from(spans), r);
}

pub(crate) fn width(spans: &[Span]) -> u16 {
    spans.iter().map(|s| s.width() as u16).sum()
}

/// Keep the end of `s` in `w` cells: "…/net/sample.c".
pub fn fit_left(s: &str, w: usize) -> String {
    if s.width() <= w {
        return s.to_string();
    }
    let keep: String = s
        .chars()
        .rev()
        .scan(0, |n, c| {
            *n += unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
            (*n < w).then_some(c)
        })
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("…{keep}")
}


/// `n` spaces: the blank cells after an icon, inside a button, at an edge.
pub(crate) fn spaces(n: u16) -> String {
    " ".repeat(n as usize)
}

pub(crate) fn inset(r: Rect, pad: u16) -> Rect {
    Rect::new(r.x + pad, r.y, r.width.saturating_sub(2 * pad), r.height)
}



/// VS Code language id for a syntect syntax name (indent-rainbow's language lists).
pub fn lang_id(name: &str) -> String {
    match name {
        "Plain Text" => "plaintext",
        "C++" => "cpp",
        "C#" => "csharp",
        "Objective-C" => "objective-c",
        "Objective-C++" => "objective-cpp",
        "Markdown" | "MultiMarkdown" => "markdown",
        "Bourne Again Shell (bash)" | "Shell-Unix-Generic" => "shellscript",
        "Git Commit" => "git-commit",
        "JavaScript" | "JavaScript (Babel)" => "javascript",
        n => return n.to_lowercase().replace(' ', ""),
    }
    .into()
}

/// Where a pane's edge `r` (a column, or a row when `row`) can be taken: with cards also
/// the other card's border before it (two borders meet there).
pub(crate) fn grab(app: &App, r: Rect, row: bool) -> Rect {
    if app.settings.blocks != BlockStyle::Cards || r.is_empty() {
        return r;
    }
    if row { Rect::new(r.x, r.y.saturating_sub(1), r.width, r.height + u16::from(r.y > 0)) } else { Rect::new(r.x.saturating_sub(1), r.y, r.width + u16::from(r.x > 0), r.height) }
}

thread_local! {
    /// Where the terminal cursor goes this frame: the last layer drawn with a caret.
    static CARET: std::cell::Cell<Option<Position>> = const { std::cell::Cell::new(None) };
}

/// The terminal cursor at `p` (a field being typed in), unless a layer drawn later covers
/// it (`cover`).
pub(crate) fn caret(p: impl Into<Position>) {
    CARET.set(Some(p.into()));
}

/// A layer over everything drawn so far (a dialog): no caret behind it shows through.
pub(crate) fn cover() {
    CARET.set(None);
}

pub fn draw(app: &mut App, f: &mut Frame) {
    CARET.set(None);
    kit::begin(app);
    pixels::begin(crate::media::pixel_cell(app));
    app.exts.begin();
    draw_frame(app, f);
    crate::ext::overlay(app, f);
    if app.prefix_armed {
        prefix_hint(app, f);
    }
    if let Some(p) = CARET.take() {
        f.set_cursor_position(p);
    }
    pixels::place(app, f);
    crate::media::flush(app, f);
    app.ui.btns = kit::end();
    scrub(f.buffer_mut(), &crate::ui::graphics::take_drawn());
    // A terminal without 24-bit colour gets the nearest it has (`colors`).
    crate::theme::depth::fit(f.buffer_mut());
}

/// Text from outside (commit messages, titles, file names) never reaches the terminal with
/// a control character in it: a tab would move its cursor, an escape would be a command to
/// it. Cells in `pictures` are escape sequences on purpose (a graphics protocol's) and stay.
pub(crate) fn scrub(buf: &mut ratatui::buffer::Buffer, pictures: &[Rect]) {
    let (area, width) = (buf.area, buf.area.width.max(1) as usize);
    for (i, cell) in buf.content.iter_mut().enumerate() {
        if cell.symbol().chars().any(char::is_control) {
            let p = Position::new(area.x + (i % width) as u16, area.y + (i / width) as u16);
            if !pictures.iter().any(|r| r.contains(p)) {
                cell.set_symbol(" ");
            } else {
                // A picture's escape is one cell on screen, whatever its text's width:
                // otherwise the diff skips that many cells after it.
                cell.diff_option = ratatui::buffer::CellDiffOption::ForcedWidth(std::num::NonZeroU16::MIN);
            }
        }
    }
}

fn draw_frame(app: &mut App, f: &mut Frame) {
    app.ui = Hits::default();
    // A moving picture on screen asks again for its next frame.
    app.anim_due = None;
    app.gitui.hits = Default::default();
    app.gh.hits = Default::default();
    app.prog.clear_hits();
    app.media.clear_hits();
    let lay = lay(app);
    let area = f.area();
    f.render_widget(Block::new().style(Style::new().bg(P.editor_bg).fg(P.editor_fg)), area);
    if area.height < 5 || area.width < 30 {
        crate::settings::dialog::draw(app, f);
        return;
    }
    // This frame's share of first-time highlighting (a far jump catches up over frames).
    let _hl = editor::FrameBudget::start();
    let title = Rect::new(area.x, area.y, area.width, 1);
    let status = Rect::new(area.x, area.bottom() - 1, area.width, 1);
    let body = Rect::new(area.x, area.y + 1, area.width, area.height - 2);
    title_bar(app, f, title, lay);
    status_bar(app, f, status, lay);
    // Cards touch at their borders beside the sidebar. Lines reserve a shared line;
    // none keeps only the sidebar's divider. Each card draws inside its own frame.
    let st = app.settings.blocks;
    crate::ui::blocks::begin();
    // The spacing widths are the content's; a card adds its frame.
    let fr = crate::ui::blocks::frame(st);
    let aw = (lay.s.activity_width + fr).min(body.width / 4);
    let act = Rect::new(body.x, body.y, aw, body.height);
    let inner = crate::ui::blocks::card(st, f, act, P.activity_bg, app.activity_lit);
    activity_bar(app, f, inner);
    let mut x = act.right();
    if st == BlockStyle::Lines {
        crate::ui::blocks::vline(x, body.y, body.bottom() - 1);
        x += 1;
    }
    if app.side_visible {
        let max = body.width.saturating_sub(x - body.x + 1 + 20).max(12);
        let w = app.side_w.map_or(lay.s.sidebar_width + fr, |w| w + if app.side_w_legacy { fr } else { 0 }).clamp(12, max);
        app.ui.sidebar = Rect::new(x, body.y, w, body.height);
        sidebar(app, f, app.ui.sidebar, lay);
        x += w;
        // The line between, or with cards the editor's left border: the resize handle (the
        // side bar's border beside it too: `grab`).
        let d = Rect::new(x, body.y, 1, body.height);
        app.ui.divider = d;
        match st {
            BlockStyle::None => {
                let lines: Vec<Line> = (0..d.height).map(|_| Line::raw("│")).collect();
                f.render_widget(Paragraph::new(lines).style(Style::new().fg(P.group_border).bg(P.sidebar_bg)), d);
            }
            BlockStyle::Lines => crate::ui::blocks::vline(x, body.y, body.bottom() - 1),
            BlockStyle::Cards => {}
        }
        x += u16::from(st != BlockStyle::Cards);
    }
    let mut ed = Rect::new(x, body.y, body.right().saturating_sub(x), body.height);
    // The Outline right of the editors (and the terminal), its width dragged; the editors
    // keep 30 columns. Drawn after them: a restored tab's document is read as it shows.
    let mut outline = None;
    // (A repository page has its own outline beside its tree.)
    // An extension's right panel takes the Outline's place in its view.
    if (app.outline_open || crate::ext::right_here(app)) && ed.width >= 50 && !crate::ext::page(app) {
        let w = app.outline_w.unwrap_or(30).clamp(16, ed.width - 30);
        ed.width -= w;
        outline = Some(Rect::new(ed.right(), ed.y, w, ed.height));
    }
    // The terminal panel under the editor groups, their width; its height dragged, the
    // groups keeping at least a tab bar and a few lines.
    let panel_here = crate::ext::terminal_here(app);
    // An extension's bottom panel takes the terminal's place in its view.
    let ext_bottom = crate::ext::bottom_here(app);
    if ((app.term_open && panel_here) || ext_bottom) && ed.height >= 12 {
        let h = app.term_h.unwrap_or(ed.height / 3).clamp(5, ed.height - 7);
        ed.height -= h;
        let pr = Rect::new(ed.x, ed.bottom(), ed.width, h);
        // Its top border (and with cards the editors' bottom one above it: `grab`).
        app.ui.term_sash = Rect::new(pr.x, pr.y, pr.width, 1);
        if !(ext_bottom && crate::ext::draw_panel(app, f, pr, crate::ext::Slot::Bottom)) {
            terminal_panel(app, f, pr);
        }
    }
    app.ui.editor_area = ed;
    editor_area(app, f, ed, lay);
    if let Some(r) = outline {
        // Whichever panel it is, its left edge resizes it (with cards, the editors' right
        // border beside it too: `grab`).
        app.ui.right_panel = r;
        app.ui.outline_sash = Rect::new(r.x, r.y, 1, r.height);
        // A serial channel's tab: its settings there instead (the same button).
        // A driver's right panel there instead (a serial channel's settings, an extension's).
        if !crate::ext::right(app, f, r) {
            outline_panel(app, f, r);
        }
    }
    app.ui.drop_preview = Rect::default();
    if let Some((g, zone)) = app.drop {
        if let Some(gh) = app.ui.groups.get(g) {
            let a = gh.area;
            let r = match zone {
                Zone::Left => Rect::new(a.x, a.y, a.width / 2, a.height),
                Zone::Right => Rect::new(a.x + a.width / 2, a.y, a.width - a.width / 2, a.height),
                Zone::Up => Rect::new(a.x, a.y, a.width, a.height / 2),
                Zone::Down => Rect::new(a.x, a.y + a.height / 2, a.width, a.height - a.height / 2),
                Zone::Center => a,
                Zone::Tab(_) => Rect::default(), // the tab bar draws its insertion marker
            };
            fill(f, r, P.drop_bg);
            app.ui.drop_preview = r;
        }
    }
    crate::ui::blocks::finish(f);
    // The line between groups under the pointer (or dragged) lit, all along it.
    let line = match app.drag {
        Drag::Group { vertical, at, .. } => Some((vertical, at)),
        _ => app.hover.and_then(|p| app.ui.group_sashes.iter().find(|(r, ..)| r.contains(p))).map(|&(_, v, at)| (v, at)),
    };
    if let Some((v, at)) = line {
        for (r, ..) in app.ui.group_sashes.iter().filter(|(_, rv, ra)| *rv == v && (ra - at).abs() < 1e-9) {
            for p in r.positions() {
                f.buffer_mut()[p].set_fg(P.sash_hover);
            }
        }
    }
    explorer_overlay(app, f, area);
    crate::nav::goto::draw(app, f);
    crate::media::thumb::draw_editor(app, f);
    settings_notice(app, f, area);
    crate::scm::draw_popups(app, f, area);
    if app.quick.is_some() {
        quick(app, f, area, lay);
    }
    if app.prompt.is_some() {
        prompt(app, f, area, lay);
    }
    crate::settings::dialog::draw(app, f);
    crate::git::pager::draw(app, f);
}

fn title_bar(app: &mut App, f: &mut Frame, r: Rect, lay: Lay) {
    let active = app
        .groups
        .get(app.ag)
        .and_then(|g| g.tabs.get(g.active))
        .map(|t| app.tab_title(&t.key));
    // file — folder — app, a part equal to the one before it once (termcode's own repo).
    let mut parts: Vec<String> = active.into_iter().chain([app.repo.clone(), "termcode".into()]).collect();
    parts.dedup();
    let text = format!("{} {}", parts.join(" — "), env!("CARGO_PKG_VERSION"));
    let st = Style::new().fg(P.title_fg).bg(P.title_bg);
    fill(f, r, P.title_bg);
    let (tp, bp) = (lay.s.title_padding.div_ceil(2), lay.s.button_padding.div_ceil(2));
    // The same cross as an editor tab's close button, bold.
    let close = format!("{}{}{}Close{}", spaces(bp), icons().tab_close, spaces(lay.s.icon_gap.div_ceil(2)), spaces(bp));
    let w = close.width() as u16;
    let t = fit(&text, r.width.saturating_sub(2 * (w + tp) + 2) as usize);
    let x = r.x + (r.width.saturating_sub(t.width() as u16)) / 2;
    f.render_widget(Span::styled(t, st), Rect::new(x, r.y, r.right().saturating_sub(x), 1));
    app.ui.close = Rect::new(r.right().saturating_sub(w + tp), r.y, w, 1);
    let hot = app.hover.is_some_and(|p| app.ui.close.contains(p)) && !matches!(app.drag, Drag::Close);
    let tint = Rgba(255, 255, 255, 255);
    let bg = if hot { tint.alpha(0.12).over(P.status_err_bg) } else { P.status_err_bg };
    f.render_widget(Span::styled(close, Style::new().fg(P.status_err_fg).bg(bg).add_modifier(Modifier::BOLD)), app.ui.close);
}


/// A broken settings.json, as a notification above the status bar's right end (the
/// last good settings stay in use). Close hides it until the error changes.
fn settings_notice(app: &mut App, f: &mut Frame, area: Rect) {
    let Some(e) = app.settings_err.clone().filter(|e| app.settings_err_closed.as_ref() != Some(e)) else { return };
    let w = 60.min(area.width.saturating_sub(2));
    if w < 24 {
        return;
    }
    let body = ratatui::widgets::Paragraph::new(e.as_str()).wrap(ratatui::widgets::Wrap { trim: true });
    let lines = body.line_count(w - 4).min(4) as u16;
    let h = lines + 5;
    if area.height < h + 2 {
        return;
    }
    let r = Rect::new(area.right() - w - 1, area.bottom() - 1 - h, w, h);
    f.render_widget(Clear, r);
    let block = popup_block(P.widget_bg, P.widget_fg, (1, 0));
    let inner = block.inner(r);
    f.render_widget(block, r);
    let icon = icons().problem[2];
    f.render_widget(Line::from(vec![Span::styled(format!("{icon} "), Style::new().fg(P.error_fg)), Span::styled("settings.json has an error", Style::new().fg(P.widget_fg).bold())]), Rect::new(inner.x, inner.y, inner.width, 1));
    f.render_widget(body.style(Style::new().fg(P.widget_fg)), Rect::new(inner.x, inner.y + 1, inner.width, lines));
    app.ui.notice_close = kit::button_at(f, inner, (inner.x, inner.bottom() - 1), "Close", kit::Look::Secondary, P.widget_bg);
}

fn status_bar(app: &mut App, f: &mut Frame, r: Rect, lay: Lay) {
    let st = Style::new().fg(P.status_fg).bg(P.status_bg);
    fill(f, r, P.status_bg);
    let edge = spaces(lay.s.status_padding);
    let sep = spaces(lay.s.status_gap);
    // Branch, sync / Publish Branch or the running git op (clickable).
    let lx = crate::git::actions::status_left(app, f, r, lay.s.status_padding, lay.s.status_gap);
    let gap = lay.s.status_gap;
    let mut items = Vec::new();
    if let Some(Doc::Text(b)) = app.groups.get(app.ag).and_then(|g| g.tabs.get(g.active)).and_then(|t| app.docs.get(&t.key)) {
        let v = &app.groups[app.ag].tabs[app.groups[app.ag].active].view;
        let c = b.clamp(v.cursor);
        let col = editor::display_col(&b.lines[c.line], c.col) + 1;
        let mut s = format!("Ln {}, Col {col}", c.line + 1);
        if let Some(sel) = b.selected_text(v) {
            s.push_str(&format!(" ({} selected)", sel.chars().count()));
        }
        let indent = if b.indent == "\t" { format!("Tab Size: {}", editor::tab()) } else { format!("Spaces: {}", b.indent.len()) };
        let enc = if b.shows == Shows::Hex {
            "Hex".into()
        } else if b.shows == Shows::Elf {
            "ELF".into()
        } else if b.readonly.is_some() {
            format!("{}{}Read-only", icons().lock, spaces(lay.s.icon_gap))
        } else {
            "UTF-8".into()
        };
        let eol = if b.crlf { "CRLF" } else { "LF" };
        items = vec![s, indent, enc, eol.to_string(), b.syntax_name().to_string()];
        // A picture, a PDF's pages or a model: no lines, columns or indent to tell.
        if let Shows::Media(kind) = b.shows {
            let what = match kind {
                crate::media::Kind::Image => "Image",
                crate::media::Kind::Pdf => "PDF",
                crate::media::Kind::Stl => "STL",
            };
            items = vec![format!("{}{}Read-only", icons().lock, spaces(lay.s.icon_gap)), what.into()];
        }
    }
    // Only the branch, the blame, the message and these: problems and errors are shown
    // where they are (underlines, the settings notification), never here.
    app.ui.status_bar = r;
    // The left items stay whole. Short of room the message goes first (below), then the
    // right items from their left end: Ln/Col first, the language last.
    let width = |items: &[String]| if items.is_empty() { 0 } else { items.iter().map(|t| t.width()).sum::<usize>() + sep.len() * (items.len() - 1) + edge.len() };
    while !items.is_empty() && lx as usize + gap as usize + width(&items) > r.right() as usize {
        items.remove(0);
    }
    let all = items.len() == 5;
    let mut x = r.right().saturating_sub((width(&items) as u16).min(r.width));
    let rx = x;
    for (k, t) in items.iter().enumerate() {
        let ir = Rect::new(x, r.y, (t.width() as u16).min(r.right().saturating_sub(x)), 1);
        let lit = app.hover.is_some_and(|p| ir.contains(p));
        f.render_widget(Span::styled(t.clone(), if lit { st.bg(P.status_hover) } else { st }), ir);
        app.ui.status_items.push(ir);
        if k == 0 && all {
            app.ui.status_line = ir;
        }
        x += ir.width + gap;
    }
    // Blame left of them; the message in what is left, cut once with "…" and `gap` cells
    // before what follows it.
    let end = crate::git::actions::status_blame(app, f, Rect::new(lx, r.y, rx.saturating_sub(lx), 1), gap);
    let room = end.saturating_sub(lx + 2 * gap) as usize;
    // Under 8 cells a cut message is noise ("op…"): it goes.
    let left = vec![Span::styled(sep.clone(), st), Span::styled(if room < 8 { String::new() } else { fit(&app.msg, room) }, st)];
    f.render_widget(Line::from(left), Rect::new(lx, r.y, end.saturating_sub(lx), 1));
}

/// VS Code's activity bar: the views at the top and Settings at the bottom, each item two
/// rows with its icon in a 2-cell slot (room for a non-Mono Nerd Font glyph). The active
/// item gets `activityBar.activeBorder` down its left edge over a subtle `activeBackground`;
/// a hovered one lights up from `inactiveForeground` to `foreground`.
fn activity_bar(app: &mut App, f: &mut Frame, r: Rect) {
    fill(f, r, P.activity_bg);
    let ic = icons();
    let empty = serde_json::Map::new();
    let theme = app.settings.theme.json.get("colors").and_then(serde_json::Value::as_object).unwrap_or(&empty);
    let active_bg = crate::ui::blocks::active_bg(theme);
    // Two rows an item: comfortable puts the icon on the second, so one blank row lies
    // between icons and the active block takes half of it on each side.
    let (ih, off): (u16, u16) = if app.settings.compact { (2, 0) } else { (2, 1) };
    let ix = r.x + 1 + r.width.saturating_sub(3) / 2;
    // The lifted block hugs the icon on row `iy`: the blank row above (comfortable) and
    // below count half, a half block each (½ + 1 + ½ rows); rows from `end` on are not
    // its to draw.
    let item = |f: &mut Frame, iy: u16, active: bool, hot: bool, icon: &str, end: u16| {
        if active {
            for row in (iy.saturating_sub(off)..=iy + 1).filter(|&row| row < end && row >= r.y) {
                if row == iy {
                    fill(f, Rect::new(r.x, row, r.width, 1), active_bg);
                    f.render_widget(Span::styled("▎", Style::new().fg(P.activity_border)), Rect::new(r.x, row, 1, 1));
                } else {
                    let half = if row < iy { "▄" } else { "▀" };
                    let st = Style::new().fg(active_bg).bg(P.activity_bg);
                    f.render_widget(Span::styled(half.repeat(r.width as usize), st), Rect::new(r.x, row, r.width, 1));
                }
            }
        }
        let fg = if active || hot { P.activity_fg } else { P.activity_inactive };
        let at = Rect::new(ix, iy, 2.min(r.right().saturating_sub(ix)), 1);
        f.render_widget(Span::styled(icon.to_string(), Style::new().fg(fg)), at);
        // In pixels: nearly the row's height, as big as VS Code's against its item, in a
        // picture centred on the bar (three cells round the middle one; two either side
        // of the middle line when the bar is even).
        let pw = (if r.width % 2 == 1 { 3 } else { 2 }).min(r.width);
        pixels::icon(f, Rect::new(r.x + (r.width - pw) / 2, iy, pw, 1), icon, fg, 0.86);
    };
    // Settings: like a view's item, its icon above one blank row at the bottom; lifted
    // while its dialog is open (the view's item is not, meanwhile).
    let settings_open = app.settings_dlg.is_some();
    let siy = r.bottom().saturating_sub(2).max(r.y);
    let top = siy.saturating_sub(off).max(r.y);
    let bottom = Rect::new(r.x, top, r.width, r.bottom() - top);
    app.ui.settings_btn = bottom;
    if r.width > 0 && r.height > 0 {
        item(f, siy, settings_open, app.hover.is_some_and(|p| bottom.contains(p)), ic.settings, r.bottom());
    }
    // Upward from Settings, where the code views leave room: the Extensions view (+), the
    // installed extensions, GitHub, the Programmer; each lit down to the icon below it.
    let top_items = crate::ext::top_items(app);
    let fits = |q: Rect| q.y >= r.y + ih * top_items.len() as u16 && r.width > 0;
    let mut views_end = bottom.y;
    let mut below = siy;
    let mut low = Vec::new();
    for (n, icon) in crate::ext::bottom_items(app) {
        let q = Rect::new(r.x, views_end.saturating_sub(ih), r.width, ih);
        if !fits(q) || q.y >= views_end {
            break;
        }
        let active = app.side == Side::View(n) && app.side_visible && !settings_open;
        let hot = app.hover.is_some_and(|p| q.contains(p));
        item(f, q.y + off, active, hot, &icon, below);
        let count = crate::ext::badge(app, n);
        if count > 0 {
            activity_badge(f, r, q, (ix, q.y + off), count, if active { active_bg } else { P.activity_bg });
        }
        below = q.y + off;
        views_end = q.y;
        low.push((q, Side::View(n)));
    }
    for (i, (n, icon)) in top_items.iter().enumerate() {
        let y = r.y + i as u16 * ih;
        if y + ih > views_end || r.width == 0 {
            break;
        }
        let item_r = Rect::new(r.x, y, r.width, ih);
        let active = app.side == Side::View(*n) && app.side_visible && !settings_open;
        let hot = app.hover.is_some_and(|p| item_r.contains(p));
        let iy = y + off;
        item(f, iy, active, hot, icon, bottom.y);
        let count = crate::ext::badge(app, *n);
        if count > 0 {
            activity_badge(f, r, item_r, (ix, iy), count, if active { active_bg } else { P.activity_bg });
        }
        app.ui.activity.push((item_r, Side::View(*n)));
    }
    app.ui.activity.extend(low);
}

/// The SCM count on its activity item, Dock / VS Code style: a pill (at most "99+") off
/// the icon's top-right corner, on the row above the icon (the icon's own row when the
/// item has none), one cell right of the icon column, shifted left to stay in the bar but
/// never onto the indicator column or the icon itself. Where no pill fits (ASCII icons,
/// a narrow bar): the bare count in the badge colours, else a dot.
fn activity_badge(f: &mut Frame, bar: Rect, item: Rect, (ix, iy): (u16, u16), n: usize, under: Color) {
    let label = if n > 99 { "99+".to_string() } else { n.to_string() };
    let st = Style::new().fg(P.activity_badge_fg).bg(P.activity_badge_bg);
    let above = iy > item.y;
    let (y, lo) = if above { (iy - 1, bar.x + 1) } else { (iy, ix + 1) };
    let lw = label.len() as u16;
    let ascii = crate::theme::ascii();
    let mut shapes = vec![(vec![Span::styled(label.clone(), st)], lw), (vec![Span::styled(if ascii { "*" } else { "●" }, Style::new().fg(P.activity_badge_bg).bg(under))], 1)];
    if !ascii {
        shapes.insert(0, (pill(label, st, under), lw + 2));
    }
    for (spans, w) in shapes {
        let x = (ix + 1).min(bar.right().saturating_sub(w)).max(lo);
        if x + w <= bar.right() {
            f.render_widget(Line::from(spans), Rect::new(x, y, w, 1));
            return;
        }
    }
}

fn horizontal_scrollbar(track: Rect, total: usize, page: usize, off: usize) -> ScrollHit {
    let g = ScrollGeo::new(total, page, off);
    let slider = decor::slider(track.width, g);
    ScrollHit { track, target: ScrollTarget::EditorHorizontal(0), slider, max_off: g.max_off, page }
}

/// Right-aligned spans inside a row.
pub(crate) fn right(f: &mut Frame, r: Rect, spans: Vec<Span<'static>>) -> u16 {
    let w = width(&spans).min(r.width);
    f.render_widget(Line::from(spans), Rect::new(r.right() - w, r.y, w, 1));
    r.right() - w
}

/// Group `g`'s hit areas, at its index (groups of other spaces keep empty ones).
fn put_hit(app: &mut App, g: usize, gh: GroupHit) {
    if app.ui.groups.len() <= g {
        app.ui.groups.resize_with(g + 1, GroupHit::default);
    }
    app.ui.groups[g] = gh;
}

/// A tab bar's scroll button with how many tabs it hides (" ‹+3 ", " +5› "): its
/// cells, lit under the pointer, easy to hit.
fn tab_arrow_w(hidden: usize) -> u16 {
    4 + hidden.to_string().len() as u16
}

/// The first tab a bar of `room` cells shows, tabs `widths` wide: the active one in
/// view when it changed since last time (else as scrolled), no room left empty at the
/// end while tabs are hidden on the left, a cell for each arrow shown.
pub(crate) fn tab_scroll(grp: &mut crate::panel::Group, widths: &[u16], room: u16) -> usize {
    let n = widths.len();
    if n == 0 || widths.iter().sum::<u16>() <= room {
        grp.tab_off = 0;
        grp.tab_follow = Some(grp.active);
        return 0;
    }
    // Tabs from `off` that fit (with the arrows they need).
    let fits = |off: usize, last: usize| {
        let arrows = if off > 0 { tab_arrow_w(off) } else { 0 } + if last + 1 < n { tab_arrow_w(n - 1 - last) } else { 0 };
        widths[off..=last].iter().sum::<u16>() + arrows <= room
    };
    let mut off = grp.tab_off.min(n - 1);
    if grp.tab_follow != Some(grp.active) {
        let a = grp.active.min(n - 1);
        if a < off {
            off = a;
        }
        while off < a && !fits(off, a) {
            off += 1;
        }
        grp.tab_follow = Some(grp.active);
    }
    // No blank end: shown from as far left as still fits the rest.
    while off > 0 && fits(off - 1, n - 1) {
        off -= 1;
    }
    grp.tab_off = off;
    off
}

fn editor_area(app: &mut App, f: &mut Frame, r: Rect, lay: Lay) {
    app.ui.groups.clear();
    app.ui.groups.resize_with(app.groups.len(), GroupHit::default);
    let space = app.space();
    if !app.groups.iter().any(|g| g.space == space) {
        // A space with nothing open yet: one word on what opens something here.
        let hint = crate::ext::hint(space);
        fill(f, r, P.editor_bg);
        if r.height > 2 && !hint.is_empty() {
            let w = hint.chars().count() as u16;
            f.render_widget(Span::styled(hint, Style::new().fg(P.dim)), Rect::new(r.x + r.width.saturating_sub(w) / 2, r.y + r.height / 2, w.min(r.width), 1));
        }
        return;
    }
    let st = app.settings.blocks;
    // Cards sit border to border; the other styles draw a 1-cell line between groups.
    let sep = u16::from(st != BlockStyle::Cards);
    // Each group at its own area; a line along its right and lower edges where another
    // group follows (the cells they share).
    let mine: Vec<usize> = (0..app.groups.len()).filter(|&g| app.groups[g].space == space).collect();
    for g in mine {
        let fr = app.groups[g].frac;
        let c = fr.cells(r);
        let (right, below) = (sep > 0 && fr.x1 < 1.0 - 1e-9, sep > 0 && fr.y1 < 1.0 - 1e-9);
        let inner = Rect::new(c.x, c.y, c.width.saturating_sub(u16::from(right)), c.height.saturating_sub(u16::from(below)));
        if inner.is_empty() {
            continue;
        }
        // Find's box sits in the group: its card keeps the focus border.
        let focused = g == app.ag && matches!(app.focus, Focus::Editor | Focus::Find) && !app.activity_lit;
        // Its right and lower edges where another group follows: grabbed there (the line
        // between; with cards, its border and the next one's), they move the groups on it.
        let grab = if sep > 0 { 1 } else { 2 };
        if fr.x1 < 1.0 - 1e-9 {
            app.ui.group_sashes.push((Rect::new(c.right() - 1, c.y, grab, c.height).intersection(r), true, fr.x1));
        }
        if fr.y1 < 1.0 - 1e-9 {
            app.ui.group_sashes.push((Rect::new(c.x, c.bottom() - 1, c.width, grab).intersection(r), false, fr.y1));
        }
        let area = crate::ui::blocks::card(st, f, inner, P.editor_bg, focused);
        group(app, f, g, area, lay, (area.y > inner.y).then_some(inner.y));
        if below {
            let y = c.bottom() - 1;
            match st {
                BlockStyle::None => f.render_widget(Paragraph::new("─".repeat(usize::from(inner.width))).style(Style::new().fg(P.group_border).bg(P.editor_bg)), Rect::new(c.x, y, inner.width, 1)),
                BlockStyle::Lines => crate::ui::blocks::hline(y, c.x, c.x + inner.width.saturating_sub(1)),
                BlockStyle::Cards => {}
            }
        }
        if right {
            let x = c.right() - 1;
            match st {
                BlockStyle::None => {
                    let lines: Vec<Line> = (0..c.height).map(|_| Line::raw("│")).collect();
                    f.render_widget(Paragraph::new(lines).style(Style::new().fg(P.group_border).bg(P.editor_bg)), Rect::new(x, c.y, 1, c.height));
                }
                BlockStyle::Lines => crate::ui::blocks::vline(x, c.y, c.bottom() - 1),
                BlockStyle::Cards => {}
            }
        }
    }
}

/// The file icon a tab shows for its document key.
fn tab_icon(app: &App, key: &str) -> (String, Color) {
    let path = match key.split_once(':') {
        Some(("file" | "preview", p)) => p,
        Some(("diff" | "cdiff", rest)) => rest.split_once(':').map_or(rest, |(_, p)| p),
        _ => return (icons().history.to_string(), P.icon_fg),
    };
    file_icon(base(path), &app.settings.file_icons)
}

/// A group's tab bar: the scroll arrows, the tabs, a dragged tab's marker, then the split,
/// terminal and outline buttons.
fn group_tabs(
    app: &mut App,
    f: &mut Frame,
    g: usize,
    area: Rect,
    lay: Lay,
    focused_group: bool,
) -> GroupHit {
    let mut gh = GroupHit { area, ..Default::default() };
    let tabbar = Rect::new(area.x, area.y, area.width, 1);
    gh.tabbar = tabbar;
    fill(f, tabbar, P.tabs_bg);
    let ic = icons();
    // Split Editor (right, then down) at the right end of the tab bar, Toggle Terminal before them.
    let split = Rect::new(tabbar.right().saturating_sub(3), tabbar.y, 2, 1);
    let split_down = Rect::new(split.x.saturating_sub(2), tabbar.y, 2, 1);
    // Each shown while that split may be made (3 columns, 3 groups a column, at most).
    let has_tabs = !app.groups[g].tabs.is_empty();
    let (can_right, can_down) = (has_tabs && app.can_split(g, false), has_tabs && app.can_split(g, true));
    let show_split = can_right || can_down;
    let term_btn = Rect::new(if show_split { split_down.x.saturating_sub(2) } else { split.x }, tabbar.y, 2, 1);
    let outline_btn = Rect::new(term_btn.x.saturating_sub(2), tabbar.y, 2, 1);
    let mut x = tabbar.x;
    let hover = app.hover;
    let pad = lay.s.tab_padding.div_ceil(2);
    let edge = spaces(pad.div_ceil(2).max(1));
    let tail_edge = spaces(pad / 2 + 1);
    let gap = spaces(lay.s.icon_gap.div_ceil(2));
    // The name keeps the icon's gap from the dirty dot after it.
    let close_gap = gap.clone();
    // A dragged tab's slot in this bar: the cell before tab n, or after the last one.
    let slot = match app.drop {
        Some((dg, Zone::Tab(n))) if dg == g => Some(n),
        _ => None,
    };
    let mut marker = None;
    // Then [dirty dot] [blank] [cross]: fixed slots, so editing never moves the cross.
    let tail_w = 3 + tail_edge.len() as u16;
    // Each tab's label and width; the bar scrolled to show the active tab when that
    // changed (Ctrl+PgDn, a file opened), else where the wheel or an arrow left it.
    let labels: Vec<(String, u16)> = app.groups[g]
        .tabs
        .iter()
        .map(|t| {
            let (glyph, _) = tab_icon(app, &t.key);
            // Dirty state and close have separate fixed slots, so hover never hides an edit.
            let label = format!("{edge}{glyph}{gap}{}{close_gap}", fit(&app.tab_title(&t.key), 30));
            let w = label.width() as u16 + tail_w;
            (label, w)
        })
        .collect();
    let room = outline_btn.x.saturating_sub(tabbar.x);
    let first = tab_scroll(&mut app.groups[g], &labels.iter().map(|l| l.1).collect::<Vec<_>>(), room);
    let n_tabs = labels.len();
    let arrow = |left: bool| if crate::theme::ascii() { if left { "<" } else { ">" } } else if left { "‹" } else { "›" };
    // A scroll button (the kit's icon button) with the tabs hidden its side.
    let draw_arrow = |f: &mut Frame, r: Rect, left: bool, hidden: usize| {
        let text = if left { format!("{}+{hidden}", arrow(true)) } else { format!("+{hidden}{}", arrow(false)) };
        kit::icon_button(f, r, &text, P.tabs_bg, false);
    };
    // Hidden on the left: their button first.
    if first > 0 {
        let r = Rect::new(x, tabbar.y, tab_arrow_w(first), 1);
        draw_arrow(f, r, true, first);
        gh.tab_prev = r;
        x += r.width;
    }
    gh.tab_first = first;
    for (i, t) in app.groups[g].tabs.iter().enumerate().skip(first) {
        if slot == Some(i) {
            marker = Some(x.saturating_sub(u16::from(i > first)));
        }
        let (label, w) = (&labels[i].0, labels[i].1);
        let (glyph, gfg) = tab_icon(app, &t.key);
        let dirty = matches!(app.docs.get(&t.key), Some(Doc::Text(b)) if b.dirty());
        let active = i == app.groups[g].active;
        // The cells before the buttons kept for the right button while more follow.
        let limit = if i + 1 < n_tabs { outline_btn.x.saturating_sub(tab_arrow_w(n_tabs - 1 - i)) } else { outline_btn.x };
        if x + w > limit {
            let rw = tab_arrow_w(n_tabs - i);
            let r = Rect::new(outline_btn.x.saturating_sub(rw), tabbar.y, rw, 1);
            draw_arrow(f, r, false, n_tabs - i);
            gh.tab_next = r;
            break;
        }
        let tr = Rect::new(x, tabbar.y, w, 1);
        let hovered = hover.is_some_and(|p| tr.contains(p));
        let (bg, fg) = if active {
            (P.tab_active_bg, if focused_group { P.tab_active_fg } else { P.tab_unfocused_fg })
        } else {
            (if hovered { P.tab_hover } else { P.tab_inactive_bg }, P.tab_inactive_fg)
        };
        let mut st = Style::new().fg(fg).bg(bg);
        if t.preview {
            st = st.add_modifier(Modifier::ITALIC);
        }
        let xr = Rect::new(x + w - tail_w + 2, tabbar.y, 1, 1);
        let dot = if dirty { ic.dirty } else { " " };
        // Every tab can be closed from its cross (in the tab's own colour).
        let tail = ic.tab_close;
        let lead = edge.to_string();
        let name = label[lead.len() + glyph.len()..].to_string();
        row(
            f,
            tr,
            bg,
            vec![
                Span::styled(lead, st),
                Span::styled(glyph, Style::new().fg(gfg).bg(bg)),
                Span::styled(name, st),
                // Unsaved changes: a bright dot, whatever the tab's colours.
                Span::styled(dot, Style::new().fg(kit::lit_fg()).bg(bg)),
                Span::styled(" ", Style::new().bg(bg)),
                Span::styled(tail, Style::new().fg(fg).bg(bg).add_modifier(Modifier::BOLD)),
                Span::styled(tail_edge.clone(), Style::new().bg(bg)),
            ],
        );
        // Every tab has a left edge: the shown one's in the accent, the others' grey.
        let color = match (active, focused_group) {
            (true, true) => P.tab_active_border,
            (true, false) => P.tab_border,
            (false, _) => P.tab_inactive_border,
        };
        let st = if active { Style::new().fg(color).bg(bg).bold() } else { Style::new().fg(color).bg(bg) };
        f.render_widget(Span::styled(if crate::theme::ascii() { "|" } else { "▎" }, st), Rect::new(x, tabbar.y, 1, 1));
        gh.tabs.push((Rect::new(x, tabbar.y, w - tail_w + 2, 1), xr));
        x += w;
    }
    if let Some(n) = slot.filter(|&n| n >= first + gh.tabs.len()) {
        marker = Some(if n == 0 { tabbar.x } else { x - 1 });
    }
    if let Some(mx) = marker.filter(|&mx| mx < tabbar.right()) {
        let st = Style::new().fg(P.tab_dnd_border).bg(P.tabs_bg);
        f.render_widget(Span::styled(if crate::theme::ascii() { "|" } else { "▌" }, st), Rect::new(mx, tabbar.y, 1, 1));
    }
    if show_split {
        for (r, glyph, down) in [(split, ic.split, false), (split_down, ic.split_down, true)].into_iter().filter(|(_, _, d)| if *d { can_down } else { can_right }) {
            kit::icon_button(f, r, glyph, P.tabs_bg, false);
            app.ui.split_btns.push((r, g, down));
        }
    }
    kit::icon_button(f, term_btn, ic.terminal, P.tabs_bg, app.term_open);
    app.ui.term_btns.push(term_btn);
    // Off on a repository page: it shows its own outline.
    let page = app.groups[g].tabs.get(app.groups[g].active).is_some_and(|t| crate::ext::page_key(&t.key));
    if page {
        kit::icon_off(f, outline_btn, ic.outline, P.tabs_bg);
    } else {
        kit::icon_button(f, outline_btn, ic.outline, P.tabs_bg, app.outline_open);
        app.ui.outline_btns.push(outline_btn);
    }
    gh
}

fn group(app: &mut App, f: &mut Frame, g: usize, area: Rect, lay: Lay, border_y: Option<u16>) {
    // A restored tab's document is read when the tab is first shown.
    crate::session::materialize(app, g);
    let focused_group = g == app.ag;
    let mut gh = group_tabs(app, f, g, area, lay, focused_group);
    let top = 1;
    let mut body = Rect::new(area.x, area.y + top, area.width, area.height.saturating_sub(top));
    let active = app.groups[g].active;
    let Some(key) = app.groups[g].tabs.get(active).map(|t| t.key.clone()) else {
        let start = body.y + body.height.saturating_sub(9) / 2;
        if start < body.bottom() {
            f.render_widget(Paragraph::new("herdr").alignment(Alignment::Center).style(Style::new().fg(P.dim).bold()), Rect::new(body.x, start, body.width, 1));
        }
        for (i, (label, side)) in [("Open File       Ctrl+P", None), ("Search          F4", Some(Side::SEARCH)), ("Source Control  F2", Some(Side::SCM))].into_iter().enumerate() {
            let y = start + 2 + i as u16 * 2;
            if y >= body.bottom() { break; }
            let label = fit(label, body.width as usize);
            let w = label.width() as u16;
            let r = Rect::new(body.x + body.width.saturating_sub(w) / 2, y, w, 1);
            row(f, r, P.editor_bg, vec![Span::styled(label, Style::new().fg(P.focus_border))]);
            app.ui.welcome.push((r, g, side));
        }
        gh.text = body;
        put_hit(app, g, gh);
        return;
    };
    // A Markdown file (a patch): its preview (diff) and source buttons, on the breadcrumbs'
    // row.
    let look = crate::panel::other_look(&key).map(|(_, l)| l);
    if app.breadcrumbs_on && (key.starts_with("file:") || look.is_some()) && body.height > 2 {
        let r = Rect::new(body.x, body.y, body.width, 1);
        breadcrumbs(app, f, r, g, &key);
        if let Some(look) = look {
            let rendered = !key.starts_with("file:");
            let shown = match look {
                "patch:" => "diff",
                "usage:" => "usage",
                "log:" => "log",
                _ => "preview",
            };
            let look = |on: bool| if on == rendered { kit::Look::Primary } else { kit::Look::Secondary };
            let (rects, _) = kit::button_row_end(f, Rect::new(r.x, r.y, r.width.saturating_sub(1), 1), &[(shown, look(true)), ("source", look(false))], P.editor_bg);
            app.ui.md_btns.extend(rects.into_iter().zip([true, false]).filter(|(b, _)| !b.is_empty()).map(|(b, on)| (b, g, on)));
        }
        gh.crumbs = r;
        body = Rect::new(body.x, body.y + 1, body.width, body.height - 1);
    }
    if let Some(rel) = key.strip_prefix("preview:") {
        markdown_preview(app, f, g, rel, body, &mut gh);
        put_hit(app, g, gh);
        return;
    }
    if let Some(rel) = key.strip_prefix("log:") {
        crate::look::log::draw(app, f, g, &key, rel, body, &mut gh);
        put_hit(app, g, gh);
        return;
    }
    // A patch as a diff: made again as the patch changes.
    if let Some(rel) = key.strip_prefix("patch:") {
        crate::look::patch::ensure(app, &key, rel);
    }
    // A map file's memory use, as its source changes.
    if let Some(rel) = key.strip_prefix("usage:") {
        crate::look::size::ensure(app, &key, rel);
    }
    // A driver's tab (ext.rs): drawn whole (a serial stream, the Programmer's page, an
    // extension's), a page (a repository's README), or its frame around the tab's
    // document, drawn below as an editor (a repository's file).
    match crate::ext::tab(app, f, g, body, &key, focused_group && app.focus == Focus::Editor) {
        Some(crate::ext::Drawn::Whole) => {
            gh.text = body;
            put_hit(app, g, gh);
            return;
        }
        Some(crate::ext::Drawn::Page(text, rows)) => {
            gh.text = text;
            gh.preview_rows = rows;
            put_hit(app, g, gh);
            return;
        }
        Some(crate::ext::Drawn::Rest(rest)) => body = rest,
        None => {}
    }
    group_doc(
        app,
        f,
        g,
        key,
        active,
        body,
        lay,
        border_y,
        focused_group,
        gh,
    );
}

/// The active tab's document in `body`: a picture, PDF or 3D model, else the text or diff
/// editor; then the group's hit areas, the conflict and blame overlay, and find.
#[allow(clippy::too_many_arguments)]
fn group_doc(
    app: &mut App,
    f: &mut Frame,
    g: usize,
    key: String,
    active: usize,
    body: Rect,
    lay: Lay,
    border_y: Option<u16>,
    focused_group: bool,
    mut gh: GroupHit,
) {
    let wrap = app.wraps(&key);
    let editor_focus = focused_group && app.focus == Focus::Editor;
    // The terminal draws its cursor over any popup: no caret where the commit card goes.
    let card = crate::scm::card_rect(app, f.area());
    let target = ScrollTarget::Editor(g);
    let track = Rect::new(body.right().saturating_sub(1), body.y, 1, body.height);
    // editor.rulers with their colours resolved (none while toggled off).
    let rulers: Vec<(usize, Color)> = if app.toggles.rulers {
        app.settings.rulers.iter().map(|(c, col)| (*c, col.map_or(P.ruler, |x| x.over(P.editor_bg)))).collect()
    } else {
        Vec::new()
    };
    let slider_c = slider_color(app, track, target);
    let hrow = body.bottom().saturating_sub(u16::from(border_y.is_none()));
    let hcolor = slider_color(app, Rect::new(body.x, hrow, body.width, 1), ScrollTarget::EditorHorizontal(g));
    // The minimap as pixels where the terminal has Kitty graphics.
    let mini_px = if app.toggles.minimap { crate::media::pixel_cell(app) } else { None };
    // A picture, a PDF's pages or a model: media/mod.rs draws the tab (its bar, its buttons).
    if let Some(Doc::Text(b)) = app.docs.get(&key) {
        if let (Shows::Media(kind), Some(path)) = (b.shows, b.path.clone()) {
            gh.text = body;
            crate::media::draw(app, f, g, &key, &path, kind, body);
            put_hit(app, g, gh);
            // Find, under the bar (a PDF's text).
            if focused_group && app.find.is_some() && kind == crate::media::Kind::Pdf {
                find_widget(app, f, Rect::new(body.x, body.y + 1, body.width, body.height.saturating_sub(1)), lay);
            }
            return;
        }
    }
    let sb = match app.docs.get_mut(&key) {
        None => {
            f.render_widget(Paragraph::new("Loading…").style(Style::new().fg(P.dim)), body);
            gh.text = body;
            None
        }
        Some(Doc::Diff(d)) => {
            // The modified side's minimap, as VS Code's diff editor shows it.
            let mini = (app.toggles.minimap && d.note.is_none()).then_some(()).and_then(|_| diff_mini(&mut app.diff_minis, &key, d)).map(|(buf, marks)| DiffMini {
                buf,
                marks,
                cfg: app.settings.minimap,
                hover: app.hover,
                drag: matches!(app.drag, Drag::Minimap(m, _) if m.group == g),
                px: mini_px,
            });
            let view = &mut app.groups[g].tabs[active].view;
            let (sb, mm, texts, hsb, img) = diff_view(f, d, view, body, slider_c, u16::from(lay.comfy), lay.s.editor_padding, &rulers, mini, focused_group, app.diff_syntax.entry(key.clone()).or_default(), app.find.as_ref().filter(|_| focused_group), border_y.is_some());
            if let Some((area, mini)) = mm {
                view.mini_start = mini.first;
                app.ui.minimaps.push(MiniHit { area, group: g, mini, scroll: view.row_of(view.scroll) });
                if let Some((img, slider)) = img {
                    let bg = |row: u16| slider.filter(|(t, l, _)| (*t..t + l).contains(&row)).map_or(P.mini_bg, |s| s.2);
                    crate::media::show_pixels(app, f, &format!("minimap:{g}"), area, &img, &bg);
                }
            }
            gh.text = body;
            gh.text.height = texts.map_or(body.height, |r| r[0].height);
            gh.diff_text = texts;
            if let Some(mut hsb) = hsb {
                hsb.target = ScrollTarget::EditorHorizontal(g);
                paint_slider(f, hsb.track, hsb.slider, hcolor);
                app.ui.scrollbars.push(hsb);
            }
            sb
        }
        Some(Doc::Text(b)) => {
            let view = &mut app.groups[g].tabs[active].view;
            let lang = lang_id(b.syntax_name());
            let rb = &app.settings.rainbow;
            let qd = app.qdiff.get(&key);
            let mut problems = app.lints.shown(&key);
            problems.sort_by_key(|p| p.3);
            let peek = app.peek.as_ref().filter(|p| p.group == g && p.key == key).and_then(|p| {
                let q = qd?;
                Some(PeekDraw {
                    hunk: q.hunks.get(p.hunk)?,
                    base: q.base.as_deref()?,
                    index: p.hunk,
                    count: q.hunks.len(),
                    file: base(key.trim_start_matches("file:")).to_string(),
                    scroll: p.scroll,
                })
            });
            let deco = Deco {
                bottom_border: border_y.is_some(),
                comfy: lay.comfy,
                gap: lay.s.editor_padding,
                icon_gap: lay.s.icon_gap,
                marks: app.qdiff.get(&key).map_or(&[][..], |q| &q.marks),
                rainbow: (app.toggles.rainbow && rb.applies(&lang)).then(|| (rb, rb.skip_errors(&lang))),
                guides: app.toggles.guides,
                ruler: app.toggles.overview_ruler,
                find: if focused_group { app.find.as_ref() } else { None },
                slider: slider_c,
                minimap: app.toggles.minimap.then_some(app.settings.minimap),
                hover: app.hover,
                mini_drag: matches!(app.drag, Drag::Minimap(m, _) if m.group == g),
                mini_px,
                mini_rows: false,
                whitespace: app.settings.render_whitespace,
                occurrences: app.settings.occurrences,
                match_brackets: app.settings.match_brackets,
                bracket_colors: app.settings.bracket_colors,
                wrap,
                peek,
                rulers: &rulers,
                problems: &problems,
            };
            let out = text_editor(f, b, view, body, focused_group, editor_focus, &deco);
            // A binary (or an ELF) file: how to show it, on the banner's right.
            if b.readonly.is_some() && (matches!(b.shows, Shows::Hex | Shows::PdfText) || b.elf_file || b.hex.is_some()) {
                let now = App::shown_as(b);
                let views = b.path.as_deref().map(|p| crate::media::buttons(p, b.elf_file)).unwrap_or_default();
                let items: Vec<(&str, kit::Look)> = views.iter().map(|&(l, how)| (l, if now == how { kit::Look::Primary } else { kit::Look::Secondary })).collect();
                let (rects, _) = kit::button_row_end(f, Rect::new(body.x, body.y, body.width.saturating_sub(2), 1), &items, P.editor_bg);
                app.ui.view_btns.extend(rects.into_iter().zip(views).filter(|(r, _)| !r.is_empty()).map(|(r, (_, how))| (r, how)));
            }
            if let Some(p) = out.caret.filter(|p| !card.is_some_and(|r| r.contains(*p))) {
                crate::ui::caret(p);
            }
            gh.text = out.text;
            gh.marks_x = out.marks_x;
            gh.folds_x = out.folds_x;
            gh.zone = out.zone.map(|z| (z.y, z.height));
            gh.rows = out.rows;
            if let Some(mut hsb) = out.hsb {
                hsb.target = ScrollTarget::EditorHorizontal(g);
                paint_slider(f, hsb.track, hsb.slider, hcolor);
                app.ui.scrollbars.push(hsb);
            }
            if let Some((area, mini)) = out.mini {
                view.mini_start = mini.first;
                app.ui.minimaps.push(MiniHit { area, group: g, mini, scroll: view.row_of(view.scroll) });
                if let Some((img, slider)) = out.mini_img {
                    // The slider's rows in its colour under the clear picture, the rest the minimap's.
                    let bg = |row: u16| slider.filter(|(t, l, _)| (*t..t + l).contains(&row)).map_or(P.mini_bg, |s| s.2);
                    crate::media::show_pixels(app, f, &format!("minimap:{g}"), area, &img, &bg);
                }
            }
            if let Some(z) = out.zone {
                app.ui.peek_zone = z;
                app.ui.peek_body = out.peek_body;
                app.ui.peek_max = out.peek_max;
                app.ui.peek_btns = out.peek_btns;
            }
            out.sb
        }
    };
    if let Some(mut sb) = sb {
        sb.target = target;
        app.ui.scrollbars.push(sb);
    }
    put_hit(app, g, gh);
    // Conflict colours and actions, blame ghost text.
    crate::git::actions::editor_overlay(app, f, g);
    if focused_group && app.find.is_some() {
        let text = app.ui.groups[g].text;
        find_widget(app, f, text, lay);
    }
}

/// VS Code's breadcrumbs: the file's folders and name, then the symbols around the
/// cursor, outermost first; cut from the left when narrow.
fn breadcrumbs(app: &mut App, f: &mut Frame, r: Rect, g: usize, key: &str) {
    fill(f, r, P.breadcrumb_bg);
    let st = Style::new().fg(P.breadcrumb_fg).bg(P.breadcrumb_bg);
    let rel = crate::panel::other_look(key).map_or_else(|| key.strip_prefix("file:").unwrap_or(key), |(rel, _)| rel);
    let names: Vec<&str> = rel.split('/').filter(|p| !p.is_empty()).collect();
    let mut parts: Vec<Vec<Span<'static>>> = names
        .iter()
        .enumerate()
        .map(|(n, p)| {
            let mut v = Vec::new();
            if n + 1 == names.len() {
                let (glyph, gfg) = file_icon(p, &app.settings.file_icons);
                v.push(Span::styled(format!("{glyph} "), Style::new().fg(gfg).bg(P.breadcrumb_bg)));
            }
            v.push(Span::styled(p.to_string(), st));
            v
        })
        .collect();
    let grp = &mut app.groups[g];
    let active = grp.active;
    let view = &mut grp.tabs[active].view;
    if let Some(Doc::Text(b)) = app.docs.get_mut(key) {
        // The folds (a symbol's extent) are worked out as the text is drawn, after this
        // row: a tab's first frame needs them now.
        b.clamp_view(view);
        let syms = b.symbols();
        let line = b.clamp(view.cursor).line;
        for s in crate::nav::symbols::path_at(&syms, &b.lines, &view.fold_ends, line) {
            parts.push(vec![Span::styled(s.name.clone(), st)]);
        }
    }
    if let Some(last) = parts.last_mut().and_then(|p| p.last_mut()) {
        last.style = last.style.fg(P.breadcrumb_focus);
    }
    let sep = if crate::theme::ascii() { " > " } else { " › " };
    let total = |parts: &[Vec<Span>]| parts.iter().map(|p| width(p) as usize).sum::<usize>() + parts.len().saturating_sub(1) * sep.width() + 1;
    let mut cut = false;
    while parts.len() > 1 && total(&parts) + if cut { 2 } else { 0 } > r.width as usize {
        parts.remove(0);
        cut = true;
    }
    let mut spans = vec![Span::styled(if cut { " …" } else { " " }, st)];
    for (n, p) in parts.into_iter().enumerate() {
        if n > 0 || cut {
            spans.push(Span::styled(sep, st));
        }
        spans.extend(p);
    }
    f.render_widget(Line::from(spans), r);
}

fn sstyle(base: Style, s: &SStyle) -> Style {
    let c = s.foreground;
    let mut st = if c.a == 0 { base } else { base.fg(Color::Rgb(c.r, c.g, c.b)) };
    if s.font_style.contains(FontStyle::BOLD) {
        st = st.add_modifier(Modifier::BOLD);
    }
    if s.font_style.contains(FontStyle::ITALIC) {
        st = st.add_modifier(Modifier::ITALIC);
    }
    if s.font_style.contains(FontStyle::UNDERLINE) {
        st = st.add_modifier(Modifier::UNDERLINED);
    }
    st
}

/// One display line: highlight segments, background overlays (byte ranges),
/// tabs expanded, wide chars clipped cleanly at both scroll edges.
pub(crate) fn render_line(
    text: &str,
    segs: Option<&[(usize, SStyle)]>,
    overlays: &[(usize, usize, Color)],
    eol_bg: Option<Color>,
    hscroll: usize,
    width: usize,
    base: Style,
) -> Line<'static> {
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut cur = String::new();
    let mut cur_st = base;
    let mut push = |s: &str, st: Style, spans: &mut Vec<Span<'static>>, cur: &mut String| {
        if st != cur_st && !cur.is_empty() {
            spans.push(Span::styled(std::mem::take(cur), cur_st));
        }
        cur_st = st;
        cur.push_str(s);
    };
    let (mut x, mut si) = (0usize, 0usize);
    let end = hscroll + width;
    for (i, c) in text.char_indices() {
        let nx = editor::advance(x, c);
        if x >= end {
            break;
        }
        if nx > hscroll {
            let mut st = base;
            if let Some(segs) = segs {
                while si < segs.len() && segs[si].0 <= i {
                    si += 1;
                }
                if let Some(s) = segs.get(si) {
                    st = sstyle(base, &s.1);
                }
            }
            if let Some(&(_, _, bg)) = overlays.iter().rev().find(|(a, b, _)| *a <= i && i < *b) {
                st = st.bg(bg);
            }
            let vis = nx.min(end) - x.max(hscroll);
            let glyph = if c == '\t' || x < hscroll || nx > end {
                " ".repeat(vis)
            } else if c.is_control() {
                "·".to_string()
            } else {
                c.to_string()
            };
            push(&glyph, st, &mut spans, &mut cur);
        }
        x = nx;
    }
    if let Some(bg) = eol_bg {
        if x >= hscroll && x < end {
            push(" ", base.bg(bg), &mut spans, &mut cur);
        }
    }
    if !cur.is_empty() {
        spans.push(Span::styled(cur, cur_st));
    }
    Line::from(spans)
}

/// What an editor draws besides the text.
struct Deco<'a> {
    /// A card's bottom frame can carry the scrollbar without taking a text row.
    bottom_border: bool,
    comfy: bool,
    /// Cells before the line numbers (editorPadding); the marker cell follows the number.
    gap: u16,
    icon_gap: u16,
    marks: &'a [Option<Mark>],
    /// indent-rainbow settings, and whether this language skips its error colour.
    rainbow: Option<(&'a Rainbow, bool)>,
    guides: bool,
    ruler: bool,
    find: Option<&'a Find>,
    slider: Rgba,
    minimap: Option<minimap::Cfg>,
    hover: Option<Position>,
    /// This editor's minimap slider is being dragged.
    mini_drag: bool,
    /// A cell's pixels where the minimap is drawn as an image (Kitty); else braille.
    mini_px: Option<(u16, u16)>,
    /// The marks tint their lines' whole rows in the minimap (a diff's changes).
    mini_rows: bool,
    whitespace: editor::Whitespace,
    occurrences: bool,
    match_brackets: bool,
    bracket_colors: bool,
    /// editor.wordWrap: lines wrap at the text width, no horizontal scrolling.
    wrap: bool,
    peek: Option<PeekDraw<'a>>,
    rulers: &'a [(usize, Color)],
    /// Problems (`lint`): line, byte range, severity; mildest first, so the worst draws last.
    problems: &'a [(usize, usize, usize, crate::lint::Severity)],
}

/// editor.rulers on one row: the cell at display column N (0-based), so the
/// line marks "after N characters", moved with horizontal scroll and drawn only
/// in a blank cell on the row's own background (never over text, a selection or
/// a find match, as VS Code draws them behind the text).
fn draw_rulers(f: &mut Frame, tr: Rect, hscroll: usize, rulers: &[(usize, Color)], line_bg: Color) {
    for &(col, fg) in rulers {
        if col < hscroll || col >= hscroll + tr.width as usize {
            continue;
        }
        let x = tr.x + (col - hscroll) as u16;
        let cell = &mut f.buffer_mut()[(x, tr.y)];
        if cell.symbol() == " " && cell.bg == line_bg {
            cell.set_symbol(icons().guide).set_fg(fg);
        }
    }
}

/// The quick-diff peek of one hunk, drawn as a zone below it.
struct PeekDraw<'a> {
    hunk: &'a Hunk,
    base: &'a [String],
    index: usize,
    count: usize,
    file: String,
    scroll: usize,
}

/// A pixel minimap's slider: its first row, rows, colour (drawn as the cells' background).
type MiniSlider = (u16, u16, Color);

/// What `text_editor` laid out, for hit-testing.
struct EdOut {
    text: Rect,
    sb: Option<ScrollHit>,
    hsb: Option<ScrollHit>,
    mini: Option<(Rect, Mini)>,
    /// The minimap as pixels, for the terminal to show (Kitty: `media::show_pixels`).
    mini_img: Option<(image::RgbaImage, Option<MiniSlider>)>,
    marks_x: Option<u16>,
    folds_x: Option<u16>,
    zone: Option<Rect>,
    peek_btns: Vec<(Rect, PeekBtn)>,
    peek_body: Rect,
    peek_max: usize,
    /// With word wrap, each text row's (line, first display column); see `GroupHit::rows`.
    rows: Vec<Option<(usize, usize)>>,
    /// Where the terminal cursor goes, when focused and on screen.
    caret: Option<Position>,
}

/// Put `glyph` in a cell that is still blank (indent guides never cover text).
fn mark_blank(f: &mut Frame, x: u16, y: u16, glyph: &str, fg: Color) {
    let cell = &mut f.buffer_mut()[(x, y)];
    if cell.symbol() == " " {
        cell.set_symbol(glyph).set_fg(fg);
    }
}

#[cfg(test)]
mod lane_tests {
    #[test]
    fn the_git_lane_marks_each_slot() {
        let g = |lit: &[bool], ascii| super::lane_glyph(lit, ascii);
        assert_eq!([g(&[true, false], false), g(&[false, true], false), g(&[true, true], false), g(&[false, false], false)], ['▘', '▖', '▌', ' ']);
        assert_eq!([g(&[true, false, false, false], false), g(&[false, true, true, false], false), g(&[true; 4], false)], ['⠉', '⠶', '⣿']);
        assert_eq!(g(&[false, false, true, false], true), '|');
    }
}
