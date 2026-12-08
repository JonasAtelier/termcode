//! The Settings dialog drawn: its categories, rows and controls, the quick keys' keyboard and the
//! pick list.

use super::*;

fn text(f: &mut Frame, r: Rect, s: &str, style: Style) {
    if r.width > 0 && r.height > 0 {
        f.render_widget(Paragraph::new(crate::ui::fit(s, r.width as usize)).style(style), r);
    }
}

pub fn draw(app: &mut App, f: &mut Frame) {
    let hover = app.hover;
    let Some(d) = app.settings_dlg.as_mut() else {
        return;
    };
    // Over everything: the editor's (or a field's) caret behind it does not show.
    crate::ui::cover();
    d.hits = Hits::default();
    d.graphics.refresh_size();
    let a = f.area();
    let w = a.width.saturating_sub(if a.width >= 50 { 6 } else { 0 }).clamp(1, 108).min(a.width);
    let h = a.height.saturating_sub(if a.height >= 16 { 4 } else { 0 }).clamp(1, 32).min(a.height);
    let preferred = d.position.unwrap_or(Position::new(a.x + (a.width - w) / 2, a.y + (a.height - h) / 2));
    let r = Rect::new(
        preferred.x.clamp(a.x, a.right().saturating_sub(w)),
        preferred.y.clamp(a.y, a.bottom().saturating_sub(h)),
        w,
        h,
    );
    if d.position.is_some() {
        d.position = Some(r.as_position());
    }
    d.hits.area = r;
    f.render_widget(Clear, r);
    let block = popup_block(P.widget_bg, P.widget_fg, (0, 0));
    f.render_widget(block, r);
    if w < 28 || h < 10 {
        text(f, r, "Settings: enlarge terminal", Style::new().fg(P.widget_fg).bg(P.widget_bg));
        return;
    }
    let st = Style::new().fg(P.widget_fg).bg(P.widget_bg);
    let dim = st.fg(P.dim);
    let active = Style::new().fg(P.button_fg).bg(P.button_bg);
    let accent = P.focus_border;
    // The title (dragging it moves the window), a dot while there are unsaved changes.
    d.hits.title = Rect::new(r.x + 1, r.y, w - 5, 1);
    text(f, Rect::new(r.x + 2, r.y, 10, 1), " Settings ", st.add_modifier(Modifier::BOLD));
    if d.dirty() {
        text(f, Rect::new(r.x + 12, r.y, 2, 1), "● ", st.fg(accent));
    }
    d.hits.close = Rect::new(r.right() - 4, r.y, 3, 1);
    text(f, d.hits.close, &format!(" {} ", icons().close), st);
    // The search box, across the top.
    let rows = d.rows();
    let sr = Rect::new(r.x + 2, r.y + 1, w - 4, 1);
    d.hits.search = sr;
    let searching = d.focus == Focus::Search;
    f.render_widget(Clear, sr);
    let count = if d.query.is_empty() { String::new() } else { format!("{} found ", rows.len()) };
    let caret = crate::ui::kit::search_input(f, sr, &d.query, "Search settings  (Ctrl+F)", searching, &count, P.dim, crate::ui::kit::line_caret(&d.query, d.query_back));
    crate::ui::pixels::round_box(f, sr, P.widget_bg);
    if searching {
        crate::ui::caret((caret, sr.y));
    }
    let nav_w = if w >= 64 { 22 } else { 16 };
    let top = r.y + 3;
    let footer_y = r.bottom() - 4;
    let divider_x = r.x + nav_w;
    let border = Style::new().fg(P.widget_border).bg(P.widget_bg);
    text(f, Rect::new(r.x + 1, top - 1, w - 2, 1), &icons().border[4].repeat((w - 2) as usize), border);
    text(f, Rect::new(r.x + 1, footer_y, w - 2, 1), &icons().border[4].repeat((w - 2) as usize), border);
    for y in top..footer_y {
        text(f, Rect::new(divider_x, y, 1, 1), icons().border[5], border);
    }
    for (x, y, glyph) in [(divider_x, top - 1, "┬"), (divider_x, footer_y, "┴"), (r.x, top - 1, "├"), (r.right() - 1, top - 1, "┤"), (r.x, footer_y, "├"), (r.right() - 1, footer_y, "┤")] {
        text(f, Rect::new(x, y, 1, 1), if crate::theme::ascii() { "+" } else { glyph }, border);
    }
    // The categories, each with how many settings it has (a search: how many it found).
    let q = d.query.trim().to_lowercase();
    let nav_count = (footer_y.saturating_sub(top + 1)).max(1) as usize;
    let nav_off = d.category.saturating_sub(nav_count - 1);
    for (slot, (i, label)) in CATEGORIES.iter().enumerate().skip(nav_off).take(nav_count).enumerate() {
        let y = top + 1 + slot as u16;
        if y >= footer_y {
            break;
        }
        let n = FIELDS.iter().filter(|f| f.category == i && (q.is_empty() || found(f, &q))).count();
        // Fonts has a page, not settings: no count.
        let page = i == FONTS && q.is_empty();
        let row = Rect::new(r.x + 1, y, nav_w - 1, 1);
        let current = i == d.category && q.is_empty();
        let style = if current && d.focus == Focus::Categories {
            active
        } else if current {
            st.bg(P.list_inactive_bg).add_modifier(Modifier::BOLD)
        } else if n == 0 && !page {
            dim
        } else {
            st
        };
        fill(f, row, style.bg.unwrap_or(P.widget_bg));
        let count = if page { String::new() } else { format!("{n} ") };
        // The name cut (with "…") before its count, a blank between them.
        let room = (row.width as usize).saturating_sub(count.width() + 1);
        text(f, Rect::new(row.x, y, room as u16, 1), &format!(" {label}"), style);
        text(f, Rect::new(row.right() - count.width() as u16, y, count.width() as u16, 1), &count, style.fg(if current && d.focus == Focus::Categories { P.button_fg } else { P.dim }));
        if current {
            crate::ui::pixels::round_box(f, row, P.widget_bg);
        }
        d.hits.categories.push((row, i));
    }
    // More than fit (a small window): a slider says so, the wheel goes through them.
    d.hits.nav = Rect::new(r.x + 1, top + 1, nav_w - 1, nav_count as u16);
    if CATEGORIES.len() > nav_count {
        crate::ui::kit::slider(f, Rect::new(divider_x - 1, top + 1, 1, nav_count as u16), CATEGORIES.len(), nav_count, nav_off);
    }
    // The settings: a heading (the category, or the search), then each one as VS Code lists
    // them: its name (a bar left of it when set in the file), what it does, its control.
    let mut content = Rect::new(divider_x + 3, top + 1, w.saturating_sub(nav_w + 6), footer_y.saturating_sub(top + 1));
    let graphics = d.graphics.enabled() && !d.confirm && d.dropdown.is_none();
    // The palettes beside Appearance's settings (a search finding only those too).
    let appearance = !rows.is_empty() && rows.iter().all(|&row| FIELDS[row].category == 0);
    let preview = (appearance && graphics && content.width >= 65 && content.height >= 17).then(|| {
        let area = Rect::new(content.right() - 26, content.y, 26, content.height);
        content.width -= 29;
        area
    });
    let heading = if q.is_empty() { CATEGORIES[d.category].to_string() } else { format!("Search: {}", d.query.trim()) };
    text(f, Rect::new(content.x, content.y, content.width, 1), &heading, st.add_modifier(Modifier::BOLD).fg(P.sidebar_title));
    content = Rect::new(content.x, content.y + 2, content.width, content.height.saturating_sub(2));
    d.hits.content = content;
    let mut keyboard = None;
    if rows.is_empty() && d.fonts_page() {
        let focus = (d.focus == Focus::Fields).then_some(d.selected);
        let pictures = !d.confirm;
        d.fonts.get_or_insert_with(FontPage::load).draw(f, content, focus, &mut d.graphics, pictures);
    } else if rows.is_empty() {
        text(f, Rect::new(content.x, content.y, content.width, 1), "No settings found.", dim);
    } else {
        d.selected = d.selected.min(rows.len() - 1);
        // Each setting its rows (the keyboard more); the list starts where the chosen one shows whole.
        let quick_h = 3 + board_h(&d.quick());
        let field_h = |row: usize| if FIELDS[row].key == QUICK { quick_h } else { FIELD_H };
        d.scroll = d.scroll.min(d.selected);
        // A key's command list opens under the keyboard: the keyboard goes to the top.
        if d.board.as_ref().is_some_and(|b| b.pick.is_some()) {
            d.scroll = d.selected;
        }
        while d.scroll < d.selected && rows[d.scroll..=d.selected].iter().map(|&r| field_h(r)).sum::<u16>() > content.height + 1 {
            d.scroll += 1;
        }
        let mut y = content.y;
        let mut shown = 0;
        for &row in rows.iter().skip(d.scroll) {
            let fh = field_h(row);
            if shown > 0 && y + fh - 1 > content.bottom() {
                break;
            }
            shown += 1;
            let field = &FIELDS[row];
            let selected = rows[d.selected] == row && d.focus == Focus::Fields;
            // Within the list: a setting taller than it (the quick keys' keyboard in a small
            // window) is cut at its bottom, not drawn past the window.
            let shown_h = (fh - 1).min(content.bottom().saturating_sub(y));
            let block = Rect::new(content.x - 1, y, content.width + 1, shown_h);
            if selected {
                fill(f, block, P.list_inactive_bg);
            }
            let bg = if selected { P.list_inactive_bg } else { P.widget_bg };
            let row_st = st.bg(bg);
            if d.is_set(row) {
                for yy in y..(y + fh - 1).min(content.bottom()) {
                    text(f, Rect::new(content.x - 2, yy, 1, 1), "▎", st.fg(accent));
                }
            }
            // "Category: Name" in a search, as VS Code shows where a setting lives.
            let name = if q.is_empty() { field.label.to_string() } else { format!("{}: {}", CATEGORIES[field.category], field.label) };
            text(f, Rect::new(content.x, y, content.width, 1), &name, row_st.add_modifier(Modifier::BOLD).fg(if selected { accent } else { P.widget_fg }));
            text(f, Rect::new(content.x, y + 1, content.width, 1), describe(field.key), row_st.fg(P.dim));
            let control = Rect::new(content.x, y + 2, content.width, 1);
            let value = d.value(row);
            let input = Style::new().fg(P.input_fg).bg(P.input_bg);
            match field.kind {
                Check(default) => {
                    let on = value.as_bool().unwrap_or(default);
                    if graphics && d.graphics.pixel_controls() {
                        // A real switch, in pixels, where the terminal draws pictures.
                        d.graphics.switch(f, Rect::new(control.x, control.y, 4, 1), on, selected, [bg, if on { P.button_bg } else { P.widget_border }, P.button_fg]);
                        text(f, Rect::new(control.x + 5, control.y, control.width.saturating_sub(5), 1), if on { "Enabled" } else { "Disabled" }, row_st);
                    } else {
                        crate::ui::kit::check(f, control, (control.x, control.y), on, if on { "Enabled" } else { "Disabled" });
                    }
                    d.hits.rows.push((Rect::new(content.x, y, content.width, FIELD_H - 1), Rect::new(control.x, control.y, control.width.min(14), 1), row));
                }
                Number(lo, hi, default) => {
                    let n = value.as_u64().unwrap_or(default as u64).clamp(lo as u64, hi as u64);
                    let track_w = control.width.saturating_sub(8).clamp(4, 30);
                    let track = Rect::new(control.x, control.y, track_w, 1);
                    let pos = ((n - lo as u64) * track_w.saturating_sub(1) as u64 / (hi - lo).max(1) as u64) as u16;
                    let (fill_c, rest) = if crate::theme::ascii() { ("=", "-") } else { ("━", "─") };
                    text(f, Rect::new(track.x, track.y, pos, 1), &fill_c.repeat(pos as usize), row_st.fg(accent));
                    text(f, Rect::new(track.x + pos, track.y, 1, 1), if crate::theme::ascii() { "O" } else { "●" }, row_st.fg(if selected { accent } else { P.widget_fg }));
                    text(f, Rect::new(track.x + pos + 1, track.y, track_w - pos - 1, 1), &rest.repeat((track_w - pos - 1) as usize), row_st.fg(P.widget_border));
                    let num = format!(" {n} ");
                    let num_r = Rect::new(track.right() + 2, control.y, num.width() as u16, 1);
                    text(f, num_r, &num, input);
                    crate::ui::pixels::round_box(f, num_r, bg);
                    if !crate::theme::ascii() {
                        let under = track.positions().map(|p| f.buffer_mut()[p].bg).collect();
                        let shape = crate::ui::pixels::Shape::Range { pos, fill: accent, rest: P.widget_border, knob: if selected { accent } else { P.widget_fg } };
                        crate::ui::pixels::ask(f, track, shape, under);
                    }
                    d.hits.rows.push((Rect::new(content.x, y, content.width, FIELD_H - 1), track, row));
                }
                Choice(options) => {
                    let wide = options.iter().map(|o| o.width()).max().unwrap_or(4).max(d.display(row).width()) + 5;
                    let r2 = Rect::new(control.x, control.y, (wide as u16).min(control.width), 1);
                    let shown = format!(" {:<w$} {} ", crate::ui::fit(&d.display(row), wide - 5), icons().chev_down, w = wide - 5);
                    text(f, r2, &shown, input);
                    crate::ui::pixels::round_box(f, r2, bg);
                    d.hits.rows.push((Rect::new(content.x, y, content.width, FIELD_H - 1), r2, row));
                }
                Json(_) if field.key == QUICK => {
                    let at = Rect::new(control.x, control.y, control.width, content.bottom().saturating_sub(control.y));
                    let frame = draw_keyboard(d, f, at, hover);
                    keyboard = Some(frame);
                    d.hits.rows.push((Rect::new(content.x, y, content.width, shown_h), frame, row));
                }
                Text(_) | Json(_) => {
                    let r2 = Rect::new(control.x, control.y, control.width.min(56), 1);
                    if let Some(e) = d.edit.as_ref().filter(|e| e.row == row) {
                        let room = r2.width.saturating_sub(2) as usize;
                        let before = &e.text[..e.cursor];
                        let tail: String = before.chars().rev().take(room.saturating_sub(1)).collect::<Vec<_>>().into_iter().rev().collect();
                        fill(f, r2, P.input_bg);
                        let style = if e.all { active } else { input };
                        text(f, Rect::new(r2.x + 1, r2.y, r2.width - 1, 1), &format!("{tail}{}", &e.text[e.cursor..]), style);
                        crate::ui::caret((r2.x + 1 + tail.width() as u16, r2.y));
                        text(f, Rect::new(r2.x - 1, r2.y, 1, 1), "▏", st.fg(accent));
                    } else {
                        fill(f, r2, P.input_bg);
                        text(f, Rect::new(r2.x + 1, r2.y, r2.width - 1, 1), &d.display(row), input);
                    }
                    d.hits.rows.push((Rect::new(content.x, y, content.width, FIELD_H - 1), r2, row));
                    crate::ui::pixels::round_box(f, r2, bg);
                }
            }
            if selected {
                crate::ui::pixels::round_box(f, block, P.widget_bg);
            }
            y += fh;
        }
        // A scrollbar when they do not all fit.
        if rows.len() > shown && content.height > 0 {
            crate::ui::kit::slider(f, Rect::new(r.right() - 2, content.y, 1, content.height), rows.len(), shown, d.scroll);
        }
    }
    if let Some(area) = preview {
        if !d.palette.as_ref().is_some_and(|(draft, _)| draft == &d.draft) {
            let palette = settings::resolve(&d.draft).map(|s| {
                crate::theme::build_pal(s.theme.json["colors"].as_object().unwrap_or(&Map::new()))
            });
            d.palette = Some((d.draft.clone(), palette));
        }
        let saved = crate::theme::build_pal(d.baseline.theme.json["colors"].as_object().unwrap_or(&Map::new()));
        for (i, label) in ["Draft palette", "Saved palette"].iter().enumerate() {
            let y = area.y + i as u16 * 9;
            text(f, Rect::new(area.x, y, area.width, 1), label, dim);
            let card = Rect::new(area.x, y + 1, area.width, 7);
            let palette = if i == 1 { Ok(&saved) } else { d.palette.as_ref().unwrap().1.as_ref() };
            match palette {
                Ok(p) => d.graphics.palette(f, card, i == 1, p),
                Err(e) => {
                    f.render_widget(Paragraph::new(format!("Preview unavailable: {e}")).wrap(ratatui::widgets::Wrap { trim: true }).style(st), card);
                }
            }
        }
    }
    // The footer: the setting's key and what last happened; the keys; Apply and Save.
    let key = rows.get(d.selected).map(|&row| FIELDS[row].key.replace('/', ".")).unwrap_or_default();
    // (A terminal termcode cannot tell has no Use: the start note there.)
    let line1 = if d.fonts_page() && d.note == START_NOTE && d.fonts.as_ref().is_some_and(|p| p.controls() > 1) {
        // Save, beside it, is Use here (other settings changed saved first). (What Save did
        // shows instead.)
        "Save or Use writes the terminal's config; Apply is for the other settings.".to_string()
    } else if d.note.is_empty() || key.is_empty() {
        format!("{key}{}", d.note)
    } else {
        format!("{key}  ·  {}", d.note)
    };
    text(f, Rect::new(r.x + 2, footer_y + 1, w.saturating_sub(4), 1), &line1, dim);
    let keys = if d.board.is_some() {
        "Arrows choose a key · Enter changes it · Esc back"
    } else if d.fonts_page() {
        d.fonts.as_ref().map_or("", FontPage::keys_hint)
    } else {
        "Tab moves · ↑↓ choose · ←→ change · Enter edits · Esc closes"
    };
    text(f, Rect::new(r.x + 2, footer_y + 2, w.saturating_sub(26), 1), keys, dim);
    let selected_row = rows.get(d.selected).copied().unwrap_or(0);
    for (index, label, focus) in [(0, "Apply", Focus::Apply), (1, "Save", Focus::Save)] {
        let button = Rect::new(r.right() - 21 + index as u16 * 10, footer_y + 2, 9, 1);
        crate::ui::kit::button(f, button, label, if index == 1 { Look::Primary } else { Look::Secondary }, P.widget_bg, d.focus == focus);
        d.hits.buttons.push((button, index));
    }
    // A quick key's command list over all of it, the footer too (drawn after it, so it
    // stays whole on top).
    if let Some(frame) = keyboard {
        draw_pick(d, f, frame, r);
    }
    // The Fonts page's list or question, over all of it too.
    if d.fonts_page() {
        if let Some(p) = d.fonts.as_mut() {
            p.draw_popups(f, r);
        }
    }
    if let Some(option) = d.dropdown {
        if let Choice(options) = FIELDS[selected_row].kind {
            if let Some((_, control, _)) = d.hits.rows.iter().find(|(_, _, row)| *row == selected_row).copied() {
                let height = (options.len() as u16 + 2).min(h - 4);
                let popup =
                    Rect::new(control.x, (control.y + 1).min(r.bottom() - height - 1), control.width.min(30), height);
                f.render_widget(Clear, popup);
                f.render_widget(
                    popup_block(P.widget_bg, P.widget_fg, (0, 0)),
                    popup,
                );
                let visible = height.saturating_sub(2) as usize;
                let off = option.saturating_sub(visible.saturating_sub(1));
                for (i, label) in options.iter().enumerate().skip(off).take(visible) {
                    let row = Rect::new(popup.x + 1, popup.y + 1 + (i - off) as u16, popup.width.saturating_sub(2), 1);
                    text(f, row, &format!(" {label}"), if i == option { active } else { st });
                    d.hits.options.push((row, i));
                }
            }
        }
    }
    if d.confirm {
        let cw = w.saturating_sub(4).min(66);
        let ch = 7;
        let pop = Rect::new(r.x + (w - cw) / 2, r.y + (h - ch) / 2, cw, ch);
        f.render_widget(Clear, pop);
        f.render_widget(popup_block(P.widget_bg, P.widget_fg, (0, 0)), pop);
        text(f, Rect::new(pop.x + 2, pop.y + 1, cw - 4, 1), "Unsaved settings", st.bold());
        text(f, Rect::new(pop.x + 2, pop.y + 2, cw - 4, 1), "Save changes? Discard also rolls back the preview.", st);
        d.hits.buttons.clear();
        let bw = ((cw - 6) / 3).min(9);
        let bx = pop.right() - 2 - (3 * bw + 2);
        for (index, label) in ["Cancel", "Discard", "Save"].iter().enumerate() {
            let button = Rect::new(bx + index as u16 * (bw + 1), pop.y + 4, bw, 1);
            crate::ui::kit::button(f, button, label, if index == d.confirm_selected { Look::Primary } else { Look::Secondary }, P.widget_bg, false);
            d.hits.buttons.push((button, index));
        }
    }
}

