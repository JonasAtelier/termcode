//! The Source Control view drawn: the CHANGES and GRAPH panes, the Explorer's TIMELINE and
//! refs panes, and the commit hover card.

use super::*;

/// A pane header; `focused`: its list has the keys. Cards show that on their border;
/// the other styles (no focused border) colour the header `focusBorder`.
#[allow(clippy::too_many_arguments)]
fn pane_header(app: &mut App, f: &mut Frame, r: Rect, title: &str, open: bool, hit: Hit, extra: &str, focused: bool) {
    if r.height == 0 {
        return;
    }
    crate::ui::section_head(app, f, r, title, open, extra, focused);
    app.gitui.hits.areas.push((r, hit));
}

/// The Source Control sidebar below its title: CHANGES over GRAPH.
pub fn draw_scm(app: &mut App, f: &mut Frame, r: Rect) {
    let s = app.settings.spacing;
    if let Some((_, risky)) = app.untrusted.clone() {
        // VS Code's Restricted Mode: what would run, and the way to allow it.
        let r = crate::ui::blocks::card(app.settings.blocks, f, r, P.sidebar_bg, app.focus == Focus::Side && !app.activity_lit);
        let area = inset(r, (s.sidebar_padding.saturating_sub(1) / 2).max(1));
        let mut lines = vec![
            Line::raw("Git is off in this repository. Its own git settings run these programs, which git would start as soon as it looks at the files:"),
            Line::raw(""),
        ];
        lines.extend(risky.iter().map(|k| Line::styled(format!("  {k}"), Style::new().fg(P.git_modified))));
        lines.extend([Line::raw(""), Line::raw("Trust it only if you know where it came from.")]);
        let p = ratatui::widgets::Paragraph::new(lines).wrap(ratatui::widgets::Wrap { trim: false }).style(Style::new().fg(P.sidebar_fg));
        let h = p.line_count(area.width) as u16;
        f.render_widget(p, area);
        let b = crate::ui::kit::button_at(f, area, (area.x, area.y + h + 1), "Trust Repository", Look::Primary, P.sidebar_bg);
        if !b.is_empty() {
            app.gitui.hits.areas.push((b, Hit::Trust));
        }
        app.ui.side_list = Rect::default();
        return;
    }
    if app.git_root.is_none() {
        // VS Code's Source Control view for a folder without a repository.
        let msg = "The folder currently open doesn't have a git repository.";
        let r = crate::ui::blocks::card(app.settings.blocks, f, r, P.sidebar_bg, app.focus == Focus::Side && !app.activity_lit);
        let area = inset(r, (s.sidebar_padding.saturating_sub(1) / 2).max(1));
        let p = ratatui::widgets::Paragraph::new(msg).wrap(ratatui::widgets::Wrap { trim: true });
        f.render_widget(p.style(Style::new().fg(P.sidebar_fg)), area);
        app.ui.side_list = Rect::default();
        return;
    }
    let (co, go) = (app.gitui.changes_open, app.gitui.graph_open);
    // CHANGES and GRAPH are two blocks: cards (sharing one border row), or a shared line.
    let st = app.settings.blocks;
    let between = between(st);
    let frame = if st == crate::ui::blocks::BlockStyle::Cards { 2 } else { 0 };
    let body = r.height.saturating_sub(2 + between + if frame > 0 { 2 } else { 0 });
    let ch = match (co, go) {
        (true, true) => {
            let lo = body.min(3);
            // Nothing to commit: CHANGES keeps its button and header, GRAPH the rest.
            let fit = app.scm_files.is_empty().then_some(2);
            app.gitui.split.or(fit).unwrap_or(body / 2).clamp(lo, body.saturating_sub(3).max(lo))
        }
        (true, false) => body,
        _ => 0,
    };
    let gh = if go { body - ch } else { 0 };
    let keys = app.focus == Focus::Side && !app.activity_lit;
    let gf = app.gitui.graph_focus;
    // CHANGES block (with its top frame), the line row (lines), then the GRAPH block; cards
    // `stack` onto the GRAPH card's top edge.
    let (h1, sep) = (1 + ch + frame / 2, u16::from(st == crate::ui::blocks::BlockStyle::Lines));
    let gy = (r.y + h1 + sep).min(r.bottom());
    let gbot = Rect::new(r.x, gy, r.width, r.bottom() - gy);
    let ctop = Rect::new(r.x, r.y, r.width, (h1 + sep).min(r.height));
    let (ctop, gbot) = crate::ui::blocks::stack(st, ctop, gbot, r.x.saturating_sub(1), r.right());
    let ci = crate::ui::blocks::card(st, f, ctop, P.sidebar_bg, keys && !gf);
    let gi = crate::ui::blocks::card(st, f, gbot, P.sidebar_bg, keys && gf);
    crate::ui::blocks::seam(st, f, ctop, gbot, keys && !gf);
    // The line between is the splitter, lit while hovered or dragged.
    // Cards: only above a framed GRAPH card (a tiny one falls back to unframed).
    if co && go && (st == crate::ui::blocks::BlockStyle::Lines || gi.y > gbot.y) && gi.y > r.y {
        let sash = Rect::new(gi.x, gi.y - 1, gi.width, 1);
        app.gitui.hits.areas.push((sash, Hit::GraphSash));
        if app.gitui.drag.is_some_and(|d| d.2 == 0) || app.hover.is_some_and(|p| sash.contains(p)) {
            crate::ui::blocks::hot(sash);
        }
    }
    let chdr = Rect::new(ci.x, ci.y, ci.width, 1).intersection(ci);
    let crect = Rect::new(ci.x, ci.y + 1, ci.width, ch).intersection(ci);
    let ghdr = Rect::new(gi.x, gi.y, gi.width, 1).intersection(gi);
    let grect = Rect::new(gi.x, gi.y + 1, gi.width, gh).intersection(gi);
    pane_header(app, f, chdr, "WORKING TREE", co, Hit::ChangesHead, "", keys && !gf);
    app.gitui.hits.changes = crect;
    app.ui.side_list = Rect::default();
    if crect.height > 0 {
        let m = (s.sidebar_padding.saturating_sub(1) / 2).min(crect.width / 2);
        let btn = Rect::new(crect.x + m, crect.y, crect.width.saturating_sub(2 * m), 1);
        let label = format!("{}{}Add commit", icons().check, spaces(crate::ui::blocks::icon_gap(s.icon_gap) / 2));
        crate::ui::kit::button(f, btn, &label, Look::Primary, P.sidebar_bg, false);
        app.ui.commit_btn = btn;
        // The list starts right under the button, no blank row between them.
        let top = 1.min(crect.height);
        changes_list(app, f, Rect::new(crect.x, crect.y + top, crect.width, crect.height - top));
    }
    let n = app.gitui.graph.commits.len();
    let extra = if n > 0 { format!("{n}{}", if app.gitui.graph.more { "+" } else { "" }) } else { String::new() };
    pane_header(app, f, ghdr, "GRAPH", go, Hit::GraphHead, &extra, keys && gf);
    app.gitui.hits.graph = grect;
    if grect.height > 0 {
        graph_list(app, f, grect);
    }
}

