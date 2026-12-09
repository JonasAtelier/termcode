use super::*;

/// The status bar from narrow to wide: the branch item stays whole (its hit rect on
/// it), the message is cut once with "…" and keeps statusBarGap blanks before the
/// right items, which drop from their left end (Ln/Col first, the language last).
#[test]
fn the_status_message_never_runs_into_the_right_items() {
    let root = repo("statusbar");
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "src/main.rs", false);
    wait(&mut app);
    let msg = "opened src/ui.rs:900";
    let gap = " ".repeat(app.settings.spacing.status_gap as usize);
    let mut line = String::new();
    for w in [40u16, 60, 75, 95, 140] {
        let mut t = Terminal::new(TestBackend::new(w, 20)).unwrap();
        app.msg = msg.into();
        line = screen(&mut app, &mut t).lines().last().unwrap().to_string();
        let (r, _) = *app.gitui.hits.cmds.iter().find(|(_, h)| *h == crate::git::actions::Hit::Branch).unwrap();
        let hit: String = (r.x..r.right()).map(|x| t.backend().buffer()[(x, r.y)].symbol()).collect();
        assert!(hit.contains(&app.branch), "{w}: the branch item and its hit rect: {hit:?} in {line:?}");
        assert!(line.contains("Rust"), "{w}: the language goes last: {line:?}");
        assert!(!line.contains("Ln") || line.contains(&format!("Ln 1, Col 1{gap}")), "{w}: {line:?}");
        if let Some(i) = line.find("opened") {
            let shown = line[i..].split(gap.as_str()).next().unwrap();
            assert!(shown == msg || shown.ends_with('…') && msg.starts_with(shown.trim_end_matches('…')), "{w}: message {shown:?} in {line:?}");
        }
    }
    assert!(line.contains(msg) && line.contains("Ln 1, Col 1"), "room for all: {line:?}");
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn title_close_brightens_on_hover_and_only_activates_after_release() {
    let root = repo("title-close-release");
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "README.md", false);
    wait(&mut app);
    app.focus = Focus::Editor;
    typ(&mut app, "unsaved");
    assert!(app.editor().unwrap().0.dirty());
    let mut t = Terminal::new(TestBackend::new(110, 30)).unwrap();
    screen(&mut app, &mut t);
    let r = app.ui.close;
    let p = (r.x + 2, r.y);
    let colours = |t: &Terminal<TestBackend>| (t.backend().buffer()[p].bg, t.backend().buffer()[(r.x, r.y)].bg);
    let brightness = |c: Color| match c { Color::Rgb(r, g, b) => r as u16 + g as u16 + b as u16, _ => 0 };
    let normal = colours(&t);
    assert_eq!(normal.0, normal.1, "the edge follows the button fill");
    assert!(app.on_mouse(MouseEvent { kind: MouseEventKind::Moved, column: p.0, row: p.1, modifiers: KeyModifiers::NONE }));
    screen(&mut app, &mut t);
    let hover = colours(&t);
    assert_eq!(hover.0, hover.1, "the hovered edge follows the bright fill");
    assert!(brightness(hover.0) > brightness(normal.0), "hover brightens the fill");
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), p.0, p.1);
    assert!(app.prompt.is_none() && !app.quit, "pressing must not start closing");
    screen(&mut app, &mut t);
    assert_eq!(colours(&t), normal, "pressed fill and edges return to their original colours");
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), r.x - 1, r.y);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), r.x - 1, r.y);
    assert!(app.prompt.is_none() && !app.quit, "releasing outside cancels");
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), p.0, p.1);
    assert!(app.prompt.is_none() && !app.quit, "release alone cannot activate the button");
    for event in [Event::FocusLost, Event::Resize(110, 30), Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))] {
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), p.0, p.1);
        app.handle_event(event);
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), p.0, p.1);
        assert!(app.prompt.is_none() && !app.quit, "cancelled presses cannot activate Close");
    }
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), p.0, p.1);
    mouse(&mut app, MouseEventKind::Moved, p.0, p.1);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), p.0, p.1);
    assert!(app.prompt.is_none() && !app.quit, "plain motion recovers a lost mouse release");
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), p.0, p.1);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), p.0, p.1);
    assert!(app.prompt.is_none() && !app.quit, "paint the released state before closing");
    let mut dirty = true;
    let delay = app.step(&mut t, &mut dirty, |_| panic!("closing should not wait for another input event")).unwrap();
    assert_eq!(delay, Duration::ZERO);
    assert_eq!(colours(&t), hover, "release restores the bright fill and edges");
    assert!(app.prompt.is_some() && !app.quit, "unsaved changes still prompt");
    assert!(dirty, "draw the close procedure on the next frame");
    assert_eq!(fs::read_to_string(root.join("README.md")).unwrap(), "hello\n");
    let mut clean = App::new(root.clone(), None);
    wait(&mut clean);
    screen(&mut clean, &mut t);
    let r = clean.ui.close;
    mouse(&mut clean, MouseEventKind::Down(MouseButton::Left), r.x + 2, r.y);
    mouse(&mut clean, MouseEventKind::Up(MouseButton::Left), r.x + 2, r.y);
    assert!(!clean.quit);
    clean.step(&mut t, &mut true, |_| panic!("clean close should not wait")).unwrap();
    assert!(clean.quit, "a clean editor closes after painting the released button");
    wait_idle(&mut app);
    wait_idle(&mut clean);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn welcome_actions_open_existing_views_and_stay_inside_editor() {
    let root = repo("welcome-actions");
    let mut app = App::new(root.clone(), None);
    let mut t = Terminal::new(TestBackend::new(110, 26)).unwrap();
    let s = screen(&mut app, &mut t);
    assert!(s.contains("herdr"));
    assert_eq!(app.ui.welcome.len(), 3);
    for (i, expected) in [None, Some(Side::SEARCH), Some(Side::SCM)].into_iter().enumerate() {
        screen(&mut app, &mut t);
        let (r, _, _) = app.ui.welcome[i];
        assert!(app.ui.groups[0].text.contains(Position::new(r.x, r.y)));
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), r.x, r.y);
        if let Some(side) = expected {
            assert_eq!(app.side, side);
            assert!(app.side_visible);
        } else {
            assert!(!app.quick.as_ref().unwrap().commands);
            app.quick = None;
        }
    }
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn tab_accent_uses_the_left_edge_without_an_extra_row() {
    let root = repo("accent-row");
    let mut app = App::new(root.clone(), None);
    app.breadcrumbs_on = false; // their row is tested on its own
    app.open_file(0, "src/main.rs", false);
    let mut t = Terminal::new(TestBackend::new(110, 26)).unwrap();
    screen(&mut app, &mut t);
    let (a, bar) = (app.ui.groups[0].area, app.ui.groups[0].tabbar);
    assert_eq!(bar.y, a.y, "tabs start immediately inside the top border");
    assert_eq!(app.ui.groups[0].text.y, bar.y + 1, "one tab row, then code");
    assert!(matches!(app.drop_target(Position::new(bar.x + 1, a.y), true), Some((0, Zone::Tab(_)))), "a tab dropped on the tab row is inserted");
    assert_eq!(t.backend().buffer()[(a.right() - 3, a.y)].bg, crate::theme::P.tabs_bg, "no editor-coloured band");
    app.focus = Focus::Editor;
    screen(&mut app, &mut t);
    let accent = if crate::theme::ascii() { "|" } else { "▎" };
    for x in a.x..a.right() {
        let cell = &t.backend().buffer()[(x, bar.y - 1)];
        assert_eq!(cell.symbol(), crate::theme::icons().border[4], "continuous border at column {x}");
        assert_eq!(cell.fg, crate::ui::blocks::border(true));
    }
    let cell = &t.backend().buffer()[(bar.x, bar.y)];
    assert_eq!(cell.symbol(), accent, "the accent sits at the active tab's left edge");
    assert!(cell.modifier.contains(ratatui::style::Modifier::BOLD), "the active tab's left edge is heavier");
    assert_eq!(cell.fg, crate::theme::P.tab_active_border, "the accent uses foreground colour");
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), bar.x + 1, bar.y);
    assert_eq!(app.focus, Focus::Editor);
    assert!(app.prompt.is_none());
    app.open_file(0, "README.md", false);
    for selected in [1, 0] {
        app.groups[0].active = selected;
        screen(&mut app, &mut t);
        let gh = &app.ui.groups[0];
        for (i, (tab, close)) in gh.tabs.iter().enumerate() {
            let cell = &t.backend().buffer()[(tab.x, tab.y)];
            assert_eq!(cell.symbol(), accent, "every tab has the left edge");
            let edge = if i == selected { crate::theme::P.tab_active_border } else { crate::theme::P.tab_inactive_border };
            assert_eq!(cell.fg, edge, "the shown tab's accent, the others' grey");
            assert_eq!(cell.modifier.contains(ratatui::style::Modifier::BOLD), i == selected, "only the selected tab has a heavy accent line");
            assert_eq!(t.backend().buffer()[(close.x, close.y)].symbol(), crate::theme::icons().tab_close, "every tab shows its cross");
        }
    }
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn dirty_tab_keeps_its_marker_on_hover_and_close_still_prompts() {
    let root = repo("dirty-tab-marker");
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "src/main.rs", false);
    app.focus = Focus::Editor;
    let mut t = Terminal::new(TestBackend::new(110, 26)).unwrap();
    screen(&mut app, &mut t);
    let before = app.ui.groups[0].tabs[0];
    typ(&mut app, "x");
    screen(&mut app, &mut t);
    assert_eq!(app.ui.groups[0].tabs[0], before, "dirty state reserves its own slot");
    let (_, close) = before;
    app.hover = Some(Position::new(close.x, close.y));
    screen(&mut app, &mut t);
    let b = t.backend().buffer();
    let (dot, cross) = (&b[(close.x - 2, close.y)], &b[(close.x, close.y)]);
    assert_eq!((dot.symbol(), dot.fg), (crate::theme::icons().dirty, Color::Rgb(255, 255, 255)), "a white dot");
    assert_eq!(b[(close.x - 1, close.y)].symbol(), " ", "a blank between the dot and the cross");
    assert_eq!(cross.symbol(), crate::theme::icons().tab_close);
    assert!(cross.modifier.contains(Modifier::BOLD), "the cross is bold");
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), close.x, close.y);
    assert!(app.prompt.is_some(), "closing an edited file still asks to save");
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn edit_save_find_split_and_scm_flow() {
    let root = repo("flow");
    let mut app = App::new(root.clone(), None);
    let mut t = Terminal::new(TestBackend::new(140, 30)).unwrap();
    let s = screen(&mut app, &mut t);
    assert!(s.contains("EXPLORER") && s.contains("README.md") && s.contains("Close"), "{s}");

    // A single click opens a preview tab; the next one replaces it.
    app.open_file(0, "README.md", true);
    assert!(app.groups[0].tabs[0].preview);
    app.open_file(0, "src/main.rs", true);
    assert_eq!(app.groups[0].tabs.len(), 1);
    assert_eq!(app.groups[0].tabs[0].key, "file:src/main.rs");

    // Typing pins the tab and marks it dirty; Ctrl+S saves.
    app.focus = Focus::Editor;
    typ(&mut app, "// hi");
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(!app.groups[0].tabs[0].preview);
    let s = screen(&mut app, &mut t);
    let gap = " ".repeat(app.settings.spacing.icon_gap.div_ceil(2) as usize); // the icon's gap
    assert!(s.contains(&format!("main.rs{gap}{}", crate::theme::icons().dirty)) && s.contains("Ln 2, Col 1"), "{s}");
    key(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert!(fs::read_to_string(root.join("src/main.rs")).unwrap().starts_with("// hi\nfn main()"));

    // In-file find with Ctrl+F; Enter moves to the match.
    key(&mut app, KeyCode::Char('f'), KeyModifiers::CONTROL);
    typ(&mut app, "needle");
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    let s = screen(&mut app, &mut t);
    assert!(s.contains("1 of 1"), "{s}");
    assert_eq!(app.find.as_ref().unwrap().cur, Some(0));
    // Replace all is one undo step.
    key(&mut app, KeyCode::Char('h'), KeyModifiers::CONTROL);
    typ(&mut app, "pin");
    app.find_button(FindBtn::ReplaceAll);
    assert!(app.editor().unwrap().0.lines[2].contains("\"pin\""));
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    key(&mut app, KeyCode::Char('z'), KeyModifiers::CONTROL);
    assert!(app.editor().unwrap().0.lines[2].contains("\"needle\""));
    key(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);

    // Drag README.md from the explorer onto the right edge: a new group.
    screen(&mut app, &mut t);
    let row = app.tree.iter().position(|n| n.path == "README.md").unwrap();
    let y = app.ui.side_list.y + (row - app.off[0]) as u16;
    let (ea, lx) = (app.ui.editor_area, app.ui.side_list.x);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), lx + 2, y);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), ea.right() - 3, ea.y + 5);
    assert_eq!(app.drop.map(|d| d.1), Some(Zone::Right));
    screen(&mut app, &mut t);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), ea.right() - 3, ea.y + 5);
    assert_eq!(app.groups.len(), 2);
    assert_eq!(app.groups[1].tabs[0].key, "file:README.md");
    assert_eq!(app.ag, 1);
    screen(&mut app, &mut t);
    let (a, b) = (app.ui.groups[0].area, app.ui.groups[1].area);
    assert_eq!(b.x, a.right() + 2, "the two cards' borders touch, no gutter column");

    // Source Control: the saved edit is under Changes; diff, stage, commit.
    app.refresh();
    wait(&mut app);
    app.show_side(Side::SCM, false);
    let s = screen(&mut app, &mut t);
    assert!(s.contains("Changes") && s.contains("main.rs") && s.contains("Add commit"), "{s}");
    let i = app.scm_files.iter().position(|f| f.path == "src/main.rs").unwrap();
    app.open_diff(i, true);
    wait(&mut app);
    let s = screen(&mut app, &mut t);
    assert!(s.contains("main.rs (Working Tree)") && s.contains("// hi"), "{s}");
    app.scm_action(ScmAct::Stage(i));
    wait(&mut app);
    assert!(app.scm_files.iter().any(|f| f.section == Section::Staged && f.path == "src/main.rs"));
    app.commit(); // "Add commit": the commit dialog, caret in its message
    typ(&mut app, "edit main");
    key(&mut app, KeyCode::Enter, KeyModifiers::ALT);
    wait(&mut app);
    assert!(app.gitui.dlg.is_none() && app.msg.starts_with("Committed"), "{}", app.msg);
    assert!(app.scm_files.is_empty());

    // Discard always asks; Cancel (the default) keeps the file, Discard deletes it.
    fs::write(root.join("junk.txt"), "x").unwrap();
    app.refresh();
    wait(&mut app);
    let j = app.scm_files.iter().position(|f| f.path == "junk.txt").unwrap();
    app.scm_action(ScmAct::Discard(j));
    assert!(app.prompt.as_ref().unwrap().text.join(" ").contains("IRREVERSIBLE"));
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(root.join("junk.txt").exists());
    app.scm_action(ScmAct::Discard(j));
    app.prompt.as_mut().unwrap().sel = 0;
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    wait(&mut app);
    assert!(!root.join("junk.txt").exists());

    // Closing a dirty tab prompts (only for its last view); quitting with unsaved edits prompts.
    // The explorer click before the drag also left README.md as a preview in group 0.
    let i0 = app.groups[0].tabs.iter().position(|t| t.key == "file:README.md").unwrap();
    app.close_tab(0, i0, false);
    assert!(app.docs.contains_key("file:README.md"), "still shown in group 1");
    app.ag = 1;
    app.groups[1].active = app.groups[1].tabs.iter().position(|t| t.key == "file:README.md").unwrap();
    app.focus = Focus::Editor;
    typ(&mut app, "x");
    key(&mut app, KeyCode::Char('w'), KeyModifiers::CONTROL);
    assert!(app.prompt.is_some());
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    key(&mut app, KeyCode::Char('q'), KeyModifiers::CONTROL);
    assert!(!app.quit && app.prompt.is_some());
    app.prompt.as_mut().unwrap().sel = 1; // Don't Save
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(app.quit);
    assert_eq!(fs::read_to_string(root.join("README.md")).unwrap(), "hello\n");
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn lines_join_where_a_section_line_meets_the_vertical_ones() {
    use crate::ui::blocks::BlockStyle;
    let root = repo("join");
    let mut app = App::new(root.clone(), None);
    app.settings.blocks = BlockStyle::Lines;
    app.open_file(0, "src/main.rs", false); // the Explorer shows TIMELINE under the tree
    let mut t = Terminal::new(TestBackend::new(110, 22)).unwrap();
    screen(&mut app, &mut t);
    let b = t.backend().buffer();
    let (l, r) = (app.ui.sidebar.x - 1, app.ui.divider.x);
    let y = (2..21).find(|&y| b[(l + 1, y)].symbol() == "─").expect("a line between the Explorer's sections");
    assert_eq!((b[(l, y)].symbol(), b[(r, y)].symbol()), ("├", "┤"));
    assert_eq!((b[(l, y - 1)].symbol(), b[(r, y + 1)].symbol()), ("│", "│"));
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

/// Stacked cards share one border row (├──┤) in both densities: the Explorer over
/// TIMELINE and CHANGES over GRAPH, no gutter row, the view title in the top frame.
/// The CHANGES/GRAPH line is the splitter, lit on hover.
#[test]
fn stacked_cards_share_one_border_and_the_graph_line_is_the_sash() {
    use crate::settings::Spacing;
    use crate::ui::blocks::BlockStyle;
    let root = repo("seam");
    for compact in [false, true] {
        let mut app = App::new(root.clone(), None);
        app.settings.compact = compact;
        app.settings.spacing = if compact { Spacing::COMPACT } else { Spacing::COMFORTABLE };
        app.settings.blocks = BlockStyle::Cards;
        app.open_file(0, "src/main.rs", false); // the Explorer shows TIMELINE under the tree
        let mut t = Terminal::new(TestBackend::new(110, 30)).unwrap();
        screen(&mut app, &mut t);
        let (l, r) = (app.ui.sidebar.x, app.ui.divider.x - 1);
        let b = t.backend().buffer().clone();
        assert_eq!(b[(l, app.ui.sidebar.y)].symbol(), "╭", "{compact}: top borders share a row");
        let seams: Vec<u16> = (0..30).filter(|&y| b[(l, y)].symbol() == "├").collect();
        assert_eq!(seams.len(), 1, "{compact}: one shared row, Explorer over TIMELINE");
        let y = seams[0];
        assert_eq!((b[(r, y)].symbol(), b[(l + 1, y)].symbol()), ("┤", "─"), "{compact}");
        assert_eq!((b[(l, y - 1)].symbol(), b[(l, y + 1)].symbol()), ("│", "│"), "{compact}: no gutter, no second border");
        // The focused card's colour wins on the shared row.
        app.focus = Focus::Side;
        screen(&mut app, &mut t);
        assert_eq!(t.backend().buffer()[(l + 1, y)].fg, crate::ui::blocks::border(true), "{compact}");

        app.side = Side::SCM;
        app.focus = Focus::Editor;
        screen(&mut app, &mut t);
        let (_, gy) = cell_of(&t, "GRAPH", 0);
        let ly = gy - 1;
        let b = t.backend().buffer();
        assert_eq!((b[(l, ly)].symbol(), b[(l + 1, ly)].symbol(), b[(r, ly)].symbol()), ("├", "─", "┤"), "{compact}: CHANGES over GRAPH");
        assert_eq!(b[(l, ly - 1)].symbol(), "│", "{compact}: no gutter row");
        assert_eq!(b[(l + 1, ly)].fg, crate::ui::blocks::border(false));
        // Hovering the line lights it (and asks for a redraw); dragging it resizes.
        assert!(app.on_mouse(MouseEvent { kind: MouseEventKind::Moved, column: l + 3, row: ly, modifiers: KeyModifiers::NONE }));
        screen(&mut app, &mut t);
        assert_eq!(t.backend().buffer()[(l + 3, ly)].fg, crate::theme::P.sash_hover, "{compact}: sash.hoverBorder");
        let ch = app.gitui.hits.changes.height;
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), l + 3, ly);
        mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), l + 3, ly + 2);
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), l + 3, ly + 2);
        screen(&mut app, &mut t);
        assert_eq!(app.gitui.hits.changes.height, ch + 2, "{compact}: the line follows the pointer");
        // A click on the line (no drag) leaves GRAPH open; one on its header folds it.
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), l + 3, ly + 2);
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), l + 3, ly + 2);
        assert!(app.gitui.graph_open, "{compact}");
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), l + 3, ly + 3);
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), l + 3, ly + 3);
        assert!(!app.gitui.graph_open, "{compact}: the header still folds");
        // However short the panel, a sash is only ever on a drawn shared row.
        app.gitui.graph_open = true;
        for h in 6..30 {
            let mut t = Terminal::new(TestBackend::new(110, h)).unwrap();
            screen(&mut app, &mut t);
            for (a, _) in app.gitui.hits.areas.iter().filter(|(_, k)| *k == crate::scm::Hit::GraphSash) {
                assert_eq!(t.backend().buffer()[(l, a.y)].symbol(), "├", "{compact}: height {h}");
            }
        }
    }
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn the_focused_card_is_focus_border_blue() {
    let root = repo("focuscard");
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "src/main.rs", false);
    app.focus = Focus::Editor;
    let mut t = Terminal::new(TestBackend::new(110, 22)).unwrap();
    screen(&mut app, &mut t);
    let b = t.backend().buffer();
    let g = app.ui.groups[0].area;
    let (ed, side) = (&b[(g.x - 1, g.y - 1)], &b[(app.ui.sidebar.x, app.ui.side_list.y - 2)]);
    assert_eq!((ed.symbol(), ed.fg), ("╭", crate::ui::blocks::border(true)), "the focused editor's card");
    assert_eq!((side.symbol(), side.fg), ("╭", crate::ui::blocks::border(false)), "the Explorer card, not focused");
    // vs-dark: #444444, focused in focusBorder (#007FD4).
    assert_eq!(crate::ui::blocks::border(false), Color::Rgb(0x44, 0x44, 0x44));
    assert_eq!(crate::ui::blocks::border(true), Color::Rgb(0x00, 0x7F, 0xD4));
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn activity_items_are_tall_with_the_active_one_marked_and_hover_lit() {
    let root = repo("activity");
    for compact in [false, true] {
        let mut app = App::new(root.clone(), None);
        app.settings.compact = compact;
        let mut t = Terminal::new(TestBackend::new(110, 22)).unwrap();
        screen(&mut app, &mut t);
        // Two rows an item; comfortable puts the icon on the second, one blank row between icons.
        let (ih, off) = if compact { (2, 0) } else { (2, 1) };
        let (items, b) = (app.ui.activity.clone(), t.backend().buffer().clone());
        assert!(items.iter().all(|(r, _)| r.height == ih), "{compact}: one {ih}-row cell per item");
        let views: Vec<_> = items.iter().filter(|(_, s)| !matches!(s, Side::View(_))).collect();
        assert!(views.windows(2).all(|w| w[1].0.y == w[0].0.bottom()), "the views stacked without gaps");
        // The icon, a blank kept after it (its 2-cell slot).
        let (scm, _) = items[2];
        let iy = scm.y + off;
        let ix = (scm.x..scm.right()).find(|&x| b[(x, iy)].symbol() == crate::theme::icons().scm).expect("the SCM icon");
        assert_eq!(b[(ix + 1, iy)].symbol(), " ");
        // The active item (Explorer): the indicator on the icon's row over the active
        // background, which takes half of each blank row around the icon.
        let (ex, side) = items[0];
        assert_eq!(side, Side::EXPLORER);
        let lifted = crate::ui::blocks::active_bg(&serde_json::Map::new());
        let ey = ex.y + off;
        assert_eq!((b[(ex.x, ey)].symbol(), b[(ex.x, ey)].fg), ("▎", crate::theme::P.activity_border));
        assert_eq!(b[(ex.x + 1, ey)].bg, lifted);
        // Half of the blank row above (comfortable) and of the one below (the next item's top).
        for y in (ey - off..=ey + 1).filter(|&y| y != ey) {
            let half = if y < ey { "▄" } else { "▀" };
            for x in ex.x..ex.right() {
                assert_eq!((b[(x, y)].symbol(), b[(x, y)].fg, b[(x, y)].bg), (half, lifted, crate::theme::P.activity_bg), "{compact}: ({x}, {y})");
            }
        }
        assert_ne!(b[(scm.x + 1, iy)].bg, lifted, "only the active item is lifted");
        // Hover: inactive foreground -> foreground, and the motion asks for a redraw.
        assert_eq!(b[(ix, iy)].fg, crate::theme::P.activity_inactive);
        assert!(app.on_mouse(MouseEvent { kind: MouseEventKind::Moved, column: ix, row: iy, modifiers: KeyModifiers::NONE }));
        screen(&mut app, &mut t);
        assert_eq!(t.backend().buffer()[(ix, iy)].fg, crate::theme::P.activity_fg, "hovered");
    }
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn widths_are_the_content_and_old_dragged_widths_keep_theirs() {
    use crate::ui::blocks::BlockStyle;
    let root = repo("widths");
    // Defaults: cards add their 2-cell frame; none keeps the old 36 and 5.
    for (st, side, act) in [(BlockStyle::Cards, 38, 7), (BlockStyle::Lines, 36, 5), (BlockStyle::None, 36, 5)] {
        let mut app = App::new(root.clone(), None);
        app.settings.blocks = st;
        let mut t = Terminal::new(TestBackend::new(120, 24)).unwrap();
        screen(&mut app, &mut t);
        assert_eq!((app.ui.divider.x - app.ui.sidebar.x, app.ui.activity[0].0.width + crate::ui::blocks::frame(st)), (side, act), "{st:?}");
    }
    // A width dragged before layout_version 2 was the content's: a card adds its frame,
    // and saving writes the outer width with the version.
    let lay = root.join("layout.json");
    fs::write(&lay, r#"{"sidebar_visible": true, "sidebar_width": 30, "sidebar_dragged": true}"#).unwrap();
    let mut app = App::new(root.clone(), Some(lay.clone()));
    let mut t = Terminal::new(TestBackend::new(120, 24)).unwrap();
    screen(&mut app, &mut t);
    assert_eq!(app.ui.divider.x - app.ui.sidebar.x, 32, "30 columns of content, in a card");
    app.save_layout();
    let v: serde_json::Value = serde_json::from_str(&fs::read_to_string(&lay).unwrap()).unwrap();
    assert_eq!((v["sidebar_width"].as_u64(), v["layout_version"].as_u64()), (Some(32), Some(2)));
    let mut again = App::new(root.clone(), Some(lay));
    screen(&mut again, &mut t);
    assert_eq!(again.ui.divider.x - again.ui.sidebar.x, 32, "a version 2 width is the outer one");
    wait_idle(&mut app);
    wait_idle(&mut again);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn sidebar_divider_stays_in_one_column() {
    use crate::ui::blocks::BlockStyle;
    let root = repo("div");
    for st in [BlockStyle::None, BlockStyle::Lines, BlockStyle::Cards] {
        let mut app = App::new(root.clone(), None);
        app.settings.blocks = st;
        app.open_file(0, "src/main.rs", false);
        let mut t = Terminal::new(TestBackend::new(100, 20)).unwrap();
        screen(&mut app, &mut t);
        let x = app.ui.divider.x;
        let b = t.backend().buffer();
        for y in 1..19 {
            if st == BlockStyle::Cards {
                // The editor's left border is the resize handle; no blank gutter.
                assert_eq!(app.ui.editor_area.x, x);
                assert!(["│", "╭", "╰"].contains(&b[(x, y)].symbol()), "{st:?} row {y}: editor border");
                let edge = b[(x - 1, y)].symbol();
                assert!(["│", "╮", "╯", "┤", " "].contains(&edge), "{st:?} row {y}: {edge:?} in the card edge");
            } else {
                // One straight line, joined where a section line meets it.
                let s = b[(x, y)].symbol();
                assert!(["│", "┤", "┼", "├"].contains(&s), "{st:?} row {y}: {s:?}");
            }
        }
        if st == BlockStyle::Cards {
            assert!((1..19).filter(|&y| b[(x - 1, y)].symbol() == "│").count() > 10, "the sidebar card's edge");
        }
        let width = app.ui.sidebar.width;
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x, 10);
        mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), x + 3, 10);
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), x + 3, 10);
        screen(&mut app, &mut t);
        assert_eq!(app.ui.sidebar.width, width + 3, "{st:?}: resize follows the border");
    }
    fs::remove_dir_all(&root).unwrap();
}

