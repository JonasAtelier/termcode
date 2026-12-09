use super::*;
use crate::api::{Client, Reply};
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyEvent, KeyModifiers};
use ratatui::Terminal;

fn app() -> App {
    App::new(std::env::temp_dir(), None)
}

fn press(app: &mut App, code: KeyCode) {
    key(app, KeyEvent::new(code, KeyModifiers::NONE));
}

fn typed(app: &mut App, s: &str) {
    s.chars().for_each(|c| press(app, KeyCode::Char(c)));
}

fn screen(app: &mut App, t: &mut Terminal<TestBackend>) -> String {
    t.draw(|f| draw(app, f)).unwrap();
    let b = t.backend().buffer();
    (0..b.area.height).map(|y| (0..b.area.width).map(|x| b[(x, y)].symbol()).collect::<String>()).collect::<Vec<_>>().join("\n")
}

/// git log's shape: n commits of 6 lines ("commit <n>", "Author", "Date", "", "    change n", "").
fn log(n: usize) -> String {
    (0..n).rev().map(|i| format!("\u{1b}[33mcommit {i:040x}\u{1b}[m\nAuthor: T <t@t>\nDate:   now\n\n    change {i}\n\n")).collect()
}

/// A window with `text` in it, all come.
fn open(app: &mut App, text: &str) -> u64 {
    let id = feed(app, &json!({"title": "git log --stat", "branch": "main", "repo": "proj", "text": ""})).unwrap()["id"].as_u64().unwrap();
    feed(app, &json!({"id": id, "text": text, "done": true})).unwrap();
    id
}

fn pg(app: &App) -> &Pager {
    app.pager.as_ref().unwrap()
}

fn mouse_at(app: &mut App, kind: MouseEventKind, x: u16, y: u16) {
    mouse(app, MouseEvent { kind, column: x, row: y, modifiers: KeyModifiers::NONE });
}

#[test]
fn git_colours_and_attributes_read_as_styles_and_other_escapes_go() {
    let base = Style::new().fg(Color::Rgb(1, 1, 1));
    let c = cells("\u{1b}[33mab\u{1b}[m\u{1b}[1;36mC\u{1b}[38;5;208md\u{1b}[38;2;1;2;3me\u{1b}[44mf\u{1b}[Kg\u{1b}[0mh\tx\r", base);
    let text: String = c.iter().map(|c| c.0).collect();
    assert_eq!(text, format!("abCdefgh{}x", " ".repeat(8)), "escapes gone, the tab to the next stop (16), \\r dropped");
    assert_eq!(c[0].1.fg, Some(Color::Indexed(3)));
    assert_eq!(c[2].1, base.add_modifier(Modifier::BOLD).fg(Color::Indexed(6)), "a reset, then bold cyan");
    assert_eq!(c[3].1.fg, Some(Color::Indexed(208)));
    assert_eq!(c[4].1.fg, Some(Color::Rgb(1, 2, 3)));
    assert_eq!(c[5].1.bg, Some(Color::Indexed(4)));
    assert_eq!(c[7].1, base, "0: back to the window's own");
}

#[test]
fn it_reads_ahead_only_as_far_as_the_window_needs_and_ends_when_it_closes() {
    let mut app = app();
    let r = feed(&mut app, &json!({"title": "git log", "text": ""})).unwrap();
    let id = r["id"].as_u64().unwrap();
    assert_eq!((r["open"].as_bool(), r["want"].as_bool()), (Some(true), Some(true)));
    // A chunk ending mid-line keeps its tail for the next.
    let r = feed(&mut app, &json!({"id": id, "text": "one\ntw"})).unwrap();
    assert_eq!(pg(&app).lines, ["one"]);
    assert_eq!(r["want"], true);
    feed(&mut app, &json!({"id": id, "text": "o\n"})).unwrap();
    assert_eq!(pg(&app).lines, ["one", "two"]);
    // Far enough ahead of the window: no more until it scrolls on.
    let r = feed(&mut app, &json!({"id": id, "text": "x\n".repeat(AHEAD + 100)})).unwrap();
    assert_eq!(r["want"], false);
    press(&mut app, KeyCode::Char('G'));
    assert_eq!(feed(&mut app, &json!({"id": id, "text": ""})).unwrap()["want"], true, "G: to the end, so all of it");
    // q: closed; the pager hears so and ends (git with it).
    press(&mut app, KeyCode::Char('q'));
    assert!(app.pager.is_none());
    let r = feed(&mut app, &json!({"id": id, "text": "late\n"})).unwrap();
    assert_eq!((r["open"].as_bool(), r["want"].as_bool()), (Some(false), Some(false)));
}