fn list_bg(selected: bool, focused: bool, hovered: bool) -> Color {
    match (selected, focused, hovered) {
        (true, true, _) => P.list_active_bg,
        (true, false, _) => P.list_inactive_bg,
        (false, _, true) => P.list_hover_bg,
        _ => P.sidebar_bg,
    }
}

/// CHANGES rows on the sidebar's generic list state.
fn changes_list(app: &mut App, f: &mut Frame, list: Rect) {
    let mut lay = app.settings.spacing;
    lay.sidebar_padding = lay.sidebar_padding.saturating_sub(1) / 2;
    app.ui.side_list = list;
    let s = Side::SCM.idx();
    let rows = app.scm_rows();
    let n = rows.len();
    let step = 1 + lay.list_gap;
    let h = (list.height as usize).div_ceil(step as usize);
    app.ui.side_rows = h;
    app.ui.side_gap = lay.list_gap;
    app.sel[s] = app.sel[s].min(n.saturating_sub(1));
    app.off[s] = app.off[s].min(n.saturating_sub(1));
    let hover = app.hover.filter(|p| list.contains(*p)).and_then(|p| app.ui.side_item(p.y, app.off[s]));
    let focused = app.focus == Focus::Side && !app.gitui.graph_focus;
    for k in 0..h {
        let i = app.off[s] + k;
        if i >= n {
            break;
        }
        let rr = Rect::new(list.x, list.y + k as u16 * step, list.width, 1);
        let bg = if matches!(rows[i], ScmRow::Gap) { P.sidebar_bg } else { list_bg(i == app.sel[s], focused, hover == Some(i)) };
        fill(f, rr, bg);
        let hot = i == app.sel[s] || hover == Some(i);
        scm_row(app, f, inset(rr, lay.sidebar_padding), bg, &rows[i], hot);
    }
    // Sticky scroll: the Merge / Staged / Changes header over its files.
    crate::ui::sticky_rows(app, f, list, lay.sidebar_padding, lay.list_gap, &rows, &[]);
    if n > h && h > 0 {
        let track = Rect::new(list.right() - 1, list.y, 1, list.height);
        let geo = ScrollGeo::new(n, h, app.off[s]);
        scrollbar(app, f, track, ScrollTarget::Side, geo);
    }
}