const SAMPLE_C: &str = "#include <stdio.h>\n#include \"mxl.h\"\n\n#define MAX_PORTS 8\n\nstruct mxl_priv {\n\tint port;\n};\n\n/* Set the port */\nstatic int mxl_set(struct mxl_priv *priv, int idx)\n{\n\tint ret = 0;\n\n\tif (idx >= MAX_PORTS)\n\t\treturn -EINVAL;\n\tpriv->port = idx;\n\tpr_info(\"port %d\\n\", idx);\n\treturn ret;\n}\n";

fn rgb(h: u32) -> Color {
    Color::Rgb((h >> 16) as u8, (h >> 8) as u8, h as u8)
}

/// Every cell has an explicit truecolor fg and bg: nothing falls back to the
/// terminal's palette (Indexed, named ANSI colours such as White, or Reset).
fn assert_all_rgb(t: &Terminal<TestBackend>, what: &str) {
    let b = t.backend().buffer();
    for y in 0..b.area.height {
        for x in 0..b.area.width {
            let c = &b[(x, y)];
            assert!(
                matches!(c.fg, Color::Rgb(..)) && matches!(c.bg, Color::Rgb(..)),
                "{what}: cell ({x},{y}) {:?} fg {:?} bg {:?}",
                c.symbol(),
                c.fg,
                c.bg
            );
        }
    }
}

