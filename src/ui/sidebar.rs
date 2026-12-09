//! The side bar drawn: its title and its lists (Explorer, Search, Source Control): their rows,
//! sticky rows, the rename field and the Explorer's overlay.

use super::*;

/// The view name sits in the card's top border, or on its own row without cards.
fn side_title(app: &App, f: &mut Frame, r: Rect, title: &str, lay: Lay, bg: Color) {
    let frame = crate::ui::blocks::frame(app.settings.blocks) / 2;
    if frame == 0 {
        fill(f, r, bg);
    }
    let x = r.x + (lay.pad + frame + 1).min(r.width);
    let end = r.right().saturating_sub(frame);
    let text = fit(title, end.saturating_sub(x + frame) as usize);
    let text = if frame > 0 { format!(" {text} ") } else { text };
    let rr = Rect::new(x.saturating_sub(frame), r.y, (text.width() as u16).min(end.saturating_sub(x.saturating_sub(frame))), 1);
    row(f, rr, bg, vec![Span::styled(text, Style::new().fg(P.sidebar_title).bold())]);
}

pub(super) fn sidebar(app: &mut App, f: &mut Frame, col: Rect, mut lay: Lay) {
    // All sidebar views share the same edge, including Search inputs and actions.
    lay.pad = lay.pad.saturating_sub(1) / 2;
    // Cards start on the same row as the activity bar and editor frames.
    let st = app.settings.blocks;
    let bg = if st == BlockStyle::Cards { crate::ui::blocks::gutter() } else { P.sidebar_bg };
    fill(f, col, bg);
    let title_row = Rect::new(col.x, col.y, col.width, 1);
    let top = col.y + if st == BlockStyle::Cards { 0 } else { 1 + lay.s.section_gap };
    // The view's driver fills the side bar under its title (ext/): every view alike.
    let Side::View(n) = app.side;
    crate::ext::side(app, f, Rect::new(col.x, top, col.width, col.bottom().saturating_sub(top)), n);
    let t = crate::ext::title(app, n);
    side_title(app, f, title_row, &t, lay, bg);
}

