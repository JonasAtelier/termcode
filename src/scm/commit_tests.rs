use super::*;
use crate::scm::ui_tests::{app, click, mouse, repo, screen, settle};
use crate::theme::P;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};

#[test]
fn message_drag_and_double_click_select_then_copy_cut_and_paste() {
    use crate::scm::ui_tests::{key, typ};
    let (t, r) = repo("msgclip", "echo a > a.txt; git add .; git commit -qm base; echo b > a.txt");
    let mut app = app(&t, &r);
    let mut tm = Terminal::new(TestBackend::new(150, 40)).unwrap();
    app.commit();
    settle(&mut app);
    screen(&mut app, &mut tm);
    typ(&mut app, "fix the bug");
    screen(&mut app, &mut tm);
    let m = app.gitui.dlg.as_ref().unwrap().hits.msg;
    let ctrl = |app: &mut App, c| key(app, KeyCode::Char(c), KeyModifiers::CONTROL);
    let text = |app: &App| app.gitui.dlg.as_ref().unwrap().msg.text();
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), (m.x + 1, m.y));
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), (m.x + 8, m.y));
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), (m.x + 8, m.y));
    assert!(!app.gitui.dlg.as_ref().unwrap().msg_drag, "the drag ends on release");
    ctrl(&mut app, 'c');
    assert_eq!((app.clip.as_str(), text(&app).as_str()), ("fix the", "fix the bug"), "a drag selects; Ctrl+C copies");
    screen(&mut app, &mut tm);
    click(&mut app, (m.x + 10, m.y));
    click(&mut app, (m.x + 10, m.y));
    ctrl(&mut app, 'x');
    assert_eq!((app.clip.as_str(), text(&app).as_str()), ("bug", "fix the "), "a double-click takes the word; Ctrl+X cuts it");
    ctrl(&mut app, 'v');
    ctrl(&mut app, 'v');
    assert_eq!(text(&app), "fix the bugbug", "Ctrl+V pastes at the caret");
}