#[test]
fn c_colours_match_vscode_cpptools_and_no_cell_uses_terminal_colours() {
    let root = repo("colors");
    fs::write(root.join("mxl.c"), SAMPLE_C).unwrap();
    fs::write(root.join("README.md"), "changed\n").unwrap(); // a change: SCM badge and counts
    let mut app = App::new(root.clone(), None);
    app.refresh();
    wait(&mut app);
    app.open_file(0, "mxl.c", false);
    let mut t = Terminal::new(TestBackend::new(150, 40)).unwrap();
    screen(&mut app, &mut t);
    let golden = [
        ("#include <stdio.h>", 0, 0x9A9A9A, "#include: keyword.control.directive"),
        ("<stdio.h>", 0, 0xE8C9BB, "< : punctuation.definition.string"),
        ("<stdio.h>", 1, 0xCE9178, "stdio.h: string"),
        ("#define MAX_PORTS", 0, 0x9A9A9A, "#define"),
        ("#define MAX_PORTS", 8, 0xBEB7FF, "MAX_PORTS in #define: macro"),
        ("MAX_PORTS 8", 10, 0xB5CEA8, "8: number"),
        ("struct mxl_priv {", 0, 0x569CD6, "struct: storage.type"),
        ("struct mxl_priv {", 7, 0x4EC9B0, "mxl_priv: entity.name.type"),
        ("int port;", 4, 0xDADADA, "struct member: property"),
        ("/* Set the port */", 0, 0x57A64A, "comment"),
        ("static int mxl_set", 0, 0x569CD6, "static: storage.modifier"),
        ("static int mxl_set", 11, 0xDCDCAA, "mxl_set: function definition"),
        ("struct mxl_priv *priv", 7, 0x4EC9B0, "type in a parameter list"),
        ("*priv, int idx", 1, 0x9A9A9A, "priv in the parameter list: variable.parameter"),
        ("int ret = 0;", 4, 0x9CDCFE, "local ret: variable"),
        ("int ret = 0;", 10, 0xB5CEA8, "0: number"),
        ("int ret = 0;", 11, 0xB4B4B4, "; : punctuation"),
        ("if (idx >= MAX_PORTS)", 0, 0xD8A0DF, "if: control keyword"),
        ("if (idx >= MAX_PORTS)", 4, 0x9A9A9A, "idx in the body: parameter"),
        ("if (idx >= MAX_PORTS)", 11, 0xBEB7FF, "MAX_PORTS use: macro"),
        ("return -EINVAL;", 8, 0xBEB7FF, "EINVAL: macro"),
        ("priv->port = idx;", 0, 0x9A9A9A, "priv: parameter"),
        ("priv->port = idx;", 6, 0xDADADA, "port: variable.other.property"),
        ("pr_info(\"port", 0, 0xDCDCAA, "pr_info( : function"),
        ("pr_info(\"port", 8, 0xE8C9BB, "quote punctuation"),
        ("pr_info(\"port", 9, 0xCE9178, "string"),
        ("return ret;", 7, 0x9CDCFE, "ret: variable"),
    ];
    let bad: Vec<String> = golden
        .iter()
        .filter(|(n, k, want, _)| fg(&t, n, *k) != rgb(*want))
        .map(|(n, k, want, why)| format!("{why}: {n:?}[{k}] is {:?}, want #{want:06X}", fg(&t, n, *k)))
        .collect();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    // The gutter: [editorPadding][number][marker] code: the last digit two cells left of it.
    let (_, y) = cell_of(&t, "#define MAX_PORTS", 0);
    let nx = app.ui.groups[0].marks_x.unwrap() - 1;
    assert_eq!(t.backend().buffer()[(nx, y)].symbol(), "4");
    assert_eq!(t.backend().buffer()[(nx, y)].fg, rgb(0x2B91AF));
    assert_all_rgb(&t, "explorer + C editor");
    // Every other view and popup, too.
    app.show_side(Side::SCM, false);
    screen(&mut app, &mut t);
    assert_eq!(fg(&t, "Changes", 0), rgb(0xCCCCCC));
    assert_all_rgb(&t, "source control");
    app.search.query = "port".into();
    app.start_search();
    wait(&mut app);
    app.show_side(Side::SEARCH, false);
    screen(&mut app, &mut t);
    assert_all_rgb(&t, "search");
    app.open_find(true);
    screen(&mut app, &mut t);
    assert_all_rgb(&t, "find widget");
    app.find = None;
    app.open_quick();
    screen(&mut app, &mut t);
    assert_all_rgb(&t, "quick open");
    app.quick = None;
    key(&mut app, KeyCode::F(1), KeyModifiers::NONE);
    screen(&mut app, &mut t);
    assert_all_rgb(&t, "command palette");
    app.quick = None;
    app.request_quit();
    app.focus = Focus::Editor;
    typ(&mut app, "x");
    app.request_quit();
    screen(&mut app, &mut t);
    assert!(app.prompt.is_some());
    assert_all_rgb(&t, "prompt");
    // The compact layout draws its popups without a frame: same rule.
    app.settings.compact = true;
    screen(&mut app, &mut t);
    assert_all_rgb(&t, "compact prompt");
    app.prompt = None;
    app.open_find(false);
    app.open_quick();
    screen(&mut app, &mut t);
    assert_all_rgb(&t, "compact quick open over the find widget");
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn settings_hot_reload_keeps_the_last_good_and_f1_opens_them() {
    let root = repo("settings");
    let cfg = root.join(".cfg/settings.json");
    let mut app = App::new(root.clone(), None);
    app.settings_file = Some(cfg.clone());
    app.check_settings();
    assert!(!app.settings.compact && app.settings_err.is_none(), "no file: defaults");
    key(&mut app, KeyCode::F(1), KeyModifiers::NONE);
    typ(&mut app, "open settings");
    assert_eq!(app.quick.as_ref().unwrap().items[0], "Preferences: Open Settings (JSON)");
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(app.quick.is_none() && cfg.exists(), "created from the template");
    assert!(app.editor().unwrap().0.text().starts_with("// termcode settings"));
    assert!(app.settings_err.is_none(), "the all-comments template is valid");
    let set = |app: &mut App, text: &str| {
        let (b, tab) = app.editor().unwrap();
        b.select_all(&mut tab.view);
        b.insert(&mut tab.view, text);
        key(app, KeyCode::Char('s'), KeyModifiers::CONTROL);
    };
    set(&mut app, "{ \"workbench.density\": \"compact\", // ok\n}\n");
    assert!(app.settings.compact, "saved in our editor: applied at once");
    set(&mut app, "{ \"workbench.density\": \"comfortable\" oops }\n");
    assert!(app.settings_err.is_some(), "{}", app.msg);
    assert!(app.settings.compact, "a bad file keeps the last good settings");
    let mut t = Terminal::new(TestBackend::new(140, 30)).unwrap();
    assert!(screen(&mut app, &mut t).contains("settings.json:"), "error in the status bar");
    set(&mut app, "{ \"workbench.density\": \"comfortable\" }\n");
    assert!(!app.settings.compact && app.settings_err.is_none());
    // Palette toggles.
    key(&mut app, KeyCode::F(1), KeyModifiers::NONE);
    typ(&mut app, "rainbow");
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert!(!app.toggles.rainbow);
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn sidebar_titles_share_the_top_frame_without_header_actions() {
    use crate::settings::Spacing;
    use crate::ui::blocks::BlockStyle;
    let root = repo("aligned-sidebar");
    let custom = Spacing::parse(Spacing::COMFORTABLE, &serde_json::json!({"sidebarPadding":3,"iconGap":3}));
    for (compact, spacing) in [(false, Spacing::COMFORTABLE), (true, Spacing::COMPACT), (false, custom)] {
        for style in [BlockStyle::Cards, BlockStyle::Lines, BlockStyle::None] {
            let mut app = App::new(root.clone(), None);
            app.repo = "demo".into();
            app.settings.compact = compact;
            app.settings.spacing = spacing;
            app.settings.blocks = style;
            let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
            screen(&mut app, &mut t);
            // The title, section chevrons and field text share a left edge.
            let title = cell_of(&t, "EXPLORER", 0).0;
            let section = cell_of(&t, "DEMO", 0).0;
            let lead = 1 + crate::ui::blocks::icon_gap(spacing.icon_gap) / 2; // chevron, gap
            let icon = cell_of(&t, "README.md", 0).0 - crate::ui::blocks::icon_gap(spacing.icon_gap) / 2 - 1;
            assert_eq!(title, section - lead, "{compact}/{style:?}: view title on the chevrons' edge");
            assert_eq!(section, icon, "{compact}/{style:?}: root label aligns with file icons");
            assert_eq!(cell_of(&t, "TIMELINE", 0).0, section, "{compact}/{style:?}: Timeline and Explorer headers align");
            println!("{style:?} compact={compact} padding={}: title={title}, section={section}, file_icon={icon}", spacing.sidebar_padding);
            let explorer_title = title;
            let top = app.ui.sidebar.y;
            assert_eq!(cell_of(&t, "EXPLORER", 0).1, top);
            assert!(!app.ui.find_btns.iter().any(|(r, _)| r.y == top));
            if style == BlockStyle::Cards {
                let b = t.backend().buffer();
                for x in [app.ui.activity[0].0.x - 1, app.ui.sidebar.x, app.ui.editor_area.x] {
                    assert_eq!(b[(x, top)].symbol(), "╭", "all three top frames align");
                }
                assert_eq!(b[(app.ui.sidebar.right() - 1, top)].symbol(), "╮");
            }
            app.show_side(Side::SEARCH, true);
            screen(&mut app, &mut t);
            let input = app.ui.side_input;
            let title = cell_of(&t, "SEARCH", 0).0;
            assert_eq!(input.x, app.ui.side_list.x + spacing.sidebar_padding.saturating_sub(1) / 2);
            assert_eq!(title, explorer_title, "Search title matches Explorer");
            assert_eq!(cell_of(&t, "SEARCH", 0).1, top);
            assert!(!app.ui.find_btns.iter().any(|(r, _)| r.y == top));
            if style == BlockStyle::Cards {
                assert_eq!(input.y, top + 1, "input starts directly inside the frame");
                assert_eq!(t.backend().buffer()[(app.ui.sidebar.x, top)].symbol(), "╭");
            }
            assert_eq!(cell_of(&t, "Search", 0).0, title, "{compact}/{style:?}: the field's text on the left edge");
            for (r, b) in app.ui.find_btns.clone() {
                if b == FindBtn::SearchCase {
                    let old = app.search.opts.case;
                    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), r.x, r.y);
                    assert_ne!(app.search.opts.case, old, "toggle hit follows rendered icon");
                }
            }
            app.show_side(Side::SCM, false);
            screen(&mut app, &mut t);
            assert_eq!(cell_of(&t, "SOURCE CONTROL", 0).0, explorer_title, "SCM title matches Explorer");
            assert_eq!(cell_of(&t, "SOURCE CONTROL", 0).1, top);
            assert!(!app.ui.find_btns.iter().any(|(r, _)| r.y == top));
            assert!(!app.gitui.hits.cmds.iter().any(|(r, _)| r.y == top));
            if style == BlockStyle::Cards {
                assert_eq!(t.backend().buffer()[(app.ui.sidebar.x, top)].symbol(), "╭");
            }
            assert_eq!(app.ui.commit_btn.x, app.ui.side_list.x + spacing.sidebar_padding.saturating_sub(1) / 2);
            assert_eq!(app.ui.commit_btn.right(), input.right());
            assert_eq!(cell_of(&t, "WORKING TREE", 0).0, section, "WORKING TREE matches Explorer's section label");
            assert_eq!(cell_of(&t, "GRAPH", 0).0, section, "GRAPH matches Explorer's section label");
            wait_idle(&mut app);
            app.git_root = None;
            let s = screen(&mut app, &mut t);
            assert!(s.contains("repository."), "{s}");
            assert_eq!(cell_of(&t, "SOURCE CONTROL", 0).1, top);
            if style == BlockStyle::Cards {
                assert_eq!(t.backend().buffer()[(app.ui.sidebar.x, top)].symbol(), "╭", "non-Git folders keep the frame");
            }
        }
    }
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn hit_testing_matches_the_drawing_for_every_spacing() {
    use crate::settings::Spacing;
    let custom = Spacing::parse(
        Spacing::COMFORTABLE,
        &serde_json::json!({ "listItemGap": 1, "sidebarPadding": 3, "sidebarWidth": 40, "sectionGap": 2,
                              "editorPadding": 4, "tabPadding": 3, "activityBarWidth": 7, "statusBarGap": 5,
                              "iconGap": 3, "treeIndent": 4, "titleBarPadding": 3, "buttonPadding": 3 }),
    );
    use crate::ui::blocks::BlockStyle;
    let styles = [BlockStyle::Cards, BlockStyle::Lines, BlockStyle::None];
    let runs = [("hitf", false, Spacing::COMFORTABLE), ("hitc", true, Spacing::COMPACT), ("hitx", false, custom)];
    for (tag, compact, sp, st) in runs.into_iter().flat_map(|r| styles.map(move |st| (r.0, r.1, r.2, st))) {
        let tag = format!("{tag}{}", st as u8); // short: the repo's name is on screen
        let tag = tag.as_str();
        let root = repo(tag);
        let mut app = App::new(root.clone(), None);
        app.settings.compact = compact;
        app.settings.spacing = sp;
        app.settings.blocks = st;
        let gap = crate::ui::blocks::icon_gap(sp.icon_gap) / 2;
        let fr = crate::ui::blocks::frame(st);
        let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
        screen(&mut app, &mut t);
        assert_eq!(app.ui.divider.x - app.ui.sidebar.x, sp.sidebar_width + fr, "{tag}: default width (and frame) until dragged");
        // Cards touch at their borders; lines reserve one separator column.
        assert_eq!(app.ui.sidebar.x, sp.activity_width + fr + u16::from(st == BlockStyle::Lines), "{tag}");
        // The activity icon is drawn inside its hit rect: the second row (the first when
        // compact), its 2-cell slot centred right of the indicator column.
        let (ar, _) = app.ui.activity[2];
        let (ix, iy) = (ar.x + 1 + ar.width.saturating_sub(3) / 2, ar.y + u16::from(!compact));
        assert_eq!(t.backend().buffer()[(ix, iy)].symbol(), crate::theme::icons().scm, "{tag}");
        // Explorer header: the root's name; the tree starts on the next row.
        let (_, hy) = cell_of(&t, &app.repo.to_uppercase(), 0);
        assert_eq!(app.ui.side_list.y, hy + 1, "{tag}: tree rows start below it");
        let (x, y) = cell_of(&t, "README.md", 0);
        // [icon][gap blanks][name]: the icon is one cell, then only blanks (wide icons:
        // the remaining blank accommodates their 2-cell slot).
        let buf = t.backend().buffer();
        assert_ne!(buf[(x - gap - 1, y)].symbol(), " ", "{tag}: the file icon");
        for k in 1..=gap {
            assert_eq!(buf[(x - k, y)].symbol(), " ", "{tag}: gap after the icon");
        }
        if sp.list_gap > 0 {
            // The blank row above README.md (below src/) hits nothing.
            let (sel, n) = (app.sel[0], app.tree.len());
            mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x, y - 1);
            assert!(app.groups[0].tabs.is_empty() && app.sel[0] == sel && app.tree.len() == n, "{tag}");
        }
        // Click the README.md row where it is drawn.
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x, y);
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), x, y);
        assert_eq!(app.groups[0].tabs[0].key, "file:README.md", "{tag}");
        screen(&mut app, &mut t);
        // A click on the drawn text puts the caret on that character.
        let (x, y) = cell_of(&t, "hello", 2);
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), x, y);
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), x, y);
        assert_eq!(app.groups[0].tabs[0].view.cursor, Pos::new(0, 2), "{tag}");
        screen(&mut app, &mut t);
        // Halved tab padding is shared across both edges; the dirty marker keeps its slot.
        let (tr, xr) = app.ui.groups[0].tabs[0];
        let buf = t.backend().buffer();
        for k in 1..=sp.icon_gap.div_ceil(2) {
            assert_eq!(buf[(tr.x + sp.tab_padding.div_ceil(4) + k, tr.y)].symbol(), " ", "{tag}: gap after the tab icon");
            assert_eq!(buf[(xr.x - k, xr.y)].symbol(), " ", "{tag}: gap before the close button");
        }
        assert_eq!(buf[(xr.x, xr.y)].symbol(), crate::theme::icons().tab_close, "{tag}");
        // The title Close button uses half the configured edge padding, rounded up.
        assert_eq!(app.ui.close.right() + sp.title_padding.div_ceil(2), 120, "{tag}");
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), xr.x, xr.y);
        assert!(app.groups[0].tabs.is_empty(), "{tag}");
        // treeIndent: src/main.rs (depth 1) is drawn treeIndent cells right of README.md.
        let (sx, sy) = cell_of(&t, "src", 0);
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), sx, sy);
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), sx, sy);
        screen(&mut app, &mut t);
        let (rx, _) = cell_of(&t, "README.md", 0);
        let (mx, my) = cell_of(&t, "main.rs", 0);
        assert_eq!(mx - rx, sp.tree_indent, "{tag}");
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), mx, my);
        assert_eq!(app.groups[0].tabs[0].key, "file:src/main.rs", "{tag}");
        wait_idle(&mut app);
        fs::remove_dir_all(&root).unwrap();
    }
}