/// Explorer's and Search's side bar (their drivers' `side`) in `r`, under the title: the
/// list (the Explorer's files, Search's input and results), the TIMELINE or REFERENCES
/// pane under it.
pub(crate) fn list_side(app: &mut App, f: &mut Frame, r: Rect) {
    let mut lay = lay(app);
    lay.pad = lay.pad.saturating_sub(1) / 2;
    let st = app.settings.blocks;
    // The whole column, the title row too (the panes below are shared out of it).
    let lead = if st == BlockStyle::Cards { 0 } else { 1 + lay.s.section_gap };
    let col = Rect::new(r.x, r.y.saturating_sub(lead), r.width, r.height + lead);
    let top = r.y;
    // The Explorer's TIMELINE pane, Search's REFERENCES, takes the bottom of the sidebar.
    let (main, timeline) = match app.side {
        Side::EXPLORER => crate::scm::split_timeline(app, col),
        _ => crate::scm::split_refs(app, col),
    };
    let main = Rect::new(col.x, top, col.width, main.bottom().saturating_sub(top));
    // A line between sections runs from the vertical line left of the sidebar to the right one.
    let (main, timeline) = crate::ui::blocks::stack(st, main, timeline, col.x.saturating_sub(1), col.right());
    let focused = matches!(app.focus, Focus::Side | Focus::SearchInput) && !app.activity_lit;
    let r = crate::ui::blocks::card(st, f, main, P.sidebar_bg, focused);
    let mut y = r.y;
    let ic = icons();
    // Inputs and buttons line up with the rows' padding (at least one cell).
    let m = lay.pad.min(r.width / 2);
    let field = |y: u16, h: u16| Rect::new(r.x + m, y, r.width.saturating_sub(2 * m), h);
    match app.side {
        Side::EXPLORER => {
            let hr = Rect::new(r.x, y, r.width, 1);
            fill(f, hr, P.section_bg);
            let hdr = format!(" {}{}{}", ic.chev_down, spaces(crate::ui::blocks::icon_gap(lay.s.icon_gap) / 2), app.repo.to_uppercase());
            row(f, inset(hr, lay.pad), P.section_bg, vec![Span::styled(hdr, Style::new().fg(P.section_fg).bold())]);
            y += 1;
        }
        Side::SEARCH => {
            let inp = field(y, 1);
            let focused = app.focus == crate::panel::Focus::SearchInput;
            let controls = if inp.width >= 8 { 6 } else { 0 };
            // The right cap needs its cell even with no toggles.
            let text = Rect::new(inp.x, inp.y, inp.width.saturating_sub(controls.max(1)), 1);
            fill(f, inp, P.input_bg);
            // A pill: its caps take the padding cells either end, so the text and the
            // toggles keep their columns; the card border and the caret show focus.
            let cx = input_marked(f, text, &app.search.query, "Search", (focused && crate::theme::ascii()).then_some(P.focus_border), kit::line_caret(&app.search.query, app.search.query_back));
            if focused && app.search.query_all {
                select_all(f, text, &app.search.query);
            }
            round_ends(f, inp, P.input_bg, P.sidebar_bg);
            app.ui.side_input = inp;
            let o = app.search.opts;
            let toggles = [(ic.case, o.case, FindBtn::SearchCase), (ic.word, o.word, FindBtn::SearchWord), (ic.regex, o.regex, FindBtn::SearchRegex)];
            let mut tx = inp.right().saturating_sub(controls);
            for (icon, on, b) in toggles.into_iter().take(if controls > 0 { 3 } else { 0 }) {
                let tr = Rect::new(tx, y, 1, 1);
                let st = if on { Style::new().fg(P.option_fg).bg(P.option_bg) } else { Style::new().fg(P.input_fg).bg(P.input_bg) };
                f.render_widget(Span::styled(icon, st), tr);
                app.ui.find_btns.push((tr, b));
                tx += 2;
            }
            if focused && text.width > 1 {
                crate::ui::caret((cx, y));
            }
            // One sectionGap between the field and the results, which the summary heads.
            y += 1 + lay.s.section_gap;
            if !app.search.hits.is_empty() {
                let files = app.search_rows().iter().filter(|r| matches!(r, SearchRow::File(..))).count();
                let summary = format!(" {} results in {files} files", app.search.hits.len());
                row(f, inset(Rect::new(r.x, y, r.width, 1), lay.pad), P.sidebar_bg, vec![Span::styled(summary, Style::new().fg(P.dim))]);
                y += 1;
            }
        }
        _ => {}
    }
    let list = Rect::new(r.x, y, r.width, r.bottom().saturating_sub(y));
    app.ui.side_list = list;
    let s = app.side.idx();
    let n = app.side_count();
    // Item k sits on row k * step; the rows between are blank (listItemGap).
    let step = 1 + lay.s.list_gap;
    let h = (list.height as usize).div_ceil(step as usize);
    app.ui.side_rows = h;
    app.ui.side_gap = lay.s.list_gap;
    app.sel[s] = app.sel[s].min(n.saturating_sub(1));
    app.off[s] = app.off[s].min(n.saturating_sub(1));
    let hover_row = app.hover.filter(|p| list.contains(*p)).and_then(|p| app.ui.side_item(p.y, app.off[s]));
    let search_rows = if app.side == Side::SEARCH { app.search_rows() } else { Vec::new() };
    for k in 0..h {
        let i = app.off[s] + k;
        if i >= n {
            if i == 0 && app.side == Side::SEARCH && app.search.query.is_empty() {
                let hint = Span::styled("  Type and press Enter (F4/Alt+4)", Style::new().fg(P.dim));
                row(f, inset(Rect::new(list.x, list.y, list.width, 1), lay.pad), P.sidebar_bg, vec![hint]);
            }
            break;
        }
        let rr = Rect::new(list.x, list.y + k as u16 * step, list.width, 1);
        // A drag's target folder lights up with what shows inside it (the root: all).
        let dropping = app.side == Side::EXPLORER
            && app.tree_drop.as_deref().is_some_and(|t| t.is_empty() || app.tree.get(i).is_some_and(|n| n.path == t || n.path.starts_with(&format!("{t}/"))));
        // Ctrl+click / Shift+click selections light up as the cursor's row does.
        let marked = app.side == Side::EXPLORER && app.tree.get(i).is_some_and(|n| app.tree_marks.contains(&n.path));
        let bg = if dropping {
            P.drop_bg
        } else if (i == app.sel[s] || marked) && app.focus == Focus::Side {
            P.list_active_bg
        } else if i == app.sel[s] || marked {
            P.list_inactive_bg
        } else if hover_row == Some(i) {
            P.list_hover_bg
        } else {
            P.sidebar_bg
        };
        fill(f, rr, bg);
        let ir = inset(rr, lay.pad);
        match app.side {
            Side::EXPLORER => {
                let (tip, field) = explorer_row(app, f, ir, bg, i);
                if let Some((full, x, file, link)) = tip {
                    app.ui.tips.push((ir, full, x, file, link));
                }
                if let Some(field) = field {
                    (app.ui.rename, app.ui.rename_field) = (ir, field);
                }
            }
            Side::SEARCH => search_row(app, f, ir, bg, &search_rows[i], i),
            Side::SCM => {}
            Side::View(_) => {}
        }
    }
    sticky_rows(app, f, list, lay.pad, lay.s.list_gap, &[], &search_rows);
    if n > h && h > 0 {
        let track = Rect::new(list.right() - 1, list.y, 1, list.height);
        let geo = ScrollGeo::new(n, h, app.off[s]);
        scrollbar(app, f, track, ScrollTarget::Side, geo);
    }
    if !timeline.is_empty() {
        let inner = crate::ui::blocks::card(st, f, timeline, P.sidebar_bg, false);
        crate::ui::blocks::seam(st, f, main, timeline, focused);
        if app.side == Side::EXPLORER {
            crate::scm::draw_timeline(app, f, inner);
        } else {
            crate::scm::draw_refs(app, f, inner);
        }
    }
}