fn graph_list(app: &mut App, f: &mut Frame, list: Rect) {
    let pal = colors(app);
    // Where the terminal shows Kitty pictures the graph is drawn in pixels (git::graph::pixels).
    let px = crate::media::pixel_cell(app);
    let rows = graph_rows(&app.gitui.graph);
    let n = rows.len();
    let h = list.height as usize;
    let l = &mut app.gitui.graph.list;
    l.sel = l.sel.min(n.saturating_sub(1));
    l.off = l.off.min(n.saturating_sub(h));
    let (sel, off) = (l.sel, l.off);
    let pad = app.settings.spacing.sidebar_padding.saturating_sub(1) / 2;
    if n == 0 {
        let t = if app.gitui.graph.loading || !app.gitui.graph.loaded { "Loading…" } else { "No commits yet" };
        row(f, inset(Rect::new(list.x, list.y, list.width, 1), pad), P.sidebar_bg, vec![Span::styled(format!(" {t}"), Style::new().fg(P.dim))]);
        return;
    }
    let scroll = n > h;
    let hover = app.hover.filter(|p| list.contains(*p)).map(|p| off + (p.y - list.y) as usize);
    let focused = app.focus == Focus::Side && app.gitui.graph_focus;
    // In pixels the graph is one picture as wide as its widest row shown: the subjects line up.
    let maxg = (inset(Rect::new(list.x, list.y, list.width.saturating_sub(u16::from(scroll)), 1), pad).width / 2) as usize;
    let gw = px.map(|_| {
        let g = &app.gitui.graph;
        rows.iter().skip(off).take(h).filter_map(|r| match *r {
            GraphItem::Commit(ci) | GraphItem::File(ci, _) => Some(g.rows[ci].cells.len()),
            GraphItem::More => None,
        }).max().unwrap_or(0).min(maxg)
    }).filter(|&w| w > 0);
    let mut bgs: Vec<Color> = Vec::new();
    for (k, gr) in rows.iter().enumerate().skip(off).take(h) {
        let y = list.y + (k - off) as u16;
        let rr = Rect::new(list.x, y, list.width.saturating_sub(u16::from(scroll)), 1);
        let hot = k == sel || hover == Some(k);
        let bg = list_bg(k == sel, focused, hover == Some(k));
        bgs.push(bg);
        fill(f, rr, bg);
        let ir = inset(rr, pad);
        app.gitui.hits.areas.push((rr, Hit::Graph(k)));
        match *gr {
            GraphItem::Commit(ci) => commit_row(app, f, ir, bg, ci, hot, &pal, gw),
            GraphItem::File(ci, j) => {
                let indent = gw.unwrap_or_else(|| app.gitui.graph.rows[ci].cells.len().min(ir.width as usize / 2)) + 3;
                let Some(fc) = app.gitui.graph.open.as_ref().and_then(|o| o.1.as_ref()).and_then(|v| v.get(j)).cloned() else { continue };
                file_row(app, f, ir, bg, indent, &fc);
            }
            GraphItem::More => {
                let t = if app.gitui.graph.loading { "Loading…".to_string() } else { format!("{}View more", spaces(1)) };
                row(f, ir, bg, vec![Span::raw(" ".repeat(3)), Span::styled(t, Style::new().fg(P.focus_border))]);
            }
        }
    }
    if let (Some(cell), Some(w)) = (px, gw) {
        // The rows above "View more": commits, and their files with the lanes passing them.
        let shown: Vec<GraphItem> = rows.iter().skip(off).take(h).copied().take_while(|r| !matches!(r, GraphItem::More)).collect();
        let g = &app.gitui.graph;
        let head = |ci: usize| g.commits[ci].refs.iter().any(|x| matches!(x, RefLabel::Current(_) | RefLabel::Head));
        let paint: Vec<crate::git::graph::Paint> = shown
            .iter()
            .map(|r| match *r {
                GraphItem::Commit(ci) => crate::git::graph::Paint::Commit(&g.rows[ci], head(ci)),
                GraphItem::File(ci, _) => crate::git::graph::Paint::Through(crate::git::graph::through(&g.rows[ci])),
                GraphItem::More => crate::git::graph::Paint::Blank,
            })
            .collect();
        let img = crate::git::graph::pixels(&paint, w, (u32::from(cell.0), u32::from(cell.1)), &|k| crate::ui::graphics::pixel(pal.lane(k)));
        let x = inset(Rect::new(list.x, list.y, list.width, 1), pad).x + 1;
        let area = Rect::new(x, list.y, w as u16, shown.len() as u16);
        crate::media::show_pixels(app, f, "graph", area, &img, &|y| bgs.get(usize::from(y)).copied().unwrap_or(P.sidebar_bg));
    }
    if scroll {
        let track = Rect::new(list.right() - 1, list.y, 1, list.height);
        let geo = ScrollGeo::new(n, h, off);
        scrollbar(app, f, track, ScrollTarget::Git(0), geo);
    }
}