#[test]
fn a_window_smaller_than_the_screen_says_the_command_branch_and_repository() {
    let mut app = app();
    open(&mut app, &log(30));
    let mut t = Terminal::new(TestBackend::new(100, 40)).unwrap();
    let s = screen(&mut app, &mut t);
    let rows: Vec<&str> = s.lines().collect();
    let top = rows.iter().position(|l| l.contains('╭')).expect("its frame");
    let edge: String = rows[top].chars().filter(|c| *c != ' ').collect();
    assert!(edge.trim_matches(['╭', '╮']).chars().all(|c| c == '─'), "the top line unbroken (in pixels a title there leaves a gap): {s}");
    let head = rows[top + 1];
    assert!(top >= 3 && head.contains("git log --stat") && head.contains(&format!("{} main", crate::theme::icons().branch)) && head.contains("proj"), "the command, branch and repository inside: {s}");
    let left = rows[top].chars().position(|c| c != ' ').unwrap();
    assert!((6..=10).contains(&left), "about 85% wide, centred: {left}\n{s}");
    assert_eq!(t.backend().buffer()[(left as u16, top as u16 + 2)].fg, P.focus_border, "a blue border");
    assert!(s.contains("lines 1-") && s.contains(" of 180 "), "{s}");
}

#[test]
fn its_keys_are_lesss_with_counts_and_its_prompt_says_where_it_is() {
    let mut app = app();
    let id = feed(&mut app, &json!({"title": "git log", "text": ""})).unwrap()["id"].as_u64().unwrap();
    feed(&mut app, &json!({"id": id, "text": log(30)})).unwrap();
    let mut t = Terminal::new(TestBackend::new(80, 24)).unwrap();
    let s = screen(&mut app, &mut t);
    let h = pg(&app).height;
    assert!(s.contains(&format!("lines 1-{h} of 180+")), "not done yet: +\n{s}");
    let top = |app: &App| pg(app).top;
    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Down);
    assert_eq!(top(&app), 2);
    press(&mut app, KeyCode::Char('k'));
    assert_eq!(top(&app), 1);
    press(&mut app, KeyCode::Char(' '));
    assert_eq!(top(&app), 1 + h, "a page: the window's rows");
    press(&mut app, KeyCode::Char('g'));
    press(&mut app, KeyCode::Char('d'));
    assert_eq!(top(&app), h / 2, "half a page");
    // A count before a key: 5j, 50g (line 50), 3k.
    typed(&mut app, "5j");
    assert_eq!(top(&app), h / 2 + 5);
    typed(&mut app, "50g");
    assert_eq!(top(&app), 49);
    assert!(screen(&mut app, &mut t).contains(&format!("lines 50-{} ", 49 + h)));
    typed(&mut app, "3");
    assert!(screen(&mut app, &mut t).contains(":3"), "the count in the prompt");
    press(&mut app, KeyCode::Char('k'));
    assert_eq!(top(&app), 46);
    press(&mut app, KeyCode::Char('g'));
    // /: the next line with it, at the top, lit; n the one after; N back; ?: backwards.
    press(&mut app, KeyCode::Char('/'));
    typed(&mut app, "change 2");
    assert!(screen(&mut app, &mut t).contains("/change 2"), "what is typed, in the prompt");
    press(&mut app, KeyCode::Enter);
    let line = |app: &App| pg(app).lines[pg(app).line(pg(app).top)].clone();
    assert_eq!(line(&app), "    change 29");
    let s = screen(&mut app, &mut t);
    let b = t.backend().buffer();
    let y = s.lines().position(|l| l.contains("change 29")).unwrap() as u16;
    let x = s.lines().nth(y as usize).unwrap().chars().position(|c| c == 'c').unwrap() as u16;
    assert!(b[(x, y)].modifier.contains(Modifier::REVERSED), "the match lit");
    press(&mut app, KeyCode::Char('n'));
    assert_eq!(line(&app), "    change 28");
    press(&mut app, KeyCode::Char('N'));
    assert_eq!(line(&app), "    change 29");
    // -i: whatever the case.
    typed(&mut app, "-i");
    press(&mut app, KeyCode::Char('/'));
    typed(&mut app, "CHANGE 27");
    press(&mut app, KeyCode::Enter);
    assert_eq!(line(&app), "    change 27");
    press(&mut app, KeyCode::Char('?'));
    typed(&mut app, "zzz");
    press(&mut app, KeyCode::Enter);
    assert!(screen(&mut app, &mut t).contains("Pattern not found"));
    // Past what has come: it waits for more, then goes there.
    press(&mut app, KeyCode::Char('/'));
    typed(&mut app, "later");
    press(&mut app, KeyCode::Enter);
    assert!(screen(&mut app, &mut t).contains("searching"));
    feed(&mut app, &json!({"id": id, "text": "x\nlater on\n", "done": true})).unwrap();
    assert_eq!(line(&app), "later on");
    // G: the end, (END) in the prompt; h: the keys, any key back; q closes it.
    press(&mut app, KeyCode::Char('G'));
    let s = screen(&mut app, &mut t);
    assert!(s.contains("(END)") && s.contains("of 182 "), "{s}");
    press(&mut app, KeyCode::Char('h'));
    let s = screen(&mut app, &mut t);
    assert!(s.contains("HELP") && s.contains("&text"), "{s}");
    press(&mut app, KeyCode::Char('x'));
    assert!(!screen(&mut app, &mut t).contains("HELP"));
    press(&mut app, KeyCode::Esc);
    assert!(app.pager.is_none());
}