#[test]
fn tiny_terminals_never_panic() {
    use crate::settings::Spacing;
    let root = repo("tiny");
    fs::write(root.join("README.md"), "changed\n").unwrap();
    let max = Spacing::parse(
        Spacing::COMFORTABLE,
        &serde_json::json!({ "sidebarWidth": 200, "sidebarPadding": 4, "sectionGap": 3, "editorPadding": 8,
            "tabPadding": 4, "statusBarGap": 8, "activityBarWidth": 9, "listItemGap": 1, "popupPadding": [8, 4],
            "iconGap": 4, "treeIndent": 8, "titleBarPadding": 6, "buttonPadding": 4, "findWidgetPadding": 3,
            "statusBarPadding": 6 }),
    );
    use crate::ui::blocks::BlockStyle;
    let looks = [BlockStyle::Cards, BlockStyle::Lines, BlockStyle::None];
    let runs = [(false, Spacing::COMFORTABLE), (true, Spacing::COMPACT), (false, max), (true, max)];
    for (compact, sp, st) in runs.into_iter().flat_map(|r| looks.map(move |l| (r.0, r.1, l))) {
        let mut app = App::new(root.clone(), None);
        app.settings.compact = compact;
        app.settings.spacing = sp;
        app.settings.blocks = st;
        app.settings.rulers = vec![(2, None), (90, None)];
        app.refresh();
        wait(&mut app);
        app.open_file(0, "src/main.rs", false);
        wait(&mut app);
        app.focus = Focus::Editor;
        typ(&mut app, "x"); // dirty: the quit dialog has something to ask
        app.update_qdiff();
        app.peek_step(1); // the peek zone open on that change, the minimap on
        for w in 30..=40 {
            for h in 5..=18 {
                app.settings.minimap.render_characters = h % 2 == 0; // braille and half blocks
                let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
                let mut draw = |app: &mut App| {
                    t.draw(|f| crate::ui::draw(app, f)).unwrap();
                };
                for side in [Side::EXPLORER, Side::SCM, Side::SEARCH] {
                    app.side = side;
                    draw(&mut app);
                }
                app.open_quick();
                draw(&mut app);
                app.quick = None;
                app.open_palette();
                draw(&mut app);
                app.quick = None;
                app.open_find(true);
                draw(&mut app);
                app.find = None;
                app.request_quit();
                draw(&mut app);
                let i = app.scm_files.iter().position(|f| f.path == "README.md").unwrap();
                app.prompt = None;
                app.scm_action(ScmAct::Discard(i));
                draw(&mut app);
                app.prompt = Some(Prompt {
                    text: vec!["README.md has unsaved changes from a closed session.".into(), "Restore them?".into()],
                    buttons: vec![("Restore".into(), PromptAction::RestoreBackup("file:README.md".into(), PathBuf::new())), ("Discard Backup".into(), PromptAction::Cancel)],
                    sel: 0,
                });
                draw(&mut app);
                app.prompt = None;
                assert!(app.peek.is_some(), "{w}x{h}");
                app.hover = Some(Position::new(w - 3, 3)); // over the minimap: slider shown
                draw(&mut app);
                app.hover = None;
                let def = crate::nav::Location { path: "src/main.rs".into(), line: 2, col: 5, preview: String::new(), kind: crate::nav::Kind::Function, score: 0 };
                crate::nav::goto::open_peek(&mut app, "println", "2 definitions".into(), vec![def.clone(), def]);
                draw(&mut app);
                app.nav.peek = None;
                // The commit dialog with each splitter dragged to both corners.
                app.commit();
                draw(&mut app);
                for k in 0..3 {
                    for (x, y) in [(0, 0), (w - 1, h - 1)] {
                        let Some(r) = app.gitui.dlg.as_ref().map(|d| d.hits.sashes[k]).filter(|r| !r.is_empty()) else { continue };
                        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), r.x, r.y);
                        mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), x, y);
                        draw(&mut app);
                        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), x, y);
                    }
                }
                app.gitui.dlg = None;
            }
        }
    }
    // Tab drags to the corners, edges and middle: splits, moves and group closes.
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "src/main.rs", false);
    app.open_file(0, "README.md", false);
    wait(&mut app);
    for w in 30..=40 {
        for h in 5..=18 {
            let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
            t.draw(|f| crate::ui::draw(&mut app, f)).unwrap();
            for (x, y) in [(0, 0), (w - 1, h - 1), (w - 1, 0), (0, h - 1), (w / 2, h / 2), (w - 3, h / 2)] {
                let Some(r) = app.ui.groups.iter().rev().find_map(|g| g.tabs.first()).map(|t| t.0) else { continue };
                mouse(&mut app, MouseEventKind::Down(MouseButton::Left), r.x, r.y);
                mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), x, y);
                t.draw(|f| crate::ui::draw(&mut app, f)).unwrap();
                mouse(&mut app, MouseEventKind::Up(MouseButton::Left), x, y);
                t.draw(|f| crate::ui::draw(&mut app, f)).unwrap();
            }
        }
    }
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn every_view_and_popup_draws_at_any_size_down_to_one_cell() {
    let root = repo("anysize");
    fs::write(root.join("README.md"), "changed\n").unwrap();
    let mut app = App::new(root.clone(), None);
    app.refresh();
    wait(&mut app);
    app.open_file(0, "src/main.rs", false);
    wait(&mut app);
    app.outline_open = true;
    app.toggle_terminal();
    let text: String = (0..40).map(|i| format!("\x1b[33mcommit {i:07x}\x1b[m line {i} {}\n", "x".repeat(i * 3))).collect();
    let sizes = [1u16, 2, 3, 5, 8, 12, 17, 23, 29, 45, 60];
    for w in sizes {
        for h in [1u16, 2, 3, 4, 6, 9, 13, 20] {
            let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
            let mut draw = |app: &mut App, what: &str| {
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    t.draw(|f| crate::ui::draw(app, f)).unwrap();
                }));
                assert!(r.is_ok(), "{what} at {w}x{h}");
            };
            for side in [Side::EXPLORER, Side::SEARCH, Side::SCM, Side::PROGRAMMER, Side::GITHUB] {
                app.side = side;
                draw(&mut app, &format!("side {}", side.idx()));
            }
            app.side = Side::EXPLORER;
            crate::git::pager::feed(&mut app, &serde_json::json!({"title": "git log --oneline", "branch": "main", "repo": "anysize", "text": text, "done": true})).unwrap();
            draw(&mut app, "the git window");
            app.pager = None;
            app.prefix_armed = true;
            draw(&mut app, "the prefix popup");
            app.prefix_armed = false;
            crate::settings::dialog::open(&mut app);
            draw(&mut app, "settings");
            app.settings_dlg = None;
        }
    }
    wait_idle(&mut app);
    drop(app);
    fs::remove_dir_all(&root).unwrap();
}

/// Press on tab `i` of group `g`, drag through `via` (live hit rects), release on the last.
fn drag_tab(app: &mut App, t: &mut Terminal<TestBackend>, g: usize, i: usize, via: &[(u16, u16)]) {
    screen(app, t);
    let r = app.ui.groups[g].tabs[i].0;
    mouse(app, MouseEventKind::Down(MouseButton::Left), r.x + 1, r.y);
    for &(x, y) in via {
        mouse(app, MouseEventKind::Drag(MouseButton::Left), x, y);
        screen(app, t);
    }
    let &(x, y) = via.last().unwrap();
    mouse(app, MouseEventKind::Up(MouseButton::Left), x, y);
    screen(app, t);
}

