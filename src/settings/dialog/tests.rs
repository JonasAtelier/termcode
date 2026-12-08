use super::*;

#[test]
fn the_settings_file_lists_every_option_at_its_default() {
    let t = template();
    assert!(crate::settings::parse_jsonc(&t).unwrap().is_empty(), "all commented out: the defaults");
    // Uncomment every setting line: each key of the window, at the window's default.
    let on: Vec<String> = t.lines().map(|l| {
        let s = l.trim_start();
        if s.starts_with("// \"") || s.starts_with("// }") || s.starts_with("//     \"") { l.replacen("// ", "", 1) } else { l.to_string() }
    }).collect();
    let m = crate::settings::parse_jsonc(&on.join("\n")).unwrap();
    for f in FIELDS {
        let got = match f.key.split_once('/') { Some((k, s)) => &m[k][s], None => &m[f.key] };
        assert_eq!(got, &default_of(f.kind), "{}", f.key);
    }
    assert_eq!(m.len() + 14, FIELDS.len(), "nothing else: the 15 spacing members are one key");
    assert!(crate::settings::resolve(&m).is_ok(), "uncommented, it loads");
    for c in CATEGORIES {
        assert!(t.contains(&format!("---- {c} ----")), "{c}");
    }
}

#[test]
fn a_refreshed_settings_file_keeps_the_users_values_and_explains_every_option() {
    let dir = std::env::temp_dir().join(format!("termcode-refresh-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("settings.json");
    std::fs::write(&p, "// mine\n{ \"editor.tabSize\": 2, \"termcode.spacing\": { \"sidebarWidth\": 40 }, \"some.other\": [1] }\n").unwrap();
    let backup = refresh(&p).unwrap();
    assert!(std::fs::read_to_string(&backup).unwrap().contains("// mine"), "the old file kept");
    let t = std::fs::read_to_string(&p).unwrap();
    let m = crate::settings::parse_jsonc(&t).unwrap();
    assert_eq!((m["editor.tabSize"].clone(), m["termcode.spacing"]["sidebarWidth"].clone(), m["some.other"].clone()), (2.into(), 40.into(), serde_json::json!([1])));
    assert_eq!(m.len(), 3, "only the user's values are on: {m:?}");
    assert!(t.contains("1 to 16 · recommended 2, 4 or 8"), "a range and its advice");
    assert!(t.contains("// ---- Keys ----") && t.contains("\"t\": \"View: Toggle Terminal\""));
    assert!(crate::settings::resolve(&m).is_ok());
    std::fs::remove_dir_all(&dir).unwrap();
}
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEventKind};
use std::fs;

fn screen(app: &mut App, t: &mut Terminal<TestBackend>) -> String {
    t.draw(|f| crate::ui::draw(app, f)).unwrap();
    let b = t.backend().buffer();
    (0..b.area.height)
        .map(|y| (0..b.area.width).map(|x| b[(x, y)].symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn assist_key_has_git_and_each_of_its_commands_on_at_first() {
    let mut app = App::new(std::env::temp_dir(), None);
    let mut t = Terminal::new(TestBackend::new(140, 44)).unwrap();
    open(&mut app);
    let n = CATEGORIES.iter().position(|c| *c == "Assist Key").expect("its category");
    app.settings_dlg.as_mut().unwrap().category(n);
    let s = screen(&mut app, &mut t);
    for want in ["Assist Key", "Git", "git log", "git diff", "Terminal pane assist keys"] {
        assert!(s.contains(want), "{want}\n{s}");
    }
    let fields: Vec<&Field> = FIELDS.iter().filter(|f| f.category == n).collect();
    assert_eq!(fields.len(), 1 + crate::settings::GIT_ASSIST.len(), "Git, then one per command");
    assert!(fields.iter().all(|f| matches!(f.kind, Check(true))), "all on at first");
    for c in crate::settings::GIT_ASSIST {
        assert!(fields.iter().any(|f| f.key == format!("termcode.assist.git.{c}")), "{c}");
    }
}

/// Ctrl+F, then `q` typed into the search box.
fn search(app: &mut App, q: &str) {
    app.on_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL));
    for c in q.chars() {
        press(app, KeyCode::Char(c));
    }
}

#[test]
fn the_arrows_go_through_the_categories_when_a_search_finds_nothing() {
    let (mut app, mut t, path) = setup("search-none-arrows");
    fn dlg(app: &App) -> &Dialog {
        app.settings_dlg.as_ref().unwrap()
    }
    search(&mut app, "zzzz");
    assert!(dlg(&app).rows().is_empty());
    // Tab: from the box to the categories, then Apply, Save and round (as before).
    press(&mut app, KeyCode::Tab);
    assert!(dlg(&app).focus == Focus::Categories);
    // ↓ and ↑ go to the next and the one before, the search let go, as with settings found.
    press(&mut app, KeyCode::Down);
    assert_eq!((dlg(&app).category, dlg(&app).query.as_str()), (1, ""));
    press(&mut app, KeyCode::Up);
    press(&mut app, KeyCode::Up);
    assert_eq!(dlg(&app).category, CATEGORIES.len() - 1, "round to the last");
    search(&mut app, "zzzz");
    for want in [Focus::Categories, Focus::Apply, Focus::Save, Focus::Search] {
        press(&mut app, KeyCode::Tab);
        assert!(dlg(&app).focus == want);
    }
    // A click on a category still opens it.
    screen(&mut app, &mut t);
    let cr = dlg(&app).hits.categories.iter().find(|c| c.1 == 2).unwrap().0;
    tap(&mut app, cr);
    assert_eq!((dlg(&app).category, dlg(&app).query.as_str()), (2, ""));
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn a_paste_goes_into_the_search_box_and_a_quick_keys_list_at_the_caret() {
    let (mut app, _t, path) = setup("paste");
    search(&mut app, "ab");
    press(&mut app, KeyCode::Left);
    app.paste_text("X\nnot this line");
    assert_eq!(app.settings_dlg.as_ref().unwrap().query, "aXb", "Settings' search: its first line, at the caret");
    press(&mut app, KeyCode::Esc);
    search(&mut app, "Quick keys");
    for _ in 0..3 {
        press(&mut app, KeyCode::Enter); // the row, its keyboard, the key's list
    }
    app.paste_text("word wrap");
    let d = app.settings_dlg.as_ref().unwrap();
    let p = d.board.as_ref().and_then(|b| b.pick.as_ref()).expect("the key's list");
    assert_eq!(p.query, "word wrap", "a quick key's list");
    assert_eq!(pick_items(&p.query).get(p.at).map(String::as_str), Some("View: Toggle Word Wrap"), "and it finds, as typing does");
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

fn click(app: &mut App, t: &mut Terminal<TestBackend>, label: &str) {
    let text = screen(app, t);
    let d = app.settings_dlg.as_ref().unwrap();
    let labels: &[&str] = if d.confirm { &["Cancel", "Discard", "Save"] } else { &["Apply", "Save"] };
    let button = labels
        .iter()
        .position(|s| *s == label)
        .and_then(|i| d.hits.buttons.iter().find(|(_, n)| *n == i))
        .map(|(r, _)| (r.x, r.y));
    let (x, y) = button.unwrap_or_else(|| {
        let (x, y) = text
            .lines()
            .enumerate()
            .find_map(|(y, line)| line.find(label).map(|x| (line[..x].chars().count() as u16, y as u16)))
            .unwrap_or_else(|| panic!("missing {label:?}\n{text}"));
        (x, y)
    });
    app.on_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: x,
        row: y,
        modifiers: KeyModifiers::NONE,
    });
}

fn press(app: &mut App, code: KeyCode) {
    app.on_key(KeyEvent::new(code, KeyModifiers::NONE));
}

/// What is wrong on the screen with Settings open, after `what`: anything drawn outside
/// its window (the screen without it, cell by cell), anything over its frame, a place to
/// click outside it, two controls on one cell.
fn faults(app: &mut App, t: &mut Terminal<TestBackend>, what: &str, out: &mut Vec<String>) {
    let snap = |app: &mut App, t: &mut Terminal<TestBackend>| {
        let mut b = None;
        t.draw(|f| {
            crate::ui::draw(app, f);
            b = Some(f.buffer_mut().clone());
        })
        .unwrap();
        b.unwrap()
    };
    let with = snap(app, t);
    let Some(d) = app.settings_dlg.take() else { return };
    let without = snap(app, t);
    let r = d.hits.area;
    let mut bad = |m: String| out.push(format!("{what}: {m}"));
    let pic = |s: &str| s.contains('\u{10EEEE}') || s.contains('\u{1b}');
    // (The activity bar lights Settings while it is open.)
    let bar = app.ui.activity.iter().map(|a| a.0.right() + 1).max().unwrap_or(0);
    for p in with.area.positions().filter(|p| !r.contains(*p) && p.x >= bar) {
        let (a, b) = (&with[p], &without[p]);
        if !pic(a.symbol()) && (a.symbol(), a.fg, a.bg, a.modifier) != (b.symbol(), b.fg, b.bg, b.modifier) {
            bad(format!("drawn outside the window at {p:?}: {:?} over {:?}", a.symbol(), b.symbol()));
            break;
        }
    }
    if r.width >= 28 && r.height >= 10 {
        let frame = |x: u16, y: u16, ok: &[&str]| pic(with[(x, y)].symbol()) || ok.contains(&with[(x, y)].symbol());
        for y in r.y + 1..r.bottom() - 1 {
            for x in [r.x, r.right() - 1] {
                if !frame(x, y, &["│", "├", "┤", "┼"]) {
                    bad(format!("{:?} over the frame at ({x}, {y})", with[(x, y)].symbol()));
                }
            }
        }
        for x in r.x + 1..r.right() - 1 {
            if !frame(x, r.bottom() - 1, &["─", "┴", "┬", "┼"]) {
                bad(format!("{:?} over the frame's bottom at ({x}, {})", with[(x, r.bottom() - 1)].symbol(), r.bottom() - 1));
            }
        }
        for (x, y, c) in [(r.x, r.y, "╭"), (r.right() - 1, r.y, "╮"), (r.x, r.bottom() - 1, "╰"), (r.right() - 1, r.bottom() - 1, "╯")] {
            if !frame(x, y, &[c]) {
                bad(format!("corner {c} is {:?}", with[(x, y)].symbol()));
            }
        }
        let h = &d.hits;
        let mut rects: Vec<(&str, Rect)> = vec![("search", h.search), ("nav", h.nav), ("content", h.content), ("pick", h.pick), ("close", h.close), ("title", h.title)];
        rects.extend(h.categories.iter().map(|c| ("category", c.0)));
        rects.extend(h.rows.iter().flat_map(|row| [("row", row.0), ("control", row.1)]));
        rects.extend(h.buttons.iter().map(|b| ("button", b.0)));
        rects.extend(h.options.iter().map(|o| ("option", o.0)));
        rects.extend(h.keys.iter().map(|k| ("key", k.0)));
        rects.extend(h.picks.iter().map(|k| ("pick row", k.0)));
        rects.extend(d.fonts.iter().filter(|_| d.fonts_page()).flat_map(FontPage::rects));
        for (name, x) in rects.into_iter().filter(|(_, x)| !x.is_empty()) {
            if x.intersection(r) != x {
                bad(format!("{name} {x:?} outside the window {r:?}"));
            }
        }
        // (A dropdown's options are over the page: only each other's; the question before
        // closing is over all of it.)
        let sets = if d.confirm { Vec::new() } else { vec![h.rows.iter().map(|row| row.1).chain(h.buttons.iter().map(|b| b.0)).collect::<Vec<_>>(), h.options.iter().map(|o| o.0).collect()] };
        for set in sets {
            let set: Vec<Rect> = set.into_iter().filter(|x| !x.is_empty()).collect();
            for (i, a) in set.iter().enumerate() {
                if let Some(b) = set[i + 1..].iter().find(|b| a.intersects(**b)) {
                    bad(format!("controls {a:?} and {b:?} overlap"));
                }
            }
        }
    }
    app.settings_dlg = Some(d);
    // The screen as the user has it again (the dialog's places from it).
    snap(app, t);
}

fn at(app: &mut App, kind: MouseEventKind, x: u16, y: u16) {
    app.on_mouse(MouseEvent { kind, column: x, row: y, modifiers: KeyModifiers::NONE });
}

fn tap(app: &mut App, r: Rect) {
    let (x, y) = (r.x + r.width / 2, r.y + r.height / 2);
    at(app, MouseEventKind::Moved, x, y);
    at(app, MouseEventKind::Down(MouseButton::Left), x, y);
    at(app, MouseEventKind::Up(MouseButton::Left), x, y);
}

/// Every click Settings takes, each checked (`faults`): the categories; every setting's
/// control (a check twice, a number's track at its ends and middle and dragged, a
/// choice's every option, a text typed into and let go, every quick key with its list);
/// the search; moving the window; closing with changes (Cancel, then Discard).
fn sweep(app: &mut App, t: &mut Terminal<TestBackend>, out: &mut Vec<String>) {
    fn dlg(app: &mut App) -> &mut Dialog {
        app.settings_dlg.as_mut().unwrap()
    }
    faults(app, t, "opened", out);
    for (c, &cat) in CATEGORIES.iter().enumerate() {
        // Not in view (a small window): the wheel over the list goes to it.
        for _ in 0..CATEGORIES.len() {
            if dlg(app).hits.categories.iter().any(|(_, i)| *i == c) {
                break;
            }
            let nav = dlg(app).hits.nav;
            at(app, MouseEventKind::ScrollDown, nav.x + 1, nav.y + 1);
            faults(app, t, &format!("categories wheeled to {c}"), out);
        }
        let Some(&(cr, _)) = dlg(app).hits.categories.iter().find(|(_, i)| *i == c) else {
            out.push(format!("category {c} not on screen"));
            continue;
        };
        tap(app, cr);
        faults(app, t, cat, out);
        for k in 0..dlg(app).rows().len() {
            let row = dlg(app).rows()[k];
            let field = &FIELDS[row];
            (dlg(app).selected, dlg(app).focus) = (k, Focus::Fields);
            faults(app, t, &format!("{cat} / {} selected", field.label), out);
            let Some(&(_, ctl, _)) = dlg(app).hits.rows.iter().find(|x| x.2 == row) else {
                out.push(format!("{cat} / {}: selected but not on screen", field.label));
                continue;
            };
            let name = format!("{cat} / {}", field.label);
            match field.kind {
                Check(_) => {
                    for n in 0..2 {
                        tap(app, Rect::new(ctl.x, ctl.y, 2, 1));
                        faults(app, t, &format!("{name}: clicked {}", n + 1), out);
                    }
                }
                Number(..) => {
                    for x in [ctl.x, ctl.x + ctl.width / 2, ctl.right() - 1] {
                        tap(app, Rect::new(x, ctl.y, 1, 1));
                        faults(app, t, &format!("{name}: track at {x}"), out);
                    }
                    at(app, MouseEventKind::Down(MouseButton::Left), ctl.x, ctl.y);
                    at(app, MouseEventKind::Drag(MouseButton::Left), ctl.x + ctl.width / 3, ctl.y);
                    faults(app, t, &format!("{name}: dragged"), out);
                    at(app, MouseEventKind::Up(MouseButton::Left), ctl.x + ctl.width / 3, ctl.y);
                }
                Choice(options) => {
                    for (o, option) in options.iter().enumerate() {
                        tap(app, ctl);
                        faults(app, t, &format!("{name}: opened"), out);
                        let Some(&(or, _)) = dlg(app).hits.options.iter().find(|(_, i)| *i == o) else {
                            out.push(format!("{name}: option {option} not on screen"));
                            break;
                        };
                        tap(app, or);
                        faults(app, t, &format!("{name}: chose {option}"), out);
                    }
                }
                Json(_) if field.key == QUICK => {
                    let keys: Vec<Rect> = dlg(app).hits.keys.iter().map(|k| k.0).collect();
                    for (i, kr) in keys.iter().enumerate() {
                        tap(app, *kr);
                        faults(app, t, &format!("{name}: key {i}"), out);
                        if i % 12 == 0 {
                            for ch in "wrap".chars() {
                                press(app, KeyCode::Char(ch));
                            }
                            faults(app, t, &format!("{name}: key {i}, a command looked for"), out);
                            if let Some(pr) = dlg(app).hits.picks.first().map(|p| p.0) {
                                tap(app, pr);
                                faults(app, t, &format!("{name}: key {i} given a command"), out);
                            }
                        }
                        // Its list let go with Esc (a second Esc would close Settings).
                        if dlg(app).board.as_ref().is_some_and(|b| b.pick.is_some()) {
                            press(app, KeyCode::Esc);
                            faults(app, t, &format!("{name}: key {i} let go"), out);
                        }
                        if app.settings_dlg.is_none() {
                            return out.push(format!("{name}: Esc closed Settings"));
                        }
                        if dlg(app).hits.keys.is_empty() {
                            // The keyboard went with the list: back to its setting.
                            (dlg(app).selected, dlg(app).focus) = (k, Focus::Fields);
                            faults(app, t, &format!("{name}: back"), out);
                        }
                    }
                }
                Text(_) | Json(_) => {
                    tap(app, ctl);
                    faults(app, t, &format!("{name}: editing"), out);
                    for ch in "x9".chars() {
                        press(app, KeyCode::Char(ch));
                    }
                    faults(app, t, &format!("{name}: typed"), out);
                    press(app, KeyCode::Esc);
                    faults(app, t, &format!("{name}: let go"), out);
                    if app.settings_dlg.is_none() {
                        return out.push(format!("{name}: Esc closed Settings"));
                    }
                }
            }
        }
        // The Fonts page: its list opened, a font chosen in it, Use asked, then Cancel.
        if c == FONTS {
            let at = |app: &mut App, what: &str| dlg(app).fonts.as_ref().and_then(|p| p.rects().into_iter().find(|r| r.0 == what)).map(|r| r.1);
            for (what, step) in [("dropdown", "list opened"), ("font", "a font chosen"), ("use", "asked"), ("button", "cancelled")] {
                let Some(r) = at(app, what) else {
                    out.push(format!("Fonts: no {what} on screen"));
                    break;
                };
                tap(app, r);
                faults(app, t, &format!("Fonts: {step}"), out);
            }
        }
    }
    // The search: found, none found, cleared.
    let sr = dlg(app).hits.search;
    tap(app, sr);
    for (q, what) in [("minimap", "found"), ("zzzz", "none found")] {
        for ch in q.chars() {
            press(app, KeyCode::Char(ch));
        }
        faults(app, t, &format!("search {what}"), out);
        for _ in 0..q.len() {
            press(app, KeyCode::Backspace);
        }
    }
    faults(app, t, "search cleared", out);
    // The window moved by its title, then back.
    let tr = dlg(app).hits.title;
    let (x, y) = (tr.x + 3, tr.y);
    at(app, MouseEventKind::Down(MouseButton::Left), x, y);
    at(app, MouseEventKind::Drag(MouseButton::Left), x.saturating_sub(8), y + 2);
    faults(app, t, "moved", out);
    at(app, MouseEventKind::Drag(MouseButton::Left), x + 200, y + 200);
    faults(app, t, "moved past the screen's corner", out);
    at(app, MouseEventKind::Up(MouseButton::Left), x + 200, y + 200);
    // Closed with changes: asked; Cancel keeps it, Discard closes it.
    let close = dlg(app).hits.close;
    tap(app, close);
    faults(app, t, "asked before closing", out);
    for (label, n) in [("Cancel", 0), ("Discard", 1)] {
        let Some(&(br, _)) = app.settings_dlg.as_ref().and_then(|d| d.hits.buttons.iter().find(|(_, i)| *i == n)) else {
            return out.push(format!("no {label} button"));
        };
        tap(app, br);
        if app.settings_dlg.is_some() {
            faults(app, t, label, out);
            if n == 0 {
                let close = dlg(app).hits.close;
                tap(app, close);
            }
        }
    }
    if app.settings_dlg.is_some() {
        out.push("Discard left Settings open".into());
    }
}

/// Pictures of Settings' states to look at (`$TERMCODE_SHOTS`): a dropdown open, a
/// text typed into, the quick keys' list, asking before closing, and a small window.
#[test]
#[ignore]
fn settings_screenshots() {
    let Some(dir) = std::env::var_os("TERMCODE_SHOTS").map(std::path::PathBuf::from) else { return };
    fs::create_dir_all(&dir).unwrap();
    let shot = |app: &mut App, t: &mut Terminal<TestBackend>, name: &str| crate::panel::tests::screenshot(app, t, &dir.join(name));
    fn dlg(app: &mut App) -> &mut Dialog {
        app.settings_dlg.as_mut().unwrap()
    }
    fn select(app: &mut App, t: &mut Terminal<TestBackend>, cat: &str, key: &str) -> Rect {
        screen(app, t);
        let c = CATEGORIES.iter().position(|c| *c == cat).unwrap();
        if let Some(cr) = dlg(app).hits.categories.iter().find(|x| x.1 == c).map(|x| x.0) {
            tap(app, cr);
        }
        let k = dlg(app).rows().iter().position(|&i| FIELDS[i].key == key).unwrap();
        (dlg(app).selected, dlg(app).focus) = (k, Focus::Fields);
        screen(app, t);
        let row = dlg(app).rows()[k];
        dlg(app).hits.rows.iter().find(|x| x.2 == row).unwrap().1
    }
    for (tag, w, h) in [("big", 110u16, 36u16), ("small", 64, 20)] {
        let (mut app, _, path) = setup(&format!("shots-{tag}"));
        app.media.kitty_cells_for_tests((10, 22));
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        let ctl = select(&mut app, &mut t, "Appearance", "termcode.blocks.style");
        tap(&mut app, ctl);
        shot(&mut app, &mut t, &format!("{tag}-dropdown.png"));
        press(&mut app, KeyCode::Esc);
        let ctl = select(&mut app, &mut t, "Appearance", "workbench.colorTheme");
        tap(&mut app, ctl);
        for ch in " (mine)".chars() {
            press(&mut app, KeyCode::Char(ch));
        }
        shot(&mut app, &mut t, &format!("{tag}-editing.png"));
        press(&mut app, KeyCode::Esc);
        select(&mut app, &mut t, "Keys", QUICK);
        let key = { let k = &dlg(&mut app).hits.keys; k[14.min(k.len() - 1)].0 };
        tap(&mut app, key);
        for ch in "split".chars() {
            press(&mut app, KeyCode::Char(ch));
        }
        shot(&mut app, &mut t, &format!("{tag}-quick-keys.png"));
        press(&mut app, KeyCode::Esc);
        // Fonts (made-up ones here): the page, its list, Use's question.
        dlg(&mut app).category(FONTS);
        press(&mut app, KeyCode::Enter);
        shot(&mut app, &mut t, &format!("{tag}-fonts.png"));
        press(&mut app, KeyCode::Enter);
        shot(&mut app, &mut t, &format!("{tag}-fonts-list.png"));
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Enter);
        shot(&mut app, &mut t, &format!("{tag}-fonts-use.png"));
        press(&mut app, KeyCode::Esc);
        let close = dlg(&mut app).hits.close;
        tap(&mut app, close);
        shot(&mut app, &mut t, &format!("{tag}-closing.png"));
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}

#[test]
fn every_click_in_settings_draws_inside_its_window_at_any_size_text_or_pixels() {
    let mut out = Vec::new();
    for (tag, w, h, pixels) in [("big", 110, 36, false), ("small", 80, 24, false), ("narrow", 64, 20, false), ("pixels", 110, 36, true)] {
        let (mut app, _, path) = setup(&format!("sweep-{tag}"));
        if pixels {
            app.media.kitty_cells_for_tests((10, 22));
        }
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        let before = fs::read_to_string(&path).unwrap();
        let mut faults = Vec::new();
        sweep(&mut app, &mut t, &mut faults);
        out.extend(faults.into_iter().map(|f| format!("[{tag} {w}x{h}] {f}")));
        assert_eq!(fs::read_to_string(&path).unwrap(), before, "{tag}: discarded, the file as it was");
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
    out.dedup();
    assert!(out.is_empty(), "{} faults:\n{}", out.len(), out.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
}

fn setup(tag: &str) -> (App, Terminal<TestBackend>, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("termcode-settingsui-{tag}-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("settings.json");
    fs::write(&path, "// keep this comment\n{\n  \"editor.tabSize\": 4, // keep this too\n  \"custom.unrelated\": {\"value\": 9},\n}\n").unwrap();
    let mut app = App::new(dir, None);
    app.settings_file = Some(path.clone());
    app.check_settings();
    open(&mut app);
    (app, Terminal::new(TestBackend::new(110, 36)).unwrap(), path)
}

/// Settings on its Fonts page, with `n` made-up fonts ("Font 00"…, the second one
/// termcode's), in Ghostty (`ghostty`) or a terminal termcode cannot tell, whose home is
/// a temporary folder (its Ghostty config `config`, when given): never the real one.
fn fonts(tag: &str, n: usize, ghostty: bool, config: Option<&str>) -> (App, Terminal<TestBackend>, std::path::PathBuf) {
    let (mut app, t, path) = setup(tag);
    let home = path.parent().unwrap().to_path_buf();
    if let Some(c) = config {
        fs::create_dir_all(home.join(".config/ghostty")).unwrap();
        fs::write(home.join(".config/ghostty/config"), c).unwrap();
    }
    let list = (0..n).map(|i| crate::font::Mono { family: format!("Font {i:02}"), file: home.join(format!("{i}.ttf")), index: 0, ours: i == 1 }).collect();
    let h = home.to_string_lossy().into_owned();
    let env = move |k: &str| match k {
        "HOME" => Some(h.clone()),
        "TERM_PROGRAM" if ghostty => Some("ghostty".to_string()),
        "TERM" => Some("xterm-256color".to_string()),
        _ => None,
    };
    let d = app.settings_dlg.as_mut().unwrap();
    d.fonts = Some(FontPage::new(list, Box::new(env)));
    d.category(FONTS);
    (app, t, home)
}

/// Fonts "Font 00"… of `n` on the screen.
fn fonts_shown(s: &str, n: usize) -> Vec<usize> {
    (0..n).filter(|i| s.contains(&format!("Font {i:02}"))).collect()
}

/// `s` without its blanks.
fn squeeze(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

/// Whether the Fonts page on screen `s` shows `want` whole, in what Use did's popup
/// (`popup`: inside its frame) or on the page (from its left edge to the window's border):
/// its rows run together without blanks, so a line wrapped over them is still whole.
fn fonts_says(app: &App, s: &str, popup: bool, want: &str) -> bool {
    let rects = app.settings_dlg.as_ref().unwrap().fonts.as_ref().unwrap().rects();
    let at = |what: &str| rects.iter().find(|r| r.0 == what).map(|r| r.1);
    let (x0, rows) = match (popup, at("done"), at("dropdown")) {
        (true, Some(r), _) => (r.x + 1, r.y..r.bottom()),
        (false, _, Some(r)) => (r.x, 0..u16::MAX),
        _ => return false,
    };
    let text: String = s.lines().enumerate().filter(|(y, _)| rows.contains(&(*y as u16))).map(|(_, l)| l.chars().skip(usize::from(x0)).take_while(|c| *c != '│').collect::<String>()).collect();
    squeeze(&text).contains(&squeeze(want))
}

#[test]
fn the_fonts_page_shows_the_terminals_font_chosen_and_termcodes_marked() {
    assert_eq!(CATEGORIES[FONTS], "Fonts");
    let (mut app, mut t, home) = fonts("fonts-page", 4, true, Some("font-size = 11\nfont-family = Font 02\n"));
    let s = screen(&mut app, &mut t);
    for want in ["Terminal font", "Font 02", "Use in Ghostty", "termcode font install", "termcode font remove"] {
        assert!(s.contains(want), "{want}\n{s}");
    }
    assert!(!s.contains("Fonts 0"), "no count beside Fonts\n{s}");
    // Save beside it writes the font as Use does: the footer says which does what.
    assert!(s.contains("Save or Use writes the terminal's config") && !s.contains("Apply previews"), "{s}");
    // Into the page, then its list: the terminal's font marked, termcode's too.
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Enter);
    let s = screen(&mut app, &mut t);
    assert!(s.contains("● Font 02"), "{s}");
    assert!(s.lines().any(|l| l.contains("Font 01") && l.contains("termcode")), "{s}");
    assert!(s.contains("Type to find a font"), "{s}");
    let _ = fs::remove_dir_all(home);
}

#[test]
fn the_font_list_shows_five_at_a_time_and_scrolls_with_keys_and_wheel_and_typing_finds() {
    let (mut app, mut t, home) = fonts("fonts-list", 12, true, None);
    let s = screen(&mut app, &mut t);
    assert!(s.contains("Ghostty's default"), "no font-family: its own\n{s}");
    assert_eq!(fonts_shown(&s, 12), [] as [usize; 0]);
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Enter);
    let s = screen(&mut app, &mut t);
    assert_eq!(fonts_shown(&s, 12), [0, 1, 2, 3, 4], "five of twelve\n{s}");
    assert!(s.contains("12 of 12"), "{s}");
    for _ in 0..5 {
        press(&mut app, KeyCode::Down);
    }
    assert_eq!(fonts_shown(&screen(&mut app, &mut t), 12), [1, 2, 3, 4, 5], "scrolled one past the window");
    press(&mut app, KeyCode::PageDown);
    assert_eq!(fonts_shown(&screen(&mut app, &mut t), 12), [6, 7, 8, 9, 10], "a window down");
    press(&mut app, KeyCode::PageUp);
    press(&mut app, KeyCode::PageUp);
    assert_eq!(fonts_shown(&screen(&mut app, &mut t), 12), [0, 1, 2, 3, 4]);
    // The wheel over the list: a row a notch.
    let s = screen(&mut app, &mut t);
    let (x, y) = s.lines().enumerate().find_map(|(y, l)| l.find("Font 02").map(|x| (l[..x].chars().count() as u16, y as u16))).unwrap();
    for _ in 0..7 {
        at(&mut app, MouseEventKind::ScrollDown, x, y);
    }
    assert_eq!(fonts_shown(&screen(&mut app, &mut t), 12), [3, 4, 5, 6, 7], "seven rows down from the top");
    at(&mut app, MouseEventKind::ScrollUp, x, y);
    assert!(app.settings_dlg.as_ref().unwrap().fonts.as_ref().unwrap().modal(), "still open");
    // Typing finds: what holds it, the first chosen; Enter takes it, the list closes.
    press(&mut app, KeyCode::Char('1'));
    let s = screen(&mut app, &mut t);
    assert_eq!(fonts_shown(&s, 12), [1, 10, 11], "{s}");
    assert!(s.contains("3 of 12"), "{s}");
    press(&mut app, KeyCode::Backspace);
    press(&mut app, KeyCode::Char('1'));
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    let s = screen(&mut app, &mut t);
    assert!(!app.settings_dlg.as_ref().unwrap().fonts.as_ref().unwrap().modal(), "closed");
    assert_eq!(fonts_shown(&s, 12), [10], "Font 10 chosen\n{s}");
    // Closed, ←→ go through the fonts.
    press(&mut app, KeyCode::Right);
    assert_eq!(fonts_shown(&screen(&mut app, &mut t), 12), [11]);
    // Esc in the list closes it, not Settings.
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Esc);
    assert!(app.settings_dlg.is_some());
    let _ = fs::remove_dir_all(home);
}

#[test]
fn use_shows_the_change_and_writes_only_once_agreed_keeping_a_bak() {
    let was = "font-size = 11\nfont-family = Font 02\n";
    let (mut app, mut t, home) = fonts("fonts-use", 6, true, Some(was));
    let cfg = home.join(".config/ghostty/config");
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Right);
    assert_eq!(fonts_shown(&screen(&mut app, &mut t), 6), [4], "Font 04 chosen, nothing written");
    assert_eq!(fs::read_to_string(&cfg).unwrap(), was);
    // Use: the change shown, Cancel first.
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    let s = screen(&mut app, &mut t);
    for want in ["Set Ghostty's font", "- font-family = Font 02", "+ font-family = Font 04", "config.bak", "Cancel", "Write"] {
        assert!(s.contains(want), "{want}\n{s}");
    }
    // The config's path whole, or its end after "…" where it is long (macOS's temporary
    // folder): its name always in view.
    let full = cfg.to_string_lossy();
    let shown = s.lines().find_map(|l| l.split_whitespace().find(|w| w.ends_with("/.config/ghostty/config"))).unwrap_or_else(|| panic!("the config's path\n{s}"));
    assert!(shown == full || shown.strip_prefix('…').is_some_and(|end| full.ends_with(end)), "{shown} for {full}");
    press(&mut app, KeyCode::Enter);
    assert_eq!(fs::read_to_string(&cfg).unwrap(), was, "Cancel writes nothing");
    assert!(!home.join(".config/ghostty/config.bak").exists());
    // Changed by someone else since it was shown: not written over.
    press(&mut app, KeyCode::Enter);
    fs::write(&cfg, "font-family = Mine\n").unwrap();
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Enter);
    assert_eq!(fs::read_to_string(&cfg).unwrap(), "font-family = Mine\n");
    let s = screen(&mut app, &mut t);
    assert!(fonts_says(&app, &s, true, "Use again shows the change now."), "said in its popup\n{s}");
    press(&mut app, KeyCode::Enter);
    assert!(!app.settings_dlg.as_ref().unwrap().fonts.as_ref().unwrap().modal(), "OK closes it");
    fs::write(&cfg, was).unwrap();
    // Write: the config changed, the old one kept, how to reload it said.
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Enter);
    assert_eq!(fs::read_to_string(&cfg).unwrap(), "font-size = 11\nfont-family = Font 04\n");
    assert_eq!(fs::read_to_string(home.join(".config/ghostty/config.bak")).unwrap(), was);
    let s = screen(&mut app, &mut t);
    // (Its key on Linux; elsewhere, the action named.)
    assert!(fonts_says(&app, &s, true, crate::font::reload_for(crate::font::Term::Ghostty, cfg!(target_os = "linux"))), "{s}");
    press(&mut app, KeyCode::Esc);
    // Now the terminal's font: marked so in the list, and Use says so.
    press(&mut app, KeyCode::Up);
    press(&mut app, KeyCode::Enter);
    assert!(screen(&mut app, &mut t).contains("● Font 04"));
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    assert!(screen(&mut app, &mut t).contains("is Ghostty's font already"));
    let _ = fs::remove_dir_all(home);
}