#[test]
fn and_keeps_only_matching_lines_and_options_fold_chop_and_number_them() {
    let mut app = app();
    let long = format!("{}END", "x".repeat(150));
    open(&mut app, &format!("{}{long}\nshort\n", log(5)));
    let mut t = Terminal::new(TestBackend::new(80, 30)).unwrap();
    // &: only the lines with it, said in the title row; & alone: all again.
    press(&mut app, KeyCode::Char('&'));
    typed(&mut app, "change");
    press(&mut app, KeyCode::Enter);
    let s = screen(&mut app, &mut t);
    assert!(s.contains("& change") && s.contains("change 4") && s.contains("change 0") && !s.contains("Author") && s.contains("of 5 "), "{s}");
    press(&mut app, KeyCode::Char('&'));
    press(&mut app, KeyCode::Enter);
    assert!(screen(&mut app, &mut t).contains("Author"));
    // A long line folds (git's less does), its end on the next row; -S chops it, → shows it.
    press(&mut app, KeyCode::Char('G'));
    let s = screen(&mut app, &mut t);
    assert!(s.contains("xEND") || s.lines().any(|l| l.trim_start_matches(['│', ' ']).starts_with("xxEND") || l.contains("END")), "folded: its end shows\n{s}");
    typed(&mut app, "-S");
    let s = screen(&mut app, &mut t);
    assert!(s.contains("Chop long lines") && !s.contains("END"), "{s}");
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Right);
    assert!(screen(&mut app, &mut t).contains("END"), "sideways to its end");
    // -N: each line's number before it (back at the left edge, where "short" shows).
    (0..3).for_each(|_| press(&mut app, KeyCode::Left));
    typed(&mut app, "-N");
    let s = screen(&mut app, &mut t);
    assert!(s.lines().any(|l| l.contains(" 32 short")), "{s}");
}

