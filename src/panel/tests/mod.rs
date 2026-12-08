use super::*;
use ratatui::backend::TestBackend;

mod diffs;
mod editing;
mod event_loop;
mod explorer;
mod github;
mod searching;
mod source_control;
mod terminals;
mod workbench;

/// The settled screen: draws again while highlighting catches up, as the event loop
/// does (one 6 ms frame is not enough under a loaded test run).
pub fn screen(app: &mut App, t: &mut Terminal<TestBackend>) -> String {
    t.draw(|f| crate::ui::draw(app, f)).unwrap();
    for _ in 0..10_000 {
        if !app.hl_pending() {
            break;
        }
        t.draw(|f| crate::ui::draw(app, f)).unwrap();
    }
    assert!(!app.hl_pending(), "highlighting never settled");
    let b = t.backend().buffer();
    (0..b.area.height)
        .map(|y| (0..b.area.width).map(|x| b[(x, y)].symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

fn key(app: &mut App, code: KeyCode, m: KeyModifiers) {
    app.on_key(KeyEvent::new(code, m));
}

fn typ(app: &mut App, s: &str) {
    for c in s.chars() {
        key(app, KeyCode::Char(c), KeyModifiers::NONE);
    }
}

fn mouse(app: &mut App, kind: MouseEventKind, x: u16, y: u16) {
    app.on_mouse(MouseEvent { kind, column: x, row: y, modifiers: KeyModifiers::NONE });
}

fn wait(app: &mut App) {
    for _ in 0..300 {
        app.drain();
        if app.search.child.is_none() && app.search.queued.is_none() && app.loading.is_empty() && !app.gitui.busy() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A throwaway repo with one commit; local config keeps hooks and signing out.
fn repo(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("termcode-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(d.join("src")).unwrap();
    let g = |args: &[&str]| {
        let ok = Command::new("git").arg("-C").arg(&d).args(args).output().unwrap().status.success();
        assert!(ok, "{args:?}");
    };
    g(&["init", "-q"]);
    g(&["config", "user.name", "t"]);
    g(&["config", "user.email", "t@t"]);
    g(&["config", "commit.gpgsign", "false"]);
    g(&["config", "core.hooksPath", "/dev/null"]);
    fs::write(d.join("src/main.rs"), "fn main() {\n    println!(\"needle\");\n}\n").unwrap();
    fs::write(d.join("README.md"), "hello\n").unwrap();
    g(&["add", "-A"]);
    g(&["commit", "-q", "-m", "init"]);
    d.canonicalize().unwrap()
}

/// Screen cell of the `k`-th char of the first `needle` on screen.
fn cell_of(t: &Terminal<TestBackend>, needle: &str, k: usize) -> (u16, u16) {
    let b = t.backend().buffer();
    for y in 0..b.area.height {
        let syms: Vec<&str> = (0..b.area.width).map(|x| b[(x, y)].symbol()).collect();
        let line: String = syms.concat();
        if let Some(i) = line.find(needle) {
            let x = line[..i].chars().count() + k;
            return (x as u16, y);
        }
    }
    panic!("{needle:?} not on screen");
}

fn fg(t: &Terminal<TestBackend>, needle: &str, k: usize) -> Color {
    let (x, y) = cell_of(t, needle, k);
    t.backend().buffer()[(x, y)].fg
}

fn tab_names(app: &App) -> Vec<Vec<String>> {
    app.groups.iter().map(|g| g.tabs.iter().map(|t| base(t.key.trim_start_matches("file:")).to_string()).collect()).collect()
}

/// A committed 100-line file with three changes in the buffer: line 5
/// modified, a line added after 20, line 40 deleted.
fn changed_file(tag: &str) -> (PathBuf, App) {
    let root = repo(tag);
    let base: Vec<String> = (1..=100).map(|i| format!("int line_{i} = {i};")).collect();
    fs::write(root.join("long.c"), base.join("\n") + "\n").unwrap();
    let g = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(&root).args(args).output().unwrap().status.success());
    g(&["add", "long.c"]);
    g(&["commit", "-q", "-m", "long"]);
    let mut cur = base.clone();
    cur[4] = "int line_5 = 50;".into();
    cur.insert(20, "int added = 1;".into());
    cur.remove(40); // base line 40 (index 39) is now gone: index 40 after the insert
    fs::write(root.join("long.c"), cur.join("\n") + "\n").unwrap();
    let mut app = App::new(root.clone(), None);
    app.breadcrumbs_on = false; // these tests measure the editor's own rows
    app.open_file(0, "long.c", false);
    wait(&mut app);
    app.update_qdiff();
    assert_eq!(app.qdiff["file:long.c"].hunks.len(), 3);
    (root, app)
}

/// A non-git tree arch/{sh/{boards/b00..b59.c, kernel.c}, x86/x.c}, block/{blk,blk2}.c,
/// zz.txt, with arch, sh and boards expanded.
fn deep_tree(tag: &str) -> (PathBuf, App) {
    let d = std::env::temp_dir().join(format!("termcode-sticky-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    for dir in ["arch/sh/boards", "arch/x86", "block"] {
        fs::create_dir_all(d.join(dir)).unwrap();
    }
    for i in 0..60 {
        fs::write(d.join(format!("arch/sh/boards/b{i:02}.c")), "x\n").unwrap();
    }
    for f in ["arch/sh/kernel.c", "arch/x86/x.c", "block/blk.c", "block/blk2.c", "zz.txt"] {
        fs::write(d.join(f), "x\n").unwrap();
    }
    let d = d.canonicalize().unwrap();
    let mut app = App::new(d.clone(), None);
    for p in ["arch", "arch/sh", "arch/sh/boards"] {
        let i = at(&app, p);
        app.toggle(i);
    }
    (d, app)
}

fn at(app: &App, path: &str) -> usize {
    app.tree.iter().position(|n| n.path == path).unwrap()
}

/// The sidebar list's cells on screen row `y`.
fn side_line(t: &Terminal<TestBackend>, app: &App, y: u16) -> String {
    let (b, l) = (t.backend().buffer(), app.ui.side_list);
    (l.x..l.right()).map(|x| b[(x, y)].symbol()).collect()
}

/// The sticky rows at `off` must be the folders, outermost first, holding the
/// first row visible below them (`off + pinned`), and no more could be pinned.
fn assert_sticky_holds(depth: &dyn Fn(usize) -> Option<usize>, pinned: &[usize], off: usize, cap: usize, sep: usize, tag: &str) {
    let c = pinned.len();
    let first = off + c + sep;
    for (k, &a) in pinned.iter().enumerate() {
        assert_eq!(depth(a), Some(k), "{tag} off {off}: pin {k} is at depth {k}");
        assert_eq!(decor::walk_back(depth, first, k), Some(a), "{tag} off {off}: pin {k} ({a}) holds the first visible row {first}");
    }
    // One more pin (the folder holding the row it would cover) would have to hold
    // the first row visible below it too.
    if c < cap {
        let more = decor::walk_back(depth, off + c, c);
        let holds_next = more.is_some_and(|a| decor::walk_back(depth, off + c + 1 + sep, c) == Some(a));
        assert!(!holds_next, "{tag} off {off}: {pinned:?} could pin {more:?} too");
    }
}

/// The one-row sticky Explorer at `off`: the folder holding the first row visible
/// below the row and its separator, while its top-level folder is above the list.
fn assert_breadcrumb_holds(app: &App, off: usize, tag: &str) {
    let first = off + 1 + app.sticky_sep();
    let depth = |j: usize| app.tree.get(j).map(|n| n.depth);
    let folder = depth(first).and_then(|d| d.checked_sub(1)).and_then(|d| decor::walk_back(depth, first, d));
    let want: Vec<usize> = folder.filter(|&f| decor::walk_back(depth, f, 0).unwrap_or(f) < off).into_iter().collect();
    assert_eq!(app.ui.sticky, want, "{tag} off {off}: the folder of row {first}");
}

/// A diff tab of a 300-line file changed in three places (line 20 replaced, five
/// lines inserted after 150, three removed at 260) with one long line at 100.
fn open_big_diff(app: &mut App) -> Vec<diff::Row> {
    let old: Vec<String> = (0..300).map(|i| if i == 100 { format!("line 100 {}", "x".repeat(300)) } else { format!("line {i:03}") }).collect();
    let mut new = old.clone();
    new[20] = "line 020 changed".into();
    for k in 0..5 {
        new.insert(151 + k, format!("inserted {k}"));
    }
    new.drain(265..268);
    let rows = diff::align(&(old.join("\n") + "\n"), &(new.join("\n") + "\n"));
    let file = ScmFile { section: Section::Changes, path: "big.c".into(), orig: None, letter: 'M' };
    let doc = DiffDoc { title: "big.c".into(), rows: rows.clone(), note: None, file, id: Default::default(), patch: None };
    app.docs.insert("cdiff:abc:big.c".into(), Doc::Diff(doc));
    app.show_tab(0, "cdiff:abc:big.c".into(), false);
    app.focus = Focus::Editor;
    rows
}

fn line_of(t: &Terminal<TestBackend>, y: u16) -> String {
    let b = t.backend().buffer();
    (0..b.area.width).map(|x| b[(x, y)].symbol()).collect()
}

/// The pictures a frame sends (Kitty), decoded: their PNGs' pixels.
fn sent_pictures(t: &Terminal<TestBackend>) -> Vec<image::RgbaImage> {
    let b64 = |s: &str| -> Vec<u8> {
        let v = |c: u8| match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            _ => 63,
        };
        let s: Vec<u8> = s.bytes().filter(|&c| c != b'=').collect();
        s.chunks(4).flat_map(|c| {
            let n = c.iter().enumerate().fold(0u32, |n, (i, &c)| n | u32::from(v(c)) << (18 - 6 * i));
            (0..c.len() - 1).map(move |i| (n >> (16 - 8 * i)) as u8)
        }).collect()
    };
    let mut out = Vec::new();
    for cell in t.backend().buffer().content.iter().filter(|c| c.symbol().contains("a=T")) {
        let payload: String = cell.symbol().split("\x1b_G").filter_map(|c| Some(c.split_once(';')?.1.split('\x1b').next()?.to_string())).collect();
        out.push(image::load_from_memory(&b64(&payload)).unwrap().to_rgba8());
    }
    out
}

/// Frames drawn until highlighting settles, and the pictures they sent (each frame's).
/// The minimap's pictures the frames send until highlighting settles: the large ones (a
/// slider's, a button's end or a bar are a cell or a line high).
fn frames(app: &mut App, t: &mut Terminal<TestBackend>) -> Vec<image::RgbaImage> {
    let mut pics = Vec::new();
    for _ in 0..10_000 {
        t.draw(|f| crate::ui::draw(app, f)).unwrap();
        pics.extend(sent_pictures(t).into_iter().filter(|p| p.width() >= 40 && p.height() >= 100));
        if !app.hl_pending() {
            return pics;
        }
    }
    panic!("highlighting never settled");
}

fn frame(app: &mut App, t: &mut Terminal<TestBackend>) {
    t.draw(|f| crate::ui::draw(app, f)).unwrap();
}

/// The screen as Ghostty would show it (10×22 px cells, the kit's shapes in pixels), as a
/// PNG at `path`: for looking at a change (`screenshots`, and other tests' ignored ones).
pub(crate) fn screenshot(app: &mut App, t: &mut Terminal<TestBackend>, path: &Path) {
    // A monospace font with the Nerd Font icons when there is one.
    static FONT: std::sync::OnceLock<fontdue::Font> = std::sync::OnceLock::new();
    let font = FONT.get_or_init(|| {
        let file = Command::new("fc-match").args(["-f", "%{file}", "monospace:charset=ea60"]).output().unwrap().stdout;
        fontdue::Font::from_bytes(fs::read(String::from_utf8_lossy(&file).trim()).unwrap(), fontdue::FontSettings::default()).unwrap()
    });
    // The screen's cells, then the shapes placed over them (`pixels::SHOTS`).
    let (cw, ch, px) = (10u32, 22u32, 15.0f32);
    crate::ui::pixels::SHOTS.set(Some(Vec::new()));
    let mut buf = None;
    t.draw(|f| {
        crate::ui::draw(app, f);
        buf = Some(f.buffer_mut().clone());
    })
    .unwrap();
    let b = buf.unwrap();
    let lm = font.horizontal_line_metrics(1.0).unwrap();
    let ascent = (ch as f32 - lm.new_line_size * px) / 2.0 + lm.ascent * px;
    let rgb = |c: Color, or: [u8; 3]| if let Color::Rgb(r, g, b) = c { [r, g, b, 255] } else { [or[0], or[1], or[2], 255] };
    let mut img = image::RgbaImage::new(u32::from(b.area.width) * cw, u32::from(b.area.height) * ch);
    for p in b.area.positions() {
        let c = &b[p];
        let (x0, y0) = (u32::from(p.x) * cw, u32::from(p.y) * ch);
        let (bg, fg) = (rgb(c.bg, [30, 30, 30]), rgb(c.fg, [204, 204, 204]));
        image::imageops::replace(&mut img, &image::RgbaImage::from_pixel(cw, ch, image::Rgba(bg)), i64::from(x0), i64::from(y0));
        // The cell's own character: after any picture sequence sent with it.
        let Some(g) = c.symbol().chars().last().filter(|g| *g != ' ' && !c.symbol().contains('\u{10EEEE}')) else { continue };
        let (m, cover) = font.rasterize(g, px);
        let top = (ascent - (m.ymin as f32 + m.height as f32)).round() as i64;
        for (i, &a) in cover.iter().enumerate().filter(|(_, a)| **a > 0) {
            let (gx, gy) = (i64::from(x0) + m.xmin as i64 + (i % m.width) as i64, i64::from(y0) + top + (i / m.width) as i64);
            if (0..i64::from(img.width())).contains(&gx) && (0..i64::from(img.height())).contains(&gy) {
                let mut dot = image::Rgba(fg);
                dot.0[3] = a;
                image::imageops::overlay(&mut img, &image::RgbaImage::from_pixel(1, 1, dot), gx, gy);
            }
        }
    }
    for (at, pic) in crate::ui::pixels::SHOTS.take().unwrap_or_default() {
        image::imageops::overlay(&mut img, &pic, i64::from(at.x) * i64::from(cw), i64::from(at.y) * i64::from(ch));
    }
    img.save(path).unwrap();
}

/// "ab", ←, "x", Home, "y", End, Ctrl+←, "z": "zyaxb" in a box that moves its caret.
fn caret_edit(app: &mut App) {
    typ(app, "ab");
    key(app, KeyCode::Left, KeyModifiers::NONE);
    typ(app, "x");
    key(app, KeyCode::Home, KeyModifiers::NONE);
    typ(app, "y");
    key(app, KeyCode::End, KeyModifiers::NONE);
    key(app, KeyCode::Left, KeyModifiers::CONTROL);
    typ(app, "z");
}