/// VS Code's tree sticky scroll over the list just drawn: the folders (Search file
/// groups, the CHANGES sections) holding the top rows, pinned over them, then a thin
/// separator line in `sideBarStickyScroll.border` along the last pinned row's bottom
/// (or its configured listItemGap). One Explorer row (the default) is the breadcrumb of the
/// folder you are in. At most `stickyScrollMaxItemCount` rows, never over 40% of the
/// list. `pad`, `gap`: the list's row padding and listItemGap; `scm_rows` /
/// `search_rows`: the rows of that view (empty for the others).
pub(crate) fn sticky_rows(app: &mut App, f: &mut Frame, list: Rect, pad: u16, gap: u16, scm_rows: &[ScmRow], search_rows: &[SearchRow]) {
    let step = 1 + gap;
    let room = (list.height as usize * 2 / 5) / step as usize;
    let cap = if app.settings.sticky { app.settings.sticky_max.min(room) } else { 0 };
    let s = app.side.idx();
    let pinned = app.pinned(app.off[s], cap, search_rows, scm_rows);
    app.ui.sticky_cap = cap;
    app.ui.sticky = pinned.clone();
    if pinned.is_empty() {
        return;
    }
    let h = pinned.len() as u16 * step;
    app.ui.sticky_h = h;
    let area = Rect::new(list.x, list.y, list.width, h);
    // Rows hidden under the sticky rows keep none of their buttons.
    app.ui.scm_btns.retain(|(b, _)| !area.contains(b.as_position()));
    let hover = app.hover.filter(|p| area.contains(*p)).and_then(|p| app.ui.sticky_at(p.y));
    // CHANGES shares the sidebar's focus with GRAPH.
    let focused = app.focus == Focus::Side && !(app.side == Side::SCM && app.gitui.graph_focus);
    for (k, &i) in pinned.iter().enumerate() {
        let bg = if i == app.sel[s] && focused {
            P.list_active_bg
        } else if i == app.sel[s] {
            P.list_inactive_bg
        } else if hover == Some(i) {
            P.list_hover_bg
        } else {
            P.sticky_bg
        };
        let y = list.y + k as u16 * step;
        // Cleared first: `fill` keeps the symbols, and the row this one covers would
        // show through after a shorter name.
        f.render_widget(Clear, Rect::new(list.x, y, list.width, step));
        fill(f, Rect::new(list.x, y, list.width, step), bg);
        let ir = inset(Rect::new(list.x, y, list.width, 1), pad);
        match app.side {
            Side::EXPLORER if cap == 1 => breadcrumb_row(app, f, ir, bg, i),
            Side::EXPLORER => {
                let (tip, field) = explorer_row(app, f, ir, bg, i);
                if let Some((full, x, file, link)) = tip {
                    app.ui.tips.push((ir, full, x, file, link));
                }
                if let Some(field) = field {
                    (app.ui.rename, app.ui.rename_field) = (ir, field);
                }
            }
            Side::SEARCH => search_row(app, f, ir, bg, &search_rows[i], i),
            Side::SCM => scm_row(app, f, ir, bg, &scm_rows[i], hover == Some(i)),
            Side::View(_) => {}
        }
    }
    // Share the last header's row rather than reserving an empty separator row.
    // With an explicit listItemGap, reuse that gap for the separator instead.
    if gap == 0 {
        f.buffer_mut().set_style(Rect::new(list.x, list.y + h - 1, list.width, 1),
            Style::new().underline_color(P.sticky_line).add_modifier(Modifier::UNDERLINED));
        return;
    }
    let line = if crate::theme::ascii() { "_" } else { "▁" };
    let buf = f.buffer_mut();
    for x in list.x..list.right() {
        let c = &mut buf[(x, list.y + h - 1)];
        c.reset();
        c.set_symbol(line).set_fg(P.sticky_line).set_bg(P.sidebar_bg);
    }
}