#[test]
fn a_drag_selects_and_ctrl_c_copies_and_a_click_on_a_commit_hash_copies_it() {
    let mut app = app();
    open(&mut app, &log(3));
    let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
    let s = screen(&mut app, &mut t);
    let rows: Vec<&str> = s.lines().collect();
    let y = rows.iter().position(|l| l.contains("Author")).unwrap() as u16;
    let x = rows[y as usize].chars().position(|c| c == 'A').unwrap() as u16;
    // Author: T  -> "Author" dragged over, then Ctrl+C.
    mouse_at(&mut app, MouseEventKind::Down(MouseButton::Left), x, y);
    mouse_at(&mut app, MouseEventKind::Drag(MouseButton::Left), x + 6, y);
    mouse_at(&mut app, MouseEventKind::Up(MouseButton::Left), x + 6, y);
    assert!(t.draw(|f| draw(&mut app, f)).is_ok() && t.backend().buffer()[(x + 1, y)].bg == P.selection, "drawn selected");
    key(&mut app, KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert_eq!(app.clip, "Author");
    // Across lines: joined by newlines.
    mouse_at(&mut app, MouseEventKind::Down(MouseButton::Left), x, y);
    mouse_at(&mut app, MouseEventKind::Drag(MouseButton::Left), x + 4, y + 1);
    key(&mut app, KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert_eq!(app.clip, "Author: T <t@t>\nDate");
    // A click on a commit hash: the whole hash.
    let cy = rows.iter().position(|l| l.contains("commit 0000")).unwrap() as u16;
    let cx = rows[cy as usize].find("commit").map(|b| rows[cy as usize][..b].chars().count()).unwrap() as u16 + 12;
    mouse_at(&mut app, MouseEventKind::Down(MouseButton::Left), cx, cy);
    mouse_at(&mut app, MouseEventKind::Up(MouseButton::Left), cx, cy);
    assert_eq!(app.clip, format!("{:040x}", 2));
    assert!(screen(&mut app, &mut t).contains("copied 000000000000"));
}

#[test]
fn a_terminals_shell_pages_the_git_commands_turned_on_here_after_any_configuration_it_had() {
    let env = git_env(None, std::path::Path::new("/opt/it's/termcode (deleted)"), &["log", "diff"]);
    assert_eq!(env[0], ("GIT_CONFIG_COUNT".to_string(), "2".to_string()));
    assert_eq!((env[1].0.as_str(), env[1].1.as_str()), ("GIT_CONFIG_KEY_0", "pager.log"));
    assert_eq!(env[2].1, r"'/opt/it'\''s/termcode' pager --command log", "quoted, the old binary's mark gone");
    assert_eq!((env[3].1.as_str(), env[4].1.as_str()), ("pager.diff", r"'/opt/it'\''s/termcode' pager --command diff"));
    let env = git_env(Some("2"), std::path::Path::new("/t"), &["log"]);
    assert_eq!((env[0].1.as_str(), env[1].0.as_str()), ("3", "GIT_CONFIG_KEY_2"), "after the two already set");
    assert!(git_env(None, std::path::Path::new("/t"), &[]).is_empty(), "all off: git as in any terminal");
    // commit and rebase: git's editors, not a pager (git/edit.rs).
    let env = git_env(None, std::path::Path::new("/t"), &["log", "commit", "rebase"]);
    assert_eq!((env[3].1.as_str(), env[4].1.as_str()), ("core.editor", "'/t' git-editor --command commit"));
    assert_eq!((env[5].1.as_str(), env[6].1.as_str()), ("sequence.editor", "'/t' git-editor --command rebase"));
    // From the settings: Git off, or one command off.
    let mut s = crate::settings::Settings::default();
    assert_eq!(s.git_assisted_commands(), crate::settings::GIT_ASSIST, "all on at first");
    assert!(s.git_assisted("commit") && s.git_assisted("rebase"), "git's editors on at first too");
    s.assist_git_off = vec!["blame".into()];
    assert!(s.git_assisted("log") && !s.git_assisted("blame") && !s.git_assisted("push"));
    s.assist_git = false;
    assert!(s.git_assisted_commands().is_empty());
}

#[test]
fn the_users_own_pager_setting_for_a_command_wins_over_termcodes() {
    assert_eq!((choice("false"), choice("Off"), choice("0")), (PagerChoice::AsIs, PagerChoice::AsIs, PagerChoice::AsIs), "no paging");
    assert_eq!((choice("true"), choice("1")), (PagerChoice::Window, PagerChoice::Window), "the usual pager: the window");
    assert_eq!(choice("delta --side-by-side"), PagerChoice::Run("delta --side-by-side".into()), "their program");
    assert_eq!(choice("'/t/termcode' pager --command log"), PagerChoice::Window, "termcode's own, never run again");
    // Read from git, with termcode's own entries (the last ones) left out.
    let dir = std::env::temp_dir().join(format!("termcode-ownpager-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let git = |a: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(&dir).args(a).status().unwrap().success());
    git(&["init", "-q"]);
    git(&["config", "pager.branch", "false"]);
    let env = |k: &str| match k {
        "GIT_CONFIG_COUNT" => Some("1".to_string()),
        "GIT_CONFIG_VALUE_0" => Some("'/t/termcode' pager --command branch".to_string()),
        _ => None,
    };
    let own = |c: &str| own_git(&["config", "--get", &format!("pager.{c}")], &env, Some(&dir));
    assert_eq!((own("branch"), own("log")), (Some("false".to_string()), None), "theirs, or none set");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_command_turned_off_since_its_terminal_started_pages_as_git_would() {
    let mut app = app();
    app.settings.assist_git_off = vec!["diff".into()];
    let r = feed(&mut app, &json!({"title": "git diff", "command": "diff", "text": ""})).unwrap();
    assert_eq!((r["open"].as_bool(), r["off"].as_bool()), (Some(false), Some(true)));
    assert!(app.pager.is_none(), "no window");
    let r = feed(&mut app, &json!({"title": "git log", "command": "log", "text": ""})).unwrap();
    assert_eq!(r["open"], true);
    app.settings.assist_git = false;
    app.pager = None;
    assert_eq!(feed(&mut app, &json!({"command": "log", "text": ""})).unwrap()["open"], false, "Git off: none");
}

#[test]
fn a_headless_termcode_leaves_git_to_its_own_pager() {
    let mut app = app();
    let r = feed_as(&mut app, &json!({"title": "git log", "command": "log", "text": ""}), true).unwrap();
    assert_eq!(r, json!({"open": false, "want": false, "off": true}), "no one to see the window");
    assert!(app.pager.is_none(), "no window");
    assert_eq!(feed_as(&mut app, &json!({"title": "git log", "text": ""}), true).unwrap()["off"], true, "with no command too");
}

#[test]
fn a_first_feed_its_pager_gave_up_on_opens_no_window() {
    let mut app = app();
    let mut p = json!({"title": "git log", "command": "log", "text": ""});
    crate::api::stamp(&mut p); // as `run` sends it
    let mut gave_up = p.clone();
    gave_up["sent"] = json!(crate::api::mono_ms().saturating_sub(crate::api::ANSWER_WAIT.as_millis() as u64));
    assert_eq!(feed(&mut app, &gave_up).unwrap(), json!({"open": false, "want": false, "late": true}));
    assert!(app.pager.is_none(), "no window that nobody feeds");
    assert_eq!(feed(&mut app, &p).unwrap()["open"], true, "in time: the window");
}

#[test]
fn only_programs_from_its_own_terminals_may_open_the_window() {
    assert!(crate::api::descends(std::process::id() as i32), "this termcode itself");
    assert!(!crate::api::descends(1), "init is no child of it");
    let mut app = app();
    let req = json!({"jsonrpc": "2.0", "id": 1, "method": "pager.feed", "params": {"text": "x\n"}});
    let outsider = Client { key: (1, 0), label: "pid 1".into(), ..Client::default() };
    let Reply::Now(v) = crate::api::respond(&mut app, &req, &outsider, true) else { panic!("answered at once") };
    assert!(v["error"]["message"].as_str().unwrap().contains("only from this termcode's terminals"));
    assert!(app.pager.is_none());
}

#[test]
fn the_search_prompt_moves_its_caret_and_shows_it() {
    let mut app = app();
    open(&mut app, &log(3));
    press(&mut app, KeyCode::Char('/'));
    typed(&mut app, "ab");
    press(&mut app, KeyCode::Left);
    typed(&mut app, "x");
    press(&mut app, KeyCode::Home);
    typed(&mut app, "y");
    press(&mut app, KeyCode::End);
    key(&mut app, KeyEvent::new(KeyCode::Left, KeyModifiers::CONTROL));
    typed(&mut app, "z");
    assert_eq!(pg(&app).input.as_ref().map(|i| i.1.as_str()), Some("zyaxb"));
    let mut t = Terminal::new(TestBackend::new(100, 30)).unwrap();
    t.draw(|f| crate::ui::draw(&mut app, f)).unwrap();
    let b = t.backend().buffer();
    let at = b.area.positions().find(|p| b[*p].symbol() == "/" && b[(p.x + 1, p.y)].symbol() == "z").expect("the prompt");
    assert_eq!(t.get_cursor_position().unwrap(), Position::new(at.x + 2, at.y), "the cursor after the z");
}