#[test]
fn as_gits_editor_it_edits_the_message_beside_gits_notes_and_answers_git() {
    use crate::scm::ui_tests::{key, typ};
    let mut app = App::new(std::env::temp_dir(), None);
    let mut tm = Terminal::new(TestBackend::new(120, 40)).unwrap();
    let e = |kind| Edit {
        id: 7,
        pid: std::process::id(),
        kind,
        title: "git commit -v".into(),
        branch: "main".into(),
        repo: "proj".into(),
        notes: vec!["On branch main".into(), "Changes to be committed:".into(), "\tmodified:   a.txt".into()],
        diff: vec!["diff --git a/a.txt b/a.txt".into(), "+new".into()],
        signoff: "Signed-off-by: T <t@t>".into(),
        allow_empty: false,
    };
    open_editor(&mut app, e(Kind::Commit), "fix it\n\nbody");
    let s = screen(&mut app, &mut tm);
    for want in ["git commit -v", "main", "proj", "On branch main", "    modified:   a.txt", "+new", "fix it", "Sign Off", "Commit", "Cancel"] {
        assert!(s.contains(want), "{want}: {s}");
    }
    for gone in ["Unstaged Changes", "Staged Changes", "Rescan", "Commit & Push", "Amend Last Commit"] {
        assert!(!s.contains(gone), "no staging, no push, no amend here (git's command says): {gone}\n{s}");
    }
    // Sign Off: the trailer from git's repository; Alt+↑ moves a line; nothing is a draft.
    let text = |app: &App| app.gitui.dlg.as_ref().unwrap().msg.text();
    key(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert_eq!(text(&app), "fix it\n\nbody\n\nSigned-off-by: T <t@t>");
    key(&mut app, KeyCode::Up, KeyModifiers::ALT);
    assert_eq!(text(&app), "fix it\n\nbody\nSigned-off-by: T <t@t>\n");
    assert!(app.gitui.draft.is_none(), "git's message, not the Commit dialog's draft");
    // An empty message is refused (Cancel aborts); Commit hands the message to git.
    key(&mut app, KeyCode::Char('a'), KeyModifiers::CONTROL);
    key(&mut app, KeyCode::Backspace, KeyModifiers::NONE);
    key(&mut app, KeyCode::Enter, KeyModifiers::CONTROL);
    assert_eq!(app.gitui.dlg.as_ref().unwrap().note, "Please supply a commit message.");
    typ(&mut app, "x");
    key(&mut app, KeyCode::Enter, KeyModifiers::CONTROL);
    assert!(app.gitui.dlg.is_none());
    assert_eq!(app.gitui.edit_done, Some((7, Some("x".to_string()))));
    // rebase's todo: Start Rebase; Alt+S makes the caret's line a squash, Alt+↓ moves it.
    open_editor(&mut app, e(Kind::Todo), "pick 1111111 one\npick 2222222 two");
    let s = screen(&mut app, &mut tm);
    assert!(s.contains("Start Rebase") && !s.contains("Sign Off"), "{s}");
    key(&mut app, KeyCode::Char('s'), KeyModifiers::ALT);
    key(&mut app, KeyCode::Down, KeyModifiers::ALT);
    key(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert_eq!(text(&app), "pick 2222222 two\nsquash 1111111 one", "no Signed-off-by in a todo");
    key(&mut app, KeyCode::Enter, KeyModifiers::CONTROL);
    assert_eq!(app.gitui.edit_done, Some((7, Some("pick 2222222 two\nsquash 1111111 one".to_string()))));
    // git commit --allow-empty-message: an empty one goes to git.
    open_editor(&mut app, Edit { allow_empty: true, ..e(Kind::Commit) }, "");
    key(&mut app, KeyCode::Enter, KeyModifiers::CONTROL);
    assert_eq!(app.gitui.edit_done, Some((7, Some(String::new()))));
    // Esc: cancelled (git aborts).
    open_editor(&mut app, e(Kind::Commit), "y");
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!((app.gitui.dlg.is_none(), app.gitui.edit_done.clone()), (true, Some((7, None))));
}

#[test]
fn the_diff_selects_by_drag_and_double_click_and_ctrl_c_copies_one_side() {
    use crate::scm::ui_tests::key;
    let (t, r) = repo("dlgdiffsel", "echo 'old words here' > a.txt; git add .; git commit -qm base; echo 'new words there' > a.txt");
    let mut app = app(&t, &r);
    let mut tm = Terminal::new(TestBackend::new(150, 40)).unwrap();
    app.commit();
    settle(&mut app);
    screen(&mut app, &mut tm);
    let texts = app.gitui.dlg.as_ref().unwrap().hits.diff_text.unwrap();
    // The right side's row with "new words there".
    let buf = tm.backend().buffer().clone();
    let y = (texts[1].y..texts[1].bottom()).find(|&y| (texts[1].x..texts[1].right()).map(|x| buf[(x, y)].symbol()).collect::<String>().contains("new words")).unwrap();
    let x0 = (texts[1].x..texts[1].right()).find(|&x| buf[(x, y)].symbol() == "n").unwrap();
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), (x0, y));
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), (x0 + 9, y));
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), (x0 + 9, y));
    assert_ne!(app.gitui.dlg.as_ref().unwrap().focus, Pane::Message, "the keys leave the message");
    key(&mut app, KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert_eq!(app.clip, "new words");
    app.last_click = None;
    click(&mut app, (x0 + 11, y));
    click(&mut app, (x0 + 11, y));
    key(&mut app, KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert_eq!(app.clip, "there", "a double-click takes the word");
    assert_eq!(app.gitui.dlg.as_ref().unwrap().msg.text(), "", "the message untouched");
}

#[test]
fn horizontal_scrollbar_and_wheel_scroll_both_diff_sides_without_changing_the_message() {
    let (t, r) = repo("horizontal", "echo before > a.txt; git add .; git commit -qm base");
    fs::write(r.join("a.txt"), format!("{} END\n", "x".repeat(240))).unwrap();
    let mut app = app(&t, &r);
    let mut tm = Terminal::new(TestBackend::new(150, 40)).unwrap();
    app.commit();
    settle(&mut app);
    screen(&mut app, &mut tm);
    let d = app.gitui.dlg.as_ref().unwrap();
    assert_eq!((d.hits.inner.y, d.hits.inner.bottom()), (7, 34), "five rows clear above and below its frame; its title row on top");
    // The grey hover follows the pointer onto a button and off it again, at once.
    let btn = d.hits.btns.iter().find(|(_, b)| *b == Btn::Rescan).unwrap().0;
    let moved = |app: &mut App, x: u16, y: u16| app.on_mouse(MouseEvent { kind: MouseEventKind::Moved, column: x, row: y, modifiers: KeyModifiers::NONE });
    assert!(moved(&mut app, btn.x + 2, btn.y), "onto a button: redraw");
    screen(&mut app, &mut tm);
    assert_eq!(tm.backend().buffer()[(btn.x + 2, btn.y)].bg, P.button2_hover, "lit");
    assert_eq!(btn.y + 1, app.gitui.dlg.as_ref().unwrap().hits.inner.bottom(), "the buttons sit on the last row, no blank one under them");
    app.gitui.dlg.as_mut().unwrap().note = "No changes to commit.".into();
    let shown = screen(&mut app, &mut tm);
    assert!(shown.lines().nth(btn.y as usize + 1).unwrap().contains("No changes to commit."), "a note goes in the bottom border");
    app.gitui.dlg.as_mut().unwrap().note.clear();
    assert!(moved(&mut app, btn.x + 2, btn.y - 3), "off it: redraw");
    screen(&mut app, &mut tm);
    assert_ne!(tm.backend().buffer()[(btn.x + 2, btn.y)].bg, P.button2_hover, "not left lit");
    let d = app.gitui.dlg.as_ref().unwrap();
    let (sb, diff, message) = (d.hits.hscroll.unwrap(), d.hits.diff, d.msg.text());
    app.on_mouse(MouseEvent { kind: MouseEventKind::ScrollDown, column: diff.x + 2, row: diff.y,
        modifiers: KeyModifiers::SHIFT });
    screen(&mut app, &mut tm);
    assert_eq!(app.gitui.dlg.as_ref().unwrap().diff_view.hscroll, 6);
    let sb = app.gitui.dlg.as_ref().unwrap().hits.hscroll.unwrap_or(sb);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), (sb.track.x + sb.slider.0, sb.track.y));
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), (sb.track.right() + 10, sb.track.y));
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), (sb.track.right() + 10, sb.track.y));
    let shown = screen(&mut app, &mut tm);
    let d = app.gitui.dlg.as_ref().unwrap();
    assert_eq!(d.diff_view.hscroll, sb.max_off);
    assert!(shown.contains("END"), "{shown}");
    assert_eq!((d.diff_view.scroll, d.msg.text()), (0, message));
    assert!(d.hdrag.is_none());
}