/// The one-row sticky Explorer: folder `p`'s path from its top-level folder, ` › `
/// between the names (each coloured as the tree colours it), cut from the left with
/// `…` to fit, the deepest names kept. Each name is hit-tested on its own.
fn breadcrumb_row(app: &mut App, f: &mut Frame, r: Rect, bg: Color, p: usize) {
    const SEP: &str = " › ";
    const MORE: &str = "… › ";
    let lead = format!(" {}{}", icons().chev_down, spaces(crate::ui::blocks::icon_gap(app.settings.spacing.icon_gap) / 2));
    let names: Vec<(usize, String, Color)> = app
        .tree_path(p)
        .into_iter()
        .map(|i| {
            let n = &app.tree[i];
            (i, n.name.clone(), app.dirty_dirs.get(&n.path).map_or(P.sidebar_fg, |&c| git_color(c)))
        })
        .collect();
    let room = (r.width as usize).saturating_sub(lead.width() + 1);
    let need = |k: usize| {
        let shown = &names[names.len() - k..];
        shown.iter().map(|(_, n, _)| n.width()).sum::<usize>() + SEP.width() * (k - 1) + if k < names.len() { MORE.width() } else { 0 }
    };
    let mut keep = names.len();
    while keep > 1 && need(keep) > room {
        keep -= 1;
    }
    let dim = Style::new().fg(P.dim);
    let mut spans = vec![Span::styled(lead.clone(), Style::new().fg(P.icon_fg))];
    let mut x = r.x + lead.width() as u16;
    if keep < names.len() {
        spans.push(Span::styled(MORE, dim));
        x += MORE.width() as u16;
    }
    for (k, (i, name, fg)) in names[names.len() - keep..].iter().enumerate() {
        if k > 0 {
            spans.push(Span::styled(SEP, dim));
            x += SEP.width() as u16;
        }
        // Only the deepest name alone can still be too wide: cut it.
        let name = fit(name, (r.right().saturating_sub(x + 1)) as usize);
        let w = name.width() as u16;
        app.ui.sticky_segs.push((Rect::new(x, r.y, w, 1).intersection(r), *i));
        spans.push(Span::styled(name, Style::new().fg(*fg)));
        x += w;
    }
    row(f, r, bg, spans);
}