#[test]
fn tabs_drag_to_reorder_split_move_and_close_their_group() {
    let root = repo("tabdnd");
    fs::write(root.join("b.txt"), "b\n").unwrap();
    fs::write(root.join("c.txt"), "c\n").unwrap();
    let mut app = App::new(root.clone(), None);
    for f in ["README.md", "b.txt", "c.txt"] {
        app.open_file(0, f, false);
    }
    wait(&mut app);
    let mut t = Terminal::new(TestBackend::new(140, 30)).unwrap();
    screen(&mut app, &mut t);
    let names = |v: &[&[&str]]| v.iter().map(|g| g.iter().map(|s| s.to_string()).collect()).collect::<Vec<Vec<String>>>();
    // A click, or a press that moves under 2 cells, is a plain tab click.
    let r = app.ui.groups[0].tabs[0].0;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), r.x + 1, r.y);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), r.x + 2, r.y);
    assert!(app.drop.is_none(), "no drop target under the threshold");
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), r.x + 2, r.y);
    assert_eq!((tab_names(&app), app.groups[0].active), (names(&[&["README.md", "b.txt", "c.txt"]]), 0));
    // Reorder: c.txt onto README.md's left half; the slot marker shows while dragging.
    let r0 = app.ui.groups[0].tabs[0].0;
    screen(&mut app, &mut t);
    let r2 = app.ui.groups[0].tabs[2].0;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), r2.x + 1, r2.y);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), r0.x + 1, r0.y);
    assert_eq!(app.drop, Some((0, Zone::Tab(0))));
    screen(&mut app, &mut t);
    let m = &t.backend().buffer()[(r0.x, r0.y)];
    assert_eq!((m.symbol(), m.fg), ("▌", crate::theme::P.tab_dnd_border), "insertion marker before the first tab");
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), r0.x + 1, r0.y);
    assert_eq!(tab_names(&app), names(&[&["c.txt", "README.md", "b.txt"]]));
    assert_eq!(app.groups[0].active, 0, "the moved tab is active");
    // Split right: b.txt onto the right part of the group, with the half overlay.
    let a = app.ui.groups[0].area;
    let right = (a.right() - 3, a.y + a.height / 2);
    screen(&mut app, &mut t);
    let rb = app.ui.groups[0].tabs[2].0;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), rb.x + 1, rb.y);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), right.0, right.1);
    screen(&mut app, &mut t);
    assert_eq!(app.drop, Some((0, Zone::Right)));
    assert_eq!(t.backend().buffer()[(a.right() - 2, a.y + 3)].bg, crate::theme::P.drop_bg, "the right half lights up");
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), right.0, right.1);
    assert_eq!(tab_names(&app), names(&[&["c.txt", "README.md"], &["b.txt"]]));
    assert_eq!(app.ag, 1);
    // Into the other group at a slot: README.md before b.txt.
    screen(&mut app, &mut t);
    let rb = app.ui.groups[1].tabs[0].0;
    drag_tab(&mut app, &mut t, 0, 1, &[(rb.x + 1, rb.y)]);
    assert_eq!(tab_names(&app), names(&[&["c.txt"], &["README.md", "b.txt"]]));
    // The last tab out closes its group: c.txt to the end of the other bar.
    let bar = app.ui.groups[1].tabbar;
    drag_tab(&mut app, &mut t, 0, 0, &[(bar.right() - 6, bar.y)]);
    assert_eq!(tab_names(&app), names(&[&["README.md", "b.txt", "c.txt"]]));
    assert_eq!((app.ag, app.groups[0].active), (0, 2));
    // Split left; then a group's only tab onto its own sides or content: nothing.
    let a = app.ui.groups[0].area;
    drag_tab(&mut app, &mut t, 0, 1, &[(a.x + 2, a.y + a.height / 2)]);
    assert_eq!(tab_names(&app), names(&[&["b.txt"], &["README.md", "c.txt"]]));
    let a = app.ui.groups[0].area;
    drag_tab(&mut app, &mut t, 0, 0, &[(a.x + 2, a.y + 5), (a.right() - 2, a.y + 5)]);
    assert!(app.drop.is_none());
    assert_eq!(tab_names(&app), names(&[&["b.txt"], &["README.md", "c.txt"]]));
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_press_drops_drags_whose_release_never_came() {
    let root = repo("stale");
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "src/main.rs", false);
    app.open_file(0, "README.md", false);
    wait(&mut app);
    let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
    screen(&mut app, &mut t);
    let a = app.ui.groups[0].area;
    let inside = (a.x + 5, 0); // the title bar: a press that starts nothing of its own
    // A tab drag, then a press with no release in between: the next drag moves nothing.
    let r = app.ui.groups[0].tabs[0].0;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), r.x + 1, r.y);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), a.right() - 2, a.y + 5);
    assert!(app.drop.is_some());
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), inside.0, inside.1);
    assert!(app.drop.is_none());
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), a.right() - 2, a.y + 6);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), a.right() - 2, a.y + 6);
    assert_eq!(app.groups.len(), 1, "no split from the stale tab drag");
    // The same for an Explorer file drag.
    app.show_side(Side::EXPLORER, false);
    screen(&mut app, &mut t);
    let row = app.ui.side_list.y + (app.tree.iter().position(|n| n.path == "README.md").unwrap() * (1 + app.ui.side_gap as usize)) as u16;
    let sx = app.ui.side_list.x + 4;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), sx, row);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), a.right() - 2, a.y + 5);
    assert!(matches!(app.drag, Drag::File { active: true, .. }));
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), inside.0, inside.1);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), a.right() - 2, a.y + 6);
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), a.right() - 2, a.y + 6);
    assert_eq!(app.groups.len(), 1, "no split from the stale file drag");
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_moved_tab_keeps_its_dirty_buffer_and_preview_tabs_get_pinned_and_esc_cancels() {
    let root = repo("tabdirty");
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "src/main.rs", false);
    app.open_file(0, "README.md", true); // a preview tab
    wait(&mut app);
    app.focus = Focus::Editor;
    typ(&mut app, "edited ");
    let (ver, text) = match app.docs.get("file:README.md") {
        Some(Doc::Text(b)) => (b.version(), b.text()),
        _ => unreachable!(),
    };
    let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
    screen(&mut app, &mut t);
    // Esc during a drag: no drop, nothing moves, the release does nothing.
    let a = app.ui.groups[0].area;
    let r = app.ui.groups[0].tabs[1].0;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), r.x + 1, r.y);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), a.right() - 2, a.y + 5);
    assert!(app.drop.is_some());
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.drop.is_none() && matches!(app.drag, Drag::None));
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), a.right() - 2, a.y + 5);
    assert_eq!(app.groups.len(), 1);
    // Split right with the dirty preview tab: the same buffer, pinned, undo intact.
    drag_tab(&mut app, &mut t, 0, 1, &[(a.right() - 2, a.y + 5)]);
    assert_eq!(tab_names(&app), vec![vec!["main.rs".to_string()], vec!["README.md".to_string()]]);
    assert!(!app.groups[1].tabs[0].preview, "a moved preview tab is pinned");
    let Some(Doc::Text(b)) = app.docs.get("file:README.md") else { unreachable!() };
    assert_eq!((b.version(), b.text(), b.dirty()), (ver, text, true), "not reloaded");
    for _ in 0..10 {
        key(&mut app, KeyCode::Char('z'), KeyModifiers::CONTROL);
    }
    let Some(Doc::Text(b)) = app.docs.get("file:README.md") else { unreachable!() };
    assert_eq!((b.text(), b.dirty()), ("hello\n".to_string(), false), "undo history came along");
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn keybindings_run_palette_commands_turn_keys_off_and_show_in_f1() {
    let root = repo("keys");
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "README.md", false);
    app.open_file(0, "src/main.rs", false);
    let json = r#"{ "termcode.keybindings": { "ctrl+alt+m": "View: Toggle Minimap", "ctrl+q": "", "f6": "View: Close Editor", "ctrl+w": "Find" } }"#;
    let s = crate::settings::resolve(&crate::settings::parse_jsonc(json).unwrap()).unwrap();
    app.apply_settings(s);
    let on = app.toggles.minimap;
    key(&mut app, KeyCode::Char('m'), KeyModifiers::CONTROL | KeyModifiers::ALT);
    assert_eq!(app.toggles.minimap, !on, "Ctrl+Alt+M runs its command");
    key(&mut app, KeyCode::Char('q'), KeyModifiers::CONTROL);
    assert!(!app.quit && app.prompt.is_none(), "\"\" turns Ctrl+Q off");
    // F6 closes the editor the way Ctrl+W does by default, though Ctrl+W is rebound.
    let tabs = app.groups[0].tabs.len();
    key(&mut app, KeyCode::F(6), KeyModifiers::NONE);
    assert_eq!(app.groups[0].tabs.len(), tabs - 1, "F6: View: Close Editor");
    key(&mut app, KeyCode::Char('w'), KeyModifiers::CONTROL);
    assert!(app.find.is_some() && app.groups[0].tabs.len() == tabs - 1, "Ctrl+W: Find now");
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    // F1 shows the user's key beside its command.
    let mut t = Terminal::new(TestBackend::new(120, 40)).unwrap();
    app.open_palette();
    typ(&mut app, "toggle minimap");
    let s = screen(&mut app, &mut t);
    assert!(s.lines().any(|l| l.contains("View: Toggle Minimap") && l.contains("Ctrl+Alt+M")), "{s}");
    // A typo is an error, not a key that silently does nothing.
    for (bad, why) in [(r#"{"termcode.keybindings": {"ctrl+m": "View: Toggle Minimapp"}}"#, "no command"),
                       (r#"{"termcode.keybindings": {"hyper+m": "Find"}}"#, "unknown modifier")] {
        let e = crate::settings::resolve(&crate::settings::parse_jsonc(bad).unwrap()).unwrap_err();
        assert!(e.contains(why), "{e}");
    }
    cleanup(&mut app, &[&root]);
}

#[test]
fn report_issue_copies_the_setup_and_names_where_to_report() {
    let root = repo("report");
    let mut app = App::new(root.clone(), None);
    app.run_command(Cmd::ReportIssue);
    assert!(app.msg.contains("https://github.com/JonasAtelier/termcode/issues/new/choose"), "{}", app.msg);
    let text = &app.clip;
    assert!(text.starts_with(&format!("termcode {}\n", env!("CARGO_PKG_VERSION"))), "{text}");
    for part in ["OS: ", "Terminal: TERM=", "Settings: icons ", "Tools: git "] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert!(!text.contains(&*root.to_string_lossy()) && !text.contains("report-"), "nothing about the files: {text}");
    cleanup(&mut app, &[&root]);
}

#[test]
fn a_256_or_16_colour_terminal_gets_no_24_bit_colour() {
    use crate::theme::depth::{test_depth, Depth};
    let (root, mut app) = changed_file("depth");
    let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
    for (d, ok) in [(Depth::C256, &(|c: Color| matches!(c, Color::Indexed(16..)) || c == Color::Reset) as &dyn Fn(Color) -> bool),
                    (Depth::C16, &|c: Color| !matches!(c, Color::Rgb(..) | Color::Indexed(_)))] {
        test_depth(Some(d));
        for side in [Side::EXPLORER, Side::SEARCH, Side::SCM] {
            app.side = side;
            screen(&mut app, &mut t);
            let bad: Vec<Color> = t.backend().buffer().content.iter().flat_map(|c| [c.fg, c.bg]).filter(|&c| !ok(c)).take(3).collect();
            assert!(bad.is_empty(), "{d:?} {side:?}: {bad:?}");
        }
    }
    test_depth(None);
    screen(&mut app, &mut t);
    assert!(t.backend().buffer().content.iter().any(|c| matches!(c.bg, Color::Rgb(..))), "24-bit by default");
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn without_a_nerd_font_no_private_use_glyph_is_drawn() {
    use crate::theme::{test_icons, IconSet};
    let (root, mut app) = changed_file("nonerd");
    let mut t = Terminal::new(TestBackend::new(140, 36)).unwrap();
    let nerd = |t: &Terminal<TestBackend>| -> Vec<String> {
        let pua = |ch: char| matches!(ch, '\u{e000}'..='\u{f8ff}' | '\u{f0000}'..='\u{10ffff}');
        t.backend().buffer().content.iter().map(|c| c.symbol()).filter(|s| s.chars().any(pua)).map(String::from).collect()
    };
    for set in [IconSet::Nerd, IconSet::Unicode, IconSet::Ascii] {
        test_icons(Some(set));
        let mut seen = Vec::new();
        // Every view: file icons, tabs, the SCM badges and pills, the graph, the status bar.
        for side in [Side::EXPLORER, Side::SEARCH, Side::SCM] {
            app.side = side;
            screen(&mut app, &mut t);
            wait_idle(&mut app);
            screen(&mut app, &mut t);
            seen.extend(nerd(&t));
        }
        if set == IconSet::Nerd {
            assert!(!seen.is_empty(), "the check sees Nerd glyphs");
        } else {
            assert!(seen.is_empty(), "{set:?} drew {seen:?}");
        }
    }
    test_icons(None);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn the_pointer_lights_inactive_tabs_status_items_and_buttons() {
    use crate::theme::P;
    let (root, mut app) = changed_file("hover-bg");
    fs::write(root.join("b.c"), "int b;\n").unwrap();
    app.groups[0].tabs[0].preview = false;
    app.open_file(0, "b.c", false);
    wait(&mut app);
    let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
    screen(&mut app, &mut t);
    let tabs = app.ui.groups[0].tabs.clone();
    let (idle, active) = if app.groups[0].active == 0 { (tabs[1].0, tabs[0].0) } else { (tabs[0].0, tabs[1].0) };
    let bg = |t: &Terminal<TestBackend>, r: Rect| t.backend().buffer()[(r.x + 1, r.y)].bg;
    assert_eq!(bg(&t, idle), P.tab_inactive_bg, "no pointer: plain");
    app.hover = Some(Position::new(idle.x + 1, idle.y));
    screen(&mut app, &mut t);
    assert_eq!(bg(&t, idle), P.tab_hover);
    app.hover = Some(Position::new(active.x + 1, active.y));
    screen(&mut app, &mut t);
    assert_eq!(bg(&t, active), P.tab_active_bg, "the active tab stays as it is");
    let branch = app.gitui.hits.cmds.iter().find(|(_, h)| matches!(h, crate::git::actions::Hit::Branch)).unwrap().0;
    app.hover = Some(Position::new(branch.x, branch.y));
    screen(&mut app, &mut t);
    assert_eq!(bg(&t, branch), P.status_hover);
    app.show_side(Side::SCM, false);
    app.hover = None;
    screen(&mut app, &mut t);
    let commit = app.ui.commit_btn;
    assert_eq!(bg(&t, commit), P.button_bg);
    assert_eq!(app.gitui.hits.changes.y + 1, app.ui.side_list.y, "the list starts right under Add commit");
    app.hover = Some(Position::new(commit.x + 2, commit.y));
    screen(&mut app, &mut t);
    assert_eq!(bg(&t, commit), P.button_hover);
    let _ = fs::remove_dir_all(&root);
}

fn text(app: &App, key: &str) -> String {
    match app.docs.get(key) {
        Some(Doc::Text(b)) => b.lines.join("\n"),
        _ => panic!("{key} is not open"),
    }
}

#[test]
fn launcher_requests_open_files_and_other_pastes_insert() {
    let root = repo("req");
    let mut app = App::new(root.clone(), None);
    app.token = Some("t0k".into());
    let main = root.join("src/main.rs");
    let req = |p: &Path, rest: &str| format!("termcode:t0k:open:{}{rest}", p.display());
    // A request opens the file pinned at line:col (col in characters); nothing is inserted.
    app.on_paste(&req(&main, ":2:5"));
    let tab = &app.groups[0].tabs[app.groups[0].active];
    assert_eq!((tab.key.as_str(), tab.preview, tab.view.cursor), ("file:src/main.rs", false, Pos::new(1, 4)));
    assert_eq!(app.focus, Focus::Editor);
    let clean = "fn main() {\n    println!(\"needle\");\n}";
    assert!(text(&app, "file:src/main.rs").starts_with(clean));
    // Refused, never inserted: outside the root, not a regular file, bad numbers, a relative path.
    let out = std::env::temp_dir().join(format!("termcode-req-out-{}", std::process::id()));
    fs::write(&out, "x").unwrap();
    let bad = [
        (req(&out, ":1:1"), "outside"),
        (req(&root.join("src"), ":1:1"), "not a regular file"),
        (req(&main, ":x:1"), "open:"),
        (req(&main, ":1"), "open:"),
        ("termcode:t0k:open:src/main.rs:1:1".into(), "open:"),
        ("termcode:t0k:shell:true".into(), "shell"),
    ];
    for (body, why) in bad {
        app.on_paste(&body);
        assert!(app.msg.starts_with("request refused") && app.msg.contains(why), "{body}: {}", app.msg);
    }
    assert_eq!(app.groups[0].tabs.len(), 1);
    assert!(text(&app, "file:src/main.rs").starts_with(clean));
    // Another token is no request, and any other paste is ordinary text.
    app.on_paste("termcode:bad:open:/x:1:1");
    app.on_paste("hi");
    assert!(text(&app, "file:src/main.rs").contains("    termcode:bad:open:/x:1:1hiprintln!"));
    fs::remove_file(&out).unwrap();
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

/// Tiny terminals scrolled into a sticky state: drawing, the wheel and a click on
/// the sticky row never panic, and it stays inside the list.
#[test]
fn tiny_terminals_scrolled_into_a_sticky_state() {
    let (d, mut app) = deep_tree("tiny");
    let (arch, b10) = (at(&app, "arch"), at(&app, "arch/sh/boards/b10.c"));
    app.settings.sticky_max = 3;
    let mut stuck = 0;
    for h in 1..=12 {
        for w in [1, 6, 12, 24, 40] {
            let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
            app.side = Side::EXPLORER;
            app.off[0] = b10;
            screen(&mut app, &mut t);
            let l = app.ui.side_list;
            if app.ui.sticky.is_empty() {
                continue;
            }
            stuck += 1;
            // Nested rows from arch, or (room for one) the breadcrumb of boards.
            assert!(app.ui.sticky[0] == arch || app.ui.sticky == [at(&app, "arch/sh/boards")], "{w}x{h}");
            assert!(app.ui.sticky_h as usize <= l.height as usize * 2 / 5 && l.bottom() <= h, "{w}x{h}: {l:?}");
            mouse(&mut app, MouseEventKind::ScrollDown, l.x, l.y);
            screen(&mut app, &mut t);
            mouse(&mut app, MouseEventKind::Down(MouseButton::Left), l.x, l.y);
            mouse(&mut app, MouseEventKind::Up(MouseButton::Left), l.x, l.y);
            screen(&mut app, &mut t);
        }
    }
    assert!(stuck > 0, "some tiny size is in a sticky state");
    wait_idle(&mut app);
    fs::remove_dir_all(&d).unwrap();
}

/// Closing tabs drops every per-document cache with the document (hc-sup6: a
/// closed diff tab used to keep its minimap buffer for good).
#[test]
fn closing_tabs_drops_every_per_doc_cache() {
    let root = repo("dropdoc");
    let mut app = App::new(root.clone(), None);
    let mut t = Terminal::new(TestBackend::new(200, 40)).unwrap();
    open_big_diff(&mut app);
    screen(&mut app, &mut t);
    assert_eq!(app.diff_minis.len(), 1, "the diff's minimap buffer");
    app.close_tab(0, app.groups[0].active, false);
    assert!(app.diff_minis.is_empty() && app.diff_syntax.is_empty() && app.docs.is_empty(), "closed: its syntax and minimap buffers go with it");
    // A text file and a diff, the diff in a second group too; then every tab closed.
    app.open_file(0, "README.md", false);
    screen(&mut app, &mut t);
    open_big_diff(&mut app);
    app.split(0, false);
    wait(&mut app);
    screen(&mut app, &mut t);
    app.groups[0].active = 0;
    screen(&mut app, &mut t);
    assert!(!app.qdiff.is_empty() && !app.diff_minis.is_empty() && !app.gitui.cmds.conflicts.is_empty(), "every cache in use");
    while let Some(g) = (0..app.groups.len()).find(|&g| !app.groups[g].tabs.is_empty()) {
        app.close_tab(g, 0, true);
    }
    assert!(app.docs.is_empty() && app.loading.is_empty() && app.qdiff.is_empty() && app.peek.is_none());
    assert!(app.diff_minis.is_empty() && app.gitui.cmds.conflicts.is_empty() && app.diff_cancel.is_none());
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

/// The activity bar's SCM count hangs off the icon's top-right corner, Dock style: a
/// pill on the row above the icon (at most "99+"), nothing under the icon; a compact
/// item (no row above) has it beside the icon, a dot where no number fits.
#[test]
fn activity_badge_hangs_off_the_icons_top_right() {
    use crate::settings::Spacing;
    let root = repo("dock");
    let file = |i: usize| ScmFile { section: Section::Changes, path: format!("f{i}"), orig: None, letter: 'M' };
    let cases = [(false, 7, "\u{e0b6}7\u{e0b4}"), (false, 42, "\u{e0b6}42\u{e0b4}"), (false, 150, "99+"), (true, 3, "3"), (true, 42, "●")];
    for (compact, n, want) in cases {
        let mut app = App::new(root.clone(), None);
        app.settings.compact = compact;
        app.settings.spacing = if compact { Spacing::COMPACT } else { Spacing::COMFORTABLE };
        wait(&mut app);
        app.scm_files = (0..n).map(file).collect();
        let mut t = Terminal::new(TestBackend::new(110, 24)).unwrap();
        screen(&mut app, &mut t);
        let b = t.backend().buffer();
        let (item, _) = app.ui.activity[2];
        assert_eq!(item.height, 2, "{n}: the hit rect is the item's");
        let iy = item.y + u16::from(!compact);
        let ix = (item.x..item.right()).find(|&x| b[(x, iy)].symbol() == crate::theme::icons().scm).expect("the icon");
        let row = |y: u16, x0: u16| (x0..item.right()).map(|x| b[(x, y)].symbol()).collect::<String>();
        if compact {
            assert_eq!(row(iy, ix + 1).trim(), want, "{n}: beside the icon, no row above");
        } else {
            assert_eq!(row(iy - 1, item.x + 1).trim(), want, "{n}: on the row above");
            // Off the top-right corner: a single digit just right of the icon column, a
            // longer badge shifted left only as far as the bar's edge needs.
            let end = (item.x..item.right()).rev().find(|&x| b[(x, iy - 1)].symbol() != " ").unwrap();
            assert_eq!(end, item.right() - 1, "{n}: against the bar's right edge");
            if n < 10 {
                assert_eq!(b[(ix + 1, iy - 1)].symbol(), "7", "a digit right of the icon column");
            }
        }
        assert_eq!(row(iy + 1, item.x + 1).trim(), "", "{n}: nothing under the icon");
    }
    fs::remove_dir_all(&root).unwrap();
}

/// Pills: the Add commit button, the count badges (a Changes header's, the activity
/// bar's), the Search field and the commit dialog's buttons end in round caps (U+E0B6,
/// U+E0B4) in their fill over the surface behind, inside their hit rects.
#[test]
fn buttons_badges_and_the_search_field_are_pills() {
    use crate::theme::P;
    let root = repo("pills");
    fs::write(root.join("README.md"), "changed\n").unwrap();
    let mut app = App::new(root.clone(), None);
    app.refresh();
    wait(&mut app);
    app.show_side(Side::SCM, false);
    let mut t = Terminal::new(TestBackend::new(110, 30)).unwrap();
    screen(&mut app, &mut t);
    let ends = |t: &Terminal<TestBackend>, r: Rect| {
        let b = t.backend().buffer();
        (b[(r.x, r.y)].clone(), b[(r.right() - 1, r.y)].clone())
    };
    let (l, r) = ends(&t, app.ui.commit_btn);
    assert_eq!((l.symbol(), r.symbol()), ("\u{e0b6}", "\u{e0b4}"), "Add commit");
    assert_eq!((l.fg, l.bg, r.fg, r.bg), (P.button_bg, P.sidebar_bg, P.button_bg, P.sidebar_bg));
    // A pill ◖1◗ at the end of a row: on the row's background.
    let pill_on_row = |t: &Terminal<TestBackend>, x0: u16, x1: u16, y: u16, under: Color| {
        let b = t.backend().buffer();
        let x = (x0..x1).find(|&x| b[(x, y)].symbol() == "\u{e0b6}").expect("a left cap");
        assert_eq!((b[(x + 1, y)].symbol(), b[(x + 2, y)].symbol()), ("1", "\u{e0b4}"), "row {y}");
        assert_eq!((b[(x, y)].bg, b[(x + 2, y)].bg), (under, under), "row {y}: caps over the surface");
        assert_eq!(b[(x, y)].fg, b[(x + 1, y)].bg, "row {y}: caps in the fill");
    };
    let (hx, hy) = cell_of(&t, "Changes", 0);
    let row_bg = t.backend().buffer()[(hx, hy)].bg;
    pill_on_row(&t, hx, app.ui.divider.x, hy, row_bg);
    let (scm, _) = app.ui.activity[2];
    let by = (scm.y..scm.bottom()).find(|&y| (scm.x..scm.right()).any(|x| t.backend().buffer()[(x, y)].symbol() == "1")).expect("the badge");
    pill_on_row(&t, scm.x, scm.right(), by, crate::ui::blocks::active_bg(&serde_json::Map::new()));
    assert_ne!(t.backend().buffer()[(scm.x, by)].symbol(), "\u{e0b6}", "the indicator column stays");
    // The Search field: caps at its ends, a click on one focuses it.
    app.show_side(Side::SEARCH, false);
    app.focus = Focus::Editor;
    screen(&mut app, &mut t);
    let inp = app.ui.side_input;
    let (l, r) = ends(&t, inp);
    assert_eq!((l.symbol(), r.symbol(), l.fg, l.bg), ("\u{e0b6}", "\u{e0b4}", P.input_bg, P.sidebar_bg), "Search");
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), inp.x, inp.y);
    assert_eq!(app.focus, Focus::SearchInput, "the cap is the field's");
    // One sectionGap between the field and the results the summary heads.
    typ(&mut app, "needle");
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    wait(&mut app);
    screen(&mut app, &mut t);
    assert_eq!(cell_of(&t, "1 results in 1 files", 0).1, inp.y + 1 + app.settings.spacing.section_gap);
    // The commit dialog's buttons, on the dialog's background.
    crate::scm::commit::open(&mut app);
    screen(&mut app, &mut t);
    let btns = app.gitui.dlg.as_ref().unwrap().hits.btns.clone();
    let (commit, _) = *btns.iter().find(|(_, b)| *b == crate::scm::commit::Btn::Commit).unwrap();
    let (l, r) = ends(&t, commit);
    assert_eq!((l.symbol(), r.symbol(), l.fg, l.bg), ("\u{e0b6}", "\u{e0b4}", P.button_bg, P.widget_bg), "Commit");
    app.gitui.dlg = None;
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn bottom_activity_opens_categorized_settings_without_editing_a_file() {
    let root = std::env::temp_dir();
    let mut app = App::new(root, None);
    let mut t = Terminal::new(TestBackend::new(110, 36)).unwrap();
    screen(&mut app, &mut t);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), 2, 32);
    let shown = screen(&mut app, &mut t);
    assert!(shown.contains("Settings"), "the bottom activity button must open Settings");
    assert!(shown.contains("Appearance") && shown.contains("Apply") && shown.contains("Save"));
    assert!(app.groups.iter().all(|g| g.tabs.is_empty()), "settings is a modal, not a file tab");
}

#[test]
fn the_settings_item_looks_like_a_view_item_and_is_lifted_while_open() {
    let root = repo("gear");
    let mut app = App::new(root.clone(), None);
    let mut t = Terminal::new(TestBackend::new(160, 30)).unwrap();
    screen(&mut app, &mut t);
    let (gear, (ex, _)) = (app.ui.settings_btn, app.ui.activity[0]);
    let (sy, ey) = (gear.bottom() - 2, ex.y + 1);
    let icon_x = |b: &ratatui::buffer::Buffer, y: u16, icon: &str| (ex.x..ex.right()).find(|&x| b[(x, y)].symbol() == icon);
    let b = t.backend().buffer().clone();
    let ic = crate::theme::icons();
    assert_eq!(icon_x(&b, sy, ic.settings), icon_x(&b, ey, ic.files), "the same icon column");
    assert_eq!((gear.y, gear.height), (sy - 1, 3), "a blank row above the icon, one below");
    assert_eq!(b[(ex.x, ey)].symbol(), "▎", "the view's item is lifted");
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), gear.x + 2, sy);
    screen(&mut app, &mut t);
    assert!(app.settings_dlg.is_some());
    let b = t.backend().buffer();
    assert_eq!((b[(gear.x, sy)].symbol(), b[(gear.x, sy)].fg), ("▎", crate::theme::P.activity_border));
    assert_eq!((b[(gear.x + 1, sy - 1)].symbol(), b[(gear.x + 1, sy + 1)].symbol()), ("▄", "▀"), "half a row each side, as a view's");
    assert_ne!(b[(ex.x, ey)].symbol(), "▎", "the view's item is not, meanwhile");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn double_clicking_a_tab_toggles_keep_open_and_italics() {
    let root = repo("keep-open");
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "README.md", true);
    app.open_file(0, "src/main.rs", false);
    app.groups[0].active = 0;
    let mut t = Terminal::new(TestBackend::new(110, 20)).unwrap();
    screen(&mut app, &mut t);
    let (tr, _) = app.ui.groups[0].tabs[0];
    let italic = |t: &Terminal<TestBackend>| t.backend().buffer()[(tr.x + 5, tr.y)].modifier.contains(Modifier::ITALIC);
    assert!(app.groups[0].tabs[0].preview && italic(&t), "a preview tab is italic");
    let double = |app: &mut App| {
        for _ in 0..2 {
            mouse(app, MouseEventKind::Down(MouseButton::Left), tr.x + 5, tr.y);
            mouse(app, MouseEventKind::Up(MouseButton::Left), tr.x + 5, tr.y);
        }
    };
    double(&mut app);
    screen(&mut app, &mut t);
    assert!(!app.groups[0].tabs[0].preview && !italic(&t), "kept open: upright");
    double(&mut app);
    screen(&mut app, &mut t);
    assert!(app.groups[0].tabs[0].preview && italic(&t), "the second double-click: preview again");
    assert!(!app.groups[0].tabs[1].preview, "one preview a group");
    // A tab with unsaved changes stays open.
    app.open_file(0, "src/main.rs", false);
    app.focus = Focus::Editor;
    typ(&mut app, "x");
    screen(&mut app, &mut t);
    let (tr, _) = app.ui.groups[0].tabs[1];
    for _ in 0..2 {
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), tr.x + 5, tr.y);
        mouse(&mut app, MouseEventKind::Up(MouseButton::Left), tr.x + 5, tr.y);
    }
    assert!(!app.groups[0].tabs[1].preview && app.msg.contains("unsaved"));
    wait_idle(&mut app);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn code_and_each_view_keep_their_own_editor_areas() {
    use crate::panel::Space;
    let root = repo("spaces");
    fs::write(root.join("a.txt"), "alpha\n").unwrap();
    let mut app = App::new(root.clone(), None);
    app.exts.list.push(crate::ext::test_ext("spaces-x", &["ttyX9"]));
    let n = crate::ext::num("spaces-x");
    app.open_file(0, "a.txt", false);
    app.focus = Focus::Editor;
    app.toggle_terminal();
    let mut t = Terminal::new(TestBackend::new(140, 40)).unwrap();
    let s = screen(&mut app, &mut t);
    assert!(s.contains("alpha") && app.term_open);
    // A view's tab (an extension's, as Serial's): its view, its own group; the code and
    // the terminal out of sight.
    app.show_tab(app.ag, "ext:spaces-x/ttyX9".into(), false);
    assert_eq!((app.side, app.space(), app.groups.len()), (Side::View(n), Space::View(n), 2));
    let s = screen(&mut app, &mut t);
    assert!(!s.contains("alpha") && s.contains("ttyX9"), "{s}");
    assert!(app.ui.groups[0].area.is_empty() && app.ui.term.is_empty(), "the code group and the terminal hidden");
    // Back to the Explorer: the code tab, its group active again, the terminal back.
    app.show_side(Side::EXPLORER, false);
    let s = screen(&mut app, &mut t);
    assert!(s.contains("alpha") && !s.contains("ttyX9"));
    assert_eq!((app.ag, app.groups[app.ag].space), (0, Space::Code));
    assert!(!app.ui.term.is_empty());
    // Opening a file from anywhere goes back to the code space.
    app.show_side(Side::View(n), false);
    app.open_file(app.ag, "a.txt", false);
    assert_eq!(app.space(), Space::Code);
    assert_eq!(app.groups.iter().filter(|g| g.space == Space::Code).count(), 1, "into the code group, not a new one");
}

