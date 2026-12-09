use super::*;

#[test]
fn caps_round_off_a_box_sliders_sit_to_the_pixel_and_a_tick_shows() {
    let fill = Color::Rgb(0, 120, 212);
    let under = Color::Rgb(30, 30, 30);
    let cap = paint(Shape::Cap { right: false, fill, under }, 8, 16, (8, 16));
    assert_eq!(cap.get_pixel(0, 0)[3], 0, "the corner is cut");
    assert_eq!(*cap.get_pixel(7, 8), image::Rgba([0, 120, 212, 255]), "the inside is the button's");
    assert_eq!(cap.get_pixel(0, 8)[3], 255, "a rounded corner, not a half circle: the middle of the edge is filled");
    let right = paint(Shape::Cap { right: true, fill, under }, 8, 16, (8, 16));
    assert_eq!((right.get_pixel(7, 0)[3], right.get_pixel(0, 0)[3]), (0, 255), "mirrored");
    // A slider from 20 px down for 30 px: clear above and below, its colour's alpha within.
    let s = paint(Shape::Slider { start: 20.0, len: 30.0, color: Rgba(200, 200, 200, 102), top: 0 }, 8, 64, (8, 16));
    assert_eq!((s.get_pixel(4, 10)[3], s.get_pixel(4, 35)[3], s.get_pixel(4, 60)[3]), (0, 102, 0));
    let on = paint(Shape::Check { on: true, fill, mark: Color::Rgb(255, 255, 255), under, round: false }, 24, 16, (8, 16));
    let off = paint(Shape::Check { on: false, fill, mark: Color::Rgb(255, 255, 255), under, round: false }, 24, 16, (8, 16));
    let white = |i: &RgbaImage| i.pixels().filter(|p| p[0] > 200 && p[1] > 200 && p[3] > 200).count();
    assert!(white(&on) > 6 && white(&off) == 0, "the tick only when ticked");
}

