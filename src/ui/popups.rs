//! What is drawn over the editors: the prefix keys' hint, the find widget, Quick Open and the
//! prompt.

use super::*;

/// After the prefix: its quick keys and what they do, at the bottom right (which-key).
pub(super) fn prefix_hint(app: &App, f: &mut Frame) {
    let Some(p) = app.settings.prefix else { return };
    let label = |c: crate::parse::Chord| match c {
        (ratatui::crossterm::event::KeyCode::Char(ch), m) if m.is_empty() => ch.to_string(),
        c => crate::parse::chord_label(c),
    };
    let mut rows: Vec<(String, String)> = app.settings.prefix_keys.iter().map(|(c, n)| (label(*c), n.clone())).collect();
    rows.sort_by_key(|r| r.0.to_lowercase());
    let p = crate::parse::chord_label(p);
    let foot = format!("{p} again: {p} itself · Esc: none");
    let kw = rows.iter().map(|r| r.0.width()).max().unwrap_or(1);
    let w = (rows.iter().map(|r| kw + 2 + r.1.width()).max().unwrap_or(0).max(foot.width()) + 4) as u16;
    let area = f.area();
    // Its frame, its title, the keys, a blank, the footer.
    let h = (rows.len() + 5) as u16;
    if area.width < w + 2 || area.height < h + 3 {
        return;
    }
    let r = Rect::new(area.right() - w - 1, area.bottom() - h - 2, w, h);
    f.render_widget(Clear, r);
    let block = popup_block(P.widget_bg, P.widget_fg, (1, 0));
    let inner = block.inner(r);
    f.render_widget(block, r);
    let inner = kit::title_row(f, inner, Span::styled(format!("{p} then"), Style::new().fg(P.sidebar_title).bg(P.widget_bg).bold()));
    let mut lines: Vec<Line> = rows
        .into_iter()
        .map(|(k, n)| Line::from(vec![Span::styled(format!("{k:>kw$}  "), Style::new().fg(P.focus_border).bold()), Span::styled(n, Style::new().fg(P.widget_fg))]))
        .collect();
    lines.push(Line::default());
    lines.push(Line::styled(foot, Style::new().fg(P.dim)));
    f.render_widget(Paragraph::new(lines).style(Style::new().bg(P.widget_bg)), inner);
}

pub(super) fn find_widget(app: &mut App, f: &mut Frame, text: Rect, lay: Lay) {
    let Some(fd) = app.find.as_ref() else { return };
    let ic = icons();
    let rows = if fd.replace.is_some() { 2 } else { 1 };
    // Comfortable: a rounded frame with findWidgetPadding inside, one cell off the scrollbar.
    let fp = lay.s.find_padding;
    // Its frame and title row (above the fields) take bh rows, top of them over the fields.
    let (bw, bh, top) = if lay.comfy { (2 + 2 * fp, 3, 2) } else { (0, 0, 0) };
    let off = u16::from(lay.comfy);
    let w = 52.min(text.width.saturating_sub(bw + off));
    if w < 30 || text.height < rows + bh + 1 {
        return;
    }
    let outer = Rect::new(text.right() - off - w - bw, text.y, w + bw, rows + bh).intersection(f.area());
    app.ui.find_area = outer;
    if lay.comfy {
        f.render_widget(Clear, outer);
        // Named as the sidebar's views are, inside its top line.
        f.render_widget(popup_block(P.widget_bg, P.widget_fg, (fp, 0)), outer);
        let head = Rect::new(outer.x + bw / 2, outer.y + 1, w, 1).intersection(outer);
        f.render_widget(Span::styled("SEARCH", Style::new().fg(P.sidebar_title).bg(P.widget_bg).bold()), head);
    }
    let r = Rect::new(outer.x + bw / 2, outer.y + top, w, rows).intersection(outer);
    fill(f, r, P.widget_bg);
    // Row 1: [query…] then "N of M" against the right edge; no buttons: Enter / Shift+Enter
    // step, Esc closes, Alt+C / Alt+W / Alt+R toggle (shown in the box only while on).
    let count = match (fd.matches.len(), fd.cur) {
        _ if fd.invalid => "Bad regex".to_string(),
        (0, _) if !fd.query.is_empty() => "No results".to_string(),
        (0, _) => String::new(),
        (n, Some(c)) => format!("{} of {n}", c + 1),
        (n, None) => format!("? of {n}"),
    };
    let cw = 12; // "No results", "999 of 9999"
    let iw = w - cw;
    let q = Rect::new(r.x, r.y, iw, 1);
    // The focus mark turns red while the query finds nothing.
    let missed = fd.invalid || (fd.matches.is_empty() && !fd.query.is_empty());
    let mark = (app.focus == Focus::Find && fd.field == 0).then_some(if missed { P.error_fg } else { P.focus_border });
    // The query's text stops before the toggles that are on (drawn at its right end).
    let qt = Rect { width: iw.saturating_sub(2 * on_count(fd)), ..q };
    fill(f, q, P.input_bg);
    let mut caret_x = input_marked(f, qt, &fd.query, "Find", mark, kit::line_caret(&fd.query, fd.back[0]));
    if mark.is_some() && fd.all {
        select_all(f, qt, &fd.query);
    }
    let on: Vec<&str> = [(ic.case, fd.opts.case), (ic.word, fd.opts.word), (ic.regex, fd.opts.regex)].into_iter().filter(|t| t.1).map(|t| t.0).collect();
    for (k, icon) in on.iter().rev().enumerate() {
        let tr = Rect::new(q.right().saturating_sub(2 + 2 * k as u16), r.y, 1, 1);
        f.render_widget(Span::styled(*icon, Style::new().fg(P.option_fg).bg(P.option_bg)), tr);
    }
    // A terminal has one font size: the count is dimmed to sit back instead.
    let count_st = Style::new().fg(if count == "No results" || fd.invalid { P.error_fg } else { P.dim });
    let shown = fit(&count, cw as usize - 1);
    let cx = r.right().saturating_sub(shown.width() as u16);
    f.render_widget(Span::styled(shown, count_st), Rect::new(cx, r.y, r.right() - cx, 1));
    let mut btns = Vec::new();
    app.ui.find_inputs.push((q, 0));
    if let Some(rep) = &fd.replace {
        let rq = Rect::new(q.x, r.y + 1, iw, 1);
        let x = input_marked(f, rq, rep, "Replace", (app.focus == Focus::Find && fd.field == 1).then_some(P.focus_border), kit::line_caret(rep, fd.back[1]));
        if fd.field == 1 {
            caret_x = x;
        }
        if app.focus == Focus::Find && fd.field == 1 && fd.all {
            select_all(f, rq, rep);
        }
        app.ui.find_inputs.push((rq, 1));
        for (k, (icon, b)) in [(ic.replace, FindBtn::ReplaceOne), (ic.replace_all, FindBtn::ReplaceAll)].into_iter().enumerate() {
            let br = Rect::new(rq.right() + 2 + 2 * k as u16, rq.y, 1, 1);
            f.render_widget(Span::styled(icon, Style::new().fg(P.icon_fg)), br);
            btns.push((br, b));
        }
    }
    if app.focus == Focus::Find {
        crate::ui::caret((caret_x, r.y + u16::from(fd.field == 1)));
    }
    app.ui.find_btns.extend(btns);
}