#[test]
fn a_views_tab_dragged_to_an_edge_splits_in_its_own_space() {
    use crate::panel::Space;
    let root = repo("drag-split");
    let mut app = App::new(root.clone(), None);
    app.exts.list.push(crate::ext::test_ext("drag-x", &["ttyA1", "ttyB2"]));
    let sp = Space::View(crate::ext::num("drag-x"));
    app.show_tab(app.ag, "ext:drag-x/ttyA1".into(), false);
    app.show_tab(app.ag, "ext:drag-x/ttyB2".into(), false);
    let mut t = Terminal::new(TestBackend::new(140, 40)).unwrap();
    screen(&mut app, &mut t);
    let g = app.ag;
    let (tab_b, area) = (app.ui.groups[g].tabs[1].0, app.ui.groups[g].area);
    let ev = |kind, x: u16, y: u16| MouseEvent { kind, column: x, row: y, modifiers: KeyModifiers::NONE };
    // ttyB2's tab dragged to the group's bottom edge: a group under it, in its space.
    app.on_mouse(ev(MouseEventKind::Down(MouseButton::Left), tab_b.x + 1, tab_b.y));
    app.on_mouse(ev(MouseEventKind::Drag(MouseButton::Left), area.x + area.width / 2, area.bottom() - 2));
    app.on_mouse(ev(MouseEventKind::Up(MouseButton::Left), area.x + area.width / 2, area.bottom() - 2));
    let serial: Vec<usize> = (0..app.groups.len()).filter(|&i| app.groups[i].space == sp).collect();
    assert_eq!(serial.len(), 2, "split in its space");
    let lower = serial[1];
    assert!(app.groups[lower].frac.y0 > app.groups[serial[0]].frac.y0 && app.groups[lower].tabs[0].key == "ext:drag-x/ttyB2", "its lower half");
    screen(&mut app, &mut t);
    let (a, b) = (app.ui.groups[serial[0]].area, app.ui.groups[lower].area);
    assert!(a.x == b.x && b.y > a.y, "{a:?} {b:?}");
    // The split-down button beside the split one does the same.
    let (r, g2, down) = *app.ui.split_btns.iter().find(|(_, g2, down)| *g2 == lower && *down).expect("a split-down button");
    let _ = (g2, down);
    app.on_mouse(ev(MouseEventKind::Down(MouseButton::Left), r.x, r.y));
    assert_eq!((0..app.groups.len()).filter(|&i| app.groups[i].space == sp).count(), 3);
}

#[test]
fn an_editor_splits_its_own_half_down_or_right() {
    let root = repo("split-down");
    fs::write(root.join("a.txt"), "alpha\n").unwrap();
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "a.txt", false);
    app.focus = Focus::Editor;
    let mut t = Terminal::new(TestBackend::new(140, 40)).unwrap();
    // Ctrl+T -: the tab again in its lower half.
    key(&mut app, KeyCode::Char('t'), KeyModifiers::CONTROL);
    key(&mut app, KeyCode::Char('-'), KeyModifiers::NONE);
    screen(&mut app, &mut t);
    assert_eq!((app.groups.len(), app.ag, app.groups[1].frac.y0), (2, 1, 0.5));
    let (top, under) = (app.ui.groups[0].area, app.ui.groups[1].area);
    assert!(top.x == under.x && top.width == under.width && under.y >= top.bottom(), "{top:?} {under:?}");
    // Ctrl+T \ from the top: the top one's right half; the lower one as it was.
    app.ag = 0;
    key(&mut app, KeyCode::Char('t'), KeyModifiers::CONTROL);
    key(&mut app, KeyCode::Char('\\'), KeyModifiers::NONE);
    screen(&mut app, &mut t);
    assert_eq!(app.ag, 1, "right after the group it came from");
    let (left, right, low) = (app.ui.groups[0].area, app.ui.groups[1].area, app.ui.groups[2].area);
    assert!(right.x >= left.right() && right.y == left.y && right.height == left.height, "{left:?} {right:?}");
    assert_eq!(low, under, "the other group untouched");
    // Ctrl+T ↓ from the top left: the one under it.
    app.ag = 0;
    key(&mut app, KeyCode::Char('t'), KeyModifiers::CONTROL);
    key(&mut app, KeyCode::Down, KeyModifiers::NONE);
    assert_eq!(app.ag, 2);
    // The top left closed: its other half (the top right) takes it back, full width.
    app.close_tab(0, 0, true);
    screen(&mut app, &mut t);
    assert_eq!(app.ui.groups[0].area, top);
}

#[test]
fn the_prefix_then_a_quick_key_runs_its_command_and_shows_the_keys_meanwhile() {
    let root = repo("prefix");
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "src/main.rs", false);
    app.focus = Focus::Editor;
    let mut t = Terminal::new(TestBackend::new(120, 40)).unwrap();
    let ctrl_t = || KeyCode::Char('t');
    // Ctrl+T: waiting, its quick keys listed.
    key(&mut app, ctrl_t(), KeyModifiers::CONTROL);
    assert!(app.prefix_armed);
    let s = screen(&mut app, &mut t);
    assert!(s.contains("Ctrl+T then") && s.contains("View: Toggle Minimap") && s.contains("Ctrl+T again: Ctrl+T itself"), "{s}");
    // m: the minimap off, the list gone.
    let on = app.toggles.minimap;
    key(&mut app, KeyCode::Char('m'), KeyModifiers::NONE);
    assert!(!app.prefix_armed && app.toggles.minimap != on);
    assert!(!screen(&mut app, &mut t).contains("Ctrl+T then"));
    // A key with none: said so; Esc: nothing.
    key(&mut app, ctrl_t(), KeyModifiers::CONTROL);
    key(&mut app, KeyCode::Char('q'), KeyModifiers::NONE);
    assert!(app.msg.contains("Ctrl+T Q: no quick key"), "{}", app.msg);
    key(&mut app, ctrl_t(), KeyModifiers::CONTROL);
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(!app.prefix_armed);
    // A click cancels it.
    key(&mut app, ctrl_t(), KeyModifiers::CONTROL);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), 60, 10);
    assert!(!app.prefix_armed);
    // Twice: the key itself goes on (here, to the editor: no command, the prefix not waiting).
    key(&mut app, ctrl_t(), KeyModifiers::CONTROL);
    key(&mut app, ctrl_t(), KeyModifiers::CONTROL);
    assert!(!app.prefix_armed);
    // Ctrl+T →: the pane on the right; ←: back. Down to the terminal and up again.
    app.split(0, false);
    app.focus = Focus::Editor;
    screen(&mut app, &mut t);
    let start = app.ag;
    key(&mut app, ctrl_t(), KeyModifiers::CONTROL);
    key(&mut app, KeyCode::Left, KeyModifiers::NONE);
    let left = app.ag;
    assert_ne!(left, start, "the group on the left");
    key(&mut app, ctrl_t(), KeyModifiers::CONTROL);
    key(&mut app, KeyCode::Right, KeyModifiers::NONE);
    assert_eq!((app.ag, app.focus), (start, Focus::Editor));
    key(&mut app, ctrl_t(), KeyModifiers::CONTROL);
    key(&mut app, KeyCode::Left, KeyModifiers::NONE);
    key(&mut app, ctrl_t(), KeyModifiers::CONTROL);
    key(&mut app, KeyCode::Left, KeyModifiers::NONE);
    assert_eq!(app.focus, Focus::Side, "past the first group: the side bar");
    // x with one terminal: hidden as t hides it, its shell kept.
    app.toggle_terminal();
    assert!(app.term_open && app.terms.len() == 1);
    key(&mut app, ctrl_t(), KeyModifiers::CONTROL);
    key(&mut app, KeyCode::Char('x'), KeyModifiers::NONE);
    assert!(!app.term_open && app.terms.len() == 1, "the last one hidden, not closed");
    // Off ("" in settings): Ctrl+T is the editor's again.
    app.settings.prefix = None;
    key(&mut app, ctrl_t(), KeyModifiers::CONTROL);
    assert!(!app.prefix_armed);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_title_names_a_folder_called_termcode_once() {
    let root = repo("title");
    let mut app = App::new(root.clone(), None);
    app.repo = "termcode".into();
    app.open_file(0, "src/main.rs", false);
    let mut t = Terminal::new(TestBackend::new(100, 20)).unwrap();
    let shown = screen(&mut app, &mut t);
    let title = shown.lines().next().unwrap();
    let ver = format!("main.rs — termcode {}", env!("CARGO_PKG_VERSION"));
    assert!(title.contains(&ver) && !title.contains("termcode — termcode"), "{title}");
    let close = app.ui.close;
    let cross = (close.x..close.right()).map(|x| &t.backend().buffer()[(x, close.y)]).find(|c| c.symbol() == crate::theme::icons().tab_close).expect("the tab's cross on Close");
    assert!(cross.modifier.contains(Modifier::BOLD), "bold, as on a tab");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_status_bar_keeps_to_its_items_lights_them_and_errors_go_to_a_notice() {
    let root = repo("statusclean");
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "src/main.rs", false);
    let mut t = Terminal::new(TestBackend::new(140, 30)).unwrap();
    screen(&mut app, &mut t);
    let items = app.ui.status_items.clone();
    assert_eq!(items.len(), 5, "Ln/Col, indent, encoding, line ends, language");
    // Each item lights under the pointer, and moving between them redraws.
    for r in &items {
        let p = Position::new(r.x + 1, r.y);
        assert!(app.on_mouse(MouseEvent { kind: MouseEventKind::Moved, column: p.x, row: p.y, modifiers: KeyModifiers::NONE }), "moving onto {r:?} redraws");
        screen(&mut app, &mut t);
        assert_eq!(t.backend().buffer()[(p.x, p.y)].bg, crate::theme::P.status_hover, "{r:?} lit");
    }
    // Ln/Col: Go to Line.
    let l = app.ui.status_line;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), l.x, l.y);
    assert!(app.quick.is_some(), "Go to Line opened");
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    // A settings error: a notification, never the status bar; Close hides it until it changes.
    app.settings_err = Some("line 3: expected `,`".into());
    let s = screen(&mut app, &mut t);
    assert!(!s.lines().last().unwrap().contains("settings.json") && s.contains("settings.json has an error") && s.contains("expected"), "{s}");
    let c = app.ui.notice_close;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), c.x, c.y);
    assert!(!screen(&mut app, &mut t).contains("settings.json has an error"), "closed");
    app.settings_err = Some("line 4: trailing garbage".into());
    assert!(screen(&mut app, &mut t).contains("trailing garbage"), "a new error shows again");
    cleanup(&mut app, &[&root]);
}