#[test]
fn the_font_size_steps_within_its_bounds_and_use_writes_it_with_the_font_in_one_question() {
    use crate::font::{reload_for, reload_size_for, Term};
    let was = "font-size = 11\nfont-family = Font 02\n";
    let (mut app, mut t, home) = fonts("fonts-size", 6, true, Some(was));
    // In macOS's words (the actions named, longer than Linux's keys) wherever it runs.
    app.settings_dlg.as_mut().unwrap().fonts.as_mut().unwrap().set_linux_for_tests(false);
    let cfg = home.join(".config/ghostty/config");
    let shows = |app: &mut App, t: &mut Terminal<TestBackend>, pt: &str| screen(app, t).contains(&format!(" {pt} pt + "));
    assert!(shows(&mut app, &mut t, "11"), "the config's\n{}", screen(&mut app, &mut t));
    // Into the page, Tab to the size: ←→ and -/+ step it a point, within 6 to 72.
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Tab);
    for _ in 0..3 {
        press(&mut app, KeyCode::Right);
    }
    assert!(shows(&mut app, &mut t, "14"), "{}", screen(&mut app, &mut t));
    assert!(screen(&mut app, &mut t).contains("Preview, at 14 pt (Ghostty's is 11 pt)"));
    for _ in 0..100 {
        press(&mut app, KeyCode::Right);
    }
    assert!(shows(&mut app, &mut t, "72"));
    for _ in 0..100 {
        press(&mut app, KeyCode::Char('-'));
    }
    assert!(shows(&mut app, &mut t, "6"));
    for _ in 0..8 {
        press(&mut app, KeyCode::Char('+'));
    }
    assert_eq!(fs::read_to_string(&cfg).unwrap(), was, "nothing written yet");
    // And another font: Use shows both lines in one question, then writes them.
    press(&mut app, KeyCode::Up);
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    let s = screen(&mut app, &mut t);
    for want in ["Set Ghostty's font and size", "- font-family = Font 02", "+ font-family = Font 03", "- font-size = 11", "+ font-size = 14", "config.bak"] {
        assert!(s.contains(want), "{want}\n{s}");
    }
    assert_eq!(s.lines().filter(|l| l.contains("/.config/ghostty/config")).count(), 1, "one file\n{s}");
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Enter);
    assert_eq!(fs::read_to_string(&cfg).unwrap(), "font-size = 14\nfont-family = Font 03\n");
    assert_eq!(fs::read_to_string(home.join(".config/ghostty/config.bak")).unwrap(), was);
    let s = screen(&mut app, &mut t);
    assert!(fonts_says(&app, &s, true, reload_for(Term::Ghostty, false)) && fonts_says(&app, &s, true, reload_size_for(Term::Ghostty, false)), "{s}");
    // Its OK, clicked.
    let ok = app.settings_dlg.as_ref().unwrap().fonts.as_ref().unwrap().rects().into_iter().find(|r| r.0 == "button").expect("OK").1;
    tap(&mut app, ok);
    assert!(!app.settings_dlg.as_ref().unwrap().fonts.as_ref().unwrap().modal(), "closed");
    screen(&mut app, &mut t);
    // The size alone, by a click on its +.
    let size = app.settings_dlg.as_ref().unwrap().fonts.as_ref().unwrap().rects().into_iter().find(|r| r.0 == "size").expect("the size on screen").1;
    at(&mut app, MouseEventKind::Down(MouseButton::Left), size.right() - 2, size.y);
    assert!(shows(&mut app, &mut t, "15"), "{}", screen(&mut app, &mut t));
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    let s = screen(&mut app, &mut t);
    assert!(s.contains("Set Ghostty's font size") && s.contains("- font-size = 14") && s.contains("+ font-size = 15") && !s.contains("- font-family") && !s.contains("+ font-family"), "{s}");
    press(&mut app, KeyCode::Esc);
    let _ = fs::remove_dir_all(home);
}

