use super::*;

#[test]
fn explorer_sticky_row_is_the_folder_path() {
    let (d, mut app) = deep_tree("one");
    let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
    let (sh, boards, x86, b10, b59) = (at(&app, "arch/sh"), at(&app, "arch/sh/boards"), at(&app, "arch/x86"), at(&app, "arch/sh/boards/b10.c"), at(&app, "arch/sh/boards/b59.c"));
    app.off[0] = b10;
    screen(&mut app, &mut t);
    // The default, one row: the full path of the folder the first visible row is in.
    assert_eq!((app.settings.sticky_max, app.ui.sticky.clone()), (1, vec![boards]));
    let (x, y) = (app.ui.side_list.x, app.ui.side_list.y);
    let (_, hy) = cell_of(&t, &app.repo.to_uppercase()[..10], 0); // a long name is cut with …
    assert_eq!(y, hy + 1);
    // Nothing of the row it covers shows through after the path.
    assert!(side_line(&t, &app, y).trim_end().ends_with("arch › sh › boards"), "{}", side_line(&t, &app, y));
    // The separator shares the path row: the next file immediately follows it.
    assert_eq!(app.ui.sticky_h, 1, "the separator must not reserve an empty row");
    assert!(side_line(&t, &app, y + 1).contains("b11.c"));
    let buf = t.backend().buffer();
    for cx in x..app.ui.side_list.right() {
        let c = &buf[(cx, y)];
        assert!(c.modifier.contains(Modifier::UNDERLINED), "separator at the path row's bottom: col {cx}");
        assert_eq!(c.underline_color, crate::theme::P.sticky_line);
    }
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x + 3, y + 1);
    assert_eq!(app.sel[0], b10 + 1, "first visible file is clickable, not a sticky row");
    assert!(![crate::theme::P.sidebar_fg, crate::theme::P.editor_fg, Color::White].contains(&crate::theme::P.sticky_line));
    // It follows the folder ends: boards' last file visible, then sh's next row.
    app.off[0] = b59 - 2;
    screen(&mut app, &mut t);
    assert_eq!(app.ui.sticky, [boards]);
    app.off[0] = b59;
    screen(&mut app, &mut t);
    assert_eq!(app.ui.sticky, [sh], "kernel.c, sh's, is the first visible row");
    assert!(side_line(&t, &app, y).contains("arch › sh") && !side_line(&t, &app, y).contains("boards"));
    app.off[0] = x86 - 1;
    screen(&mut app, &mut t);
    assert!(app.ui.sticky.len() == 1 && app.tree[app.ui.sticky[0]].path == "arch", "x86, arch's, is the first visible row");
    app.off[0] = x86;
    screen(&mut app, &mut t);
    assert!(app.ui.sticky.is_empty(), "block, top level, is the first visible row");
    // Each name is its own target: sh scrolls back so it is visible again.
    app.off[0] = b10;
    screen(&mut app, &mut t);
    let seg = |app: &App, name: &str| app.ui.sticky_segs.iter().find(|(_, i)| app.tree[*i].name == name).map(|s| s.0);
    let r = seg(&app, "sh").unwrap();
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), r.x, r.y);
    assert_eq!(app.sel[0], sh);
    screen(&mut app, &mut t);
    assert!(side_line(&t, &app, y + (sh - app.off[0]) as u16).contains("sh"), "sh on screen");
    // Too narrow: cut from the left, the deepest names kept.
    (app.side_w, app.off[0]) = (Some(19), b10);
    screen(&mut app, &mut t);
    assert!(side_line(&t, &app, y).contains("… › sh › boards") && !side_line(&t, &app, y).contains("arch"), "{}", side_line(&t, &app, y));
    assert!(seg(&app, "arch").is_none() && seg(&app, "boards").is_some());
    wait_idle(&mut app);
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn explorer_sticky_scroll_pins_the_ancestors() {
    let (d, mut app) = deep_tree("pin");
    app.settings.sticky_max = 7;
    let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
    screen(&mut app, &mut t);
    assert!(app.ui.sticky.is_empty(), "at the top");
    let (arch, sh, boards, b10) = (at(&app, "arch"), at(&app, "arch/sh"), at(&app, "arch/sh/boards"), at(&app, "arch/sh/boards/b10.c"));
    app.off[0] = b10;
    screen(&mut app, &mut t);
    assert_eq!(app.ui.sticky, [arch, sh, boards], "above 1: outermost first");
    let (x, y) = (app.ui.side_list.x, app.ui.side_list.y);
    let rows: Vec<String> = (0..5).map(|k| side_line(&t, &app, y + k)).collect();
    // Each pinned row is drawn as in the tree: its own indent, chevron and icon.
    let col = |r: &str, name: &str| r.find(name).map(|i| r[..i].chars().count()).unwrap_or_else(|| panic!("{name} in {r:?}"));
    let ind = app.settings.spacing.tree_indent as usize;
    assert_eq!(col(&rows[1], "sh"), col(&rows[0], "arch") + ind, "{rows:?}");
    assert_eq!(col(&rows[2], "boards"), col(&rows[1], "sh") + ind, "{rows:?}");
    assert!(rows[..3].iter().all(|r| r.contains(crate::theme::icons().chev_down)), "{rows:?}");
    // Each pinned row is only itself: nothing of the longer row under it shows.
    for (r, name) in rows.iter().zip(["arch", "sh", "boards"]) {
        assert!(r.trim_end().ends_with(name), "{rows:?}");
    }
    // No separator-only row hides b13.
    assert!(rows[3].contains("b13.c") && rows[4].contains("b14.c"), "{rows:?}");
    // The wheel over a sticky row scrolls the tree.
    mouse(&mut app, MouseEventKind::ScrollDown, x + 2, y);
    assert_eq!(app.off[0], b10 + 3);
    assert!(app.groups[0].tabs.is_empty());
    // Up from the first row under them: that row would hide, so it shows just below them.
    app.off[0] = b10;
    screen(&mut app, &mut t);
    (app.focus, app.sel[0]) = (Focus::Side, b10 + 3);
    key(&mut app, KeyCode::Up, KeyModifiers::NONE);
    assert_eq!((app.sel[0], app.off[0]), (b10 + 2, b10 - 1));
    screen(&mut app, &mut t);
    assert!(side_line(&t, &app, y + 3).contains("b12.c"));
    // A click on a sticky row reveals that folder right under its own parents.
    app.off[0] = b10;
    screen(&mut app, &mut t);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x + 4, y + 1);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), x + 4, y + 1);
    assert_eq!((app.sel[0], app.off[0]), (sh, arch));
    assert!(app.tree[sh].open, "it reveals, it does not collapse");
    screen(&mut app, &mut t);
    assert!(app.ui.sticky.is_empty() && side_line(&t, &app, y + 1).contains("sh"));
    // A real row below the sticky ones is hit as itself.
    app.off[0] = b10;
    screen(&mut app, &mut t);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x + 4, y + 4);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), x + 4, y + 4);
    assert_eq!(app.groups[0].tabs[0].key, "file:arch/sh/boards/b14.c");
    wait_idle(&mut app);
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn sticky_scroll_caps_densities_gaps_and_off() {
    use crate::settings::Spacing;
    let (d, mut app) = deep_tree("cap");
    let (arch, sh, boards, b10) = (at(&app, "arch"), at(&app, "arch/sh"), at(&app, "arch/sh/boards"), at(&app, "arch/sh/boards/b10.c"));
    // Clamped like VS Code's setting: 1..=10.
    for (v, want) in [(0, 1), (3, 3), (99, 10)] {
        let user = serde_json::json!({ "workbench.tree.stickyScrollMaxItemCount": v });
        let s = settings::from_maps(user.as_object().unwrap(), None, &[]).unwrap();
        assert_eq!(s.sticky_max, want);
    }
    app.off[0] = b10;
    app.settings.sticky_max = 2;
    let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
    screen(&mut app, &mut t);
    assert_eq!(app.ui.sticky, [arch, sh], "stickyScrollMaxItemCount");
    app.settings.sticky_max = 3;
    screen(&mut app, &mut t);
    assert_eq!(app.ui.sticky, [arch, sh, boards], "3: all three, outermost first");
    app.settings.sticky_max = 1;
    screen(&mut app, &mut t);
    assert_eq!(app.ui.sticky, [boards], "1: one row, the path of the folder the first visible row is in");
    app.settings.sticky_max = 7;
    for h in [10, 12, 16] {
        let mut t = Terminal::new(TestBackend::new(100, h)).unwrap();
        screen(&mut app, &mut t);
        let lh = app.ui.side_list.height as usize;
        // With their separator row: never over 40% of the list.
        assert_eq!(app.ui.sticky.len(), 3.min(lh * 2 / 5), "{lh} rows");
        assert!(app.ui.sticky_h as usize <= lh * 2 / 5, "{lh} rows");
    }
    // Both densities and listItemGap 1: slot k is its item row and its gap row.
    let gap = Spacing::parse(Spacing::COMFORTABLE, &serde_json::json!({ "listItemGap": 1 }));
    for (tag, compact, sp) in [("comfortable", false, Spacing::COMFORTABLE), ("compact", true, Spacing::COMPACT), ("gap", false, gap)] {
        (app.settings.compact, app.settings.spacing) = (compact, sp);
        app.off[0] = b10;
        let mut t = Terminal::new(TestBackend::new(100, 40)).unwrap();
        screen(&mut app, &mut t);
        let (x, y, step) = (app.ui.side_list.x, app.ui.side_list.y, 1 + sp.list_gap);
        assert_eq!(app.ui.sticky, [arch, sh, boards], "{tag}");
        for (k, name) in ["arch", "sh", "boards"].into_iter().enumerate() {
            let row = y + k as u16 * step;
            assert!(side_line(&t, &app, row).contains(name), "{tag}: slot {k}");
            for r in row..row + step {
                assert_eq!(app.ui.sticky_at(r), Some(app.ui.sticky[k]), "{tag}: row {r}");
            }
        }
        // The separator does not add a row, including with a configured gap.
        let sep = 0;
        assert_eq!(app.ui.sticky_h, 3 * step + sep, "{tag}");
        assert_eq!(app.ui.sticky_at(y + 3 * step + sep), None, "{tag}: the tree below");
        assert_eq!(app.ui.side_item(y + 3 * step, app.off[0]), Some(b10 + 3), "{tag}");
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x + 3, y + 3 * step - 1);
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), x + 3, y + 3 * step - 1);
        assert_eq!(app.sel[0], boards, "{tag}: boards' last row");
    }
    // workbench.tree.enableStickyScroll off: the top row is the tree's own.
    (app.settings.sticky, app.off[0]) = (false, b10);
    screen(&mut app, &mut t);
    assert!(app.ui.sticky.is_empty() && side_line(&t, &app, app.ui.side_list.y).contains("b10.c"));
    // A tiny terminal never panics, in any view.
    app.settings.sticky = true;
    for (w, h) in [(1, 1), (10, 3), (20, 5), (40, 8)] {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        for side in [Side::EXPLORER, Side::SEARCH, Side::SCM] {
            app.side = side;
            app.off[0] = b10;
            screen(&mut app, &mut t);
        }
    }
    wait_idle(&mut app);
    fs::remove_dir_all(&d).unwrap();
}