/// A commit's row: its graph (or, `gw`, room for the graph's picture that wide), its
/// subject and author, its branch and tag badges.
#[allow(clippy::too_many_arguments)]
fn commit_row(app: &mut App, f: &mut Frame, r: Rect, bg: Color, ci: usize, hot: bool, pal: &ScmColors, gw: Option<usize>) {
    let g = &app.gitui.graph;
    let c = &g.commits[ci];
    let head = c.refs.iter().any(|x| matches!(x, RefLabel::Current(_) | RefLabel::Head));
    let maxg = (r.width / 2) as usize;
    let mut spans = vec![Span::raw(" ")];
    if let Some(w) = gw {
        spans.push(Span::raw(" ".repeat(w)));
    }
    for cell in g.rows[ci].cells.iter().take(if gw.is_some() { 0 } else { maxg }) {
        let glyph = if cell.glyph == '●' && !head { '○' } else { cell.glyph };
        let glyph = if crate::theme::ascii() && matches!(glyph, '●' | '○') { if head { '*' } else { 'o' } } else { glyph };
        spans.push(Span::styled(glyph.to_string(), Style::new().fg(pal.lane(cell.color))));
    }
    spans.push(Span::raw(spaces(crate::ui::blocks::icon_gap(app.settings.spacing.icon_gap) / 2)));
    // The subject keeps at least ~20 cells and 2 blank ones after it; the badges get the
    // rest before they collapse into +N, then go.
    let info = if hot { 3 } else { 0 };
    let keep = c.subject.width().min(SUBJECT_MIN);
    let avail = (r.width as usize).saturating_sub(width(&spans) as usize);
    let mut rs = badges(&c.refs, pal, avail.saturating_sub(keep + 2 + info));
    if hot {
        // A blank cell after it: a Nerd Font glyph often draws wider than its one cell
        // and would spill onto the scrollbar.
        rs.push(Span::styled(format!(" {} ", info_icon()), Style::new().fg(P.icon_fg)));
    }
    let mut st = Style::new().fg(P.sidebar_fg);
    if head {
        st = st.bold();
    }
    let (subject, author) = fit_pair(&c.subject, &format!(" {}", c.author_name), room_before(&rs, avail));
    spans.push(Span::styled(subject, st));
    spans.push(Span::styled(author, Style::new().fg(P.dim)));
    let hash = c.hash.clone();
    row(f, r, bg, spans);
    if !rs.is_empty() {
        right(f, r, rs);
    }
    app.gitui.hits.hovers.push((r, hash));
    if hot {
        app.gitui.hits.areas.push((Rect::new(r.right().saturating_sub(2), r.y, 1, 1), Hit::Info(ci)));
    }
}

fn file_row(app: &App, f: &mut Frame, r: Rect, bg: Color, indent: usize, fc: &FileChange) {
    let (glyph, gfg) = crate::theme::file_icons::file_icon(base(&fc.path), &app.settings.file_icons);
    let g = crate::ui::blocks::icon_gap(app.settings.spacing.icon_gap) / 2;
    let dir = fc.path.rsplit_once('/').map_or(String::new(), |(d, _)| format!(" {d}"));
    let letter = vec![Span::styled(format!(" {} ", fc.status), Style::new().fg(git_color(fc.status)))];
    let room = room_before(&letter, (r.width as usize).saturating_sub(indent + 1 + g as usize));
    let (name, dir) = fit_pair(base(&fc.path), &dir, room);
    let mut name_st = Style::new().fg(git_color(fc.status));
    if fc.status == 'D' {
        name_st = name_st.add_modifier(Modifier::CROSSED_OUT);
    }
    row(
        f,
        r,
        bg,
        vec![
            Span::raw(" ".repeat(indent)),
            Span::styled(glyph, Style::new().fg(gfg)),
            Span::raw(spaces(g)),
            Span::styled(name, name_st),
            Span::styled(dir, Style::new().fg(P.dim)),
        ],
    );
    right(f, r, letter);
}