/// An Explorer row's tooltip (a cut name's full name, the name's column, a file's path)
/// and rename box (box, scrolled cols).
type RowExtras = (Option<(Option<String>, u16, Option<String>, Option<String>)>, Option<(Rect, usize)>);

/// One Explorer row; its tooltip when it has one (a cut name in full, a file's MD5) with
/// the column the name starts at, and the rename box with how far it is scrolled when this
/// row is being renamed (for the mouse).
fn explorer_row(app: &App, f: &mut Frame, r: Rect, bg: Color, i: usize) -> RowExtras {
    let n = &app.tree[i];
    let ic = icons();
    let fi = &app.settings.file_icons;
    let mark = if n.dir { app.dirty_dirs.get(&n.path).copied() } else { app.marks.get(&n.path).copied() };
    let fg = mark.map_or(P.sidebar_fg, git_color);
    let (chev, (glyph, gfg)) = if n.dir {
        (if n.open { ic.chev_down } else { ic.chev_right }, folder_icon(&n.name, n.open, fi))
    } else {
        (" ", file_icon(&n.name, fi))
    };
    let s = app.settings.spacing;
    let indent = spaces(s.tree_indent * n.depth as u16);
    let gap = spaces(crate::ui::blocks::icon_gap(s.icon_gap) / 2);
    // VS Code: a folder holding changes gets the colour and a dot; a file its letter.
    let right_spans = match mark {
        Some(c) if n.dir => vec![Span::styled(format!("{} ", ic.folder_dot), Style::new().fg(git_color(c)))],
        Some(c) => vec![Span::styled(format!("{c} "), Style::new().fg(git_color(c)))],
        None => vec![],
    };
    let rw = width(&right_spans) as usize;
    // [indent][twistie][gap][icon][gap][name]: an icon is laid out as one cell.
    let lead = format!(" {indent}{chev}{gap}");
    // A symlink: an arrow after its name (red when what it points to is not there).
    let arrow = n.link.as_ref().map(|(_, there)| Span::styled(if crate::theme::ascii() { " ->" } else { " ↪" }, Style::new().fg(if *there { P.dim } else { P.error_fg })));
    let aw = arrow.as_ref().map_or(0, |a| a.width());
    let name = fit(&n.name, (r.width as usize).saturating_sub(lead.width() + 1 + gap.len() + rw + 1 + aw));
    let name_x = r.x + (lead.width() + 1 + gap.len()) as u16;
    let mut spans = vec![
        Span::styled(lead, Style::new().fg(P.icon_fg)),
        Span::styled(glyph, Style::new().fg(gfg)),
        Span::raw(gap),
        Span::styled(name.clone(), Style::new().fg(fg)),
    ];
    spans.extend(arrow);
    row(f, r, bg, spans);
    if !right_spans.is_empty() {
        right(f, r, right_spans);
    }
    if let Some(rn) = app.rename.as_ref().filter(|rn| rn.path == n.path) {
        // The name's place to the row's end, as VS Code's rename box.
        let field = Rect::new(name_x, r.y, r.right().saturating_sub(name_x), 1);
        let skip = rename_field(f, field, rn, app.rename_conflict());
        return (None, Some((field, skip)));
    }
    let full = (name != n.name).then(|| n.name.clone());
    let file = (!n.dir).then(|| n.path.clone());
    let link = n.link.as_ref().map(|_| n.path.clone());
    ((full.is_some() || file.is_some() || link.is_some()).then_some((full, name_x, file, link)), None)
}