// ---- Editor group splits: a split halves its group, exactly where its drop preview shows ----

fn split_app_in(root: &Path, w: u16, h: u16) -> (App, Terminal<TestBackend>) {
    let mut app = App::new(root.to_path_buf(), None);
    app.open_file(0, "a.txt", false);
    app.focus = Focus::Editor;
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    frame(&mut app, &mut t);
    (app, t)
}

fn code_groups(app: &App) -> Vec<usize> {
    (0..app.groups.len()).filter(|&g| app.groups[g].space == Space::Code).collect()
}

/// The code view's groups tile it (their areas: none empty or overlapping, all of it);
/// as drawn, each inside the editor area, none overlapping.
fn assert_tiles(app: &App, label: &str) {
    let fr: Vec<crate::panel::Frac> = code_groups(app).iter().map(|&g| app.groups[g].frac).collect();
    assert!(crate::panel::tiles(&fr), "{label}: {fr:?}");
    let ed = app.ui.editor_area;
    let drawn: Vec<Rect> = code_groups(app).iter().map(|&g| app.ui.groups[g].area).collect();
    for (i, a) in drawn.iter().enumerate() {
        assert!(a.width > 0 && a.height > 0, "{label}: an empty group {a:?}");
        assert!(a.x >= ed.x && a.right() <= ed.right() && a.y >= ed.y && a.bottom() <= ed.bottom(), "{label}: {a:?} outside {ed:?}");
        for b in &drawn[i + 1..] {
            assert!(a.intersection(*b).is_empty(), "{label}: {a:?} overlaps {b:?}");
        }
    }
}

/// Every sequence of up to 3 splits: each of a group then there, right or down.
type Seq = Vec<(usize, bool)>;

fn split_sequences() -> Vec<Seq> {
    let (mut all, mut last): (Vec<Seq>, Vec<Seq>) = (vec![vec![]], vec![vec![]]);
    for _ in 0..3 {
        let next: Vec<Seq> = last
            .iter()
            .flat_map(|seq| (0..=seq.len()).flat_map(move |g| [false, true].map(|d| [seq.clone(), vec![(g, d)]].concat())))
            .collect();
        all.extend(next.clone());
        last = next;
    }
    all
}

fn build(app: &mut App, seq: &[(usize, bool)]) {
    for &(g, down) in seq {
        app.split(g, down);
    }
}

/// Within `d` cells on every edge.
fn near(a: Rect, b: Rect, d: i32) -> bool {
    let e = |p: u16, q: u16| (i32::from(p) - i32::from(q)).abs() <= d;
    e(a.x, b.x) && e(a.y, b.y) && e(a.right(), b.right()) && e(a.bottom(), b.bottom())
}