/// The Explorer split: the tree above, TIMELINE (header, and list when open) below.
pub fn split_timeline(app: &App, r: Rect) -> (Rect, Rect) {
    split_bottom(app, r, app.gitui.timeline.open, app.gitui.timeline_height)
}

/// The Search split: the results above, REFERENCES below.
pub fn split_refs(app: &App, r: Rect) -> (Rect, Rect) {
    split_bottom(app, r, app.gitui.refs.open, None)
}

/// A pane at the sidebar's bottom: its header alone when closed, else `height` rows
/// (a third of the sidebar by default).
fn split_bottom(app: &App, r: Rect, open: bool, height: Option<u16>) -> (Rect, Rect) {
    // A card's frame takes 2 rows: the pane keeps its rows inside it.
    let frame = if app.settings.blocks == crate::ui::blocks::BlockStyle::Cards { 2 } else { 0 };
    let min = if open { 4 } else { 1 };
    if r.height < frame + min + 8 {
        return (r, Rect::default());
    }
    let h = frame + if open { height.unwrap_or((r.height / 3).clamp(4, 14)).clamp(4, r.height - frame - 8) } else { 1 };
    (Rect::new(r.x, r.y, r.width, r.height - h), Rect::new(r.x, r.bottom() - h, r.width, h))
}

pub fn draw_refs(app: &mut App, f: &mut Frame, r: Rect) {
    fill(f, r, P.sidebar_bg);
    let (open, sym) = (app.gitui.refs.open, app.gitui.refs.sym.clone());
    pane_header(app, f, Rect::new(r.x, r.y, r.width, 1), "REFERENCES", open, Hit::RefsHead, &sym, false);
    let list = Rect::new(r.x, r.y + 1, r.width, r.height.saturating_sub(1));
    app.gitui.hits.refs = list;
    if !open || list.height == 0 {
        return;
    }
    let s = app.settings.spacing;
    let pad = s.sidebar_padding.saturating_sub(1) / 2;
    let rows = refs_rows(&app.gitui.refs);
    let n = rows.len();
    if n == 0 {
        let rf = &app.gitui.refs;
        let msg = match (&rf.err, rf.pending.is_some() || rf.due.is_some()) {
            (Some(e), _) => e.clone(),
            (None, true) => "Searching…".into(),
            (None, false) if rf.sym.is_empty() => "Place the cursor on a symbol to see its references.".into(),
            (None, false) => format!("No references to '{}'.", rf.sym),
        };
        row(f, inset(Rect::new(list.x, list.y, list.width, 1), pad), P.sidebar_bg, vec![Span::styled(fit(&format!(" {msg}"), list.width as usize), Style::new().fg(P.dim))]);
        return;
    }
    let h = list.height as usize;
    let l = &mut app.gitui.refs.list;
    l.off = l.off.min(n.saturating_sub(h));
    let (sel, off) = (l.sel, l.off);
    let scroll = n > h;
    let hover = app.hover.filter(|p| list.contains(*p)).map(|p| off + (p.y - list.y) as usize);
    let g = crate::ui::blocks::icon_gap(s.icon_gap);
    for (k, rw) in rows.iter().enumerate().skip(off).take(h) {
        let rr = Rect::new(list.x, list.y + (k - off) as u16, list.width.saturating_sub(u16::from(scroll)), 1);
        let bg = list_bg(k == sel, false, hover == Some(k));
        fill(f, rr, bg);
        let ir = inset(rr, pad);
        app.gitui.hits.areas.push((rr, Hit::Ref(k)));
        // Laid out as the search results above, less the fold chevron.
        match *rw {
            RefRow::File(i, cnt) => {
                let p = app.gitui.refs.items[i].path.clone();
                let dir = p.rsplit_once('/').map_or(String::new(), |(d, _)| format!(" {d}"));
                let (glyph, gfg) = crate::theme::file_icons::file_icon(base(&p), &app.settings.file_icons);
                let count = crate::ui::badge(cnt, bg);
                let room = room_before(&count, (ir.width as usize).saturating_sub(3 + 2 * g as usize));
                let (name, dir) = fit_pair(base(&p), &dir, room);
                let lead = Span::raw(format!("  {}", spaces(g)));
                let spans = vec![lead, Span::styled(glyph, Style::new().fg(gfg)), Span::raw(spaces(g)), Span::styled(name, Style::new().fg(P.sidebar_fg)), Span::styled(dir, Style::new().fg(P.dim))];
                row(f, ir, bg, spans);
                right(f, ir, count);
            }
            RefRow::Ref(i) => {
                let it = &app.gitui.refs.items[i];
                let mut spans = vec![Span::raw(spaces(3 + 2 * g))];
                spans.extend(crate::ui::match_spans(&it.preview, it.col, sym.len()));
                row(f, ir, bg, spans);
            }
        }
    }
    if scroll {
        let track = Rect::new(list.right() - 1, list.y, 1, list.height);
        let geo = ScrollGeo::new(n, h, off);
        scrollbar(app, f, track, ScrollTarget::Git(2), geo);
    }
}