/// Where a panel `w`×`h` opens for the key at `key`: under it, or over it when the dialog
/// `dlg` has no room below; inside the dialog's frame.
fn below(key: Rect, w: u16, h: u16, dlg: Rect) -> Rect {
    let w = w.min(dlg.width.saturating_sub(2));
    let x = key.x.min(dlg.right().saturating_sub(w + 1)).max(dlg.x + 1);
    let y = if key.bottom() + h < dlg.bottom() { key.bottom() } else { key.y.saturating_sub(h).max(dlg.y + 1) };
    Rect::new(x, y, w, h.min(dlg.height.saturating_sub(2)))
}

/// A key on the drawn keyboard (a key settings.json names that is not, F5 or Ctrl+X,
/// gets a row of its own under it).
fn on_board((code, mods): Chord) -> bool {
    mods.is_empty()
        && match code {
            KeyCode::Char(c) => c == ' ' || BOARD.iter().any(|(_, row)| row.contains(c)),
            KeyCode::Left | KeyCode::Right | KeyCode::Up | KeyCode::Down => true,
            _ => false,
        }
}

/// The keyboard's rows: its frame, its title, five rows of keys a blank row apart, and a
/// row for keys off the board when settings.json names some.
fn board_h(quick: &[(Chord, String)]) -> u16 {
    12 + if quick.iter().all(|(c, _)| on_board(*c)) { 0 } else { 2 }
}