#[test]
fn a_drop_lands_exactly_where_its_preview_shows() {
    let root = repo("split-drop");
    fs::write(root.join("a.txt"), "alpha\n").unwrap();
    fs::write(root.join("b.txt"), "beta\n").unwrap();
    let seqs = split_sequences();
    assert_eq!(seqs.len(), 59);
    for seq in &seqs {
        let (mut app, mut t) = split_app_in(&root, 200, 60);
        build(&mut app, seq);
        frame(&mut app, &mut t);
        assert_tiles(&app, &format!("{seq:?}"));
        for g in code_groups(&app) {
            for zone in [Zone::Left, Zone::Right, Zone::Up, Zone::Down] {
                if !app.can_split(g, matches!(zone, Zone::Up | Zone::Down)) {
                    continue;
                }
                let label = format!("{seq:?}: group {g} {zone:?}");
                // The preview as drawn, and every group where it was.
                app.drop = Some((g, zone));
                frame(&mut app, &mut t);
                let preview = app.ui.drop_preview;
                let before: Vec<(Rect, crate::panel::Frac)> = app.groups.iter().enumerate().map(|(i, x)| (app.ui.groups[i].area, x.frac)).collect();
                let target = app.ui.groups[g].area;
                // Dropped: the new group where the preview was; the target the other half;
                // every other group just where it was.
                app.drop = None;
                let n = app.new_group_beside(g, zone);
                app.open_file(n, "b.txt", false);
                frame(&mut app, &mut t);
                assert!(near(app.ui.groups[n].area, preview, 2), "{label}: dropped at {:?}, preview {preview:?}", app.ui.groups[n].area);
                let kept = app.ui.groups[if n <= g { g + 1 } else { g }].area;
                assert!(kept.intersection(preview).area() <= 2 * u32::from(preview.width.max(preview.height)), "{label}: the target keeps the other half {kept:?}");
                assert!(target.contains(Position::new(kept.x, kept.y)), "{label}");
                for (i, (area, frac)) in before.iter().enumerate().filter(|&(i, _)| i != g) {
                    let now = if i >= n { i + 1 } else { i };
                    assert_eq!((app.ui.groups[now].area, app.groups[now].frac), (*area, *frac), "{label}: group {i} moved");
                }
                assert_tiles(&app, &label);
                // The new one closed: exactly as before.
                app.close_tab(n, 0, true);
                frame(&mut app, &mut t);
                let fr: Vec<crate::panel::Frac> = app.groups.iter().map(|x| x.frac).collect();
                assert_eq!(fr, before.iter().map(|b| b.1).collect::<Vec<_>>(), "{label}: closed, back as it was");
            }
        }
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn closing_any_group_of_any_layout_leaves_a_tiling() {
    let root = repo("split-close");
    fs::write(root.join("a.txt"), "alpha\n").unwrap();
    for seq in split_sequences() {
        // (A split with no room for it is refused: count what was made.)
        let n = {
            let (mut app, _) = split_app_in(&root, 200, 60);
            build(&mut app, &seq);
            code_groups(&app).len()
        };
        for gone in 0..n {
            let (mut app, mut t) = split_app_in(&root, 200, 60);
            build(&mut app, &seq);
            app.close_tab(gone, 0, true);
            frame(&mut app, &mut t);
            assert_eq!(code_groups(&app).len(), (n - 1).max(1), "{seq:?} without {gone}");
            assert_tiles(&app, &format!("{seq:?} without group {gone}"));
        }
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn three_on_the_left_one_on_the_right_the_right_still_splits_down() {
    let root = repo("split-3-1");
    fs::write(root.join("a.txt"), "alpha\n").unwrap();
    let (mut app, mut t) = split_app_in(&root, 200, 60);
    // Left and right; the left down twice: 3 on the left, 1 on the right.
    build(&mut app, &[(0, false), (0, true), (0, true)]);
    let right = (0..app.groups.len()).find(|&g| app.groups[g].frac.x0 == 0.5).unwrap();
    assert!(app.can_split(right, true));
    app.split(right, true);
    let low = app.ag;
    app.split(low, true);
    frame(&mut app, &mut t);
    let (left, right): (Vec<usize>, Vec<usize>) = code_groups(&app).into_iter().partition(|&g| app.groups[g].frac.x0 == 0.0);
    assert_eq!((left.len(), right.len()), (3, 3));
    assert_tiles(&app, "3 + 3");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_split_stops_where_a_half_would_be_too_small() {
    use crate::panel::{MIN_GROUP_H, MIN_GROUP_W};
    let root = repo("split-size");
    fs::write(root.join("a.txt"), "alpha\n").unwrap();
    for (w, h) in [(90, 24), (140, 40), (200, 60), (400, 100)] {
        let (mut app, mut t) = split_app_in(&root, w, h);
        let sep = u16::from(app.settings.blocks != crate::ui::blocks::BlockStyle::Cards);
        // Its right half split again and again: until a half would be under the minimum.
        for _ in 0..12 {
            let g = app.ag;
            let c = app.group_cells(g);
            let fits = c.width.saturating_sub(sep) / 2 >= MIN_GROUP_W;
            assert_eq!(app.can_split(g, false), fits, "{w}x{h}: {c:?}");
            if !fits {
                app.split(g, false);
                assert!(app.msg.contains("No room to split"), "{}", app.msg);
                break;
            }
            app.split(g, false);
            frame(&mut app, &mut t);
        }
        for _ in 0..12 {
            let g = app.ag;
            let fits = app.group_cells(g).height.saturating_sub(sep) / 2 >= MIN_GROUP_H;
            assert_eq!(app.can_split(g, true), fits);
            if !fits {
                break;
            }
            app.split(g, true);
            frame(&mut app, &mut t);
        }
        frame(&mut app, &mut t);
        assert_tiles(&app, &format!("{w}x{h}"));
        // The split buttons and the drop edges: only where a split fits.
        for g in code_groups(&app) {
            for down in [false, true] {
                let shown = app.ui.split_btns.iter().any(|&(_, bg, d)| bg == g && d == down);
                assert_eq!(shown, app.can_split(g, down), "{w}x{h} group {g}");
            }
            let a = app.ui.groups[g].area;
            let mid = (a.x + a.width / 2, a.y + a.height / 2);
            for ((x, y), down) in [((a.x, mid.1), false), ((a.right() - 1, mid.1), false), ((mid.0, a.y + a.height * 2 / 10), true), ((mid.0, a.bottom() - 1), true)] {
                if let Some((_, zone)) = app.drop_target(Position::new(x, y), false) {
                    assert!(matches!(zone, Zone::Center | Zone::Tab(_)) || app.can_split(g, down), "{w}x{h}: group {g} offered {zone:?}");
                }
            }
        }
        if w >= 400 {
            assert!(code_groups(&app).len() >= 6, "a big screen takes many: {}", code_groups(&app).len());
        }
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn another_views_groups_between_are_left_alone() {
    let root = repo("split-spaces");
    fs::write(root.join("a.txt"), "alpha\n").unwrap();
    let (mut app, mut t) = split_app_in(&root, 200, 60);
    build(&mut app, &[(0, true), (0, false)]);
    app.exts.list.push(crate::ext::test_ext("split-x", &["t"]));
    let n = crate::ext::num("split-x");
    app.groups.insert(1, Group { tabs: vec![Tab { key: "ext:split-x/t".into(), preview: false, view: Default::default() }], active: 0, space: Space::View(n), ..Group::default() });
    app.split(0, false);
    app.close_tab(0, 0, true);
    frame(&mut app, &mut t);
    assert_tiles(&app, "with another view's group between");
    let other = app.groups.iter().find(|g| g.space == Space::View(n)).expect("still there");
    assert_eq!(other.frac, crate::panel::Frac::default(), "its own area, whole");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn an_older_sessions_layout_becomes_columns_and_empty_groups_give_their_area_back() {
    use crate::panel::{columns_layout, remove_group_in, tiles, Frac};
    let g = |key: &str| Group { tabs: if key.is_empty() { vec![] } else { vec![Tab { key: key.into(), preview: false, view: Default::default() }] }, space: Space::Code, ..Group::default() };
    // Saved as columns (heads: a new column): [a, b] [c].
    let mut groups = vec![g("file:a"), g("file:b"), g("file:c")];
    columns_layout(&mut groups, Space::Code, &[true, false, true]);
    assert_eq!(groups[1].frac, Frac { x0: 0.0, y0: 0.5, x1: 0.5, y1: 1.0 });
    assert_eq!(groups[2].frac, Frac { x0: 0.5, y0: 0.0, x1: 1.0, y1: 1.0 });
    remove_group_in(&mut groups, 0);
    assert_eq!(groups[0].frac, Frac { x0: 0.0, y0: 0.0, x1: 0.5, y1: 1.0 }, "b takes a's place");
    assert!(tiles(&groups.iter().map(|x| x.frac).collect::<Vec<_>>()));
}

#[test]
fn a_long_tab_list_scrolls_and_keeps_the_active_tab_in_view() {
    let root = repo("tab-scroll");
    for i in 0..20 {
        fs::write(root.join(format!("file{i:02}.txt")), "x\n").unwrap();
    }
    let mut app = App::new(root.clone(), None);
    for i in 0..20 {
        app.open_file(0, &format!("file{i:02}.txt"), false);
    }
    app.focus = Focus::Editor;
    let mut t = Terminal::new(TestBackend::new(170, 20)).unwrap();
    // The tab bar's own row of the screen.
    let bar = |s: &str, r: Rect| s.lines().nth(r.y as usize).unwrap_or("").chars().skip(r.x as usize).take(r.width as usize).collect::<String>();
    let s = screen(&mut app, &mut t);
    // The active tab (the last opened) in view; the ones before it behind ‹.
    let gh = app.ui.groups[0].clone();
    let s = bar(&s, gh.tabbar);
    assert_eq!(app.groups[0].active, 19);
    assert!(gh.tab_first > 0 && !gh.tab_prev.is_empty() && gh.tab_next.is_empty(), "first {}", gh.tab_first);
    assert!(s.contains("file19.txt") && !s.contains("file00.txt"));
    // ‹ says how many are hidden on the left.
    assert!(s.starts_with(&format!(" ‹+{} ", gh.tab_first)), "{s}");
    // The wheel over the bar: back to the first tabs; the bar stays there (no snap back).
    for _ in 0..30 {
        app.wheel(Position::new(gh.tabbar.x + 5, gh.tabbar.y), -1);
    }
    let s = screen(&mut app, &mut t);
    let gh = app.ui.groups[0].clone();
    let s = bar(&s, gh.tabbar);
    assert!(gh.tab_first == 0 && gh.tab_prev.is_empty() && !gh.tab_next.is_empty());
    assert!(gh.tab_next.width >= 5, "an arrow easy to hit");
    assert!(s.contains("file00.txt") && !s.contains("file19.txt"), "{s}");
    // It says how many are hidden right of it: those after the last drawn.
    let shown = gh.tabs.len();
    assert!(s.contains(&format!(" +{}› ", 20 - shown)), "{s}");
    assert_eq!(app.groups[0].active, 19, "scrolling picks no tab");
    // A drawn tab clicked: that tab, by its index in the group.
    let ev = |kind, p: Rect| MouseEvent { kind, column: p.x + 2, row: p.y, modifiers: KeyModifiers::NONE };
    app.on_mouse(ev(MouseEventKind::Down(MouseButton::Left), gh.tabs[1].0));
    app.on_mouse(ev(MouseEventKind::Up(MouseButton::Left), gh.tabs[1].0));
    assert_eq!(app.groups[0].active, 1);
    // › : one tab further; its tabs' clicks and drop slots count from the first shown.
    // (Its last cell: `ev` clicks two cells in.) Held down: drawn pressed; let go: not.
    app.on_mouse(ev(MouseEventKind::Down(MouseButton::Left), gh.tab_next));
    screen(&mut app, &mut t);
    let held = app.ui.groups[0].tab_next;
    let cell = |t: &Terminal<TestBackend>, r: Rect| t.backend().buffer()[(r.x + 1, r.y)].bg;
    assert_eq!(cell(&t, held), crate::theme::P.button_bg, "pressed while held");
    app.on_mouse(ev(MouseEventKind::Up(MouseButton::Left), gh.tab_next));
    screen(&mut app, &mut t);
    assert!(app.pressed.is_none() && cell(&t, app.ui.groups[0].tab_next) != crate::theme::P.button_bg, "back once let go");
    // The pointer moved onto it: a redraw asked for (the loop draws only then), lit white.
    let on = app.ui.groups[0].tab_next;
    app.on_mouse(ev(MouseEventKind::Moved, Rect { y: on.y + 6, ..on }));
    assert!(app.on_mouse(ev(MouseEventKind::Moved, on)), "moving onto an arrow redraws");
    screen(&mut app, &mut t);
    assert_eq!(t.backend().buffer()[(on.x + 1, on.y)].fg, ratatui::style::Color::Rgb(255, 255, 255), "white under the pointer");
    screen(&mut app, &mut t);
    let gh = app.ui.groups[0].clone();
    assert_eq!(gh.tab_first, 1);
    let (r, _) = gh.tabs[1];
    assert_eq!(app.drop_target(Position::new(r.x, r.y), true).map(|d| d.1), Some(Zone::Tab(2)), "a slot in the whole list");
    // Ctrl+PgDn to the last tab: the bar follows it.
    app.groups[0].active = 19;
    let s = screen(&mut app, &mut t);
    let s = bar(&s, app.ui.groups[0].tabbar);
    assert!(s.contains("file19.txt"), "{s}");
    // Tabs closed: the bar fills from the left, no blank end while some are hidden.
    for _ in 0..17 {
        app.close_tab(0, 0, true);
    }
    let s = screen(&mut app, &mut t);
    let gh = app.ui.groups[0].clone();
    let s = bar(&s, gh.tabbar);
    assert!(gh.tab_prev.is_empty() && gh.tab_next.is_empty() && gh.tab_first == 0, "3 tabs fit: first {}", gh.tab_first);
    assert!(s.contains("file17.txt") && s.contains("file19.txt"), "{s}");
    let _ = fs::remove_dir_all(&root);
}

/// Pictures of the Settings and Commit dialogs as Ghostty would show them (10×22 px cells,
/// the kit's shapes in pixels), into `$TERMCODE_SHOTS`:
/// `TERMCODE_SHOTS=/tmp/shots cargo test --release screenshots -- --ignored`.
#[test]
#[ignore]
fn screenshots() {
    let Some(dir) = std::env::var_os("TERMCODE_SHOTS").map(PathBuf::from) else { return };
    fs::create_dir_all(&dir).unwrap();
    let snap = |app: &mut App, t: &mut Terminal<TestBackend>, name: &str| screenshot(app, t, &dir.join(name));
    let root = repo("screenshots");
    fs::write(root.join("src/main.rs"), "fn main() {\n    println!(\"changed\");\n}\n").unwrap();
    fs::write(root.join("new.txt"), "x\n").unwrap();
    let mut app = App::new(root.clone(), None);
    app.media.kitty_cells_for_tests((10, 22));
    let mut t = Terminal::new(TestBackend::new(120, 36)).unwrap();
    wait_idle(&mut app);
    crate::settings::dialog::open(&mut app);
    snap(&mut app, &mut t, "settings.png");
    key(&mut app, KeyCode::Down, KeyModifiers::NONE);
    snap(&mut app, &mut t, "settings-layout.png");
    app.settings_dlg = None;
    crate::scm::commit::open(&mut app);
    wait_idle(&mut app);
    snap(&mut app, &mut t, "commit.png");
    app.gitui.dlg = None;
    wait_idle(&mut app);
    app.show_side(Side::SCM, false);
    let i = app.scm_files.iter().position(|f| f.path == "src/main.rs").unwrap();
    app.open_diff(i, true);
    wait(&mut app);
    snap(&mut app, &mut t, "diff.png");
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn no_caret_shows_through_a_dialog_unless_the_dialog_takes_typing() {
    let root = repo("dialog-caret");
    let mut app = App::new(root.clone(), None);
    let mut t = Terminal::new(TestBackend::new(120, 36)).unwrap();
    app.open_file(0, "src/main.rs", false);
    app.focus = Focus::Editor;
    t.draw(|f| crate::ui::draw(&mut app, f)).unwrap();
    assert!(t.backend().cursor_visible(), "the editor's caret");
    crate::settings::dialog::open(&mut app);
    t.draw(|f| crate::ui::draw(&mut app, f)).unwrap();
    assert!(!t.backend().cursor_visible(), "Settings over the editor: no caret from behind it");
    app.settings_dlg = None;
    crate::scm::commit::open(&mut app);
    wait_idle(&mut app);
    app.gitui.dlg.as_mut().unwrap().focus = crate::scm::commit::Pane::Unstaged;
    t.draw(|f| crate::ui::draw(&mut app, f)).unwrap();
    assert!(!t.backend().cursor_visible(), "nor over the Commit dialog while its lists have the keys");
    app.gitui.dlg.as_mut().unwrap().focus = crate::scm::commit::Pane::Message;
    t.draw(|f| crate::ui::draw(&mut app, f)).unwrap();
    assert!(t.backend().cursor_visible(), "the message's caret");
    app.gitui.dlg = None;
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_views_panels_resize_by_their_edges_as_the_code_views_do() {
    let root = repo("view-panels");
    let mut app = App::new(root.clone(), None);
    app.exts.list.push(crate::ext::test_ext_panels("panels-x", &["ttyP1"]));
    let mut t = Terminal::new(TestBackend::new(140, 40)).unwrap();
    app.show_tab(app.ag, "ext:panels-x/ttyP1".into(), false);
    let s = screen(&mut app, &mut t);
    assert!(s.contains("Settings row") && s.contains("Log row"), "its right and bottom panels: {s}");
    let drag = |app: &mut App, from: (u16, u16), to: (u16, u16)| {
        mouse(app, MouseEventKind::Down(MouseButton::Left), from.0, from.1);
        mouse(app, MouseEventKind::Drag(MouseButton::Left), to.0, to.1);
        mouse(app, MouseEventKind::Up(MouseButton::Left), to.0, to.1);
    };
    // The right panel (Serial's settings) by its left edge, as the Outline: 6 wider.
    let (sash, w) = (app.ui.outline_sash, app.ui.right_panel.width);
    assert_eq!(sash.x, app.ui.right_panel.x, "its left edge is its handle");
    drag(&mut app, (sash.x, sash.y + 3), (sash.x - 6, sash.y + 3));
    screen(&mut app, &mut t);
    assert_eq!(app.ui.right_panel.width, w + 6);
    // Lit under the pointer, as the Outline's edge.
    let edge = app.ui.outline_sash;
    mouse(&mut app, MouseEventKind::Moved, edge.x, edge.y + 3);
    screen(&mut app, &mut t);
    assert_eq!(t.backend().buffer()[(edge.x, edge.y + 3)].fg, crate::theme::P.sash_hover);
    // The bottom panel by its top edge, as the terminal: 3 taller.
    let (ts, h) = (app.ui.term_sash, app.ui.term.height);
    drag(&mut app, (ts.x + 5, ts.y), (ts.x + 5, ts.y - 3));
    screen(&mut app, &mut t);
    assert_eq!(app.ui.term.height, h + 3);
    // The side bar by its edge: 4 wider.
    let (d, sw) = (app.ui.divider, app.ui.sidebar.width);
    drag(&mut app, (d.x, d.y + 5), (d.x + 4, d.y + 5));
    screen(&mut app, &mut t);
    assert_eq!(app.ui.sidebar.width, sw + 4);
    cleanup(&mut app, &[&root]);
}

#[test]
fn every_pane_resizes_from_either_side_of_its_edge_and_groups_from_the_line_between() {
    let root = repo("group-sash");
    let mut app = App::new(root.clone(), None);
    app.open_file(0, "src/main.rs", false);
    app.run_command(Cmd::Split(false));
    app.toggle_terminal();
    let mut t = Terminal::new(TestBackend::new(140, 40)).unwrap();
    screen(&mut app, &mut t);
    assert_eq!(app.settings.blocks, crate::ui::blocks::BlockStyle::Cards, "cards: two borders meet at each edge");
    let drag = |app: &mut App, t: &mut Terminal<TestBackend>, from: (u16, u16), to: (u16, u16)| {
        mouse(app, MouseEventKind::Down(MouseButton::Left), from.0, from.1);
        mouse(app, MouseEventKind::Drag(MouseButton::Left), to.0, to.1);
        mouse(app, MouseEventKind::Up(MouseButton::Left), to.0, to.1);
        screen(app, t);
    };
    // Two groups side by side: the line between, from either one's border, moves both.
    let (a, b) = (app.ui.groups[0].area, app.ui.groups[1].area);
    let line: Vec<_> = app.ui.group_sashes.iter().filter(|s| s.1).map(|s| s.0).collect();
    assert_eq!(line.len(), 1, "{:?}", app.ui.group_sashes);
    let (l, y) = (line[0].x, line[0].y + 5);
    drag(&mut app, &mut t, (l, y), (l - 10, y));
    let (a2, b2) = (app.ui.groups[0].area, app.ui.groups[1].area);
    assert_eq!((a2.width + 10, b2.width), (a.width, b.width + 10), "the left one 10 narrower, the right 10 wider");
    let l = app.ui.group_sashes.iter().find(|s| s.1).unwrap().0.x;
    drag(&mut app, &mut t, (l + 1, y), (l + 6, y));
    assert_eq!(app.ui.groups[0].area.width, a2.width + 5, "the right one's border too");
    assert!((app.groups[0].frac.x1 - app.groups[1].frac.x0).abs() < 1e-9, "still edge to edge");
    // Never under 12 columns.
    drag(&mut app, &mut t, (l + 5, y), (0, y));
    assert!(app.ui.groups[0].area.width >= 10, "{:?}", app.ui.groups[0].area);
    // The side bar from its own border (not only the editors'), the terminal from the
    // editors' bottom border.
    let (d, sw) = (app.ui.divider, app.ui.sidebar.width);
    drag(&mut app, &mut t, (d.x - 1, d.y + 5), (d.x + 2, d.y + 5));
    assert_eq!(app.ui.sidebar.width, sw + 3, "from the side bar's border");
    let (ts, h) = (app.ui.term_sash, app.ui.term.height);
    drag(&mut app, &mut t, (ts.x + 5, ts.y - 1), (ts.x + 5, ts.y - 3));
    assert_eq!(app.ui.term.height, h + 2, "from the editors' bottom border");
    // Split down too: the line across moves the rows.
    app.run_command(Cmd::Split(true));
    screen(&mut app, &mut t);
    let across = *app.ui.group_sashes.iter().find(|s| !s.1).unwrap();
    let g = app.ag;
    let top = app.ui.groups.iter().map(|gh| gh.area).find(|r| r.right() == app.ui.groups[g].area.right() && r.y < app.ui.groups[g].area.y).unwrap();
    drag(&mut app, &mut t, (across.0.x + 3, across.0.y), (across.0.x + 3, across.0.y + 3));
    let top2 = app.ui.groups.iter().map(|gh| gh.area).find(|r| r.x == top.x && r.y == top.y).unwrap();
    assert_eq!(top2.height, top.height + 3);
    assert!(crate::panel::tiles(&app.groups.iter().filter(|g| g.space == app.space()).map(|g| g.frac).collect::<Vec<_>>()), "the groups still tile the area");
    wait_idle(&mut app);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn the_activity_bars_icons_in_pixels_sit_in_its_middle() {
    // Without the icon font (CI) they stay text, where the bar centres them anyway.
    if !crate::ui::pixels::has_icon(crate::theme::icons().settings.chars().next().unwrap()) {
        return;
    }
    let root = repo("activity-px");
    let mut app = App::new(root.clone(), None);
    app.media.kitty_cells_for_tests((10, 22));
    let mut t = Terminal::new(TestBackend::new(120, 36)).unwrap();
    for width in [5, 4] {
        app.settings.spacing.activity_width = width;
        crate::ui::pixels::SHOTS.set(Some(Vec::new()));
        t.draw(|f| crate::ui::draw(&mut app, f)).unwrap();
        let shots = crate::ui::pixels::SHOTS.take().unwrap_or_default();
        let bar = app.ui.activity[0].0;
        let mid = f32::from(bar.x) * 10.0 + f32::from(bar.width) * 5.0;
        let mut seen = 0;
        for (r, _) in &app.ui.activity {
            // The icon's picture on the item's row: its ink's middle on the bar's.
            let Some((at, pic)) = shots.iter().find(|(at, _)| r.contains(at.as_position()) && at.y == r.y + r.height.saturating_sub(1).min(1)) else { continue };
            let ink: Vec<u32> = (0..pic.width()).filter(|&x| (0..pic.height()).any(|y| pic.get_pixel(x, y).0[3] > 0)).collect();
            let (a, b) = (ink[0] as f32, *ink.last().unwrap() as f32 + 1.0);
            let centre = f32::from(at.x) * 10.0 + (a + b) / 2.0;
            assert!((centre - mid).abs() <= 1.0, "width {width}: icon at {centre}px, the bar's middle {mid}px");
            seen += 1;
        }
        assert!(seen >= 3, "width {width}: the views' icons in pixels ({seen})");
    }
    cleanup(&mut app, &[&root]);
}

#[test]
fn search_quick_open_a_git_input_and_the_terminals_find_move_their_caret() {
    let root = repo("inputs-caret");
    let mut app = App::new(root.clone(), None);
    let mut t = Terminal::new(TestBackend::new(110, 20)).unwrap();
    app.show_side(Side::SEARCH, true);
    caret_edit(&mut app);
    assert_eq!(app.search.query, "zyaxb", "Search");
    screen(&mut app, &mut t);
    let r = app.ui.side_input;
    assert_eq!(t.get_cursor_position().unwrap(), Position::new(r.x + 2, r.y), "the terminal cursor after the z");
    key(&mut app, KeyCode::Char('p'), KeyModifiers::CONTROL);
    caret_edit(&mut app);
    assert_eq!(app.quick.as_ref().unwrap().query, "zyaxb", "Quick Open");
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    crate::git::actions::run_cmd(&mut app, crate::git::actions::GitCmd::CreateBranch);
    caret_edit(&mut app);
    assert_eq!(app.gitui.cmds.picker.as_ref().unwrap().query, "zyaxb", "a git input box (ui.input's, ui.pick's)");
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    (app.term_find, app.focus) = (Some(crate::term::TermFind::default()), Focus::Term);
    caret_edit(&mut app);
    assert_eq!(app.term_find.as_ref().unwrap().query, "zyaxb", "the terminal's find");
    let _ = fs::remove_dir_all(&root);
}