#[test]
fn shapes_go_over_the_kits_cells_but_never_over_what_was_drawn_on_them() {
    let d = std::env::temp_dir().join(format!("termcode-pixels-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let mut app = App::new(d.clone(), None);
    app.media.kitty_for_tests();
    let mut t = Terminal::new(ratatui::backend::TestBackend::new(20, 6)).unwrap();
    let mut out = None;
    t.draw(|f| {
        begin(Some((8, 16)));
        let under = Color::Rgb(30, 30, 30);
        crate::ui::kit::button(f, Rect::new(0, 0, 8, 1), "Save", crate::ui::kit::Look::Primary, under, false);
        crate::ui::kit::button(f, Rect::new(0, 1, 8, 1), "Undo", crate::ui::kit::Look::Primary, under, false);
        crate::ui::kit::slider(f, Rect::new(19, 0, 1, 6), 100, 20, 50);
        // A popup drawn later over the second button's right end.
        f.buffer_mut()[(7, 1)].set_symbol("X");
        place(&mut app, f);
        out = Some(f.buffer_mut().clone());
    })
    .unwrap();
    let b = out.take().unwrap();
    let pic = |x: u16, y: u16| b[(x, y)].symbol().contains('\u{10EEEE}');
    assert!(pic(0, 0) && pic(7, 0) && pic(0, 1), "the buttons' ends, in pixels");
    assert_eq!(b[(7, 1)].symbol(), "X", "what is in front stays");
    assert_eq!(pic(3, 0), text_font().is_some(), "the label in the picture where the terminal's font is, else text");
    assert_eq!(b[(0, 0)].bg, Color::Rgb(30, 30, 30), "round the end, the surface behind");
    assert!((0..6).any(|y| pic(19, y)) && !(0..6).all(|y| pic(19, y)), "the slider, in pixels, only where it is");
    // Text the kit drew as spans (a badge), and bars written as text: found in the frame.
    let mut t = Terminal::new(ratatui::backend::TestBackend::new(40, 4)).unwrap();
    t.draw(|f| {
        begin(Some((8, 16)));
        let under = Color::Rgb(30, 30, 30);
        f.render_widget(Line::from(crate::ui::kit::badge(3, under)), Rect::new(0, 0, 5, 1));
        f.render_widget(Line::raw("80% ████████░░ done"), Rect::new(0, 1, 40, 1));
        f.render_widget(Line::raw("FLASH ██████████████████████░░ 92%"), Rect::new(0, 2, 40, 1));
        f.render_widget(Line::raw("art ██░ not a bar"), Rect::new(0, 3, 40, 1));
        place(&mut app, f);
        out = Some(f.buffer_mut().clone());
    })
    .unwrap();
    let b = out.unwrap();
    let pic = |x: u16, y: u16| b[(x, y)].symbol().contains('\u{10EEEE}');
    assert!(pic(0, 0) && b[(1, 0)].symbol() == "3" && pic(2, 0), "the badge's caps in pixels, its count text");
    assert!((4..14).all(|x| pic(x, 1)), "a progress bar of 10 cells");
    assert!((6..30).all(|x| pic(x, 2)), "a memory region's bar of 24 cells");
    assert!(!pic(4, 3) && b[(4, 3)].symbol() == "█", "a short run stays text");
    std::fs::remove_dir_all(&d).unwrap();
}

const MONO: &[u8] = include_bytes!("../../assets/fonts/TermcodeMonoDraft-Regular.ttf");

#[test]
fn a_buttons_picture_has_room_above_and_below_its_label_centred_and_pressed_a_pixel_lower() {
    let font = fontdue::Font::from_bytes(MONO, fontdue::FontSettings::default()).unwrap();
    let (fill, fg) = (Color::Rgb(0, 120, 212), Color::Rgb(255, 255, 255));
    let body = |held| paint(Shape::Button { label: String::new(), fill, fg, held }, 72, 16, (8, 16));
    let row = |i: &RgbaImage, y| (0..72).map(|x| i.get_pixel(x, y)[3]).max().unwrap();
    let m = button_margin((8, 16)) as u32;
    let up = body(false);
    assert!((0..m).chain(16 - m..16).all(|y| row(&up, y) == 0) && row(&up, m) == 255 && row(&up, 15 - m) == 255, "{m} px clear above and below");
    assert_eq!(*up.get_pixel(36, 8), image::Rgba([0, 120, 212, 255]));
    assert!(up.get_pixel(0, m)[3] < 128, "its corners rounded");
    let down = body(true);
    assert_eq!((row(&down, m), row(&down, 16 - m)), (0, 255), "held: the body a pixel lower");
    // The room: half what the cell has past the text's line (adjust-cell-height's), 1 px to ch/8.
    assert_eq!((margin(22.0, 18.48), margin(18.0, 18.48), margin(40.0, 18.48)), (2.0, 1.0, 5.0));
    // The label: in its colour (the body has no red), centred to the pixel; held, a pixel lower.
    let face = (font.clone(), None, (1.0, 0.0));
    let ink = |img: &RgbaImage| {
        let px: Vec<(u32, u32)> = img.enumerate_pixels().filter(|(_, _, p)| p[0] > 0).map(|(x, y, _)| (x, y)).collect();
        let (xs, ys) = (px.iter().map(|p| p.0), px.iter().map(|p| p.1));
        (px.len(), xs.clone().min().unwrap(), xs.max().unwrap(), ys.clone().min().unwrap(), ys.max().unwrap())
    };
    let label = |held| {
        let mut img = body(held);
        draw_label(&mut img, &face, "Monitor", fg, held, (8, 16));
        ink(&img)
    };
    let (n, x0, x1, y0, y1) = label(false);
    assert!(n > 40 && (x0 + x1 + 1).abs_diff(72) <= 4, "drawn, centred: {x0}..{x1}");
    assert!(y0 >= 2 && y1 < 16, "inside the picture: {y0}..{y1}");
    assert_eq!(label(true), (n, x0, x1, y0 + 1, y1 + 1));
    // No picture where it would not read: too narrow, a character the font lacks.
    assert!(fits(&font, "Monitor", 9) && !fits(&font, "Monitor", 8) && !fits(&font, "Mon\u{10FFFD}", 9));
    // The terminal's own size where its config's makes these cells: JetBrains Mono's advance
    // and line a pixel of size, 10.5 pt at 96 dpi (14 px), adjust-cell-height 20%: 8x22.
    let jbm = (0.6, 1.32);
    assert_eq!(own_px(105, jbm, (8, 22), (1.2, 0.0)), Some(14.0));
    // Zoomed out a step (Ctrl+-: 9.5 pt, 8x20): 10.5 pt no longer makes these cells.
    assert_eq!((own_px(105, jbm, (8, 20), (1.2, 0.0)), own_px(95, jbm, (8, 20), (1.2, 0.0)).map(|p| (p * 100.0).round())), (None, Some(1267.0)));
    assert_eq!((own_px(105, jbm, (8, 18), (1.0, 0.0)), own_px(105, jbm, (17, 37), (1.0, 0.0)), own_px(105, jbm, (8, 20), (1.0, 2.0))), (Some(14.0), Some(28.0), Some(14.0)));
    // A size whose characters run past their cells (as 14 px JetBrains Mono's 8.4 in 8)...
    let (a, l) = (font.metrics('M', 1.0).advance_width, font.horizontal_line_metrics(1.0).unwrap().new_line_size);
    let pt = (80..200).find(|&t| (0.3..0.5).contains(&(a * f32::from(t) / 7.5).fract())).unwrap();
    let px = f32::from(pt) / 7.5;
    let (cw, ch) = ((a * px).round() as u16, ((l * px).round() * 1.2).round() as u16);
    let face = (font.clone(), Some(pt), (1.2, 0.0));
    assert_eq!(text_px(&face, (cw, ch)), px, "the configured size");
    assert_eq!(text_px(&face, (cw, ch - 2)), (f32::from(ch - 2) / 1.2 / l).min(f32::from(cw) / a), "zoomed: from the cells, their adjustment taken off");
    // ...set a character a cell, as the terminal sets them: seven Ms span six cells and one M.
    let mut img = RgbaImage::new(9 * u32::from(cw), u32::from(ch));
    draw_label(&mut img, &face, "MMMMMMM", fg, false, (cw, ch));
    let (_, x0, x1, ..) = ink(&img);
    let m = font.rasterize('M', px).0;
    assert_eq!(x1 - x0 + 1, 6 * u32::from(cw) + m.width as u32, "a cell each, not the glyph's advance");
}

#[test]
fn a_kit_button_goes_out_whole_from_its_cells_or_its_spans_else_stays_as_it_was() {
    use crate::ui::kit::{self, Look};
    let d = std::env::temp_dir().join(format!("termcode-pixels-button-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let mut app = App::new(d.clone(), None);
    app.media.kitty_for_tests();
    let mut t = Terminal::new(ratatui::backend::TestBackend::new(24, 5)).unwrap();
    let mut out = None;
    let under = Color::Rgb(30, 30, 30);
    SHOTS.set(Some(Vec::new()));
    t.draw(|f| {
        begin(Some((8, 16)));
        crate::ui::fill(f, f.area(), under);
        kit::button(f, Rect::new(0, 0, 10, 1), "Off", Look::Off, under, false);
        // As an extension's row draws its tool button (ext/process.rs): spans in a paragraph.
        let r = Rect::new(2, 1, kit::tool_w("Monitor"), 1);
        let mut spans = vec![Span::raw("ab")];
        spans.extend(kit::button_spans("Monitor", Look::Primary, r, under));
        f.render_widget(ratatui::widgets::Paragraph::new(Line::from(spans)).style(Style::new().fg(Color::Rgb(200, 200, 200)).bg(under)), Rect::new(0, 1, 24, 1));
        // Cut short at the row's end; drawn over after.
        let cut = Rect::new(20, 2, 4, 1);
        f.render_widget(Line::from(kit::button_spans("Monitor", Look::Danger, cut, under)), cut);
        let over = Rect::new(0, 3, kit::tool_w("Monitor"), 1);
        f.render_widget(Line::from(kit::button_spans("Monitor", Look::Primary, over, under)), over);
        f.buffer_mut()[(4, 3)].set_symbol("X");
        // The keyboard's choice.
        kit::button(f, Rect::new(0, 4, 10, 1), "Lit", Look::Primary, under, true);
        place(&mut app, f);
        out = Some(f.buffer_mut().clone());
    })
    .unwrap();
    let shots = SHOTS.take().unwrap();
    let b = out.unwrap();
    let pic = |x: u16, y: u16| b[(x, y)].symbol().contains('\u{10EEEE}');
    if text_font().is_some() {
        assert!((0..10).all(|x| pic(x, 0)), "a greyed button, whole");
        assert!((2..11).all(|x| pic(x, 1)) && !pic(1, 1) && !pic(11, 1), "a tool button in a line of text, whole");
        let lit = &shots.iter().find(|s| s.0 == Rect::new(0, 4, 10, 1)).unwrap().1;
        let Rgba(r, g, b, _) = opaque(crate::theme::P.button_hover);
        assert_eq!(*lit.get_pixel(4, 8), image::Rgba([r, g, b, 255]), "the keyboard's choice, lit");
    } else {
        assert!(!pic(4, 0) && !pic(5, 1), "no font: the label stays text");
    }
    assert!(pic(20, 2) && b[(21, 2)].symbol() == "M", "cut short: its cap only, its label text");
    assert!(pic(0, 3) && pic(8, 3) && b[(4, 3)].symbol() == "X" && b[(3, 3)].symbol() == "n", "drawn over: its caps only");
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_scrollbars_marks_go_out_in_its_picture_over_the_whole_track() {
    let d = std::env::temp_dir().join(format!("termcode-pixels-ruler-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let mut app = App::new(d.clone(), None);
    app.media.kitty_for_tests();
    let mut t = Terminal::new(ratatui::backend::TestBackend::new(4, 6)).unwrap();
    let mut out = None;
    let red = Rgba(255, 0, 0, 255);
    t.draw(|f| {
        begin(Some((8, 16)));
        let track = Rect::new(3, 0, 1, 6);
        crate::ui::kit::ruler_px(f, track, crate::ui::decor::ScrollGeo::new(100, 20, 0), Rgba(200, 200, 200, 102), &[(0, 0, red), (90, 1, red)], vec![Color::Rgb(30, 30, 30); 6]);
        place(&mut app, f);
        out = Some(f.buffer_mut().clone());
    })
    .unwrap();
    let b = out.unwrap();
    assert!((0..6).all(|y| b[(3, y)].symbol().contains('\u{10EEEE}')), "the whole track, not the slider's cells only");
    // The marks: line 0 at the top in the left lane, line 90 near the bottom in the right.
    let mut img = paint(Shape::Slider { start: 0.0, len: 20.0, color: Rgba(200, 200, 200, 102), top: 0 }, 10, 96, (10, 16));
    draw_ticks(&mut img, &[Tick { y: 0.0, h: 3.0, lane: 0, color: red }, Tick { y: 86.0, h: 3.0, lane: 1, color: red }]);
    assert_eq!(*img.get_pixel(1, 1), image::Rgba([255, 0, 0, 255]));
    assert_eq!(img.get_pixel(7, 10)[0], 200, "the right lane by the first mark is the slider's");
    assert_eq!(*img.get_pixel(8, 87), image::Rgba([255, 0, 0, 255]));
    assert_eq!(img.get_pixel(1, 87)[3], 0, "clear elsewhere");
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_popups_frame_goes_out_in_pixels_its_title_stays_text_its_corners_show_whats_beside() {
    let d = std::env::temp_dir().join(format!("termcode-pixels-frame-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let mut app = App::new(d.clone(), None);
    app.media.kitty_for_tests();
    let mut t = Terminal::new(ratatui::backend::TestBackend::new(16, 6)).unwrap();
    let mut out = None;
    let (behind, bg) = (Color::Rgb(30, 30, 30), Color::Rgb(37, 37, 38));
    t.draw(|f| {
        begin(Some((8, 16)));
        crate::ui::fill(f, f.area(), behind);
        let r = Rect::new(2, 1, 12, 4);
        f.render_widget(ratatui::widgets::Clear, r);
        f.render_widget(crate::ui::popup_block(bg, Color::Rgb(200, 200, 200), (0, 0)).title(" Find "), r);
        place(&mut app, f);
        out = Some(f.buffer_mut().clone());
    })
    .unwrap();
    let b = out.unwrap();
    let pic = |x: u16, y: u16| b[(x, y)].symbol().contains('\u{10EEEE}');
    assert!([(2, 1), (13, 1), (2, 4), (13, 4), (10, 1), (5, 4), (2, 2), (13, 3)].iter().all(|&(x, y)| pic(x, y)), "corners and edges");
    assert_eq!(b[(4, 1)].symbol(), "F", "the title stays text");
    assert_eq!((b[(2, 1)].bg, b[(5, 4)].bg), (behind, bg), "a corner shows what is beside the popup; an edge is the popup's");
    assert!(!pic(5, 2), "inside stays text");
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn fields_round_their_blank_corners_and_sliders_and_radio_buttons_paint() {
    let d = std::env::temp_dir().join(format!("termcode-pixels-round-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let mut app = App::new(d.clone(), None);
    app.media.kitty_for_tests();
    let mut t = Terminal::new(ratatui::backend::TestBackend::new(12, 3)).unwrap();
    let mut out = None;
    let (under, field, mark) = (Color::Rgb(30, 30, 30), Color::Rgb(60, 60, 60), Color::Rgb(0, 120, 212));
    t.draw(|f| {
        begin(Some((8, 16)));
        crate::ui::fill(f, f.area(), under);
        f.render_widget(Line::styled(" abc ", Style::new().bg(field)), Rect::new(0, 0, 5, 1));
        f.render_widget(Line::styled(" abcde", Style::new().bg(field)), Rect::new(0, 1, 6, 1));
        f.render_widget(Line::styled("▎ab ", Style::new().fg(mark).bg(field)), Rect::new(0, 2, 4, 1));
        for y in 0..3 {
            round_box(f, Rect::new(0, y, if y == 1 { 6 } else { 5 - y }, 1), under);
        }
        place(&mut app, f);
        out = Some(f.buffer_mut().clone());
    })
    .unwrap();
    let b = out.unwrap();
    let pic = |x: u16, y: u16| b[(x, y)].symbol().contains('\u{10EEEE}');
    assert!(pic(0, 0) && pic(4, 0) && b[(0, 0)].bg == under, "both blank ends, round on what is behind");
    assert!(pic(0, 1) && b[(5, 1)].symbol() == "e", "text at an end stays");
    assert!(pic(0, 2), "the focus mark becomes the corner's line");
    // A value's slider: the knob in its cell, the fill before it, the rest after.
    let (fill, rest, knob) = (Color::Rgb(0, 120, 212), Color::Rgb(80, 80, 80), Color::Rgb(220, 220, 220));
    let s = paint(Shape::Range { pos: 2, fill, rest, knob }, 64, 16, (8, 16));
    assert_eq!((*s.get_pixel(20, 8), *s.get_pixel(12, 8), *s.get_pixel(50, 8)), (image::Rgba([220, 220, 220, 255]), image::Rgba([0, 120, 212, 255]), image::Rgba([80, 80, 80, 255])));
    assert_eq!(s.get_pixel(50, 2)[3], 0, "a thin track");
    // A radio button: a dot when chosen, a ring when not.
    let on = paint(Shape::Check { on: true, fill, mark: knob, under, round: true }, 24, 16, (8, 16));
    let off = paint(Shape::Check { on: false, fill: rest, mark: knob, under, round: true }, 24, 16, (8, 16));
    assert_eq!((on.get_pixel(12, 8)[0], off.get_pixel(12, 8)[0]), (220, 80));
    assert!(off.get_pixel(12, 2)[0] > 150, "the ring, at the edge");
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn an_icon_goes_out_bigger_than_its_glyph_where_the_icon_font_is_else_stays_text() {
    let d = std::env::temp_dir().join(format!("termcode-pixels-icon-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let mut app = App::new(d.clone(), None);
    app.media.kitty_for_tests();
    let glyph = crate::theme::icons().settings;
    let mut t = Terminal::new(ratatui::backend::TestBackend::new(6, 2)).unwrap();
    let mut out = None;
    t.draw(|f| {
        begin(Some((8, 16)));
        f.render_widget(Span::raw(glyph), Rect::new(0, 0, 2, 1));
        icon(f, Rect::new(0, 0, 2, 1), glyph, Color::Rgb(200, 200, 200), 0.9);
        icon(f, Rect::new(3, 0, 2, 1), "ab", Color::Rgb(200, 200, 200), 0.9);
        place(&mut app, f);
        out = Some(f.buffer_mut().clone());
    })
    .unwrap();
    let b = out.unwrap();
    let pic = |x: u16| b[(x, 0)].symbol().contains('\u{10EEEE}');
    assert!(!pic(3), "not one glyph: text");
    // Without the icon font (CI), it stays the font's glyph; here, a picture 0.9 of the row high.
    if !has_icon(glyph.chars().next().unwrap()) {
        assert_eq!(b[(0, 0)].symbol(), glyph);
    } else {
        assert!(pic(0) && pic(1), "the icon's two cells, in pixels");
        let img = icon_image(icon_font(), glyph.chars().next().unwrap(), Color::Rgb(200, 200, 200), 16, 16, 0.9);
        let rows: Vec<u32> = (0..16).filter(|&y| (0..16).any(|x| img.get_pixel(x, y)[3] > 0)).collect();
        assert!(rows.len() >= 12, "as tall as asked: {rows:?}");
        // From the terminal's own Nerd Font (a Mono one's icons are smaller in its cells),
        // the same size as from fontconfig's.
        let ink = |font, c| {
            let img = icon_image(font, c, Color::Rgb(200, 200, 200), 32, 32, 0.9);
            let on: Vec<(u32, u32)> = img.enumerate_pixels().filter(|p| p.2[3] > 0).map(|p| (p.0, p.1)).collect();
            let span = |v: Vec<u32>| v.iter().max().unwrap() - v.iter().min().unwrap();
            (span(on.iter().map(|p| p.0).collect()), span(on.iter().map(|p| p.1).collect()))
        };
        let fc = fc_icon_font();
        for c in [glyph.chars().next().unwrap(), '\u{ea60}', '\u{e5ff}', '\u{f07b}', '\u{f013}'] {
            if let Some(fc) = fc.as_ref().filter(|f| f.lookup_glyph_index(c) != 0 && has_icon(c)) {
                let (a, b) = (ink(icon_font(), c), ink(Some(fc), c));
                assert!(a.0.abs_diff(b.0) <= 1 && a.1.abs_diff(b.1) <= 1, "{c:?}: {a:?} against {b:?}");
            }
        }
    }
    std::fs::remove_dir_all(&d).unwrap();
}