/// The in-place rename box: the name on the input colours with its selection, scrolled
/// to keep the caret in view, and the terminal cursor there. A name already taken (or not
/// a name) is in `errorForeground` while it is typed.
pub(crate) fn rename_field(f: &mut Frame, r: Rect, rn: &crate::panel::Rename, conflict: bool) -> usize {
    if r.width < 2 {
        return 0;
    }
    // Over the row's name and git letter: nothing of them may show through.
    f.render_widget(Clear, r);
    fill(f, r, P.input_bg);
    let caret = rn.text[..rn.cur].width();
    let w = r.width as usize - 1;
    let skip = caret.saturating_sub(w);
    let sel: Vec<(usize, usize, Color)> = rn.selection().map(|(a, b)| (a, b, P.selection)).into_iter().collect();
    let fg = if conflict { P.error_fg } else { P.input_fg };
    let line = render_line(&rn.text, None, &sel, None, skip, w, Style::new().fg(fg).bg(P.input_bg));
    f.render_widget(line, r);
    crate::ui::caret((r.x + (caret - skip) as u16, r.y));
    skip
}

/// Over everything but popups, an Explorer row whose name was cut grows to the right to
/// show all of it: the row the pointer rests on (a click or double-click there is a click
/// on the row), and the rename box while it is being edited.
pub(super) fn explorer_overlay(app: &mut App, f: &mut Frame, area: Rect) {
    if let Some(rn) = app.rename.as_ref() {
        let (field, _) = app.ui.rename_field;
        let need = rn.text.width() as u16 + 2;
        if field.width > 0 && need > field.width {
            let wide = Rect::new(field.x, field.y, need.min(area.right().saturating_sub(field.x)), 1);
            let skip = rename_field(f, wide, rn, app.rename_conflict());
            app.ui.rename_field = (wide, skip);
        }
        return;
    }
    let Some(t) = app.tip.as_ref().filter(|t| t.shown) else { return };
    let ext = t.full_name_rect(area.right());
    // A picture's file: a card with the picture right of the side bar (media/thumb.rs).
    let picture = t.file.as_deref().map(|p| app.root.join(p)).filter(|p| crate::media::kind(p) == Some(crate::media::Kind::Image)).map(|p| (p, t.rect.y));
    // Lines under the row (over the rows above it at the list's foot): where a link points,
    // a file's MD5 with its Copy button.
    let mut info: Vec<(String, bool, bool)> = Vec::new(); // text, an error, a Copy button
    if let Some(to) = &t.link_to {
        info.push((format!(" Link {} {to} ", if crate::theme::ascii() { "->" } else { "→" }), to.ends_with("(missing)"), false));
    }
    if t.file.is_some() {
        info.push(match &t.md5 {
            None => (" MD5  computing… ".to_string(), false, false),
            Some(Ok(s)) => (format!(" MD5  {s} "), false, true),
            Some(Err(e)) => (format!(" MD5  {e} "), true, false),
        });
    }
    let n = info.len() as u16;
    let below = t.rect.y + n < app.ui.side_list.bottom();
    let y0 = if below { t.rect.y + 1 } else { t.rect.y.saturating_sub(n) };
    let lines: Vec<(Rect, String, bool, bool)> = info
        .into_iter()
        .enumerate()
        .map(|(k, (text, err, button))| {
            let w = (text.width() as u16 + if button { 7 } else { 0 }).min(area.right().saturating_sub(t.x));
            (Rect::new(t.x, y0 + k as u16, w, 1), text, err, button)
        })
        .collect();
    let block = lines.iter().fold(Rect::default(), |acc, (r, ..)| if acc.is_empty() { *r } else { acc.union(*r) });
    let on = |p: Position| t.rect.contains(p) || ext.contains(p) || block.contains(p);
    let shown = app.hover.is_some_and(on) && app.ui.tips.iter().any(|(r, s, _, file, _)| *r == t.rect && *s == t.text && *file == t.file);
    if !shown {
        return;
    }
    if let Some(text) = &t.text {
        // The row's own look (hover or selection background, git colour), carried on.
        let look = f.buffer_mut()[(t.x, t.rect.y)].style();
        f.render_widget(Clear, ext);
        fill(f, ext, look.bg.unwrap_or(P.sidebar_bg));
        f.render_widget(Span::styled(format!("{text} "), look), ext);
        app.ui.tip_ext = ext;
    }
    for (r, text, err, button) in lines {
        f.render_widget(Clear, r);
        fill(f, r, P.widget_bg);
        let mut spans = vec![Span::styled(text.clone(), Style::new().fg(if err { P.error_fg } else { P.widget_fg }))];
        if button {
            let br = Rect::new(r.x + text.width() as u16, r.y, kit::tool_w("Copy"), 1).intersection(r);
            spans.extend(kit::button_spans("Copy", kit::Look::Secondary, br, P.widget_bg));
            app.ui.tip_copy = br;
        }
        f.render_widget(Line::from(spans), r);
    }
    app.ui.tip_md5 = block;
    if let Some((path, y)) = picture {
        let x = app.ui.sidebar.right().max(ext.right()).max(block.right());
        crate::media::thumb::card(app, f, &path, Rect::new(x, y, 1, 1), true);
    }
}