#[test]
fn splitter_geometry_defaults_minimums_and_tiny_dialogs() {
    let inner = Rect::new(2, 1, 156, 40);
    let g = geometry(inner, [None; 3]);
    // git-gui's defaults: lists 2/5 wide, halved; the message up to 8 rows.
    assert_eq!((g.unstaged, g.staged), (Rect::new(2, 1, 62, 14), Rect::new(2, 16, 62, 14)));
    assert_eq!(g.diff, Rect::new(65, 1, 93, 29));
    assert_eq!(g.sashes, [Rect::new(64, 1, 1, 29), Rect::new(2, 15, 62, 1), Rect::new(2, 30, 156, 1)]);
    assert_eq!((g.mode.y, g.msg, g.buttons.y), (31, Rect::new(2, 32, 156, 8), 40), "the buttons on the last row");
    // Dragged to either end: 3 file rows a list, 20 diff columns, 4 message rows, 12 list columns.
    let lo = geometry(inner, [Some(0.0); 3]);
    assert_eq!((lo.unstaged.width, lo.unstaged.height, lo.msg.height), (12, 5, 4));
    let hi = geometry(inner, [Some(1.0); 3]);
    assert_eq!((hi.diff.width, hi.staged.height, hi.unstaged.height, hi.msg.height), (20, 5, 5, 26));
    // The ratio for a pointer position lands on the clamped size.
    assert_eq!(ratio_at(inner, [None; 3], Sash::Left, Position::new(0, 0)), (12.0f64 / 155.0 * 1000.0).round() / 1000.0);
    assert_eq!(geometry(inner, [Some(ratio_at(inner, [None; 3], Sash::Left, Position::new(42, 9))), None, None]).unstaged.width, 40);
    assert_eq!(geometry(inner, [None, None, Some(ratio_at(inner, [None; 3], Sash::Message, Position::new(9, 20)))]).sashes[2].y, 20);
    // Too small for the minimums: shared in proportion, every pane inside, nothing overlaps.
    for h in 0..20 {
        for w in [0u16, 5, 31, 40] {
            let inner = Rect::new(3, 2, w, h);
            for r in [[None; 3], [Some(0.0); 3], [Some(1.0); 3]] {
                let g = geometry(inner, r);
                for x in [g.unstaged, g.staged, g.diff, g.mode, g.msg, g.buttons].iter().chain(&g.sashes) {
                    assert_eq!(x.intersection(inner), *x, "{w}x{h} {r:?}: {x:?}");
                }
                assert!(g.unstaged.height + g.sashes[1].height + g.staged.height <= g.sashes[0].height, "{w}x{h}: the lists fit their column");
                if h >= 4 {
                    assert_eq!(g.sashes[0].height + g.msg.height + 3, h, "{w}x{h}: upper, message and 3 fixed rows");
                }
                if h >= 6 {
                    assert!(g.msg.height >= 1, "{w}x{h}: a message row");
                }
            }
        }
    }
}