/// A `w`x`h` rect centred in `area` (`top`: one row below its top), always inside it.
pub(crate) fn centered(area: Rect, w: u16, h: u16, top: bool) -> Rect {
    let (w, h) = (w.min(area.width), h.min(area.height.saturating_sub(u16::from(top))));
    let y = if top { area.y + 1 } else { area.y + (area.height - h) / 2 };
    Rect::new(area.x + (area.width - w) / 2, y, w, h).intersection(area)
}

pub(super) fn quick(app: &mut App, f: &mut Frame, area: Rect, lay: Lay) {
    let fi = app.settings.file_icons.clone();
    let drag = match app.drag {
        Drag::Scroll(sb, _) => Some(sb.target),
        _ => None,
    };
    let hover = app.hover;
    let Some(q) = app.quick.as_mut() else { return };
    let (ph, pv) = lay.s.popup_padding;
    let extra = if lay.comfy { 3 + 2 * pv } else { 0 };
    let pop = centered(area, (area.width * 6 / 10).max(40), (area.height * 6 / 10).max(6 + extra), true);
    f.render_widget(Clear, pop);
    let (inp, list) = if lay.comfy {
        let block = popup_block(P.quick_bg, P.quick_fg, (ph, pv));
        let inner = block.inner(pop);
        f.render_widget(block, pop);
        let inp = Rect::new(inner.x, inner.y, inner.width, 1).intersection(pop);
        (inp, Rect::new(inner.x, inner.y + 2, inner.width, inner.height.saturating_sub(2)).intersection(pop))
    } else {
        f.buffer_mut().set_style(pop, Style::new().bg(P.quick_bg).fg(P.quick_fg));
        let inp = Rect::new(pop.x + 1, pop.y, pop.width.saturating_sub(2), 1).intersection(pop);
        (inp, Rect::new(pop.x, pop.y + 1, pop.width, pop.height.saturating_sub(1)).intersection(pop))
    };
    let ph = if q.commands { "Type the name of a command to run" } else { "Search files by name (append : to go to a line or @ to go to a symbol)" };
    let goto = !q.commands && matches!(q.query.chars().next(), Some(':' | '@'));
    let cx = input_marked(f, inp, &q.query, ph, Some(P.focus_border), kit::line_caret(&q.query, q.back));
    crate::ui::caret((cx, inp.y));
    let lh = list.height.max(1) as usize;
    if q.sel < q.off {
        q.off = q.sel;
    } else if q.sel >= q.off + lh {
        q.off = q.sel + 1 - lh;
    }
    for (k, item) in q.items.iter().skip(q.off).take(lh).enumerate() {
        let rr = Rect::new(list.x, list.y + k as u16, list.width, 1);
        let on = q.off + k == q.sel;
        let (bg, fg) = if on { (P.quick_sel_bg, P.quick_sel_fg) } else { (P.quick_bg, P.quick_fg) };
        if goto {
            row(f, rr, bg, vec![Span::styled(format!(" {item}"), Style::new().fg(fg))]);
            if let Some((_, kind)) = q.goto.get(q.off + k).filter(|(_, kind)| !kind.is_empty()) {
                right(f, rr, vec![Span::styled(format!("{kind} "), Style::new().fg(P.dim))]);
            }
            continue;
        }
        if q.commands {
            row(f, rr, bg, vec![Span::styled(format!(" {item}"), Style::new().fg(fg))]);
            // The user's own key for it first, else the default one.
            let user = app.settings.keybindings.iter().find(|(_, l)| l == item).map(|(c, _)| crate::parse::chord_label(*c));
            if let Some(hint) = user.or_else(|| COMMANDS.iter().find(|c| c.0 == item).filter(|c| !c.2.is_empty()).map(|c| c.2.to_string())) {
                right(f, rr, vec![Span::styled(format!("{hint} "), Style::new().fg(P.dim))]);
            }
            continue;
        }
        let dir = item.rsplit_once('/').map_or("", |(d, _)| d);
        let (glyph, gfg) = file_icon(base(item), &fi);
        row(
            f,
            rr,
            bg,
            vec![
                Span::raw(" "),
                Span::styled(glyph, Style::new().fg(gfg)),
                Span::raw(spaces(lay.s.icon_gap)),
                Span::styled(base(item).to_string(), Style::new().fg(fg)),
                Span::styled(format!("  {dir}"), Style::new().fg(P.dim)),
            ],
        );
    }
    let (n, off) = (q.items.len(), q.off);
    app.ui.quick = pop;
    app.ui.quick_list = list;
    if n > lh {
        // In the padding, one blank column off the rows when there is room;
        // compact: over the rows' last column.
        let x = if lay.comfy { list.right() + u16::from(lay.s.popup_padding.0 >= 2) } else { list.right() - 1 };
        let track = Rect::new(x, list.y, 1, list.height);
        let s = decor::slider(track.height, n, lh, off, n - lh);
        let c = if drag == Some(ScrollTarget::Quick) {
            P.slider_active
        } else if hover.is_some_and(|p| track.contains(p)) {
            P.slider_hover
        } else {
            P.slider
        };
        kit::draw_slider(f, track, s, (n, lh, off, n - lh), c);
        app.ui.scrollbars.push(ScrollHit { track, target: ScrollTarget::Quick, slider: s, max_off: n - lh, page: lh });
    }
}