fn search_row(app: &mut App, f: &mut Frame, r: Rect, bg: Color, hr: &SearchRow, i: usize) {
    let ic = icons();
    let g = crate::ui::blocks::icon_gap(app.settings.spacing.icon_gap);
    match hr {
        SearchRow::File(p, n) => {
            let chev = if app.search.closed.contains(p) { ic.chev_right } else { ic.chev_down };
            app.ui.search_folds.push((Rect::new(r.x, r.y, (2 + g).min(r.width), 1), i));
            let dir = p.rsplit_once('/').map_or(String::new(), |(d, _)| format!(" {d}"));
            let (glyph, gfg) = file_icon(base(p), &app.settings.file_icons);
            let count = badge(*n, bg);
            let room = room_before(&count, (r.width as usize).saturating_sub(3 + 2 * g as usize));
            let (name, dir) = fit_pair(base(p), &dir, room);
            row(
                f,
                r,
                bg,
                vec![
                    Span::styled(format!(" {chev}{}", spaces(g)), Style::new().fg(P.icon_fg)),
                    Span::styled(glyph, Style::new().fg(gfg)),
                    Span::raw(spaces(g)),
                    Span::styled(name, Style::new().fg(P.sidebar_fg)),
                    Span::styled(dir, Style::new().fg(P.dim)),
                ],
            );
            right(f, r, count);
        }
        SearchRow::Hit(h) => {
            let h = &app.search.hits[*h];
            let mut spans = vec![Span::raw(spaces(3 + 2 * g))]; // under the file name
            spans.extend(match_spans(&h.text, h.col, app.search.query.len()));
            row(f, r, bg, spans);
        }
    }
}

/// A result line with its match (`len` bytes at 1-based byte column `col`) marked, and
/// at most 12 characters kept before it.
pub(crate) fn match_spans(t: &str, col: usize, len: usize) -> Vec<Span<'static>> {
    let s = col.saturating_sub(1).min(t.len());
    let e = (s + len).min(t.len());
    let (a, m, z) = if t.is_char_boundary(s) && t.is_char_boundary(e) { (&t[..s], &t[s..e], &t[e..]) } else { (t, "", "") };
    let a = a.trim_start();
    let keep = a.chars().rev().take(12).collect::<Vec<_>>().into_iter().rev().collect::<String>();
    let clean = |s: &str| s.replace('\t', " ").chars().map(|c| if c.is_control() { '·' } else { c }).collect::<String>();
    vec![
        Span::styled(clean(&keep), Style::new().fg(P.sidebar_fg)),
        Span::styled(clean(m), Style::new().fg(P.sidebar_fg).bg(P.find_other)),
        Span::styled(clean(z), Style::new().fg(P.sidebar_fg)),
    ]
}