#[test]
fn splitters_drag_clamp_persist_and_double_click_reset() {
    let (t, r) = repo("sash", "echo a > a.txt; git add .; git commit -qm first; echo b >> a.txt; echo u > u.txt; echo s > s.txt; git add s.txt");
    let mut app = app(&t, &r);
    let mut tm = Terminal::new(TestBackend::new(120, 40)).unwrap();
    app.commit();
    settle(&mut app);
    screen(&mut app, &mut tm);
    let hits = |app: &App| {
        let h = &app.gitui.dlg.as_ref().unwrap().hits;
        (h.sashes, h.inner, h.lists, h.diff, h.msg)
    };
    let mid = |r: Rect| (r.x + r.width / 2, r.y + r.height / 2);
    let moved = |app: &mut App, (x, y): (u16, u16)| app.on_mouse(MouseEvent { kind: MouseEventKind::Moved, column: x, row: y, modifiers: KeyModifiers::NONE });
    let (s, inner, ..) = hits(&app);
    // Hovering a splitter redraws it in sash.hoverBorder; leaving it puts the border back.
    assert!(moved(&mut app, mid(s[0])), "entering a splitter redraws");
    screen(&mut app, &mut tm);
    let cell = |tm: &Terminal<TestBackend>, p: (u16, u16)| tm.backend().buffer()[p].clone();
    assert_eq!((cell(&tm, mid(s[0])).symbol(), cell(&tm, mid(s[0])).fg), ("│", P.sash_hover));
    assert_eq!((cell(&tm, mid(s[2])).symbol(), cell(&tm, mid(s[2])).fg), ("─", P.widget_border));
    assert!(moved(&mut app, (inner.x + 1, inner.y + 1)), "leaving it redraws");
    screen(&mut app, &mut tm);
    assert_eq!(cell(&tm, mid(s[0])).fg, P.widget_border);
    // Lists | diff: to the far left the lists keep 12 columns, to the far right the diff keeps 20.
    let drag = |app: &mut App, tm: &mut Terminal<TestBackend>, k: usize, to: &[(u16, u16)]| {
        mouse(app, MouseEventKind::Down(MouseButton::Left), mid(hits(app).0[k]));
        let mut out = Vec::new();
        for &p in to {
            mouse(app, MouseEventKind::Drag(MouseButton::Left), p);
            screen(app, tm);
            out.push(hits(app));
            assert_eq!(cell(tm, mid(hits(app).0[k])).fg, P.sash_hover, "highlighted while dragged");
        }
        mouse(app, MouseEventKind::Up(MouseButton::Left), *to.last().unwrap());
        out
    };
    let (y, x) = (mid(s[0]).1, mid(s[1]).0);
    let got = drag(&mut app, &mut tm, 0, &[(0, y), (119, y), (40, y)]);
    assert_eq!(got[0].2[0].width, 12);
    assert_eq!(got[1].3.width, 20);
    assert_eq!(got[2].2[0].width, 40 - inner.x, "follows the pointer between the limits");
    // Unstaged / Staged: each list keeps 3 file rows.
    let got = drag(&mut app, &mut tm, 1, &[(x, 0), (x, 39)]);
    assert_eq!((got[0].2[0].height, got[1].2[1].height), (3, 3));
    // Upper panes / message: the message keeps 4 rows, the lists 3 each.
    let got = drag(&mut app, &mut tm, 2, &[(x, 39), (x, 0)]);
    assert_eq!(got[0].4.height, 4);
    assert_eq!((got[1].2[0].height, got[1].2[1].height), (3, 3));
    // A splitter press whose release never came: the next press forgets it.
    let before = app.gitui.dlg_split;
    let (s, ..) = hits(&app);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), mid(s[0]));
    assert_eq!(app.gitui.dlg.as_ref().unwrap().drag, Some(Sash::Left));
    let m = hits(&app).4;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), (m.x + 2, m.y));
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), (inner.x + 15, m.y));
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), (inner.x + 15, m.y));
    assert_eq!(app.gitui.dlg_split, before, "the stale sash drag moved nothing");
    // Kept in layout.json: a restart reads the same ratios.
    let file = t.0.join("state/layout.json");
    let saved = fs::read_to_string(&file).unwrap();
    assert!(saved.contains("\"commit_dialog\""), "{saved}");
    let fresh = App::new(r.clone(), Some(file.clone()));
    assert!(app.gitui.dlg_split.iter().all(Option::is_some));
    assert_eq!(fresh.gitui.dlg_split, app.gitui.dlg_split);
    // A double click puts one splitter back to its default.
    let (s, inner, ..) = hits(&app);
    click(&mut app, mid(s[0]));
    click(&mut app, mid(s[0]));
    assert_eq!(app.gitui.dlg_split[0], None);
    screen(&mut app, &mut tm);
    assert_eq!(hits(&app).2[0].width, geometry(inner, [None; 3]).unstaged.width);
    let saved = fs::read_to_string(&file).unwrap();
    assert!(!saved.contains("\"left\"") && saved.contains("\"lists\""), "{saved}");
}