#[test]
fn an_unset_font_size_shows_the_terminal_s_default_and_writes_only_another() {
    use crate::font::{points, Term};
    let (mut app, mut t, home) = fonts("fonts-size-unset", 3, true, None);
    let cfg = home.join(".config/ghostty/config");
    // (Ghostty's default on Linux; elsewhere its own.)
    let d = Term::Ghostty.default_size();
    let s = screen(&mut app, &mut t);
    assert!(s.contains(&format!(" {} pt + ", points(d))) && s.contains(&format!("Preview, at {} pt (Ghostty's default)", points(d))), "{s}");
    // Narrow: the size on a row of its own under the dropdown, Use still beside it.
    let s = screen(&mut app, &mut Terminal::new(TestBackend::new(64, 20)).unwrap());
    let row = |w: &str| s.lines().position(|l| l.contains(w));
    assert!(row(" pt + ").is_some() && row(" pt + ") == row("Use in").map(|r| r + 1), "{s}");
    // Stepped back to it: nothing to write.
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Left);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    assert!(!app.settings_dlg.as_ref().unwrap().fonts.as_ref().unwrap().modal(), "no question");
    assert!(screen(&mut app, &mut t).contains("Choose a font or a size first."));
    assert!(!cfg.exists());
    // Another: added, in a new file.
    press(&mut app, KeyCode::Up);
    press(&mut app, KeyCode::Tab);
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    let s = screen(&mut app, &mut t);
    assert!(s.contains(&format!("+ font-size = {}   (added at the end)", points(d + 10))) && s.contains("A new file."), "{s}");
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Enter);
    assert_eq!(fs::read_to_string(&cfg).unwrap(), format!("font-size = {}\n", points(d + 10)));
    let _ = fs::remove_dir_all(home);
}