/// Scroll through a tree of several nested top-level folders one row at a time:
/// at every offset the sticky row is the folder holding the first visible row.
#[test]
fn sticky_rows_hold_the_first_visible_row_at_every_offset() {
    let (d, mut app) = deep_tree("sweep");
    for p in ["arch/x86", "block"] {
        let i = at(&app, p);
        app.toggle(i);
    }
    let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
    for cap in [1, 3] {
        app.settings.sticky_max = cap;
        for off in 0..app.tree.len() {
            app.off[0] = off;
            screen(&mut app, &mut t);
            let depth = |j: usize| app.tree.get(j).map(|n| n.depth);
            let tag = format!("cap {cap}, top {}", app.tree[off].path);
            if cap == 1 {
                assert_breadcrumb_holds(&app, off, &tag);
            } else {
                assert_sticky_holds(&depth, &app.ui.sticky, off, cap, app.sticky_sep(), &tag);
            }
            // What the screen says: the sticky row's name, then a row inside it.
            if let Some(&a) = app.ui.sticky.first() {
                let y = app.ui.side_list.y;
                assert!(side_line(&t, &app, y).contains(&app.tree[a].name), "{tag}");
            }
        }
    }
    wait_idle(&mut app);
    fs::remove_dir_all(&d).unwrap();
}

