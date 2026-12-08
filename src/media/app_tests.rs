use super::*;
use crate::panel::App;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::Terminal;
use std::fs;
use std::os::unix::fs::PermissionsExt;

fn screen(app: &mut App, t: &mut Terminal<TestBackend>) -> String {
    t.draw(|f| crate::ui::draw(app, f)).unwrap();
    let b = t.backend().buffer();
    (0..b.area.height).map(|y| (0..b.area.width).map(|x| b[(x, y)].symbol()).collect::<String>()).collect::<Vec<_>>().join("\n")
}

/// The jobs (decoding, pdfinfo, pdftoppm) given time to come.
fn settle(app: &mut App, t: &mut Terminal<TestBackend>, until: &str) -> String {
    for _ in 0..300 {
        tick(app);
        let s = screen(app, t);
        if s.contains(until) {
            return s;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("no {until:?}\n{}", screen(app, t));
}

fn mouse(app: &mut App, kind: MouseEventKind, x: u16, y: u16) {
    app.on_mouse(MouseEvent { kind, column: x, row: y, modifiers: KeyModifiers::NONE });
}

fn click(app: &mut App, r: Rect) {
    mouse(app, MouseEventKind::Down(MouseButton::Left), r.x + 1, r.y);
    mouse(app, MouseEventKind::Up(MouseButton::Left), r.x + 1, r.y);
}

fn press(app: &mut App, c: char) {
    app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
}

#[test]
fn a_picture_opens_as_one_zooms_and_shows_its_bytes_on_asking() {
    let dir = std::env::temp_dir().join(format!("termcode-media-png-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    RgbaImage::from_pixel(40, 20, Rgba([200, 30, 30, 255])).save(dir.join("red.png")).unwrap();
    let mut app = App::new(dir.clone(), None);
    let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
    app.open_file(0, "red.png", false);
    app.focus = Focus::Editor;
    app.side_visible = false; // the bar whole in 120 columns
    let s = settle(&mut app, &mut t, "red.png · 40×20 · PNG");
    assert!(s.contains(&crate::ui::kit::btn_text("Fit")) && s.contains(&crate::ui::kit::btn_text("1:1")) && s.contains(&crate::ui::kit::btn_text("picture")) && s.contains(&crate::ui::kit::btn_text("hexdump")), "{s}");
    assert!(matches!(app.docs.get("file:red.png"), Some(Doc::Text(b)) if b.shows == crate::editor::Shows::Media(Kind::Image) && b.lines.len() == 1), "no lines read");
    let status = s.lines().last().unwrap_or("");
    assert!(status.contains("Image") && !status.contains("Ln 1"), "{status}");
    // 1: its own pixels (100%); +: larger; 0: fitted again.
    press(&mut app, '1');
    assert!(screen(&mut app, &mut t).contains(" 100% "));
    press(&mut app, '+');
    assert!(screen(&mut app, &mut t).contains(" 125% "));
    press(&mut app, '0');
    assert!(!screen(&mut app, &mut t).contains(" 125% "));
    // hexdump, then the picture again.
    let btn = |app: &App, how: As| app.ui.view_btns.iter().find(|(_, h)| *h == how).unwrap().0;
    let r = btn(&app, As::Hex);
    click(&mut app, r);
    let s = screen(&mut app, &mut t);
    assert!(s.contains("00000000  89 50 4e 47"), "its bytes\n{s}");
    let r = btn(&app, As::Main);
    click(&mut app, r);
    settle(&mut app, &mut t, "40×20");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn an_stl_model_is_drawn_shaded_and_turned_by_keys_drag_and_wheel() {
    let dir = std::env::temp_dir().join(format!("termcode-media-stl-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    use super::stl::tests::{binary, boxed};
    fs::write(dir.join("cube.stl"), binary(b"solid cube", &boxed([2.0, 3.0, 4.0]))).unwrap();
    fs::write(dir.join("bad.STL"), "solid nothing here\nendsolid\n").unwrap();
    let mut app = App::new(dir.clone(), None);
    let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
    app.open_file(0, "cube.stl", false);
    (app.focus, app.side_visible) = (Focus::Editor, false);
    let s = settle(&mut app, &mut t, "cube.stl · 12 triangles · 2×3×4 · 684 bytes");
    let btn = crate::ui::kit::btn_text;
    assert!(s.contains(&btn("Reset")) && s.contains(&btn("model")) && s.contains(&btn("hexdump")) && !s.contains(&btn("1:1")) && s.contains(" 100% "), "{s}");
    assert!(s.lines().last().unwrap_or("").contains("STL"), "{s}");
    // Its picture comes from a job: the model in the middle, the background in a corner.
    let key = "file:cube.stl";
    for _ in 0..300 {
        tick(&mut app);
        screen(&mut app, &mut t);
        if !app.media.views[key].shots.is_empty() && !app.media.busy() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    screen(&mut app, &mut t);
    let geo = app.media.views[key].geo.unwrap();
    let cell = |t: &Terminal<TestBackend>, x: u16, y: u16| t.backend().buffer()[(x, y)].bg;
    let bg = crate::ui::graphics::pixel(P.editor_bg);
    let corner = cell(&t, geo.area.x, geo.area.bottom() - 1);
    assert_eq!(corner, ratatui::style::Color::Rgb(bg[0], bg[1], bg[2]), "the background in the corner");
    assert_ne!(cell(&t, geo.area.x + geo.area.width / 2, geo.area.y + geo.area.height / 2), corner, "the model in the middle");
    // The arrows turn it 15° a press.
    app.on_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    app.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(app.media.views[key].turn, (15.0, 15.0));
    app.on_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
    app.on_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
    assert_eq!(app.media.views[key].turn, (345.0, 15.0), "past 0: on round");
    // A drag: half a degree a pixel.
    let (x, y) = (geo.area.x + 20, geo.area.y + 10);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x, y);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), x + 4, y);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), x + 4, y + 1);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), x + 4, y + 1);
    let (cw, ch) = (f32::from(geo.cell.0), f32::from(geo.cell.1));
    assert_eq!(app.media.views[key].turn, ((345.0 + 4.0 * cw * 0.5) % 360.0, 15.0 + ch * 0.5));
    assert!(matches!(app.drag, Drag::None), "let go");
    // A new angle: a new picture.
    let before = app.media.views[key].shots.last().map(|s| s.0);
    settle(&mut app, &mut t, "cube.stl");
    for _ in 0..300 {
        tick(&mut app);
        screen(&mut app, &mut t);
        if app.media.views[key].shots.last().map(|s| s.0) != before {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_ne!(app.media.views[key].shots.last().map(|s| s.0), before, "drawn again");
    // The wheel zooms (no Ctrl needed); 0 resets the zoom and the angle.
    mouse(&mut app, MouseEventKind::ScrollUp, x, y);
    settle(&mut app, &mut t, " 110% ");
    press(&mut app, '0');
    settle(&mut app, &mut t, " 100% ");
    assert_eq!(app.media.views[key].turn, (0.0, 0.0));
    let idle = |app: &mut App, t: &mut Terminal<TestBackend>| {
        for _ in 0..300 {
            tick(app);
            screen(app, t);
            if !app.media.busy() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("still drawing");
    };
    idle(&mut app, &mut t);
    // One picture at a time: turned again before the first came back (its reply waits
    // for `tick`), still one job.
    app.on_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    screen(&mut app, &mut t);
    app.on_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    screen(&mut app, &mut t);
    assert_eq!((app.media.jobs, app.media.drawing.len()), (1, 1), "one drawing at a time");
    idle(&mut app, &mut t);
    // The file changed (a later mtime): read again, as turned as it was, drawn again.
    let shown = app.media.views[key].shots.last().map(|s| s.0);
    fs::write(dir.join("cube.stl"), binary(b"", &boxed([5.0; 3])[..1])).unwrap();
    fs::File::options().write(true).open(dir.join("cube.stl")).unwrap().set_modified(SystemTime::now() + Duration::from_secs(60)).unwrap();
    settle(&mut app, &mut t, "cube.stl · 1 triangle · 5×5×0 · 134 bytes");
    idle(&mut app, &mut t);
    assert_eq!(app.media.views[key].turn, (30.0, 0.0));
    assert!(app.media.views[key].shots.last().is_some_and(|s| Some(s.0) != shown), "drawn again");
    // A file without triangles says so.
    app.open_file(0, "bad.STL", false);
    settle(&mut app, &mut t, "no triangles");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn one_model_in_two_groups_of_different_sizes_settles() {
    let dir = std::env::temp_dir().join(format!("termcode-media-stl-split-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("cube.stl"), stl::tests::binary(b"", &stl::tests::boxed([1.0; 3]))).unwrap();
    let mut app = App::new(dir.clone(), None);
    let mut t = Terminal::new(TestBackend::new(120, 40)).unwrap();
    app.open_file(0, "cube.stl", false);
    (app.focus, app.side_visible) = (Focus::Editor, false);
    settle(&mut app, &mut t, "cube.stl · 12 triangles");
    // The same model above and below, the halves of different heights: each its picture.
    app.split(0, true);
    assert_eq!(app.groups.len(), 2);
    (app.groups[0].frac.y1, app.groups[1].frac.y0) = (0.3, 0.3);
    let settled = (0..300).any(|_| {
        tick(&mut app);
        screen(&mut app, &mut t);
        std::thread::sleep(Duration::from_millis(10));
        !app.media.busy()
    });
    assert!(settled, "still drawing: {} jobs", app.media.jobs);
    // Then frames draw nothing new.
    for _ in 0..5 {
        std::thread::sleep(Duration::from_millis(20));
        tick(&mut app);
        screen(&mut app, &mut t);
        assert_eq!((app.media.jobs, app.media.drawing.len()), (0, 0), "drawn again and again");
    }
    assert_eq!(app.media.views["file:cube.stl"].shots.len(), 3, "the one before the split, then one a group");
    // A picture that failed (its job panicked) says so, and frees the tab.
    app.media.drawing.insert("file:cube.stl".into());
    app.media.jobs += 1;
    app.media.tx.send(Msg::Shot("file:cube.stl".into(), 0, Err("could not draw it (a bug in termcode)".into()))).unwrap();
    settle(&mut app, &mut t, "could not draw it");
    assert_eq!((app.media.jobs, app.media.drawing.len()), (0, 0));
    let _ = fs::remove_dir_all(&dir);
}

fn script(path: &Path, body: &str) {
    fs::write(path, format!("#!/bin/sh\n{body}")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// A PDF in `dir` and poppler's tools, as far as termcode asks them: three letter
/// pages, each with a line of two words at its top left.
fn fake_pdf(dir: &Path) -> PathBuf {
    let _ = fs::remove_dir_all(dir);
    let tools = dir.join("tools");
    fs::create_dir_all(&tools).unwrap();
    fs::write(dir.join("doc.pdf"), "%PDF-1.4 fake\n").unwrap();
    RgbaImage::from_pixel(17, 22, Rgba([255, 255, 255, 255])).save(tools.join("page.png")).unwrap();
    script(&tools.join("pdfinfo"), "printf 'Pages:          3\\n'; for n in 1 2 3; do printf 'Page    %s size: 612 x 792 pts\\n' $n; done\n");
    script(&tools.join("pdftoppm"), "echo \"$*\" >> \"$(dirname \"$0\")/ppm.log\"\ncat \"$(dirname \"$0\")/page.png\"\n");
    script(
        &tools.join("pdftotext"),
        concat!(
            "line() { printf '<line xMin=\"0\">\\n<word xMin=\"0\" yMin=\"0\" xMax=\"300\" yMax=\"100\">%s</word>\\n<word xMin=\"300\" yMin=\"0\" xMax=\"612\" yMax=\"100\">world</word>\\n</line>\\n' \"$1\"; }\n",
            "case \"$*\" in\n",
            "  *'-bbox-layout -f '*) line Hello ;;\n",
            "  *-bbox-layout*) for w in Hello Hi Third; do printf '<page width=\"612\">\\n'; line $w; done ;;\n",
            "  *) printf 'Intro\\nfirst page\\fSecond\\fThird\\n' ;;\n",
            "esac\n"
        ),
    );
    script(&tools.join("pdftohtml"), "printf '<outline>\\n<item page=\"1\">Intro</item>\\n<item page=\"3\">The end</item>\\n</outline>\\n'\n");
    tools
}

/// The Kitty graphics commands a frame sends (in its cells' text).
fn sent(t: &Terminal<TestBackend>) -> String {
    t.backend().buffer().content.iter().map(|c| c.symbol()).filter(|s| s.contains("\x1b_G")).collect()
}

#[test]
fn a_pdf_in_kitty_is_tiles_sent_once_then_scrolled_by_cells() {
    let dir = std::env::temp_dir().join(format!("termcode-media-tiles-{}", std::process::id()));
    let tools = fake_pdf(&dir);
    let mut app = App::new(dir.clone(), None);
    (app.media.tools, app.media.gfx) = (Some(tools), Some(crate::ui::graphics::Graphics::kitty()));
    let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
    app.open_file(0, "doc.pdf", false);
    (app.focus, app.side_visible) = (Focus::Editor, false);
    // The pages come; their tiles go out (PNG, as placeholders' images), then nothing.
    let mut first = String::new();
    for _ in 0..300 {
        tick(&mut app);
        screen(&mut app, &mut t);
        first.push_str(&sent(&t));
        if app.media.views["file:doc.pdf"].tiles.len() >= 6 && sent(&t).is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(first.contains("a=T,U=1,f=100") && first.contains(&format!("c={},r={}", TILE.0, TILE.1)), "tiles sent");
    let geo = app.media.views["file:doc.pdf"].geo.unwrap();
    let top = |t: &Terminal<TestBackend>| t.backend().buffer()[(geo.area.x + 30, geo.area.y)].symbol().to_string();
    let before = top(&t);
    assert!(before.starts_with('\u{10EEEE}'), "a placeholder: {before:?}");
    // A notch of the wheel: three rows on, the same tiles, no pixels sent.
    mouse(&mut app, MouseEventKind::ScrollDown, geo.area.x + 30, geo.area.y + 5);
    screen(&mut app, &mut t);
    assert!(!sent(&t).contains(&format!("c={},r={}", TILE.0, TILE.1)), "scrolling sends no tiles, cells only (the slider's own picture aside)");
    assert_ne!(top(&t), before, "the cells point further down");
    // A selection remakes the tiles under it; the old ones leave the frame after.
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), geo.area.x + 2, geo.area.y + 1);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), geo.area.x + 2, geo.area.y + 1);
    screen(&mut app, &mut t);
    assert!(sent(&t).contains("a=T"), "the lit tile sent");
    screen(&mut app, &mut t);
    assert!(sent(&t).contains("a=d,d=I"), "the one it replaced deleted");
    // Ctrl+wheel zooms around the mouse.
    app.on_mouse(MouseEvent { kind: MouseEventKind::ScrollUp, column: geo.area.x + 30, row: geo.area.y + 5, modifiers: KeyModifiers::CONTROL });
    assert!(app.media.views["file:doc.pdf"].scale.is_some_and(|s| s > geo.scale), "zoomed in");
    let _ = fs::remove_dir_all(&dir); // a page may still be drawing (the fake logs here)
}

#[test]
fn a_pdf_finds_its_text_across_its_pages() {
    let dir = std::env::temp_dir().join(format!("termcode-media-find-{}", std::process::id()));
    let tools = fake_pdf(&dir);
    let mut app = App::new(dir.clone(), None);
    app.media.tools = Some(tools);
    let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
    app.open_file(0, "doc.pdf", false);
    (app.focus, app.side_visible) = (Focus::Editor, false);
    settle(&mut app, &mut t, "page 1 of 3");
    // Ctrl+F, "world": one a page, in the whole document (its words asked for).
    app.on_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL));
    assert_eq!(app.focus, Focus::Find);
    for c in "world".chars() {
        press(&mut app, c);
    }
    for _ in 0..300 {
        tick(&mut app);
        if app.find.as_ref().is_some_and(|f| f.matches.len() == 3) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let s = screen(&mut app, &mut t);
    assert_eq!(app.find.as_ref().map(|f| (f.matches.len(), f.cur)), Some((3, Some(0))), "{s}");
    assert!(s.contains("1 of 3"), "the Find box counts them\n{s}");
    // Enter: the next, on page 2, then page 3; Shift+Enter back.
    app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    settle(&mut app, &mut t, "2 of 3");
    assert_eq!(app.media.views["file:doc.pdf"].now, 1, "at page 2");
    app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    settle(&mut app, &mut t, "page 3 of 3");
    app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT));
    settle(&mut app, &mut t, "2 of 3");
    // A phrase across words; nothing found says so.
    app.find.as_mut().unwrap().query = "third world".into();
    app.find_refresh();
    assert_eq!(app.find.as_ref().unwrap().matches.len(), 1);
    app.find.as_mut().unwrap().query = "nowhere".into();
    app.find_step(1);
    assert_eq!(app.msg, "No results");
    let _ = fs::remove_dir_all(&dir); // a page may still be drawing (the fake logs here)
}

#[test]
fn a_pdf_scrolls_selects_and_copies_its_text() {
    let dir = std::env::temp_dir().join(format!("termcode-media-pdf-{}", std::process::id()));
    let tools = fake_pdf(&dir);
    let mut app = App::new(dir.clone(), None);
    app.media.tools = Some(tools.clone());
    let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
    app.open_file(0, "doc.pdf", false);
    app.focus = Focus::Editor;
    app.side_visible = false;
    let s = settle(&mut app, &mut t, "page 1 of 3");
    assert!(s.contains("612×792 pt") && s.contains(&crate::ui::kit::btn_text("pages")) && s.contains(&crate::ui::kit::btn_text("text")) && s.contains(&crate::ui::kit::btn_text("‹")), "{s}");
    assert!(app.ui.scrollbars.iter().any(|sb| sb.target == ScrollTarget::Media(0)), "a scrollbar");
    // Down the document: PgDn moves a screen, › a page, End to the end.
    let top = app.media.views["file:doc.pdf"].scroll;
    app.on_key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE));
    screen(&mut app, &mut t);
    assert!(app.media.views["file:doc.pdf"].scroll > top + 100.0, "a screen down");
    let next = app.media.hits.iter().find(|(_, h)| *h == Hit::Next).unwrap().0;
    click(&mut app, next);
    settle(&mut app, &mut t, "page 2 of 3");
    app.on_key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE));
    settle(&mut app, &mut t, "page 3 of 3");
    let drawn = (0..300).any(|_| {
        tick(&mut app);
        std::thread::sleep(Duration::from_millis(10));
        fs::read_to_string(tools.join("ppm.log")).unwrap_or_default().contains("-f 3 -l 3")
    });
    assert!(drawn, "drawn as they came into view");
    // The scrollbar dragged to its top: page 1 again.
    set_scroll(&mut app, 0, 0);
    let s = settle(&mut app, &mut t, "page 1 of 3");
    // A drag from the first word to the second selects both; Ctrl+C copies them.
    settle(&mut app, &mut t, "page 1 of 3");
    for _ in 0..100 {
        tick(&mut app);
        if app.media.views.values().any(|v| v.words.contains_key(&0)) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let geo = app.media.views.get("file:doc.pdf").and_then(|v| v.geo).unwrap();
    let (y, x0, x1) = (geo.area.y + 1, geo.area.x + 2, geo.area.right() - 3);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x0, y);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), x1, y);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), x1, y);
    app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert_eq!(app.clip, "Hello world", "{s}\n{}", app.msg);
    app.on_key(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::CONTROL));
    assert_eq!(app.msg, "a PDF is read-only");
    // The table of contents in the Outline: its rows go to their pages.
    app.outline_open = true;
    let s = settle(&mut app, &mut t, "The end");
    assert!(s.contains("Intro"), "{s}");
    let row = app.ui.outline_rows[1].0;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), row.x + 4, row.y);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), row.x + 4, row.y);
    screen(&mut app, &mut t);
    assert_eq!(app.media.views["file:doc.pdf"].now, 2, "at page 3");
    (app.outline_open, app.focus) = (false, Focus::Editor);
    // Two pages a row while whole pages fit; zoomed in, one again.
    let two = app.media.hits.iter().find(|(_, h)| *h == Hit::Two).unwrap().0;
    click(&mut app, two);
    app.on_key(KeyEvent::new(KeyCode::Home, KeyModifiers::NONE));
    settle(&mut app, &mut t, "pages 1–2 of 3");
    press(&mut app, '1');
    settle(&mut app, &mut t, "page 1 of 3");
    press(&mut app, '0');
    settle(&mut app, &mut t, "pages 1–2 of 3");
    // Its text: the pages as headings.
    let btn = app.ui.view_btns.iter().find(|(_, h)| *h == As::Text).unwrap().0;
    click(&mut app, btn);
    let s = screen(&mut app, &mut t);
    assert!(s.contains("## Page 2") && s.contains("first page") && s.contains("Third"), "{s}");
    let _ = fs::remove_dir_all(&dir); // a page may still be drawing (the fake logs here)
}

#[test]
fn while_a_pdf_loads_the_loop_looks_often_then_rests() {
    let dir = std::env::temp_dir().join(format!("termcode-media-busy-{}", std::process::id()));
    let tools = fake_pdf(&dir);
    let mut app = App::new(dir.clone(), None);
    app.media.tools = Some(tools);
    let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
    app.open_file(0, "doc.pdf", false);
    (app.focus, app.side_visible) = (Focus::Editor, false);
    // Its first frame asks pdfinfo and the outline: their replies wait for the next turn.
    let wait = app.step(&mut t, &mut true, |_| Ok(None)).unwrap();
    assert!(wait <= Duration::from_millis(100), "a PDF loading, yet the loop looks every {wait:?}");
    // Then its pages and their words, each reply counted out: then the loop rests.
    let end = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let wait = app.step(&mut t, &mut true, |_| Ok(None)).unwrap();
        if wait > Duration::from_millis(100) {
            break;
        }
        assert!(std::time::Instant::now() < end, "never rests: wait {wait:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!app.media.views["file:doc.pdf"].pages.is_empty(), "its pages came first");
    let _ = fs::remove_dir_all(&dir);
}