pub fn draw_timeline(app: &mut App, f: &mut Frame, r: Rect) {
    sync_timeline(app);
    fill(f, r, P.sidebar_bg);
    let name = app.gitui.timeline.path.as_deref().map(base).unwrap_or("").to_string();
    let open = app.gitui.timeline.open;
    if open && r.y > app.ui.side_list.bottom() {
        let sash = Rect::new(r.x, r.y - 1, r.width, 1);
        app.gitui.hits.areas.push((sash, Hit::TimelineSash));
        if app.gitui.timeline_drag.is_some() || app.hover.is_some_and(|p| sash.contains(p)) {
            crate::ui::blocks::hot(sash);
        }
    }
    pane_header(app, f, Rect::new(r.x, r.y, r.width, 1), "TIMELINE", open, Hit::TimelineHead, &name, false);
    let list = Rect::new(r.x, r.y + 1, r.width, r.height.saturating_sub(1));
    app.gitui.hits.timeline = list;
    if !open || list.height == 0 {
        return;
    }
    let s = app.settings.spacing;
    let pad = s.sidebar_padding.saturating_sub(1) / 2;
    let gap = spaces(crate::ui::blocks::icon_gap(s.icon_gap) / 2);
    let dot = match crate::theme::icon_set() {
        crate::theme::IconSet::Nerd => "\u{eafc}",
        crate::theme::IconSet::Unicode => "•",
        crate::theme::IconSet::Ascii => "o",
    };
    // Reserve Explorer's empty fold column so icons and labels share its grid.
    let lead = format!("  {gap}{dot}{gap}");
    let t = &app.gitui.timeline;
    let n = timeline_rows(app);
    if n == 0 {
        let msg = match (&t.path, t.loading) {
            (None, _) => "The active editor cannot provide timeline information.",
            (Some(_), true) => "Loading…",
            (Some(_), false) => "No timeline information.",
        };
        row(f, inset(Rect::new(list.x, list.y, list.width, 1), pad), P.sidebar_bg, vec![Span::styled(fit(&format!(" {msg}"), list.width as usize), Style::new().fg(P.dim))]);
        return;
    }
    let h = list.height as usize;
    let l = &mut app.gitui.timeline.list;
    l.off = l.off.min(n.saturating_sub(h));
    let (sel, off) = (l.sel, l.off);
    let scroll = n > h;
    let hover = app.hover.filter(|p| list.contains(*p)).map(|p| off + (p.y - list.y) as usize);
    let now = now();
    for k in off..(off + h).min(n) {
        let rr = Rect::new(list.x, list.y + (k - off) as u16, list.width.saturating_sub(u16::from(scroll)), 1);
        let bg = list_bg(k == sel, false, hover == Some(k));
        fill(f, rr, bg);
        let ir = inset(rr, pad);
        let Some(it) = app.gitui.timeline.items.get(k) else {
            let t = if app.gitui.timeline.loading { "Loading…" } else { "Load more" };
            row(f, ir, bg, vec![Span::styled(format!("{}{t}", spaces(lead.width() as u16)), Style::new().fg(P.focus_border))]);
            app.gitui.hits.areas.push((rr, Hit::TimelineMore));
            continue;
        };
        // The time gives way first: "1 hour ago" while the subject keeps ~20 cells, then
        // "1h" while it keeps 12, then none.
        let (avail, sw, t) = ((ir.width as usize).saturating_sub(lead.width()), it.commit.subject.width(), it.commit.author_time);
        let rs = [(ago(t, now), SUBJECT_MIN), (ago_short(t, now), SUBJECT_FLOOR)]
            .into_iter()
            .map(|(s, keep)| (vec![Span::styled(format!("{s} "), Style::new().fg(P.dim))], keep))
            .find(|(m, keep)| room_before(m, avail) >= sw.min(*keep))
            .map_or(Vec::new(), |(m, _)| m);
        let (subject, author) = fit_pair(&it.commit.subject, &format!(" {}", it.commit.author_name), room_before(&rs, avail));
        row(f, ir, bg, vec![Span::styled(lead.clone(), Style::new().fg(P.icon_fg)), Span::styled(subject, Style::new().fg(P.sidebar_fg)), Span::styled(author, Style::new().fg(P.dim))]);
        right(f, ir, rs);
        let hash = it.commit.hash.clone();
        app.gitui.hits.areas.push((rr, Hit::Timeline(k)));
        app.gitui.hits.hovers.push((rr, hash));
    }
    if scroll {
        let track = Rect::new(list.right() - 1, list.y, 1, list.height);
        let geo = ScrollGeo::new(n, h, off);
        scrollbar(app, f, track, ScrollTarget::Git(1), geo);
    }
}