#[test]
fn what_use_wrote_shows_whole_at_any_size_in_either_platform_s_words() {
    use crate::font::{after_write, reload_size_for, Term};
    for (w, h) in [(110, 36), (80, 24), (64, 20)] {
        // Linux: Ghostty reloaded, or not (its keys); the actions named elsewhere (longer):
        // macOS's words on any.
        for (linux, reloaded) in [(true, true), (true, false), (false, false)] {
            let (mut app, _, home) = fonts(&format!("fonts-notes-{w}-{linux}-{reloaded}"), 3, true, Some("font-size = 11\nfont-family = Font 00\n"));
            let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
            let page = app.settings_dlg.as_mut().unwrap().fonts.as_mut().unwrap();
            page.set_linux_for_tests(linux);
            page.set_reload_for_tests(if reloaded { || true } else { || false });
            let said = after_write(Term::Ghostty, linux, || reloaded);
            // Another font and size, written.
            for k in [KeyCode::Enter, KeyCode::Right, KeyCode::Tab, KeyCode::Right, KeyCode::Down, KeyCode::Enter, KeyCode::Right, KeyCode::Enter] {
                press(&mut app, k);
            }
            assert_eq!(fs::read_to_string(home.join(".config/ghostty/config")).unwrap(), "font-size = 12\nfont-family = Font 01\n");
            // Its popup, over the window: every line whole, the path cut from the left.
            let s = screen(&mut app, &mut t);
            for want in ["ghostty/config (the old one kept as config.bak).", said.as_str(), reload_size_for(Term::Ghostty, linux)] {
                assert!(fonts_says(&app, &s, true, want), "[{w}x{h}, linux {linux}] {want}\n{s}");
            }
            assert!(s.contains("Written: …"), "the path cut from the left\n[{w}x{h}] {s}");
            // OK: the page keeps a line of it.
            press(&mut app, KeyCode::Enter);
            let s = screen(&mut app, &mut t);
            assert!(fonts_says(&app, &s, false, "ghostty/config (the old one kept as config.bak).") && !fonts_says(&app, &s, false, &said), "[{w}x{h}, linux {linux}]\n{s}");
            let _ = fs::remove_dir_all(home);
        }
    }
}