/// The quick keys as a keyboard in a frame at `at`: a key with a command in the button
/// colour, a free one plain, the one the arrows chose white; what the key pointed at (or
/// chosen) runs on the frame's bottom line. Its frame.
fn draw_keyboard(d: &mut Dialog, f: &mut Frame, at: Rect, hover: Option<Position>) -> Rect {
    let quick = d.quick();
    let defaults = settings::prefix_keys(None).unwrap_or_default();
    let cmd_of = |keys: &[(Chord, String)], c: Chord| keys.iter().find(|(k, _)| *k == c).map(|(_, n)| n.clone());
    let sel = d.board.as_ref().map(|b| b.sel);
    // Keys 3 cells wide, a blank between them where it fits.
    let step = 3 + u16::from(at.width >= 60);
    // Under its title row.
    let (x0, y0) = (at.x + 2, at.y + 2);
    let none = KeyModifiers::NONE;
    let mut keys: Vec<(Rect, Chord, String)> = Vec::new();
    for (i, (indent, row)) in BOARD.iter().enumerate() {
        for (j, ch) in row.chars().enumerate() {
            keys.push((Rect::new(x0 + indent + j as u16 * step, y0 + 2 * i as u16, 3, 1), (KeyCode::Char(ch), none), ch.to_uppercase().collect()));
        }
    }
    let space = Rect::new(x0 + 4 + 2 * step, y0 + 8, 6 * step - 1, 1);
    keys.push((space, (KeyCode::Char(' '), none), "Space".into()));
    for (i, (code, label)) in [(KeyCode::Left, "←"), (KeyCode::Up, "↑"), (KeyCode::Down, "↓"), (KeyCode::Right, "→")].into_iter().enumerate() {
        keys.push((Rect::new(space.right() + 2 + i as u16 * step, space.y, 3, 1), (code, none), label.into()));
    }
    let mut x = x0;
    for (c, _) in quick.iter().filter(|(c, _)| !on_board(*c)) {
        let label = crate::parse::chord_label(*c);
        let w = label.width() as u16 + 2;
        keys.push((Rect::new(x, y0 + 10, w, 1), *c, label));
        x += w + 1;
    }
    let right = keys.iter().map(|k| k.0.right()).max().unwrap_or(x0);
    let frame = Rect::new(at.x, at.y, (right + 2 - at.x).min(at.width), board_h(&quick)).intersection(Rect::new(at.x, at.y, at.width, at.height.max(1)));
    // The keyboard's case: the editor's colour, a free key lighter, so each kind stands apart.
    let case = P.editor_bg;
    let lit = crate::ui::kit::lit_fg();
    let Color::Rgb(lr, lg, lb) = lit else { return frame };
    let free = Rgba(lr, lg, lb, 255).alpha(0.16).over(case);
    let free_hot = Rgba(lr, lg, lb, 255).alpha(0.3).over(case);
    let st = Style::new().fg(P.widget_fg).bg(case);
    let swatch = if crate::theme::ascii() { "#" } else { "■" };
    let prefix = match d.draft.get("termcode.prefix").and_then(Value::as_str).unwrap_or(settings::DEFAULT_PREFIX) {
        "" => " The prefix is off ".to_string(),
        p => format!(" {}, then ", crate::parse::parse_chord(p).map_or_else(|_| p.to_string(), crate::parse::chord_label)),
    };
    let legend = Line::from(vec![
        Span::styled(swatch, st.fg(P.button_bg)),
        Span::styled(" runs a command  ", st.fg(P.dim)),
        Span::styled(swatch, st.fg(free)),
        Span::styled(" free ", st.fg(P.dim)),
    ])
    .right_aligned();
    let pointed = hover.and_then(|p| keys.iter().find(|k| k.0.contains(p)).map(|k| k.1)).or(sel);
    let info = match pointed {
        Some(c) => {
            let what = cmd_of(&quick, c);
            let was = cmd_of(&defaults, c);
            let mut spans = vec![
                Span::styled(format!(" {}  ", crate::parse::chord_label(c)), st.fg(P.focus_border).bold()),
                Span::styled(what.clone().unwrap_or_else(|| "No command".into()), st),
            ];
            if what != was {
                spans.push(Span::styled(format!("  (default: {})", was.as_deref().unwrap_or("none")), st.fg(P.dim)));
            }
            spans.push(Span::styled(" ", st));
            Line::from(spans)
        }
        None => Line::styled(" Point at a key to see its command; click it to change it ", st.fg(P.dim)),
    };
    f.render_widget(popup_block(case, P.widget_fg, (0, 0)).title_bottom(info), frame);
    // Its title inside (the prefix), the legend beside it where it fits (a narrow window:
    // the prefix alone).
    let head = Rect::new(frame.x + 1, frame.y + 1, frame.width.saturating_sub(2), 1).intersection(frame);
    f.render_widget(Span::styled(prefix.clone(), st.fg(P.sidebar_title).bold()), head);
    if usize::from(frame.width) >= prefix.width() + legend.width() + 4 {
        f.render_widget(legend, head);
    }
    let inner = Rect::new(frame.x + 1, frame.y + 1, frame.width.saturating_sub(2), frame.height.saturating_sub(2));
    for (r, c, label) in keys {
        if r.right() > inner.right() || r.bottom() > inner.bottom() {
            continue;
        }
        let bound = cmd_of(&quick, c).is_some();
        // Noted as a button: lit under the pointer, pressed while held.
        let kit = crate::ui::kit::look_at(if bound { Look::Primary } else { Look::Secondary }, r);
        let style = if sel == Some(c) {
            Style::new().fg(P.editor_bg).bg(lit).bold()
        } else if bound {
            kit
        } else {
            Style::new().fg(P.widget_fg).bg(if crate::ui::kit::hot(r) { free_hot } else { free })
        };
        let bg = style.bg.unwrap_or(free);
        fill(f, r, bg);
        let t = crate::ui::fit(&label, r.width.saturating_sub(2) as usize);
        text(f, Rect::new(r.x + r.width.saturating_sub(t.width() as u16) / 2, r.y, t.width() as u16, 1), &t, style);
        crate::ui::kit::round_ends(f, r, bg, case);
        d.hits.keys.push((r, c));
    }
    frame
}