/// Popups over everything but the app's prompt: the card, the commit dialog.
pub fn draw_popups(app: &mut App, f: &mut Frame, area: Rect) {
    draw_card(app, f, area);
    if app.gitui.dlg.is_some() {
        commit::draw(app, f, area);
    }
    crate::git::actions::draw_popups(app, f, area);
}

/// The card's text: who and when, the whole message (wrapped when drawn), the stats; and
/// whether its buttons go under it (once the commit is in).
fn card_lines(c: &Card, pal: &ScmColors, w: usize) -> (Vec<Line<'static>>, bool) {
    let st = |c: Color| Style::new().fg(c);
    let h = match &c.hover {
        None => return (vec![Line::styled("Loading…", st(P.dim))], false),
        Some(Err(e)) => return (vec![Line::styled(e.clone(), st(P.error_fg))], false),
        Some(Ok(h)) => h,
    };
    let cm = &h.commit;
    let mut v = vec![
        Line::from(vec![
            Span::styled(fit(&cm.author_name, w), st(P.widget_fg).bold()),
            Span::styled(fit(&format!(" <{}>", cm.author_email), w.saturating_sub(cm.author_name.width())), st(P.dim)),
        ]),
        Line::styled(fit(&format!("{} ({})", ago(cm.author_time, now()), local_time(cm.author_time)), w), st(P.dim)),
        Line::raw(""),
        Line::styled(untab(&cm.subject), st(P.widget_fg).bold()),
    ];
    if !cm.body.is_empty() {
        v.push(Line::raw(""));
        v.extend(cm.body.lines().map(|l| Line::styled(untab(l), st(P.widget_fg))));
    }
    v.push(Line::raw(""));
    let plural = |n: u64, one: &str| if n == 1 { one.to_string() } else { format!("{one}s") };
    v.push(Line::from(vec![
        Span::styled(format!("{} {} changed, ", h.files, plural(h.files as u64, "file")), st(P.widget_fg)),
        Span::styled(format!("{} {}(+)", h.insertions, plural(h.insertions, "insertion")), st(pal.added)),
        Span::styled(", ", st(P.widget_fg)),
        Span::styled(format!("{} {}(-)", h.deletions, plural(h.deletions, "deletion")), st(pal.deleted)),
    ]));
    v.push(Line::raw(""));
    (v, true)
}