/// The Explorer's parent links find the same folders as walking back, and follow
/// the tree when it changes.
#[test]
fn explorer_parent_links_match_walking_back() {
    let (d, mut app) = deep_tree("links");
    let check = |app: &App, tag: &str| {
        for i in 0..app.tree.len() {
            for k in 0..4 {
                let walked = decor::walk_back(|j| app.tree.get(j).map(|n| n.depth), i, k);
                assert_eq!(app.tree_ancestor(i, k), walked, "{tag}: row {i}, depth {k}");
            }
        }
    };
    check(&app, "expanded");
    let sh = at(&app, "arch/sh");
    app.toggle(sh);
    check(&app, "sh collapsed");
    let x86 = at(&app, "arch/x86");
    app.toggle(x86);
    app.toggle(sh);
    check(&app, "x86 and sh expanded");
    app.reload_all();
    check(&app, "reloaded");
    wait_idle(&mut app);
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_cut_explorer_name_shows_in_full_once_the_pointer_rests_on_it() {
    let root = repo("tip");
    let long = format!("{}.txt", "a_really_long_file_name_".repeat(2));
    fs::write(root.join(&long), "x\n").unwrap();
    let mut app = App::new(root.clone(), None);
    let mut t = Terminal::new(TestBackend::new(100, 20)).unwrap();
    assert!(!screen(&mut app, &mut t).contains(&long), "cut in the Explorer");
    let (r, _, name_x, ..) = app.ui.tips.iter().find(|(_, s, ..)| s.as_deref() == Some(long.as_str())).cloned().expect("its row offers the full name");
    assert!(app.ui.tips.iter().all(|(_, s, ..)| s.is_none() || s.as_deref() == Some(long.as_str())), "only cut names offer one");
    app.on_mouse(MouseEvent { kind: MouseEventKind::Moved, column: r.x + 3, row: r.y, modifiers: KeyModifiers::NONE });
    assert!(app.tip.as_ref().is_some_and(|t| !t.shown), "not at once");
    app.on_mouse(MouseEvent { kind: MouseEventKind::Moved, column: r.x + 6, row: r.y, modifiers: KeyModifiers::NONE });
    let tip = app.tip.as_mut().unwrap();
    tip.since -= TIP_DELAY; // rested long enough; moving along the row kept the timer
    let mut dirty = false;
    app.step(&mut t, &mut dirty, |_| Ok(None)).unwrap();
    assert!(app.tip.as_ref().is_some_and(|t| t.shown), "the loop woke to draw it");
    let (x, y) = cell_of(&t, &long, 0);
    assert_eq!((x, y), (name_x, r.y), "the row itself grows to the whole name");
    let b = t.backend().buffer();
    assert_eq!(b[(x + long.len() as u16, y)].bg, b[(x, y)].bg, "in the row's own colours, a blank after it");
    let end = x + long.len() as u16 - 1;
    assert!(end >= app.ui.sidebar.right(), "past the Explorer");
    // Along it, it stays; a double-click there renames that row, in a box as wide.
    app.on_mouse(MouseEvent { kind: MouseEventKind::Moved, column: end, row: y, modifiers: KeyModifiers::NONE });
    assert!(app.tip.as_ref().is_some_and(|t| t.shown));
    app.last_click = None;
    for _ in 0..2 {
        assert!(app.handle_event(Event::Mouse(MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: end, row: y, modifiers: KeyModifiers::NONE })));
        app.handle_event(Event::Mouse(MouseEvent { kind: MouseEventKind::Up(MouseButton::Left), column: end, row: y, modifiers: KeyModifiers::NONE }));
    }
    assert_eq!(app.rename.as_ref().map(|r| r.text.as_str()), Some(long.as_str()), "{}", app.msg);
    screen(&mut app, &mut t);
    let field = app.ui.rename_field.0;
    assert!(field.right() > end, "the rename box shows all of it: {field:?}");
    // A click in its grown part places the caret, not the editor's.
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), end, y);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), end, y);
    assert_eq!(app.rename.as_ref().unwrap().cur, long.len() - 1);
    assert!(app.tip.is_none(), "renaming closed it");
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.rename.is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn double_clicking_a_file_name_renames_it_and_its_open_buffer_follows() {
    let root = repo("rename");
    let mut app = App::new(root.clone(), None);
    let mut t = Terminal::new(TestBackend::new(110, 24)).unwrap();
    screen(&mut app, &mut t);
    let (x, y) = cell_of(&t, "README.md", 0);
    let click = |app: &mut App| {
        mouse(app, MouseEventKind::Down(MouseButton::Left), x + 1, y);
        mouse(app, MouseEventKind::Up(MouseButton::Left), x + 1, y);
    };
    click(&mut app);
    app.focus = Focus::Editor;
    typ(&mut app, "edit ");
    app.last_click = None;
    click(&mut app);
    click(&mut app);
    let rn = app.rename.as_ref().expect("a double-click edits the name");
    assert_eq!((rn.text.as_str(), rn.selection()), ("README.md", Some((0, 6))), "the stem selected");
    screen(&mut app, &mut t);
    assert_eq!(t.get_cursor_position().unwrap(), Position::new(x + 6, y), "the field over the name, the caret after the stem");
    let name_dx = x - app.ui.rename.x; // where the field starts in its row
    // Shift+arrows select, Ctrl+C copies the selection (the whole name without one).
    key(&mut app, KeyCode::End, KeyModifiers::NONE);
    key(&mut app, KeyCode::Left, KeyModifiers::SHIFT);
    key(&mut app, KeyCode::Left, KeyModifiers::SHIFT);
    key(&mut app, KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert_eq!(app.clip, "md");
    key(&mut app, KeyCode::Right, KeyModifiers::NONE);
    key(&mut app, KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert_eq!(app.clip, "README.md");
    // A click places the caret, a drag selects, a double-click takes the word.
    let field = app.ui.rename_field.0;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), field.x + 2, field.y);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), field.x + 5, field.y);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), field.x + 5, field.y);
    assert_eq!(app.rename.as_ref().unwrap().selection(), Some((2, 5)));
    assert!(app.rename.is_some(), "still editing");
    app.last_click = None;
    for _ in 0..2 {
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), field.x + 7, field.y);
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), field.x + 7, field.y);
    }
    assert_eq!(app.rename.as_ref().unwrap().selection(), Some((7, 9)), "md");
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), field.x + 7, field.y);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), field.x + 7, field.y);
    assert_eq!(app.rename.as_ref().unwrap().selection(), Some((0, 9)), "a third click: all of it");
    key(&mut app, KeyCode::Char('a'), KeyModifiers::CONTROL);
    key(&mut app, KeyCode::Home, KeyModifiers::NONE);
    key(&mut app, KeyCode::End, KeyModifiers::SHIFT);
    key(&mut app, KeyCode::Left, KeyModifiers::SHIFT);
    key(&mut app, KeyCode::Left, KeyModifiers::SHIFT);
    key(&mut app, KeyCode::Left, KeyModifiers::SHIFT);
    assert_eq!(app.rename.as_ref().unwrap().selection(), Some((0, 6)), "README again");
    app.on_paste("N\nignored second line");
    assert_eq!(app.rename.as_ref().unwrap().text, "N.md", "a paste replaces the selection, first line only");
    screen(&mut app, &mut t);
    let field = app.ui.rename;
    let shown: String = (x..field.right()).map(|cx| t.backend().buffer()[(cx, y)].symbol()).collect();
    assert_eq!(shown.trim_end(), "N.md", "nothing of the old name is left behind");
    typ(&mut app, "OTES");
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(app.rename.is_none(), "{}", app.msg);
    assert!(root.join("NOTES.md").exists() && !root.join("README.md").exists());
    assert_eq!(app.groups[0].tabs[0].key, "file:NOTES.md");
    let Some(Doc::Text(b)) = app.docs.get("file:NOTES.md") else { panic!("the buffer moved") };
    assert!(b.dirty() && b.lines[0] == "edit hello", "unsaved edits kept");
    assert!(!app.docs.contains_key("file:README.md"));
    app.focus = Focus::Editor;
    key(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert_eq!(fs::read_to_string(root.join("NOTES.md")).unwrap(), "edit hello\n", "saved to the new name");
    // A taken name is refused and stays editable; Esc gives up.
    let i = app.tree.iter().position(|n| n.path == "NOTES.md").unwrap();
    app.start_rename(i);
    key(&mut app, KeyCode::Char('a'), KeyModifiers::CONTROL);
    typ(&mut app, "sr");
    screen(&mut app, &mut t);
    let at = (app.ui.rename.x + name_dx + 1, app.ui.rename.y);
    let fg = |t: &Terminal<TestBackend>| t.backend().buffer()[at].fg;
    assert_eq!(fg(&t), crate::theme::P.input_fg, "a free name: the input colour");
    typ(&mut app, "c");
    screen(&mut app, &mut t);
    assert_eq!(fg(&t), crate::theme::P.error_fg, "src is taken: red as it is typed");
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(app.msg.contains("already exists") && app.rename.is_some(), "{}", app.msg);
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.rename.is_none() && root.join("NOTES.md").exists());
    wait_idle(&mut app);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn double_clicking_a_folder_renames_it_and_what_is_open_in_it_follows() {
    let root = repo("rename-dir");
    fs::create_dir_all(root.join("docs/deep")).unwrap();
    fs::write(root.join("docs/deep/x.md"), "x\n").unwrap();
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "docs/deep/x.md", false);
    let mut t = Terminal::new(TestBackend::new(110, 24)).unwrap();
    screen(&mut app, &mut t);
    let (x, y) = cell_of(&t, "docs", 0);
    app.last_click = None;
    for _ in 0..2 {
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x + 1, y);
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), x + 1, y);
    }
    let rn = app.rename.as_ref().expect("a folder's name is edited too");
    assert_eq!((rn.text.as_str(), rn.selection()), ("docs", Some((0, 4))), "a folder's whole name selected");
    let i = app.tree.iter().position(|n| n.path == "docs").unwrap();
    if !app.tree[i].open {
        app.toggle(i);
    }
    let deep = app.tree.iter().position(|n| n.path == "docs/deep").unwrap();
    app.toggle(deep);
    typ(&mut app, "notes.d");
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(app.rename.is_none(), "{}", app.msg);
    assert!(root.join("notes.d/deep/x.md").exists() && !root.join("docs").exists());
    assert_eq!(app.groups[0].tabs[0].key, "file:notes.d/deep/x.md", "the tab inside follows");
    assert!(app.docs.contains_key("file:notes.d/deep/x.md"));
    let open: Vec<&str> = app.tree.iter().filter(|n| n.open).map(|n| n.path.as_str()).collect();
    assert_eq!(open, ["notes.d", "notes.d/deep"], "still expanded");
    wait_idle(&mut app);
    let _ = fs::remove_dir_all(&root);
}