/// The chosen key's command list, under the keyboard `frame`: a box to find a command,
/// "none", then the commands; the key's own marked.
fn draw_pick(d: &mut Dialog, f: &mut Frame, frame: Rect, dlg: Rect) {
    let Some((sel, query, at, back)) = d.board.as_ref().and_then(|b| b.pick.as_ref().map(|p| (b.sel, p.query.clone(), p.at, p.back))) else { return };
    let Some(kr) = d.hits.keys.iter().find(|k| k.1 == sel).map(|k| k.0) else { return };
    let st = Style::new().fg(P.widget_fg).bg(P.widget_bg);
    let items = pick_items(&query);
    let at = at.min(items.len().saturating_sub(1));
    if let Some(p) = d.board.as_mut().and_then(|b| b.pick.as_mut()) {
        p.at = at;
    }
    // Under the keyboard, over what follows it (the footer too); over it only when there is no room.
    let room = dlg.bottom().saturating_sub(frame.bottom() + 1);
    let w = 52.min(dlg.width.saturating_sub(2));
    let x = kr.x.saturating_sub(2).min(dlg.right().saturating_sub(w + 1)).max(dlg.x + 1);
    // As tall as its commands need (its title, box, a blank, them), 15 rows at most.
    let want = (items.len() as u16 + 5).clamp(8, 15);
    let panel = if room >= 6 { Rect::new(x, frame.bottom(), w, room.min(want)) } else { below(Rect::new(x, frame.y, kr.width, frame.height), w, want, dlg) };
    f.render_widget(Clear, panel);
    let title = Span::styled(format!("{} runs", crate::parse::chord_label(sel)), st.fg(P.sidebar_title).bold());
    let block = popup_block(P.widget_bg, P.widget_fg, (1, 0));
    let inner = block.inner(panel);
    f.render_widget(block, panel);
    let inner = crate::ui::kit::title_row(f, inner, title);
    d.hits.pick = panel;
    // What it covers takes no clicks (Apply and Save under it).
    d.hits.buttons.retain(|(b, _)| !b.intersects(panel));
    if inner.height < 3 {
        return;
    }
    let input = Rect::new(inner.x, inner.y, inner.width, 1);
    let caret = crate::ui::kit::search_input(f, input, &query, "Type to find a command", true, "", P.dim, crate::ui::kit::line_caret(&query, back));
    crate::ui::caret((caret, input.y));
    let list = Rect::new(inner.x, inner.y + 2, inner.width, inner.height - 2);
    let cur = d.quick().into_iter().find(|(c, _)| *c == sel).map(|(_, n)| n).unwrap_or_default();
    let off = at.saturating_sub(list.height as usize - 1);
    let active = Style::new().fg(P.button_fg).bg(P.button_bg);
    for (i, item) in items.iter().enumerate().skip(off).take(list.height as usize) {
        let row = Rect::new(list.x, list.y + (i - off) as u16, list.width, 1);
        let style = if i == at { active } else { st };
        let mark = if *item == cur { "● " } else { "  " };
        fill(f, row, style.bg.unwrap_or(P.widget_bg));
        text(f, row, &format!("{mark}{}", if item.is_empty() { "None (a free key)" } else { item }), style);
        d.hits.picks.push((row, item.clone()));
    }
    if items.len() > list.height as usize {
        crate::ui::kit::slider(f, Rect::new(panel.right() - 1, list.y, 1, list.height), items.len(), list.height as usize, off);
    }
}