/// The card's text as drawn `w` wide: lines wrap.
fn card_text(lines: Vec<Line<'static>>) -> ratatui::widgets::Paragraph<'static> {
    ratatui::widgets::Paragraph::new(lines).wrap(ratatui::widgets::Wrap { trim: false })
}

/// Where the card goes in `area` (beside the sidebar, by its row), with its lines and
/// whether a button row ends it; None when there is no card or no room for one. As tall
/// as its wrapped text and buttons, up to the area's height: the text scrolls in it.
fn card_layout(app: &App, area: Rect) -> Option<(Rect, Vec<Line<'static>>, bool)> {
    let c = app.gitui.card.as_ref()?;
    let sb = app.ui.sidebar;
    let room_right = area.right().saturating_sub(sb.right() + 1);
    let x = if room_right >= 40 { sb.right() + 1 } else { area.x + 1 };
    let w = 64.min(area.right().saturating_sub(x + 1));
    if w < 20 || area.height < 6 {
        return None;
    }
    let (lines, btns) = card_lines(c, &colors(app), (w - 4) as usize);
    let rows = card_text(lines.clone()).line_count(w - 4) + usize::from(btns);
    let h = (rows.min(u16::MAX as usize) as u16).saturating_add(2).min(area.height.saturating_sub(2));
    let y = c.anchor.y.min(area.bottom().saturating_sub(h + 1)).max(area.y + 1);
    Some((Rect::new(x, y, w, h).intersection(area), lines, btns))
}

/// The card's rect this frame (once the sidebar is laid out): the editor puts no caret
/// under it.
pub fn card_rect(app: &App, area: Rect) -> Option<Rect> {
    card_layout(app, area).map(|l| l.0)
}

fn draw_card(app: &mut App, f: &mut Frame, area: Rect) {
    let Some((r, lines, btns)) = card_layout(app, area) else { return };
    let pal = colors(app);
    let Some(c) = app.gitui.card.as_mut() else { return };
    f.render_widget(Clear, r);
    let block = popup_block(P.widget_bg, P.widget_fg, (1, 0));
    let inner = block.inner(r);
    f.render_widget(block, r);
    // The text above the button row, scrolled; a thumb on the right edge when it is taller.
    let text = Rect { height: inner.height.saturating_sub(u16::from(btns)), ..inner };
    let p = card_text(lines);
    let total = p.line_count(text.width).min(u16::MAX as usize);
    c.max_scroll = total.saturating_sub(text.height as usize);
    c.scroll = c.scroll.min(c.max_scroll);
    // Wrapped once in full off screen: the rows shown come from it, and a selection's text.
    let mut bg = ratatui::buffer::Cell::default();
    bg.set_bg(P.widget_bg);
    let mut all = ratatui::buffer::Buffer::filled(Rect::new(0, 0, text.width, total as u16), bg);
    ratatui::widgets::Widget::render(p, all.area, &mut all);
    c.rows = (0..total as u16).map(|y| buf_row(&all, y)).collect();
    let sel = c.sel.map(|(a, b)| if a <= b { (a, b) } else { (b, a) });
    for y in 0..text.height.min((total - c.scroll) as u16) {
        let src = (c.scroll + y as usize) as u16;
        for x in 0..text.width {
            let mut cell = all[(x, src)].clone();
            if sel.is_some_and(|(a, b)| (a.0, a.1) <= (src as usize, x) && (src as usize, x) < (b.0, b.1)) {
                cell.set_bg(P.selection);
            }
            f.buffer_mut()[(text.x + x, text.y + y)] = cell;
        }
    }
    let (scroll, max_scroll) = (c.scroll, c.max_scroll);
    if max_scroll > 0 && text.height > 0 {
        crate::ui::scrollbar(app, f, Rect::new(r.right() - 1, text.y, 1, text.height), ScrollTarget::Card, ScrollGeo { total, view: text.height as usize, off: scroll, max_off: max_scroll });
    }
    let c = app.gitui.card.as_ref().expect("drawn above");
    (app.gitui.hits.card, app.gitui.hits.card_text) = (r, text);
    if !btns || inner.height < 2 {
        return;
    }
    let by = inner.bottom() - 1;
    let short = &c.hash[..c.hash.len().min(7)];
    let mut x = inner.x;
    f.render_widget(Span::styled(short.to_string(), Style::new().fg(P.dim)), Rect::new(x, by, 8.min(inner.width), 1));
    x += 9;
    let row = Rect::new(x, by, inner.right().saturating_sub(x), 1);
    let items = [("Copy hash", Look::Secondary), ("Open changes", Look::Secondary)];
    for (br, hit) in crate::ui::kit::button_row(f, row, &items, P.widget_bg).into_iter().zip([Hit::CardCopy, Hit::CardOpen]) {
        if br.is_empty() {
            break;
        }
        app.gitui.hits.areas.push((br, hit));
        x = br.right() + 1;
    }
    // The refs follow the buttons, collapsing into +N in what room is left.
    if let Some(Ok(h)) = &c.hover {
        let room = inner.right().saturating_sub(x);
        let mut b = badges(&h.commit.refs, &pal, room as usize);
        if !b.is_empty() {
            b.remove(0);
        }
        f.render_widget(Line::from(b), Rect::new(x.min(inner.right()), by, room, 1));
    }
}

/// A commit message's line with its tabs as spaces to the next tab stop (a message
/// indented with tabs keeps its shape; a raw tab would move the terminal's cursor).
fn untab(l: &str) -> String {
    let tab = crate::editor::tab().max(1);
    let mut s = String::with_capacity(l.len());
    let mut col = 0;
    for c in l.chars() {
        if c == '\t' {
            let n = tab - col % tab;
            s.extend(std::iter::repeat_n(' ', n));
            col += n;
        } else {
            s.push(c);
            col += unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
        }
    }
    s
}

/// Row `y` of `b` as text: each cell's symbol, a wide character's second cell skipped.
fn buf_row(b: &ratatui::buffer::Buffer, y: u16) -> String {
    let (mut s, mut x) = (String::new(), 0);
    while x < b.area.width {
        let sym = b[(x, y)].symbol();
        s.push_str(sym);
        x += (sym.width() as u16).max(1);
    }
    s
}