pub(super) fn prompt(app: &mut App, f: &mut Frame, area: Rect, lay: Lay) {
    let Some(p) = app.prompt.as_ref() else { return };
    // Wide enough for the text and for the button row.
    let buttons: usize = p.buttons.iter().map(|(l, _)| kit::button_w(l) as usize + 2).sum();
    let cw = p.text.iter().map(|t| t.width()).max().unwrap_or(20).max(36).max(buttons) as u16 + 2;
    let (r, body, by) = if lay.comfy {
        // Border, popupPadding, the text, a blank row, the buttons.
        let (ph, pv) = lay.s.popup_padding;
        let r = centered(area, cw + 2 + 2 * ph, p.text.len() as u16 + 4 + 2 * pv, false);
        f.render_widget(Clear, r);
        let block = popup_block(P.widget_bg, P.widget_fg, (ph, pv));
        let inner = block.inner(r);
        f.render_widget(block, r);
        (r, inner, inner.bottom().saturating_sub(1))
    } else {
        let r = centered(area, cw + 2, p.text.len() as u16 + 4, false);
        f.render_widget(Clear, r);
        f.buffer_mut().set_style(r, Style::new().bg(P.widget_bg).fg(P.widget_fg));
        (r, Rect::new(r.x + 1, r.y + 1, r.width - 2, p.text.len() as u16), r.bottom() - 2)
    };
    let lines: Vec<Line> = p
        .text
        .iter()
        .enumerate()
        .map(|(k, t)| {
            let st = if k == 0 { Style::new().fg(P.widget_fg).bold() } else { Style::new().fg(P.widget_fg) };
            Line::styled(if lay.comfy { t.clone() } else { format!(" {t}") }, st)
        })
        .collect();
    f.render_widget(Paragraph::new(lines), Rect::new(body.x, body.y, body.width, p.text.len() as u16).intersection(r));
    let gap = 1 + u16::from(lay.comfy);
    let mut x = if lay.comfy { body.right() + gap } else { r.right() - 1 };
    let mut btns = Vec::new();
    for (i, (label, _)) in p.buttons.iter().enumerate().rev() {
        let bw = kit::button_w(label);
        x = x.saturating_sub(bw + gap);
        // Too small a terminal: a button cut by the edge is drawn (and hit) only where visible.
        let br = Rect::new(x, by, bw, 1).intersection(r);
        if br.is_empty() {
            continue;
        }
        kit::button(f, br, label, if i == p.sel { kit::Look::Primary } else { kit::Look::Secondary }, P.widget_bg, false);
        btns.push((br, i));
    }
    app.ui.prompt_btns = btns;
}