/// The screen row of Explorer item `path` (as drawn last).
fn tree_row(app: &App, path: &str) -> u16 {
    let i = app.tree.iter().position(|n| n.path == path).unwrap_or_else(|| panic!("{path} in the tree"));
    app.ui.side_list.y + (i - app.off[0]) as u16 * (1 + app.ui.side_gap)
}

#[test]
fn dragging_an_explorer_item_onto_a_folder_moves_it_once_confirmed() {
    let root = repo("tree-move");
    fs::create_dir_all(root.join("docs/old")).unwrap();
    fs::write(root.join("docs/old/x.md"), "x").unwrap();
    fs::write(root.join("notes.md"), "n").unwrap();
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "notes.md", false);
    wait(&mut app);
    app.show_side(Side::EXPLORER, false);
    let mut t = Terminal::new(TestBackend::new(110, 30)).unwrap();
    screen(&mut app, &mut t);
    let x = app.ui.side_list.x + 4;
    // notes.md over docs: docs lights up; let go: asked first.
    let (from, to) = (tree_row(&app, "notes.md"), tree_row(&app, "docs"));
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x, from);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), x, from - 1);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), x, to);
    assert_eq!(app.tree_drop.as_deref(), Some("docs"));
    screen(&mut app, &mut t);
    assert_eq!(t.backend().buffer()[(x, to)].bg, crate::theme::P.drop_bg, "the target folder lights up");
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), x, to);
    let text = app.prompt.as_ref().map(|p| p.text.join(" ")).unwrap_or_default();
    assert!(text.contains("move 'notes.md' into 'docs'"), "{text}");
    assert!(root.join("notes.md").exists(), "nothing moves before it is confirmed");
    app.run_prompt(PromptAction::Move(vec!["notes.md".into()], "docs".into()));
    assert!(root.join("docs/notes.md").exists() && !root.join("notes.md").exists());
    assert!(app.groups[0].tabs.iter().any(|tb| tb.key == "file:docs/notes.md"), "the open editor follows");
    assert_eq!(app.tree.get(app.sel[0]).map(|n| n.path.as_str()), Some("docs/notes.md"), "shown and selected");
    // No target over its own folder, nor (a folder) inside itself.
    screen(&mut app, &mut t);
    let (from, own) = (tree_row(&app, "docs"), tree_row(&app, "docs/old"));
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x, from);
    screen(&mut app, &mut t); // the folder folds on the press: its rows move
    let own = if app.tree.iter().any(|n| n.path == "docs/old") { tree_row(&app, "docs/old") } else { own };
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), x, from + 1);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), x, own);
    assert_eq!(app.tree_drop, None, "{:?}", app.tree.iter().map(|n| &n.path).collect::<Vec<_>>());
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), x, own);
    assert!(app.prompt.is_none());
    // A name already there: said, not asked.
    fs::write(root.join("README2.md"), "r").unwrap();
    fs::write(root.join("docs/README2.md"), "taken").unwrap();
    app.ask_move(vec!["README2.md".into()], "docs".into());
    assert!(app.prompt.is_none() && app.msg.contains("already exists in docs"), "{}", app.msg);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn explorer_copy_cut_and_paste_number_the_copies() {
    let root = repo("tree-copy");
    fs::create_dir_all(root.join("lib/deep")).unwrap();
    fs::write(root.join("lib/deep/a.txt"), "a").unwrap();
    fs::write(root.join("a.tar.gz"), "z").unwrap();
    fs::write(root.join(".env"), "e").unwrap();
    let mut app = App::new(root.clone(), None);
    app.show_side(Side::EXPLORER, false);
    let ctrl = |app: &mut App, c: char| key(app, KeyCode::Char(c), KeyModifiers::CONTROL);
    let select = |app: &mut App, path: &str| app.sel[0] = app.tree.iter().position(|n| n.path == path).unwrap();
    // A file copied next to itself: (1), then (2), the extension kept last.
    select(&mut app, "a.tar.gz");
    ctrl(&mut app, 'c');
    ctrl(&mut app, 'v');
    file_settle(&mut app);
    ctrl(&mut app, 'v');
    file_settle(&mut app);
    assert!(root.join("a.tar (1).gz").exists() && root.join("a.tar (2).gz").exists());
    assert_eq!(app.tree.get(app.sel[0]).map(|n| n.path.as_str()), Some("a.tar (2).gz"), "the copy selected");
    assert_eq!(app.free_name("", ".env", &[]), ".env (1)", "a dotfile's dot is no extension");
    // A folder with all in it, into a folder (a file selected: its folder).
    select(&mut app, "lib");
    ctrl(&mut app, 'c');
    app.reveal_path("src/main.rs");
    ctrl(&mut app, 'v');
    file_settle(&mut app);
    assert_eq!(fs::read_to_string(root.join("src/lib/deep/a.txt")).unwrap(), "a");
    // Not into itself.
    select(&mut app, "lib");
    ctrl(&mut app, 'v');
    assert!(app.msg.contains("cannot go inside itself") && !root.join("lib/lib").exists(), "{}", app.msg);
    // Cut and paste moves it, once.
    select(&mut app, ".env");
    ctrl(&mut app, 'x');
    select(&mut app, "src");
    ctrl(&mut app, 'v');
    assert!(root.join("src/.env").exists() && !root.join(".env").exists() && app.tree_clip.is_none());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn delete_moves_to_the_trash_once_asked_and_shift_delete_removes_for_good() {
    let root = repo("tree-delete");
    let trash = std::env::temp_dir().join(format!("termcode-trash-{}", std::process::id()));
    let _ = fs::remove_dir_all(&trash);
    fs::write(root.join("a b.txt"), "one").unwrap();
    fs::write(root.join("kept.txt"), "two").unwrap();
    fs::create_dir_all(root.join("old/inner")).unwrap();
    fs::write(root.join("old/inner/x"), "x").unwrap();
    let mut app = App::new(root.clone(), None);
    app.trash = trash.clone();
    app.open_file(0, "a b.txt", false);
    app.open_file(0, "kept.txt", false);
    wait(&mut app);
    app.focus = Focus::Editor;
    typ(&mut app, "edited "); // kept.txt has unsaved edits
    app.show_side(Side::EXPLORER, false);
    let select = |app: &mut App, path: &str| app.sel[0] = app.tree.iter().position(|n| n.path == path).unwrap();
    // Delete: asked; Move to Trash: in the Trash with what restores it.
    select(&mut app, "a b.txt");
    key(&mut app, KeyCode::Delete, KeyModifiers::NONE);
    let p = app.prompt.as_ref().unwrap();
    assert_eq!((p.text[0].as_str(), p.buttons[0].0.as_str()), ("Are you sure you want to delete 'a b.txt'?", "Move to Trash"));
    assert!(root.join("a b.txt").exists(), "nothing before it is confirmed");
    app.run_prompt(p.buttons[0].1.clone());
    assert!(!root.join("a b.txt").exists() && rename::trashed(&trash, "a b.txt").exists());
    // freedesktop records where it came from; macOS's Trash keeps no info file.
    let info = if cfg!(target_os = "macos") { None } else { Some(fs::read_to_string(trash.join("info/a b.txt.trashinfo")).unwrap()) };
    let abs = root.canonicalize().unwrap().join("a%20b.txt");
    // A symlink trashed is recorded where the link was, not where it pointed: restoring
    // never lands on the file it points to.
    fs::write(root.join("target.txt"), "t").unwrap();
    std::os::unix::fs::symlink("target.txt", root.join("link.txt")).unwrap();
    app.reload_all();
    select(&mut app, "link.txt");
    key(&mut app, KeyCode::Delete, KeyModifiers::NONE);
    app.run_prompt(app.prompt.as_ref().unwrap().buttons[0].1.clone());
    assert!(root.join("target.txt").exists() && rename::trashed(&trash, "link.txt").symlink_metadata().is_ok_and(|m| m.is_symlink()));
    if let Some(info) = info {
        let link_info = fs::read_to_string(trash.join("info/link.txt.trashinfo")).unwrap();
        assert!(link_info.contains(&format!("Path={}\n", root.canonicalize().unwrap().join("link.txt").display())), "{link_info}");
        assert!(info.starts_with("[Trash Info]\nPath=") && info.contains(&format!("Path={}", abs.display())) && info.contains("DeletionDate=20"), "{info}");
    }
    assert!(!app.groups[0].tabs.iter().any(|t| t.key == "file:a b.txt"), "its editor closed");
    // A second one of the name: NAME.2.
    fs::write(root.join("a b.txt"), "again").unwrap();
    app.reload_all();
    select(&mut app, "a b.txt");
    app.delete_paths(&["a b.txt".into()], false);
    assert_eq!(fs::read_to_string(rename::trashed(&trash, "a b.txt.2")).unwrap(), "again");
    // An editor with unsaved edits stays open.
    select(&mut app, "kept.txt");
    app.delete_paths(&["kept.txt".into()], false);
    assert!(app.groups[0].tabs.iter().any(|t| t.key == "file:kept.txt"), "unsaved edits are kept");
    // Shift+Delete: a folder and its contents, for good.
    select(&mut app, "old");
    key(&mut app, KeyCode::Delete, KeyModifiers::SHIFT);
    let p = app.prompt.as_ref().unwrap();
    assert_eq!(p.text[0], "Are you sure you want to permanently delete 'old' and its contents?");
    app.run_prompt(p.buttons[0].1.clone());
    assert!(!root.join("old").exists() && !rename::trashed(&trash, "old").exists());
    fs::remove_dir_all(&trash).unwrap();
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn ctrl_z_takes_back_explorer_moves_copies_and_deletes_and_ctrl_y_redoes_them() {
    let root = repo("tree-undo");
    let trash = std::env::temp_dir().join(format!("termcode-trash-undo-{}", std::process::id()));
    let _ = fs::remove_dir_all(&trash);
    fs::create_dir_all(root.join("docs")).unwrap();
    fs::write(root.join("notes.md"), "n").unwrap();
    let mut app = App::new(root.clone(), None);
    app.trash = trash.clone();
    app.open_file(0, "notes.md", false);
    wait(&mut app);
    app.show_side(Side::EXPLORER, false);
    app.focus = Focus::Side;
    let ctrl = |app: &mut App, c: char, shift: bool| {
        let m = if shift { KeyModifiers::CONTROL | KeyModifiers::SHIFT } else { KeyModifiers::CONTROL };
        key(app, KeyCode::Char(c), m);
    };
    let at = |p: &str| root.join(p).exists();
    // A move: back, then again; the open editor follows both ways.
    app.move_into(&["notes.md".into()], "docs");
    ctrl(&mut app, 'z', false);
    assert!(at("notes.md") && !at("docs/notes.md") && app.groups[0].tabs.iter().any(|t| t.key == "file:notes.md"), "{}", app.msg);
    ctrl(&mut app, 'y', false);
    assert!(at("docs/notes.md") && !at("notes.md") && app.groups[0].tabs.iter().any(|t| t.key == "file:docs/notes.md"), "{}", app.msg);
    // A paste: the copy goes to the Trash; Ctrl+Shift+Z pastes it again.
    app.sel[0] = app.tree.iter().position(|n| n.path == "docs").unwrap();
    app.tree_clip = Some((vec!["README.md".into()], false));
    app.tree_paste();
    file_settle(&mut app);
    assert!(at("docs/README.md"));
    ctrl(&mut app, 'z', false);
    assert!(!at("docs/README.md") && rename::trashed(&trash, "README.md").exists(), "{}", app.msg);
    ctrl(&mut app, 'z', true);
    file_settle(&mut app);
    assert!(at("docs/README.md"), "{}", app.msg);
    // A delete: restored from the Trash, with its info file gone.
    app.delete_paths(&["docs/README.md".into()], false);
    let name = match app.file_undo.last().map(Vec::as_slice) { Some([crate::panel::rename::FileOp::Trashed { name, .. }]) => name.clone(), op => panic!("{op:?}") };
    ctrl(&mut app, 'z', false);
    assert!(at("docs/README.md") && !trash.join("info").join(format!("{name}.trashinfo")).exists(), "{}", app.msg);
    // Changed meanwhile (the moved file deleted elsewhere): said, nothing touched.
    app.move_into(&["docs/notes.md".into()], "");
    fs::remove_file(root.join("notes.md")).unwrap();
    ctrl(&mut app, 'z', false);
    assert!(app.msg.contains("couldn't undo: it is no longer where it was"), "{}", app.msg);
    fs::remove_dir_all(&trash).unwrap();
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn delete_on_another_disk_goes_to_that_disks_trash_and_ctrl_z_brings_it_back() {
    use std::os::unix::fs::MetadataExt;
    let shm = Path::new("/dev/shm");
    let dev = |p: &Path| fs::metadata(p).map(|m| m.dev()).ok();
    if dev(shm).is_none() || dev(shm) == dev(&std::env::temp_dir()) {
        return; // no second disk to try it on
    }
    let root = shm.join(format!("termcode-test-disk-{}", std::process::id()));
    let disk_trash = shm.join(format!(".Trash-test-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("a.txt"), "a").unwrap();
    let mut app = App::new(root.clone(), None);
    app.trash = std::env::temp_dir().join(format!("termcode-trash-disk-{}", std::process::id()));
    app.delete_paths(&["a.txt".into()], false);
    assert!(app.prompt.is_none(), "not asked to delete it for good");
    assert!(!root.join("a.txt").exists() && rename::trashed(&disk_trash, "a.txt").exists(), "{}", app.msg);
    assert!(fs::read_to_string(disk_trash.join("info/a.txt.trashinfo")).unwrap().contains("/a.txt"));
    assert_eq!(fs::metadata(&disk_trash).unwrap().mode() & 0o777, 0o700);
    app.focus = Focus::Side;
    app.show_side(Side::EXPLORER, false);
    key(&mut app, KeyCode::Char('z'), KeyModifiers::CONTROL);
    assert!(root.join("a.txt").exists() && !rename::trashed(&disk_trash, "a.txt").exists(), "{}", app.msg);
    let _ = fs::remove_dir_all(&disk_trash);
    let _ = fs::remove_dir_all(&app.trash);
    fs::remove_dir_all(&root).unwrap();
}

/// Waits for an Explorer paste on its thread to finish, and folds it in.
fn file_settle(app: &mut App) {
    let t = Instant::now();
    while app.file_job.is_some() {
        app.file_job_tick();
        assert!(t.elapsed() < Duration::from_secs(10), "the paste never finished");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn explorer_multi_select_moves_copies_and_deletes_together_and_ctrl_z_takes_all_back() {
    let root = repo("tree-multi");
    let trash = std::env::temp_dir().join(format!("termcode-trash-multi-{}", std::process::id()));
    let _ = fs::remove_dir_all(&trash);
    fs::create_dir_all(root.join("docs/deep")).unwrap();
    fs::create_dir_all(root.join("box")).unwrap();
    for f in ["a.txt", "b.txt", "c.txt", "docs/deep/x.md"] {
        fs::write(root.join(f), f).unwrap();
    }
    let mut app = App::new(root.clone(), None);
    app.trash = trash.clone();
    app.show_side(Side::EXPLORER, false);
    let mut t = Terminal::new(TestBackend::new(110, 30)).unwrap();
    screen(&mut app, &mut t);
    let x = app.ui.side_list.x + 4;
    let press = |app: &mut App, kind, y, m| app.on_mouse(MouseEvent { kind, column: x, row: y, modifiers: m });
    let click = |app: &mut App, path: &str, m| {
        let y = tree_row(app, path);
        press(app, MouseEventKind::Down(MouseButton::Left), y, m);
        press(app, MouseEventKind::Up(MouseButton::Left), y, m);
    };
    let at = |p: &str| root.join(p).exists();
    // Ctrl+click: a.txt, then c.txt; both lit, nothing opened.
    click(&mut app, "a.txt", KeyModifiers::NONE);
    click(&mut app, "c.txt", KeyModifiers::CONTROL);
    assert_eq!(app.tree_selected(), ["a.txt", "c.txt"]);
    screen(&mut app, &mut t);
    let lit = |app: &App, t: &Terminal<TestBackend>, p: &str| t.backend().buffer()[(x, tree_row(app, p))].bg == crate::theme::P.list_active_bg;
    assert!(lit(&app, &t, "a.txt") && lit(&app, &t, "c.txt") && !lit(&app, &t, "b.txt"));
    // Dragged together onto box: asked once, both move; Ctrl+Z brings both back.
    let to = tree_row(&app, "box");
    let y = tree_row(&app, "a.txt");
    press(&mut app, MouseEventKind::Down(MouseButton::Left), y, KeyModifiers::NONE);
    press(&mut app, MouseEventKind::Drag(MouseButton::Left), to - 1, KeyModifiers::NONE);
    press(&mut app, MouseEventKind::Drag(MouseButton::Left), to, KeyModifiers::NONE);
    press(&mut app, MouseEventKind::Up(MouseButton::Left), to, KeyModifiers::NONE);
    let p = app.prompt.as_ref().unwrap();
    assert!(p.text[0].contains("move the following 2 items into 'box'") && p.text[1] == "a.txt, c.txt", "{:?}", p.text);
    app.run_prompt(p.buttons[0].1.clone());
    assert!(at("box/a.txt") && at("box/c.txt") && !at("a.txt") && !at("c.txt"), "{}", app.msg);
    app.focus = Focus::Side;
    key(&mut app, KeyCode::Char('z'), KeyModifiers::CONTROL);
    assert!(at("a.txt") && at("c.txt") && !at("box/a.txt"), "{}", app.msg);
    // Shift+↓ from b.txt: b.txt and c.txt; Ctrl+drag onto box copies them, unasked.
    screen(&mut app, &mut t);
    app.sel[0] = app.tree.iter().position(|n| n.path == "b.txt").unwrap();
    app.tree_unmark(app.sel[0]);
    key(&mut app, KeyCode::Down, KeyModifiers::SHIFT);
    assert_eq!(app.tree_selected(), ["b.txt", "c.txt"]);
    let to = tree_row(&app, "box");
    let y = tree_row(&app, "b.txt");
    press(&mut app, MouseEventKind::Down(MouseButton::Left), y, KeyModifiers::NONE);
    press(&mut app, MouseEventKind::Drag(MouseButton::Left), to + 1, KeyModifiers::CONTROL);
    press(&mut app, MouseEventKind::Drag(MouseButton::Left), to, KeyModifiers::CONTROL);
    press(&mut app, MouseEventKind::Up(MouseButton::Left), to, KeyModifiers::CONTROL);
    assert!(app.prompt.is_none());
    file_settle(&mut app);
    assert!(at("box/b.txt") && at("box/c.txt") && at("b.txt") && at("c.txt"), "{}", app.msg);
    assert_eq!(app.msg, "pasted 2 items");
    // Both copies selected again with Ctrl+click, then deleted at once: one question.
    screen(&mut app, &mut t);
    click(&mut app, "box/b.txt", KeyModifiers::NONE);
    click(&mut app, "box/c.txt", KeyModifiers::CONTROL);
    key(&mut app, KeyCode::Delete, KeyModifiers::NONE);
    let p = app.prompt.as_ref().unwrap();
    assert_eq!(p.text[0], "Are you sure you want to delete the following 2 items?");
    app.run_prompt(p.buttons[0].1.clone());
    assert!(!at("box/b.txt") && !at("box/c.txt") && rename::trashed(&trash, "b.txt").exists(), "{}", app.msg);
    key(&mut app, KeyCode::Char('z'), KeyModifiers::CONTROL);
    assert!(at("box/b.txt") && at("box/c.txt"), "{}", app.msg);
    assert_eq!(app.msg, "took back 2 file operations");
    // A plain click leaves one item selected; Esc drops a selection.
    click(&mut app, "box/b.txt", KeyModifiers::CONTROL);
    click(&mut app, "a.txt", KeyModifiers::NONE);
    assert_eq!(app.tree_selected(), ["a.txt"]);
    key(&mut app, KeyCode::Char('a'), KeyModifiers::CONTROL);
    assert!(app.tree_selected().len() > 3);
    app.focus = Focus::Side;
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.tree_marks.is_empty());
    // A dragged item resting on a closed folder opens it.
    screen(&mut app, &mut t);
    let docs = tree_row(&app, "docs");
    app.last_click = None; // not a double-click on a.txt
    let y = tree_row(&app, "a.txt");
    press(&mut app, MouseEventKind::Down(MouseButton::Left), y, KeyModifiers::NONE);
    press(&mut app, MouseEventKind::Drag(MouseButton::Left), docs + 1, KeyModifiers::NONE);
    press(&mut app, MouseEventKind::Drag(MouseButton::Left), docs, KeyModifiers::NONE);
    assert_eq!(app.tree_spring.as_ref().map(|s| s.0.as_str()), Some("docs"), "{} {:?}", matches!(app.drag, Drag::File { active: true, .. }), app.tree.iter().map(|n| (&n.path, n.open)).collect::<Vec<_>>());
    app.tree_spring.as_mut().unwrap().1 = Instant::now();
    let mut dirty = false;
    let _ = app.step(&mut t, &mut dirty, |_| Ok(None));
    assert!(app.tree.iter().any(|n| n.path == "docs/deep"), "docs opened");
    press(&mut app, MouseEventKind::Up(MouseButton::Left), docs, KeyModifiers::NONE);
    let _ = fs::remove_dir_all(&trash);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn resting_on_an_explorer_file_shows_its_md5_with_a_copy_button() {
    let root = repo("tip-md5");
    fs::write(root.join("fw.bin"), "x\n").unwrap();
    let mut app = App::new(root.clone(), None);
    let mut t = Terminal::new(TestBackend::new(170, 20)).unwrap();
    screen(&mut app, &mut t);
    let (r, _, _, file, _) = app.ui.tips.iter().find(|(_, _, _, f, _)| f.as_deref() == Some("fw.bin")).cloned().expect("a file's row has a tooltip");
    assert_eq!(file.as_deref(), Some("fw.bin"));
    assert!(app.ui.tips.iter().all(|(_, _, _, f, _)| f.as_deref() != Some("src")), "not a folder's");
    app.on_mouse(MouseEvent { kind: MouseEventKind::Moved, column: r.x + 3, row: r.y, modifiers: KeyModifiers::NONE });
    app.tip.as_mut().unwrap().since -= TIP_DELAY;
    let mut dirty = false;
    let deadline = Instant::now() + Duration::from_secs(10);
    while !app.tip.as_ref().is_some_and(|t| t.md5.is_some()) {
        assert!(Instant::now() < deadline, "no MD5");
        app.step(&mut t, &mut dirty, |_| Ok(None)).unwrap();
        std::thread::sleep(Duration::from_millis(10));
    }
    let s = screen(&mut app, &mut t);
    assert!(s.contains("MD5  401b30e3b8b5d629635a5c613cdb7919") && s.contains("Copy"), "{s}");
    assert_eq!(app.ui.tip_md5.y, r.y + 1, "on the line under the row");
    // Onto the line it stays; Copy copies the sum.
    let c = app.ui.tip_copy;
    app.on_mouse(MouseEvent { kind: MouseEventKind::Moved, column: c.x + 2, row: c.y, modifiers: KeyModifiers::NONE });
    assert!(app.tip.as_ref().is_some_and(|t| t.shown));
    app.handle_event(Event::Mouse(MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: c.x + 2, row: c.y, modifiers: KeyModifiers::NONE }));
    app.handle_event(Event::Mouse(MouseEvent { kind: MouseEventKind::Up(MouseButton::Left), column: c.x + 2, row: c.y, modifiers: KeyModifiers::NONE }));
    assert_eq!(app.clip, "401b30e3b8b5d629635a5c613cdb7919");
    assert!(app.msg.starts_with("copied the MD5 of fw.bin"), "{}", app.msg);
    // Elsewhere on the line, a click is the row under it's: the tooltip closes.
    let m = app.ui.tip_md5;
    let below = app.tree.iter().position(|n| n.path == "README.md").unwrap();
    assert_eq!(app.ui.side_item(m.y, app.off[0]), Some(below), "the line lies over README.md's row");
    app.handle_event(Event::Mouse(MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: m.x + 2, row: m.y, modifiers: KeyModifiers::NONE }));
    app.handle_event(Event::Mouse(MouseEvent { kind: MouseEventKind::Up(MouseButton::Left), column: m.x + 2, row: m.y, modifiers: KeyModifiers::NONE }));
    assert!(app.tip.is_none() && app.sel[0] == below, "{}", app.sel[0]);
    // Off it, it goes; opened, a .bin is its hexdump.
    app.on_mouse(MouseEvent { kind: MouseEventKind::Moved, column: 0, row: 0, modifiers: KeyModifiers::NONE });
    assert!(app.tip.is_none());
    app.open_file(0, "fw.bin", false);
    wait(&mut app);
    let s = screen(&mut app, &mut t);
    assert!(s.contains("00000000  78 0a") && s.contains("|x.|") && s.contains("Hex"), "{s}");
    let gh = app.ui.groups[0].text;
    let first = s.lines().nth(gh.y as usize).unwrap();
    let at = first.find("00000000").unwrap();
    assert!(!first[..at].trim_end().ends_with('1'), "no line numbers before the offsets: {first}");
    // F1 View: Toggle Hexdump: the same file as text, and back.
    app.run_command(Cmd::ToggleHex);
    let s = screen(&mut app, &mut t);
    assert!(!s.contains("00000000") && !s.contains("Hex") && app.msg == "shown as text", "{s}");
    app.run_command(Cmd::ToggleHex);
    assert!(screen(&mut app, &mut t).contains("00000000  78 0a"));
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn esc_stops_a_paste_and_takes_out_what_it_half_copied() {
    let root = repo("paste-stop");
    let big = root.join("big");
    fs::create_dir_all(&big).unwrap();
    for i in 0..2000 {
        fs::write(big.join(format!("f{i}")), "data").unwrap();
    }
    let mut app = App::new(root.clone(), None);
    app.show_side(Side::EXPLORER, false);
    app.focus = Focus::Side;
    app.sel[0] = app.tree.iter().position(|n| n.path == "src").unwrap();
    app.tree_clip = Some((vec!["big".into()], false));
    app.tree_paste();
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE); // 2000 files take longer than this
    file_settle(&mut app);
    assert_eq!(app.msg, "paste stopped");
    assert!(!root.join("src/big").exists(), "the half copy is gone");
    assert!(app.file_undo.is_empty(), "nothing to take back");
    // Unstopped, it reports its files as it goes, then the item.
    app.tree_paste();
    file_settle(&mut app);
    assert_eq!((app.msg.as_str(), fs::read_dir(root.join("src/big")).unwrap().count()), ("pasted big", 2000));
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn symlinks_carry_an_arrow_and_their_tooltip_says_where_they_point() {
    let root = repo("tree-links");
    fs::create_dir_all(root.join("docs")).unwrap();
    fs::write(root.join("libz.so.1.3"), "x\n").unwrap();
    std::os::unix::fs::symlink("libz.so.1.3", root.join("libz.so.1")).unwrap();
    std::os::unix::fs::symlink("docs", root.join("docs-link")).unwrap();
    std::os::unix::fs::symlink("nowhere", root.join("broken")).unwrap();
    let mut app = App::new(root.clone(), None);
    let mut t = Terminal::new(TestBackend::new(170, 24)).unwrap();
    let s = screen(&mut app, &mut t);
    let node = |p: &str| app.tree.iter().find(|n| n.path == p).unwrap();
    assert_eq!(node("libz.so.1").link, Some(("libz.so.1.3".to_string(), true)));
    assert!(node("docs-link").dir && node("docs-link").link.is_some(), "a link to a folder opens as one");
    assert_eq!(node("broken").link, Some(("nowhere".to_string(), false)));
    assert!(node("libz.so.1.3").link.is_none());
    let row = |s: &str, w: &str| s.lines().find(|l| l.contains(w)).unwrap().to_string();
    assert!(row(&s, "libz.so.1 ").contains("↪") && !row(&s, "libz.so.1.3").contains("↪"), "{s}");
    let (r, ..) = app.ui.tips.iter().find(|(_, _, _, _, l)| l.as_deref() == Some("broken")).cloned().unwrap();
    let ax = s.lines().nth(r.y as usize).unwrap().chars().position(|c| c == '↪').unwrap() as u16;
    assert_eq!(t.backend().buffer()[(ax, r.y)].fg, crate::theme::P.error_fg, "a broken link's arrow is red");
    // Resting on the link: where it points, then its target's MD5.
    let (r, ..) = app.ui.tips.iter().find(|(_, _, _, _, l)| l.as_deref() == Some("libz.so.1")).cloned().unwrap();
    app.on_mouse(MouseEvent { kind: MouseEventKind::Moved, column: r.x + 3, row: r.y, modifiers: KeyModifiers::NONE });
    app.tip.as_mut().unwrap().since -= TIP_DELAY;
    let mut dirty = false;
    let deadline = Instant::now() + Duration::from_secs(10);
    while !app.tip.as_ref().is_some_and(|t| t.md5.is_some()) {
        assert!(Instant::now() < deadline, "no MD5");
        app.step(&mut t, &mut dirty, |_| Ok(None)).unwrap();
        std::thread::sleep(Duration::from_millis(10));
    }
    let s = screen(&mut app, &mut t);
    let link = s.lines().nth(r.y as usize + 1).unwrap();
    assert!(link.contains("Link → libz.so.1.3 ") && !link.contains(&*root.to_string_lossy()), "as written, no absolute path: {s}");
    assert!(s.lines().nth(r.y as usize + 2).unwrap().contains("MD5  401b30e3b8b5d629635a5c613cdb7919"), "{s}");
    fs::remove_dir_all(&root).unwrap();
}

/// explorer.autoReveal: the active editor's file shows in the Explorer, as the active
/// editor changes, and only then.
#[test]
fn the_explorer_shows_the_active_editors_file() {
    let root = repo("reveal");
    fs::create_dir_all(root.join("drivers/net/eth")).unwrap();
    fs::write(root.join("drivers/net/eth/phy.c"), "int phy;\n").unwrap();
    fs::write(root.join("top.c"), "int top;\n").unwrap();
    let mut app = App::new(root.clone(), None);
    wait(&mut app);
    app.show_side(Side::EXPLORER, false);
    app.auto_reveal();
    let at = |app: &App, p: &str| app.tree.iter().position(|n| n.path == p);
    // A file deep in folders: they open, it is selected.
    app.open_file(0, "drivers/net/eth/phy.c", false);
    assert!(app.auto_reveal());
    assert!(["drivers", "drivers/net", "drivers/net/eth"].iter().all(|d| app.tree[at(&app, d).unwrap()].open));
    assert_eq!(app.sel[0], at(&app, "drivers/net/eth/phy.c").unwrap());
    // A folder closed by hand stays closed while the same editor is active.
    let d = at(&app, "drivers").unwrap();
    app.toggle(d);
    assert!(!app.auto_reveal() && at(&app, "drivers/net").is_none());
    // Another editor: shown in its turn; back to the first: open again.
    app.open_file(0, "top.c", false);
    assert!(app.auto_reveal());
    assert_eq!(app.sel[0], at(&app, "top.c").unwrap());
    app.cycle_tab(-1);
    assert!(app.auto_reveal() && at(&app, "drivers/net/eth/phy.c").is_some());
    // Turned off: the Explorer stays as it is.
    app.settings.auto_reveal = false;
    let d = at(&app, "drivers").unwrap();
    app.toggle(d);
    app.cycle_tab(1);
    assert!(!app.auto_reveal() && at(&app, "drivers/net").is_none());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn resting_on_a_picture_shows_it_in_a_card_in_the_explorer_and_the_editor() {
    let root = repo("hover-picture");
    image::RgbaImage::from_pixel(64, 32, image::Rgba([200, 30, 30, 255])).save(root.join("shot.png")).unwrap();
    fs::write(root.join("notes.md"), "See shot.png for it.\n").unwrap();
    let mut app = App::new(root.clone(), None);
    let mut t = Terminal::new(TestBackend::new(170, 30)).unwrap();
    screen(&mut app, &mut t);
    // The Explorer: the tooltip's card, right of the side bar, the picture's size on it.
    let (r, ..) = app.ui.tips.iter().find(|(_, _, _, f, _)| f.as_deref() == Some("shot.png")).cloned().expect("a file's tooltip");
    app.on_mouse(MouseEvent { kind: MouseEventKind::Moved, column: r.x + 3, row: r.y, modifiers: KeyModifiers::NONE });
    app.tip.as_mut().unwrap().since -= TIP_DELAY;
    let mut dirty = false;
    app.step(&mut t, &mut dirty, |_| Ok(None)).unwrap();
    let s = screen(&mut app, &mut t);
    let line = s.lines().nth(r.y as usize).unwrap();
    assert!(line.contains(" shot.png "), "the card's title on the row's line: {line}");
    assert!(s.contains(" 64×32 "), "{s}");
    let b = t.backend().buffer();
    let red = (0..b.area.width).flat_map(|x| (0..b.area.height).map(move |y| (x, y))).any(|(x, y)| b[(x, y)].fg == Color::Rgb(200, 30, 30));
    assert!(red, "the picture, in half-blocks without Kitty graphics");
    // The editor: its path under the pointer.
    app.on_mouse(MouseEvent { kind: MouseEventKind::Moved, column: 0, row: 0, modifiers: KeyModifiers::NONE });
    app.open_file(0, "notes.md", false);
    screen(&mut app, &mut t);
    let text = app.ui.groups[0].text;
    let s = screen(&mut app, &mut t);
    assert!(!s.contains(" 64×32 "), "nothing until the pointer is on it");
    app.on_mouse(MouseEvent { kind: MouseEventKind::Moved, column: text.x + 6, row: text.y, modifiers: KeyModifiers::NONE });
    let s = screen(&mut app, &mut t);
    assert!(s.contains(" 64×32 "), "{s}");
    let _ = fs::remove_dir_all(&root);
}