#[test]
fn save_on_the_fonts_page_asks_as_use_does_then_writes_the_font() {
    let was = "font-family = Font 00\n";
    let (mut app, mut t, home) = fonts("fonts-save", 3, true, Some(was));
    let (cfg, json) = (home.join(".config/ghostty/config"), app.settings_file.clone().unwrap());
    let save = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
    let asked = |app: &App| app.settings_dlg.as_ref().unwrap().fonts.as_ref().unwrap().modal();
    let tab_size = FIELDS.iter().position(|f| f.key == "editor.tabSize").unwrap();
    assert!(screen(&mut app, &mut t).contains("Save or Use writes the terminal's config"));
    // Font 01 chosen and a setting changed in another category: Ctrl+S saves that, then
    // asks about the font as Use does.
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Right);
    app.settings_dlg.as_mut().unwrap().set(tab_size, Value::from(2));
    app.on_key(save);
    assert!(fs::read_to_string(&json).unwrap().contains("\"editor.tabSize\": 2"), "the other setting kept");
    let s = screen(&mut app, &mut t);
    assert!(s.contains("Set Ghostty's font") && s.contains("+ font-family = Font 01"), "{s}");
    press(&mut app, KeyCode::Esc);
    // Enter on Save asks too; nothing written until Write.
    app.settings_dlg.as_mut().unwrap().focus = Focus::Save;
    press(&mut app, KeyCode::Enter);
    assert!(asked(&app), "Enter on Save asks");
    press(&mut app, KeyCode::Esc);
    assert_eq!(fs::read_to_string(&cfg).unwrap(), was);
    // A click on Save, then Write: written, the old file kept.
    screen(&mut app, &mut t);
    let b = app.settings_dlg.as_ref().unwrap().hits.buttons.iter().find(|b| b.1 == 1).expect("Save").0;
    tap(&mut app, b);
    assert!(asked(&app), "a click on Save asks");
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Enter);
    assert_eq!(fs::read_to_string(&cfg).unwrap(), "font-family = Font 01\n");
    assert_eq!(fs::read_to_string(home.join(".config/ghostty/config.bak")).unwrap(), was);
    press(&mut app, KeyCode::Enter);
    // Other settings that cannot be saved: said so, nothing asked.
    app.settings_dlg.as_mut().unwrap().set(tab_size, Value::from(3));
    app.settings_file = None;
    app.on_key(save);
    assert!(!asked(&app) && screen(&mut app, &mut t).contains("No settings file in this session"), "the error, no question");
    let _ = fs::remove_dir_all(home);
}