pub(crate) fn scm_row(app: &mut App, f: &mut Frame, r: Rect, bg: Color, sr: &ScmRow, hot: bool) {
    let ic = icons();
    let g = crate::ui::blocks::icon_gap(app.settings.spacing.icon_gap) / 2;
    match sr {
        ScmRow::Gap => {}
        ScmRow::MergeHead(n) => {
            let chev = if app.scm_folded[0] { ic.chev_right } else { ic.chev_down };
            row(f, r, bg, vec![Span::styled(format!(" {chev}{}Merge Changes", spaces(g)), Style::new().fg(P.sidebar_fg).bold())]);
            let mut spans = vec![Span::styled(format!("{} ", ic.add), Style::new().fg(P.icon_fg))];
            spans.extend(badge(*n, bg));
            let x0 = right(f, r, spans);
            app.ui.scm_btns.push((Rect::new(x0, r.y, 1, 1), ScmAct::StageMerge));
        }
        ScmRow::Head(sec, n) => {
            let label = if *sec == Section::Staged { "Staged Changes" } else { "Changes" };
            let chev = if app.scm_folded[usize::from(*sec != Section::Staged) + 1] { ic.chev_right } else { ic.chev_down };
            row(f, r, bg, vec![Span::styled(format!(" {chev}{}{label}", spaces(g)), Style::new().fg(P.sidebar_fg).bold())]);
            let acts: Vec<(&str, ScmAct)> = if *sec == Section::Staged {
                vec![(ic.remove, ScmAct::UnstageAll)]
            } else {
                vec![(ic.discard, ScmAct::DiscardAll), (ic.add, ScmAct::StageAll)]
            };
            let mut spans = Vec::new();
            for (icon, _) in &acts {
                spans.push(Span::styled(format!("{icon} "), Style::new().fg(P.icon_fg)));
            }
            spans.extend(badge(*n, bg));
            let x0 = right(f, r, spans);
            for (k, (_, a)) in acts.into_iter().enumerate() {
                app.ui.scm_btns.push((Rect::new(x0 + 2 * k as u16, r.y, 1, 1), a));
            }
        }
        ScmRow::File(i) => {
            let file = app.scm_files[*i].clone();
            let dir = file.path.rsplit_once('/').map_or("", |(d, _)| d).to_string();
            let letter = file.letter;
            let mut acts: Vec<(&str, ScmAct)> = vec![(ic.open_file, ScmAct::OpenFile(*i))];
            if file.section == Section::Staged {
                acts.push((ic.remove, ScmAct::Unstage(*i)));
            } else {
                acts.push((ic.discard, ScmAct::Discard(*i)));
                acts.push((ic.add, ScmAct::Stage(*i)));
            }
            let mut spans = Vec::new();
            if hot {
                for (icon, _) in &acts {
                    spans.push(Span::styled(format!("{icon} "), Style::new().fg(P.icon_fg)));
                }
            }
            spans.push(Span::styled(format!(" {letter} "), Style::new().fg(git_color(letter))));
            let deleted = letter == 'D';
            let mut name_st = Style::new().fg(git_color(letter));
            if deleted {
                name_st = name_st.add_modifier(Modifier::CROSSED_OUT);
            }
            let (glyph, gfg) = file_icon(base(&file.path), &app.settings.file_icons);
            // The icon lines up under the section label, the name after the gap.
            let lead = 2 + g as usize;
            let avail = room_before(&spans, (r.width as usize).saturating_sub(lead + 1 + g as usize));
            let (name, dir) = fit_pair(base(&file.path), &if dir.is_empty() { dir } else { format!(" {dir}") }, avail);
            row(
                f,
                r,
                bg,
                vec![
                    Span::raw(" ".repeat(lead)),
                    Span::styled(glyph, Style::new().fg(gfg)),
                    Span::raw(spaces(g)),
                    Span::styled(name, name_st),
                    Span::styled(dir, Style::new().fg(P.dim)),
                ],
            );
            let x0 = right(f, r, spans);
            if hot {
                for (k, (_, a)) in acts.into_iter().enumerate() {
                    app.ui.scm_btns.push((Rect::new(x0 + 2 * k as u16, r.y, 1, 1), a));
                }
            }
        }
    }
}
