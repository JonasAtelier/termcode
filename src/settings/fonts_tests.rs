use super::*;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyModifiers};

const MONO: &[u8] = include_bytes!("../../assets/fonts/TermcodeMonoDraft-Regular.ttf");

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
    assert_eq!(*img.get_pixel(0, 0), crate::ui::graphics::pixel(bg), "the background");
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