#[test]
fn a_terminal_termcode_cannot_tell_gets_the_lines_to_add_and_no_use() {
    let (mut app, mut t, home) = fonts("fonts-unknown", 3, false, None);
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Right);
    let s = screen(&mut app, &mut t);
    assert!(s.contains("cannot tell which terminal"), "{s}");
    assert!(s.contains("font-family = Font 00") && s.contains("font_family Font 00"), "Ghostty's and kitty's lines\n{s}");
    assert!(!s.contains("Use in") && !s.contains("Save or Use writes"), "{s}");
    // Save there is settings.json's alone, and says so.
    app.on_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
    assert!(screen(&mut app, &mut t).contains("Settings saved and applied."));
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    assert!(app.settings_dlg.as_ref().unwrap().fonts.as_ref().unwrap().modal(), "Down stays on the dropdown: Enter opens its list");
    assert!(!home.join(".config").exists(), "nothing written");
    let _ = fs::remove_dir_all(home);
}

#[test]
fn switch_fallback_stays_legible_and_keeps_mouse_keyboard_and_apply_behavior() {
    let (mut app, mut t, path) = setup("graphical-switch");
    click(&mut app, &mut t, "Minimap");
    screen(&mut app, &mut t);
    let (_, control, _) = app.settings_dlg.as_ref().unwrap().hits.rows[0];
    let symbols: String = (control.x..control.x + 3)
        .map(|x| t.backend().buffer()[(x, control.y)].symbol()).collect();
    assert_eq!(symbols, format!(" {} ", icons().check), "a checkbox, ticked (no low-resolution image blocks)");
    app.on_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: control.x + 2, row: control.y, modifiers: KeyModifiers::NONE,
    });
    assert_eq!(app.settings_dlg.as_ref().unwrap().draft["editor.minimap.enabled"], false);
    assert!(app.settings.minimap.enabled, "a switch edits only the draft");
    assert!(screen(&mut app, &mut t).contains("    Disabled"));
    press(&mut app, KeyCode::Char(' '));
    assert_eq!(app.settings_dlg.as_ref().unwrap().value(app.settings_dlg.as_ref().unwrap().rows()[0]), true);
    press(&mut app, KeyCode::Char(' '));
    click(&mut app, &mut t, "Apply");
    assert!(!app.settings.minimap.enabled);
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn palette_cards_preview_draft_colors_without_applying_or_saving() {
    let (mut app, mut t, path) = setup("palette-cards");
    let before = fs::read(&path).unwrap();
    let original = app.settings.theme.clone();
    search(&mut app, "workbench colors");
    click(&mut app, &mut t, "Workbench colors");
    app.on_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL));
    app.paste_text(r##"{"editor.background":"#123456"}"##);
    press(&mut app, KeyCode::Enter);
    let shown = screen(&mut app, &mut t);
    assert!(shown.contains("Draft palette") && shown.contains("Saved palette"), "{shown}");
    let b = t.backend().buffer();
    let (x, y) = shown.lines().enumerate().find_map(|(y, line)| {
        line.find("Draft palette").map(|x| (line[..x].chars().count() as u16, y as u16))
    }).unwrap();
    assert!((y + 1..y + 7).any(|yy| (x..x + 24).any(|xx| {
        let cell = &b[(xx, yy)];
        cell.bg == Color::Rgb(0x12, 0x34, 0x56) || cell.fg == Color::Rgb(0x12, 0x34, 0x56)
    })), "draft palette must use the edited background");
    assert_eq!(app.settings.theme, original);
    assert_eq!(fs::read(&path).unwrap(), before);
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn apply_only_previews_and_discard_restores_the_previous_settings() {
    let (mut app, mut t, path) = setup("preview");
    let before = fs::read(&path).unwrap();
    click(&mut app, &mut t, "Editor");
    click(&mut app, &mut t, "Tab size");
    press(&mut app, KeyCode::Right);
    assert_eq!(app.settings.tab_size, 4, "editing must not apply");
    click(&mut app, &mut t, "Apply");
    assert_eq!(app.settings.tab_size, 5, "Apply must update the running editor");
    assert_eq!(fs::read(&path).unwrap(), before, "Apply must not persist");
    app.refresh();
    assert_eq!(app.settings.tab_size, 5, "focus refresh must not replace the preview");
    press(&mut app, KeyCode::Esc);
    assert!(screen(&mut app, &mut t).contains("Unsaved settings"));
    click(&mut app, &mut t, "Cancel");
    assert!(app.settings_dlg.is_some());
    press(&mut app, KeyCode::Esc);
    click(&mut app, &mut t, "Discard");
    assert!(app.settings_dlg.is_none());
    assert_eq!(app.settings.tab_size, 4, "discard must roll back previews");
    assert_eq!(fs::read(&path).unwrap(), before);
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

/// Discard puts back the view toggles as they were when Settings opened, though Apply set
/// them from the settings meanwhile.
#[test]
fn discarding_settings_restores_the_view_toggles() {
    let (mut app, mut t, path) = setup("toggles");
    app.settings_dlg = None;
    let off = ViewToggles {
        rainbow: false,
        guides: false,
        overview_ruler: false,
        minimap: false,
        rulers: false,
    };
    app.toggles = off;
    open(&mut app);
    click(&mut app, &mut t, "Editor");
    click(&mut app, &mut t, "Tab size");
    press(&mut app, KeyCode::Right);
    click(&mut app, &mut t, "Apply");
    assert!(app.toggles.rulers, "Apply sets them from the settings");
    press(&mut app, KeyCode::Esc);
    click(&mut app, &mut t, "Discard");
    assert!(app.settings_dlg.is_none());
    assert_eq!(app.toggles, off);
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn save_applies_and_persists_without_losing_comments_or_other_keys() {
    let (mut app, mut t, path) = setup("save");
    click(&mut app, &mut t, "Editor");
    click(&mut app, &mut t, "Tab size");
    press(&mut app, KeyCode::Right);
    click(&mut app, &mut t, "Save");
    assert_eq!(app.settings.tab_size, 5);
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("// keep this comment") && text.contains("// keep this too"));
    let values = crate::settings::parse_jsonc(&text).unwrap();
    assert_eq!(values["editor.tabSize"], 5);
    assert_eq!(values["custom.unrelated"], serde_json::json!({"value": 9}));
    press(&mut app, KeyCode::Esc);
    assert!(app.settings_dlg.is_none(), "saved settings close without a warning");
    assert_eq!(crate::settings::load(&path).unwrap().tab_size, 5);
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn leaving_unsaved_settings_defaults_to_cancel_and_never_saves_on_enter() {
    let (mut app, mut t, path) = setup("cancel-default");
    let before = fs::read(&path).unwrap();
    click(&mut app, &mut t, "Editor");
    press(&mut app, KeyCode::Right);
    for _ in 0..3 {
        press(&mut app, KeyCode::Down);
    }
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Esc);
    screen(&mut app, &mut t);
    press(&mut app, KeyCode::Enter);
    assert!(app.settings_dlg.is_some(), "Enter on the warning must keep editing by default");
    assert!(!app.settings_dlg.as_ref().unwrap().confirm);
    assert_eq!(fs::read(&path).unwrap(), before, "Enter must not save implicitly");
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn checkbox_dropdown_and_drag_use_the_drawn_positions() {
    let (mut app, mut t, path) = setup("controls");
    click(&mut app, &mut t, "Editor");
    click(&mut app, &mut t, "Render whitespace");
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    click(&mut app, &mut t, "Apply");
    assert_eq!(app.settings.render_whitespace, crate::editor::Whitespace::None);
    click(&mut app, &mut t, "Minimap");
    click(&mut app, &mut t, "Enable minimap");
    click(&mut app, &mut t, "Apply");
    assert!(!app.settings.minimap.enabled);
    screen(&mut app, &mut t);
    let from = app.settings_dlg.as_ref().unwrap().hits.area;
    let mouse = |app: &mut App, kind, x, y| {
        app.on_mouse(MouseEvent { kind, column: x, row: y, modifiers: KeyModifiers::NONE });
    };
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), from.x + 12, from.y);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), 1, 1);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), 1, 1);
    screen(&mut app, &mut t);
    let after = app.settings_dlg.as_ref().unwrap().hits.area;
    assert_eq!(after.as_position(), Position::new(0, 1));
    let close = app.settings_dlg.as_ref().unwrap().hits.close;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), close.x, close.y);
    click(&mut app, &mut t, "Discard");
    assert!(app.settings.minimap.enabled);
    assert_eq!(app.settings.render_whitespace, crate::editor::Whitespace::Boundary);
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn save_refuses_external_edits_and_invalid_json_without_losing_the_draft() {
    let (mut app, mut t, path) = setup("conflict");
    click(&mut app, &mut t, "Editor");
    click(&mut app, &mut t, "Tab size");
    press(&mut app, KeyCode::Right);
    fs::write(&path, "{\"editor.tabSize\": 8}\n").unwrap();
    click(&mut app, &mut t, "Save");
    assert_eq!(fs::read_to_string(&path).unwrap(), "{\"editor.tabSize\": 8}\n");
    assert_eq!(app.settings.tab_size, 4);
    assert!(app.settings_dlg.as_ref().unwrap().note.contains("changed on disk"));
    press(&mut app, KeyCode::Esc);
    click(&mut app, &mut t, "Discard");
    assert_eq!(app.settings.tab_size, 8, "closing should load the external settings");
    open(&mut app);
    search(&mut app, "workbench colors");
    click(&mut app, &mut t, "Workbench colors");
    app.on_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL));
    app.paste_text("{invalid JSON}");
    click(&mut app, &mut t, "Apply");
    assert!(app.settings_dlg.as_ref().unwrap().edit.is_some());
    assert_eq!(app.settings.tab_size, 8);
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn tiny_terminals_and_resize_keep_the_dialog_within_the_frame() {
    let (mut app, mut t, path) = setup("resize");
    for (w, h) in [(110, 36), (50, 18), (30, 10), (15, 4), (1, 1), (100, 30)] {
        t.backend_mut().resize(w, h);
        t.resize(Rect::new(0, 0, w, h)).unwrap();
        screen(&mut app, &mut t);
        let r = app.settings_dlg.as_ref().unwrap().hits.area;
        assert!(r.right() <= w && r.bottom() <= h, "{w}x{h}: {r:?}");
    }
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn sliders_drag_to_both_limits_and_save_nested_spacing() {
    let (mut app, mut t, path) = setup("slider");
    click(&mut app, &mut t, "Layout");
    screen(&mut app, &mut t);
    let (_, track, _) = app.settings_dlg.as_ref().unwrap().hits.rows[0];
    let mouse = |app: &mut App, kind, x| {
        app.on_mouse(MouseEvent { kind, column: x, row: track.y, modifiers: KeyModifiers::NONE });
    };
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), track.x);
    assert_eq!(app.settings_dlg.as_ref().unwrap().draft["termcode.spacing"]["sidebarWidth"], 12);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), track.right() + 10);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), track.right() + 10);
    assert_eq!(app.settings_dlg.as_ref().unwrap().draft["termcode.spacing"]["sidebarWidth"], 200);
    assert_eq!(app.settings.spacing.sidebar_width, 36);
    click(&mut app, &mut t, "Save");
    assert_eq!(settings::load(&path).unwrap().spacing.sidebar_width, 200);
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn save_then_preview_then_discard_returns_to_the_last_save() {
    let (mut app, mut t, path) = setup("save-preview");
    click(&mut app, &mut t, "Editor");
    click(&mut app, &mut t, "Tab size");
    press(&mut app, KeyCode::Right);
    click(&mut app, &mut t, "Save");
    click(&mut app, &mut t, "Tab size");
    press(&mut app, KeyCode::Right);
    click(&mut app, &mut t, "Apply");
    assert_eq!(app.settings.tab_size, 6);
    press(&mut app, KeyCode::Esc);
    click(&mut app, &mut t, "Discard");
    assert_eq!(app.settings.tab_size, 5);
    assert_eq!(settings::load(&path).unwrap().tab_size, 5);
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn quick_keys_show_as_a_keyboard_and_a_key_takes_a_command_from_its_list() {
    let (mut app, mut t, path) = setup("keyboard");
    search(&mut app, "Quick keys");
    let s = screen(&mut app, &mut t);
    assert!(s.contains("Ctrl+T, then") && s.contains("Space") && s.contains("runs a command"), "the keyboard, on the page: {s}");
    let key = |app: &App, ch: char| {
        let d = app.settings_dlg.as_ref().unwrap();
        d.hits.keys.iter().find(|k| k.1 == (KeyCode::Char(ch), KeyModifiers::NONE)).unwrap().0
    };
    let at = |app: &mut App, kind, r: Rect| app.on_mouse(MouseEvent { kind, column: r.x + 1, row: r.y, modifiers: KeyModifiers::NONE });
    let draft = |app: &App| app.settings_dlg.as_ref().unwrap().draft.get(QUICK).cloned();
    // Pointing at a key: a card with what it runs.
    let (q, tk) = (key(&app, 'q'), key(&app, 't'));
    at(&mut app, MouseEventKind::Moved, q);
    assert!(screen(&mut app, &mut t).contains(" Q  No command "));
    at(&mut app, MouseEventKind::Moved, tk);
    assert!(screen(&mut app, &mut t).contains("T  View: Toggle Terminal"));
    // Clicking one: its list; typing finds a command, Enter gives it to the key.
    at(&mut app, MouseEventKind::Down(MouseButton::Left), q);
    for c in "toggle word wrap".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    let s = screen(&mut app, &mut t);
    assert!(s.contains("Q runs") && s.contains("View: Toggle Word Wrap"), "{s}");
    press(&mut app, KeyCode::Enter);
    assert_eq!(draft(&app), Some(serde_json::json!({"q": "View: Toggle Word Wrap"})));
    // A default key set to none is written as ""; given its default again, it is not written.
    at(&mut app, MouseEventKind::Down(MouseButton::Left), tk);
    for _ in 0..40 {
        press(&mut app, KeyCode::PageUp);
    }
    press(&mut app, KeyCode::Enter);
    assert_eq!(draft(&app), Some(serde_json::json!({"q": "View: Toggle Word Wrap", "t": ""})));
    screen(&mut app, &mut t);
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Left);
    press(&mut app, KeyCode::Enter);
    for c in "toggle terminal".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    assert_eq!(draft(&app), Some(serde_json::json!({"q": "View: Toggle Word Wrap"})));
    // Esc: back to the settings; Save keeps it.
    press(&mut app, KeyCode::Esc);
    assert!(app.settings_dlg.as_ref().unwrap().board.is_none());
    assert!(app.settings_dlg.is_some(), "Esc left the keyboard, not the dialog");
    click(&mut app, &mut t, "Save");
    let c = (KeyCode::Char('q'), KeyModifiers::NONE);
    assert!(app.settings.prefix_keys.contains(&(c, "View: Toggle Word Wrap".into())));
    let saved = settings::parse_jsonc(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(saved.get(QUICK), Some(&serde_json::json!({"q": "View: Toggle Word Wrap"})));
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn the_search_box_and_a_quick_keys_list_move_their_caret() {
    let (mut app, _t, path) = setup("caret");
    // "ab", ←, "x", Home, "y", End, Ctrl+←, "z": "zyaxb".
    let edit = |app: &mut App| {
        "ab".chars().for_each(|c| press(app, KeyCode::Char(c)));
        press(app, KeyCode::Left);
        press(app, KeyCode::Char('x'));
        press(app, KeyCode::Home);
        press(app, KeyCode::Char('y'));
        press(app, KeyCode::End);
        app.on_key(KeyEvent::new(KeyCode::Left, KeyModifiers::CONTROL));
        press(app, KeyCode::Char('z'));
    };
    search(&mut app, "");
    edit(&mut app);
    assert_eq!(app.settings_dlg.as_ref().unwrap().query, "zyaxb", "Settings' search");
    press(&mut app, KeyCode::Esc);
    search(&mut app, "Quick keys");
    for _ in 0..3 {
        press(&mut app, KeyCode::Enter); // the row, its keyboard, the key's list
    }
    edit(&mut app);
    let d = app.settings_dlg.as_ref().unwrap();
    assert_eq!(d.board.as_ref().and_then(|b| b.pick.as_ref()).map(|p| p.query.as_str()), Some("zyaxb"), "a quick key's list");
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}
