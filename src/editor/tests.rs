use super::*;

/// A frame that draws a view one line short of exact, then finishes that line in a
/// later call (the minimap's), must still ask for one more frame: else the view stays
/// drawn with that line's speculative colours.
#[test]
fn a_view_drawn_before_its_last_line_was_exact_asks_for_one_more_frame() {
    let mut lines = vec!["/* a comment opened far above".to_string()];
    lines.extend((1..40).map(|i| format!("int v{i} = {i};")));
    lines.push("*/".into());
    let mut b = Buffer::from_lines("a.c", lines, "test");
    let (scroll, end) = (20, 30);
    b.highlight_upto(end - 2); // outside a frame: unbudgeted, two lines short of the view's end
    set_frame_budget(Some(Duration::ZERO)); // one line per call
    {
        let _frame = FrameBudget::start();
        b.highlight_view(scroll, end); // the text: line 28 exact, line 29 drawn speculative
        assert_eq!(b.hl.as_ref().unwrap().segs.len(), end - 1);
        b.highlight_upto(end); // the minimap, after the text: finishes line 29
    }
    set_frame_budget(Some(FRAME_BUDGET));
    assert!(b.hl_pending(), "line 29 was drawn speculative: one more frame");
    {
        let _frame = FrameBudget::start();
        b.highlight_view(scroll, end);
    }
    assert!(!b.hl_pending(), "drawn exact: settled");
}

#[test]
fn backup_round_trip_restores_unsaved_text() {
    let d = tmpdir("bak");
    let p = d.join("f.txt");
    fs::write(&p, "one\r\ntwo\r\n").unwrap();
    let bak = d.join("backup");
    let mut b = Buffer::open(&p);
    let mut v = View::default();
    b.insert(&mut v, "zero ");
    write_backup(&bak, "s1", "w1:p1-7", &b).unwrap();
    let file = backup_file(&bak, "s1", "w1:p1-7", &p);
    assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(fs::metadata(&bak).unwrap().permissions().mode() & 0o777, 0o700);
    assert_ne!(file, backup_file(&bak, "s1", "w1:p2-8", &p), "another panel writes its own");
    assert_ne!(file, backup_file(&bak, "s2", "w1:p1-7", &p), "and so does another session");
    assert!(read_backup(&file, &d.join("other.txt")).is_none(), "a record for another file");
    // A fresh session: the file on disk is unchanged, the backup holds the edit.
    let mut b2 = Buffer::open(&p);
    let rec = read_backup(&file, &p).unwrap();
    assert!(!Buffer::backup_is_stale(&rec, &p));
    let mut v2 = View::default();
    assert!(b2.restore_backup(&mut v2, &rec));
    assert!(b2.dirty());
    assert_eq!(b2.text(), "zero one\r\ntwo\r\n");
    b2.undo(&mut v2);
    assert_eq!(b2.text(), "one\r\ntwo\r\n");
    std::thread::sleep(std::time::Duration::from_millis(20));
    fs::write(&p, "changed\n").unwrap();
    assert!(Buffer::backup_is_stale(&rec, &p));
    remove_backup(&bak, "s1", "w1:p1-7", &p);
    assert!(read_backup(&file, &p).is_none());
    fs::remove_dir_all(&d).unwrap();
}

/// A running panel's backup is its own; any other (dead pid, none: an older
/// format) is offered, newest first.
#[test]
fn only_backups_no_running_panel_owns_are_offered() {
    let d = tmpdir("orphan");
    let bak = d.join("backup");
    fs::create_dir_all(&bak).unwrap();
    let rec = |pid: Option<u32>, taken: u64| serde_json::json!({ "path": "/r/f.c", "text": "t", "pid": pid, "taken": taken });
    let me = std::process::id();
    for (name, r) in [("live", rec(Some(me), 30)), ("dead", rec(Some(u32::MAX), 10)), ("old", rec(None, 20))] {
        fs::write(bak.join(format!("{name}.json")), r.to_string()).unwrap();
    }
    fs::write(bak.join("x.tmp"), "{}").unwrap();
    let comm = crate::api::proc_stat(std::process::id() as i32).unwrap().0;
    let names = |live: &[&str]| -> Vec<String> {
        orphan_backups(&bak, live).iter().map(|(p, _)| p.file_stem().unwrap().to_string_lossy().into_owned()).collect()
    };
    assert_eq!(names(&[comm.trim_end()]), ["old", "dead"], "our own pid is a running panel");
    assert_eq!(names(&["termcode"]), ["live", "old", "dead"], "a pid under another name is no panel");
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn backup_taken_after_an_external_write_is_stale_and_save_refuses_once() {
    let d = tmpdir("bakstale");
    let p = d.join("f.txt");
    fs::write(&p, "base\n").unwrap();
    let bak = d.join("backup");
    let mut b = Buffer::open(&p);
    let mut v = View::default();
    b.insert(&mut v, "mine ");
    std::thread::sleep(std::time::Duration::from_millis(20));
    fs::write(&p, "agent\n").unwrap(); // an agent writes before the backup timer fires
    write_backup(&bak, "s", "i", &b).unwrap();
    let rec = read_backup(&backup_file(&bak, "s", "i", &p), &p).unwrap();
    assert!(Buffer::backup_is_stale(&rec, &p), "the backup is based on the old version");
    let mut b2 = Buffer::open(&p);
    let mut v2 = View::default();
    assert!(b2.restore_backup(&mut v2, &rec));
    assert!(b2.save().is_err(), "first save refuses: the disk has the agent's edit");
    assert_eq!(fs::read_to_string(&p).unwrap(), "agent\n");
    b2.save().unwrap();
    assert_eq!(fs::read_to_string(&p).unwrap(), "mine base\n");
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn backup_without_base_mtime_is_stale_and_save_refuses_once() {
    let d = tmpdir("nobase");
    let p = d.join("f.txt");
    fs::write(&p, "disk\n").unwrap();
    let rec = serde_json::json!({ "path": p, "text": "mine", "crlf": false, "final_newline": true });
    assert!(Buffer::backup_is_stale(&rec, &p));
    let mut b = Buffer::open(&p);
    let mut v = View::default();
    assert!(b.restore_backup(&mut v, &rec));
    assert!(b.save().is_err(), "nothing proves the disk is the base: refuse once");
    assert_eq!(fs::read_to_string(&p).unwrap(), "disk\n");
    b.save().unwrap();
    assert_eq!(fs::read_to_string(&p).unwrap(), "mine\n");
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn hardlinked_file_is_saved_in_place() {
    let d = tmpdir("link");
    let (a, b) = (d.join("a"), d.join("b"));
    fs::write(&a, "x\n").unwrap();
    fs::hard_link(&a, &b).unwrap();
    let mut buf = Buffer::open(&a);
    let mut v = View::default();
    buf.insert(&mut v, "y");
    buf.save().unwrap();
    assert_eq!(fs::read_to_string(&b).unwrap(), "yx\n", "the other link sees the save");
    assert_eq!(fs::metadata(&a).unwrap().nlink(), 2);
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn undo_breaks_at_word_boundary() {
    let mut b = buf("");
    let mut v = View::default();
    for c in "ab cd".chars() {
        b.insert(&mut v, &c.to_string());
    }
    b.undo(&mut v);
    assert_eq!(b.text(), "ab");
}

#[test]
fn regex_find_reports_every_match_on_every_line() {
    let re = find_regex(r"foo\d+", true, false).unwrap();
    let hits = find_re([(0, "foo1 bar"), (1, "x foo22 foo3")], &re);
    assert_eq!(hits, vec![(Pos::new(0, 0), Pos::new(0, 4)), (Pos::new(1, 2), Pos::new(1, 7)), (Pos::new(1, 8), Pos::new(1, 12))]);
}

#[test]
fn regex_find_follows_the_case_and_word_toggles() {
    let line = [(0, "Foo foo food")];
    assert_eq!(find_re(line, &find_regex("foo", true, false).unwrap()).len(), 2, "exact case: foo, food");
    assert_eq!(find_re(line, &find_regex("foo", false, false).unwrap()).len(), 3, "any case");
    assert_eq!(find_re(line, &find_regex("foo", false, true).unwrap()).len(), 2, "whole words: Foo, foo");
    assert_eq!(find_re([(0, "abc")], &find_regex("a|b", true, true).unwrap()).len(), 0, "the word test covers the whole alternation");
}

#[test]
fn regex_find_skips_empty_matches_and_rejects_bad_patterns() {
    assert_eq!(find_re([(0, "aaé")], &find_regex("x*", true, false).unwrap()), vec![], "x* matches nothing visible");
    assert!(find_regex("(", true, false).is_err());
}

#[test]
fn a_regex_replacement_expands_groups_in_their_line() {
    let re = find_regex(r"(\w+)=(\d+)", true, false).unwrap();
    assert_eq!(expand(&re, "a=1 bc=22", 4, "$2:$1"), "22:bc", "the match at that column");
    assert_eq!(expand(&re, "a=1", 0, "$$"), "$");
}

fn at(text: &str, line: usize, col: usize) -> (Buffer, View) {
    let mut b = buf(text);
    let mut v = View::default();
    b.clamp_view(&mut v);
    b.move_to(&mut v, Pos::new(line, col), false);
    (b, v)
}

#[test]
fn line_comments_toggle_at_the_least_indent_and_keep_the_cursor_on_its_text() {
    let (mut b, mut v) = at("    x();\n\n        y();\n", 0, 6);
    v.anchor = Some(Pos::new(2, 12));
    b.toggle_comment(&mut v, ("//", ""));
    assert_eq!(b.lines[..3], ["    // x();", "", "    //     y();"]);
    assert_eq!((v.cursor, v.anchor), (Pos::new(0, 9), Some(Pos::new(2, 15))));
    b.toggle_comment(&mut v, ("//", ""));
    assert_eq!(b.lines[..3], ["    x();", "", "        y();"]);
    assert_eq!((v.cursor, v.anchor), (Pos::new(0, 6), Some(Pos::new(2, 12))));
    b.undo(&mut v);
    assert_eq!(b.lines[0], "    // x();", "each toggle is one undo step");
    let (mut b, mut v) = at("a\n", 0, 0);
    b.toggle_comment(&mut v, ("<!--", "-->"));
    assert_eq!(b.lines[0], "<!-- a -->");
    b.toggle_comment(&mut v, ("<!--", "-->"));
    assert_eq!(b.lines[0], "a");
    assert_eq!(comment_marks("Rust", "x.rs"), Some(("//", "")));
    assert_eq!(comment_marks("Plain Text", "drivers/Kconfig"), Some(("#", "")));
    assert_eq!(comment_marks("Plain Text", "notes.txt"), None);
}

#[test]
fn wrapping_breaks_after_blanks_and_never_splits_a_wide_character() {
    assert_eq!(wrap_starts("aaa bbb ccc", 5), [0, 4, 8]);
    assert_eq!(wrap_starts("abcdefghij", 4), [0, 4, 8]);
    assert_eq!(wrap_starts("ab中文", 3), [0, 2, 4]);
    assert_eq!(wrap_starts("", 3), [0]);
    assert_eq!([wrap_row(&[0, 4, 8], 3), wrap_row(&[0, 4, 8], 4), wrap_row(&[0, 4, 8], 11)], [0, 1, 2]);
    // Up/Down by screen rows, the column kept within the row.
    let (mut b, mut v) = at("aaaa bbbb cccc\nxy\n", 0, 1);
    b.vertical_wrapped(&mut v, 1, false, 5);
    assert_eq!(v.cursor, Pos::new(0, 6));
    b.vertical_wrapped(&mut v, 1, false, 5);
    assert_eq!(v.cursor, Pos::new(0, 11));
    b.vertical_wrapped(&mut v, 1, false, 5);
    assert_eq!(v.cursor, Pos::new(1, 1));
    b.vertical_wrapped(&mut v, -2, false, 5);
    assert_eq!(v.cursor, Pos::new(0, 6));
    b.vertical_wrapped(&mut v, -5, false, 5);
    assert_eq!(v.cursor, Pos::new(0, 0), "past the top: the line's start");
}

#[test]
fn a_line_moves_down_and_up_with_the_cursor() {
    let (mut b, mut v) = at("a\nb\nc", 0, 1);
    b.move_lines(&mut v, true);
    assert_eq!((b.lines.clone(), v.cursor), (vec!["b".to_string(), "a".into(), "c".into()], Pos::new(1, 1)));
    b.move_lines(&mut v, true);
    assert_eq!(b.lines, ["b", "c", "a"], "onto the last line");
    b.move_lines(&mut v, false);
    assert_eq!((b.lines.clone(), v.cursor.line), (vec!["b".to_string(), "a".into(), "c".into()], 1));
}

#[test]
fn a_line_at_the_edge_stays_and_leaves_no_undo_step() {
    let (mut b, mut v) = at("a\nb", 0, 0);
    b.move_lines(&mut v, false);
    assert_eq!(b.lines, ["a", "b"]);
    assert!(!b.undo(&mut v), "nothing happened");
    let (mut b, mut v) = at("a\nb", 1, 0);
    b.move_lines(&mut v, true);
    assert_eq!(b.lines, ["a", "b"]);
}

#[test]
fn moving_takes_every_selected_line_and_keeps_the_selection() {
    let (mut b, mut v) = at("a\nb\nc\nd", 0, 0);
    b.move_to(&mut v, Pos::new(1, 1), true);
    b.move_lines(&mut v, true);
    assert_eq!(b.lines, ["c", "a", "b", "d"]);
    assert_eq!((v.anchor, v.cursor), (Some(Pos::new(1, 0)), Pos::new(2, 1)));
    assert!(b.undo(&mut v));
    assert_eq!(b.lines, ["a", "b", "c", "d"], "one undo step");
}

#[test]
fn a_selection_ending_at_column_zero_leaves_that_line_out() {
    let (mut b, mut v) = at("a\nb\nc", 0, 0);
    b.move_to(&mut v, Pos::new(1, 0), true);
    b.move_lines(&mut v, true);
    assert_eq!(b.lines, ["b", "a", "c"]);
}

#[test]
fn duplicating_copies_below_and_follows_the_copy() {
    let (mut b, mut v) = at("a\nb", 0, 1);
    b.duplicate_lines(&mut v);
    assert_eq!((b.lines.clone(), v.cursor), (vec!["a".to_string(), "a".into(), "b".into()], Pos::new(1, 1)));
    let (mut b, mut v) = at("a", 0, 0);
    b.duplicate_lines(&mut v);
    assert_eq!(b.lines, ["a", "a"], "the last line too");
    let (mut b, mut v) = at("a\nb\nc", 0, 0);
    b.move_to(&mut v, Pos::new(1, 1), true);
    b.duplicate_lines(&mut v);
    assert_eq!(b.lines, ["a", "b", "a", "b", "c"]);
    assert_eq!((v.anchor, v.cursor), (Some(Pos::new(2, 0)), Pos::new(3, 1)));
    assert!(b.undo(&mut v));
    assert_eq!(b.lines, ["a", "b", "c"], "one undo step");
}

#[test]
fn the_cursor_finds_the_partner_of_the_bracket_beside_it() {
    let b = buf("f(a, (b))[c]");
    assert_eq!(b.bracket_pair(Pos::new(0, 1)), Some((Pos::new(0, 1), Pos::new(0, 8))), "in front of it");
    assert_eq!(b.bracket_pair(Pos::new(0, 2)), Some((Pos::new(0, 1), Pos::new(0, 8))), "just after it");
    assert_eq!(b.bracket_pair(Pos::new(0, 9)), Some((Pos::new(0, 8), Pos::new(0, 1))), "from the closer, the inner pair skipped");
    assert_eq!(b.bracket_pair(Pos::new(0, 3)), None, "no bracket beside it");
}

#[test]
fn a_bracket_pair_can_span_lines_and_may_have_no_partner() {
    let b = buf("if (x) {\n  y;\n}");
    assert_eq!(b.bracket_pair(Pos::new(0, 7)), Some((Pos::new(0, 7), Pos::new(2, 0))));
    assert_eq!(b.bracket_pair(Pos::new(2, 0)), Some((Pos::new(2, 0), Pos::new(0, 7))));
    assert_eq!(buf("(oops").bracket_pair(Pos::new(0, 0)), None);
    assert_eq!(buf("oops)").bracket_pair(Pos::new(0, 4)), None);
}

#[test]
fn bracket_search_ignores_other_kinds_and_text_after_multibyte_characters() {
    let b = buf("中[(中]");
    assert_eq!(b.bracket_pair(Pos::new(0, 3)), Some((Pos::new(0, 3), Pos::new(0, 8))), "a [ does not count ( as nesting");
}

#[test]
fn the_cursor_word_is_the_one_it_is_in_or_just_after() {
    assert_eq!(cursor_word("foo bar", 1), Some("foo"), "inside");
    assert_eq!(cursor_word("foo bar", 0), Some("foo"), "at its start");
    assert_eq!(cursor_word("foo bar", 3), Some("foo"), "just after it");
    assert_eq!(cursor_word("foo bar", 4), Some("bar"), "at the next word's start");
    assert_eq!(cursor_word("a  b", 2), None, "between spaces");
    assert_eq!(cursor_word("(+)", 1), None, "punctuation is no word");
    assert_eq!(cursor_word("中文 x", 3), Some("中文"), "after a multibyte word");
    assert_eq!(cursor_word("", 0), None);
}

#[test]
fn whitespace_modes_choose_which_blanks_show() {
    let marks = |line, mode, sel| whitespace_marks(line, mode, sel);
    let line = "  a b\tc  ";
    let spaces = |v: &[usize]| v.iter().map(|&i| (i, false)).collect::<Vec<_>>();
    assert_eq!(marks(line, Whitespace::None, None), vec![]);
    let mut all = spaces(&[0, 1, 3]);
    all.push((5, true));
    all.extend(spaces(&[7, 8]));
    assert_eq!(marks(line, Whitespace::All, None), all);
    let mut boundary = spaces(&[0, 1]);
    boundary.push((5, true));
    boundary.extend(spaces(&[7, 8]));
    assert_eq!(marks(line, Whitespace::Boundary, None), boundary, "a single space between words stays bare");
    assert_eq!(marks(line, Whitespace::Trailing, None), spaces(&[7, 8]));
    assert_eq!(marks(line, Whitespace::Selection, Some((1, 4))), spaces(&[1, 3]));
    assert_eq!(marks(line, Whitespace::Selection, None), vec![]);
    assert_eq!(marks("   ", Whitespace::Trailing, None), spaces(&[0, 1, 2]), "a blank line is all trailing");
}

fn multi(text: &str, at: &[(usize, usize)]) -> (Buffer, View) {
    let b = buf(text);
    let mut v = View::default();
    b.clamp_view(&mut v);
    v.cursor = Pos::new(at[0].0, at[0].1);
    v.extra = at[1..].iter().map(|&(l, c)| Pos::new(l, c)).collect();
    (b, v)
}

#[test]
fn a_new_cursor_lands_on_the_next_line_at_the_same_column() {
    let (mut b, mut v) = multi("abcd\nef\nghij", &[(0, 3)]);
    b.add_cursor(&mut v, true);
    assert_eq!((v.cursor, v.extra.clone()), (Pos::new(1, 2), vec![Pos::new(0, 3)]), "a short line ends the column");
    b.add_cursor(&mut v, true);
    assert_eq!(v.cursor, Pos::new(2, 3), "the column is remembered");
    assert_eq!(v.extra.len(), 2);
    b.add_cursor(&mut v, true);
    assert_eq!(v.extra.len(), 2, "no line below: nothing added");
    let (mut b, mut v) = multi("a\nb", &[(1, 0)]);
    b.add_cursor(&mut v, false);
    assert_eq!((v.cursor, v.extra.clone()), (Pos::new(0, 0), vec![Pos::new(1, 0)]), "upward");
}

#[test]
fn adding_a_cursor_drops_the_selection() {
    let (mut b, mut v) = multi("ab\ncd", &[(0, 0)]);
    b.move_to(&mut v, Pos::new(0, 2), true);
    b.add_cursor(&mut v, true);
    assert_eq!(v.anchor, None);
}

#[test]
fn typing_goes_to_every_cursor_as_one_undo_step() {
    let (mut b, mut v) = multi("ab\ncd", &[(1, 1), (0, 1)]);
    for c in "XY".chars() {
        b.at_cursors(&mut v, Kind::Type, |b, v| b.type_char(v, c, true, true));
    }
    assert_eq!(b.lines, ["aXYb", "cXYd"]);
    assert_eq!((v.cursor, v.extra.clone()), (Pos::new(1, 3), vec![Pos::new(0, 3)]));
    assert!(b.undo(&mut v));
    assert_eq!(b.lines, ["ab", "cd"]);
    assert_eq!(v.extra, [], "undo leaves one cursor");
}

#[test]
fn cursors_keep_their_places_when_an_edit_moves_text() {
    let (mut b, mut v) = multi("ab\ncd", &[(0, 1), (1, 1)]);
    b.at_cursors(&mut v, Kind::Other, |b, v| b.newline(v));
    assert_eq!(b.lines, ["a", "b", "c", "d"], "Enter adds a line above the later cursor");
    assert_eq!((v.cursor, v.extra.clone()), (Pos::new(1, 0), vec![Pos::new(3, 0)]));
    let (mut b, mut v) = multi("ab\ncd", &[(0, 2), (1, 2)]);
    b.at_cursors(&mut v, Kind::Erase, |b, v| b.backspace(v));
    assert_eq!((b.lines.clone(), v.cursor, v.extra.clone()), (vec!["a".to_string(), "c".into()], Pos::new(0, 1), vec![Pos::new(1, 1)]));
    let (mut b, mut v) = multi("a b", &[(0, 0), (0, 2)]);
    b.at_cursors(&mut v, Kind::Type, |b, v| b.type_char(v, 'X', false, false));
    assert_eq!(b.lines, ["Xa Xb"], "two cursors on one line");
    assert_eq!((v.cursor, v.extra.clone()), (Pos::new(0, 1), vec![Pos::new(0, 4)]));
    let (mut b, mut v) = multi("ab\ncd", &[(1, 2), (0, 2)]);
    b.at_cursors(&mut v, Kind::Other, |b, v| b.insert(v, "x\ny"));
    assert_eq!(b.lines, ["abx", "y", "cdx", "y"], "a paste of several lines");
    assert_eq!((v.cursor, v.extra.clone()), (Pos::new(3, 1), vec![Pos::new(1, 1)]));
}

#[test]
fn auto_closing_works_at_every_cursor() {
    let (mut b, mut v) = multi("\n\n", &[(0, 0), (1, 0)]);
    b.at_cursors(&mut v, Kind::Type, |b, v| b.type_char(v, '(', true, true));
    assert_eq!(b.lines, ["()", "()"]);
    assert_eq!((v.cursor, v.extra.clone()), (Pos::new(0, 1), vec![Pos::new(1, 1)]));
}

#[test]
fn arrows_move_every_cursor_and_cursors_that_meet_merge() {
    let (mut b, mut v) = multi("ab\ncd", &[(0, 1), (1, 1)]);
    b.move_cursors(&mut v, |b, v| b.left(v, false, false));
    assert_eq!((v.cursor, v.extra.clone()), (Pos::new(0, 0), vec![Pos::new(1, 0)]));
    let (mut b, mut v) = multi("ab", &[(0, 0), (0, 1)]);
    b.move_cursors(&mut v, |b, v| b.left(v, false, false));
    assert_eq!((v.cursor, v.extra.clone()), (Pos::new(0, 0), vec![]), "they became one");
}

#[test]
fn jumping_somewhere_ends_multi_cursor_mode() {
    let (mut b, mut v) = multi("ab\ncd", &[(0, 1), (1, 1)]);
    b.move_to(&mut v, Pos::new(0, 0), false);
    assert_eq!(v.extra, []);
}

fn typed(start: &str, col: usize, keys: &str) -> (Vec<String>, usize) {
    let mut b = buf(start);
    let mut v = View::default();
    b.clamp_view(&mut v);
    b.move_to(&mut v, Pos::new(0, col), false);
    for c in keys.chars() {
        b.type_char(&mut v, c, true, true);
    }
    (b.lines.clone(), v.cursor.col)
}

#[test]
fn typing_an_opener_closes_it_where_nothing_follows() {
    assert_eq!(typed("", 0, "("), (vec!["()".to_string()], 1));
    assert_eq!(typed(")", 0, "["), (vec!["[])".to_string()], 1), "before a closer");
    assert_eq!(typed("x", 0, "("), (vec!["(x".to_string()], 1), "not in front of a word");
    assert_eq!(typed("", 0, "(("), (vec!["(())".to_string()], 2), "nested");
}

#[test]
fn typing_the_closer_steps_over_it() {
    assert_eq!(typed("", 0, "()"), (vec!["()".to_string()], 2));
    assert_eq!(typed("", 0, "\"\""), (vec!["\"\"".to_string()], 2));
}

#[test]
fn quotes_stay_single_after_a_word_or_a_backslash() {
    assert_eq!(typed("", 0, "'"), (vec!["''".to_string()], 1));
    assert_eq!(typed("a", 1, "'"), (vec!["a'".to_string()], 2), "an apostrophe");
    assert_eq!(typed("\\", 1, "\""), (vec!["\\\"".to_string()], 2), "an escape");
}

#[test]
fn typing_an_opener_wraps_a_selection() {
    let mut b = buf("ab cd");
    let mut v = View::default();
    b.clamp_view(&mut v);
    b.move_to(&mut v, Pos::new(0, 2), true);
    b.type_char(&mut v, '(', true, true);
    assert_eq!(b.lines, ["(ab) cd"]);
    assert_eq!(b.selected_text(&v).as_deref(), Some("ab"), "the text stays selected");
    assert!(b.undo(&mut v));
    assert_eq!(b.lines, ["ab cd"], "one undo step");
}

#[test]
fn backspace_in_an_empty_pair_removes_both_halves() {
    let mut b = buf("()");
    let mut v = View::default();
    b.clamp_view(&mut v);
    b.move_to(&mut v, Pos::new(0, 1), false);
    b.backspace_pair(&mut v, true, true);
    assert_eq!((b.lines.clone(), v.cursor.col), (vec![String::new()], 0));
    let mut b = buf("(x)");
    b.move_to(&mut v, Pos::new(0, 2), false);
    b.backspace_pair(&mut v, true, true);
    assert_eq!(b.lines, ["()"], "only an empty pair");
}

#[test]
fn a_closed_pair_is_one_undo_step() {
    let mut b = buf("");
    let mut v = View::default();
    b.clamp_view(&mut v);
    b.type_char(&mut v, '(', true, true);
    assert!(b.undo(&mut v));
    assert_eq!(b.lines, [""]);
}

#[test]
fn auto_closing_can_be_turned_off_per_kind() {
    let mut b = buf("");
    let mut v = View::default();
    b.clamp_view(&mut v);
    b.type_char(&mut v, '(', false, true);
    assert_eq!(b.lines, ["("], "brackets off");
    b.type_char(&mut v, '"', false, true);
    assert_eq!(b.lines, ["(\"\""], "quotes still on");
    let mut b = buf("()");
    b.clamp_view(&mut v);
    b.move_to(&mut v, Pos::new(0, 1), false);
    b.backspace_pair(&mut v, false, true);
    assert_eq!(b.lines, [")"], "off: a plain Backspace");
}

#[test]
fn a_save_tidies_only_the_lines_that_were_edited() {
    let d = tmpdir("tidy-edited");
    let p = d.join("a.c");
    fs::write(&p, "old  \nkeep\n").unwrap();
    let mut b = Buffer::open(&p);
    let mut v = View::default();
    b.move_to(&mut v, Pos::new(1, 4), false);
    b.insert(&mut v, "  ");
    b.tidy(&mut v, true, true);
    assert_eq!(b.lines, ["old  ", "keep"], "an untouched line keeps its spaces");
    assert_eq!(v.cursor, Pos::new(1, 4), "pulled back to the new end of the line");
    assert!(b.undo(&mut v));
    assert_eq!(b.lines, ["old  ", "keep  "], "one undo step brings them back");
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_new_file_is_tidied_on_every_line() {
    let d = tmpdir("tidy-new");
    let mut b = Buffer::empty(Some(d.join("new.c")));
    let mut v = View::default();
    b.insert(&mut v, "a  \n\tb\t");
    b.tidy(&mut v, true, true);
    assert_eq!(b.lines, ["a", "\tb"], "only trailing whitespace goes");
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_save_ends_the_file_with_a_newline() {
    let d = tmpdir("tidy-eof");
    let p = d.join("a.c");
    fs::write(&p, "x").unwrap();
    let mut b = Buffer::open(&p);
    let mut v = View::default();
    b.tidy(&mut v, true, false);
    assert!(!b.final_newline, "off when the setting is off");
    b.tidy(&mut v, true, true);
    assert!(b.final_newline);
    let empty = d.join("empty.c");
    fs::write(&empty, "").unwrap();
    let mut e = Buffer::open(&empty);
    e.tidy(&mut v, true, true);
    assert!(!e.final_newline, "an empty file stays empty");
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn markdown_and_patches_keep_their_trailing_spaces() {
    let d = tmpdir("tidy-exempt");
    for name in ["a.md", "a.patch", "a.diff"] {
        fs::write(d.join(name), "").unwrap();
        let mut b = Buffer::open(&d.join(name));
        let mut v = View::default();
        b.insert(&mut v, "x  ");
        b.tidy(&mut v, true, true);
        assert_eq!(b.lines, ["x  "], "{name}");
    }
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn trimming_can_be_turned_off() {
    let d = tmpdir("tidy-off");
    fs::write(d.join("a.c"), "").unwrap();
    let mut b = Buffer::open(&d.join("a.c"));
    let mut v = View::default();
    b.insert(&mut v, "x  ");
    b.tidy(&mut v, false, true);
    assert_eq!(b.lines, ["x  "]);
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn folding_nested_blocks_blanks_tabs_and_edits() {
    let mut b = buf("def outer():\n\tif ready:\n\t\twork()\n\n\tfinish()\nnext()");
    let mut v = View::default();
    b.clamp_view(&mut v);
    assert_eq!(v.fold_ends, vec![Some(4), Some(3), None, None, None, None]);
    v.collapsed.extend([0, 1]);
    v.rebuild_folds();
    assert_eq!(v.visible, vec![0, 5]);
    v.collapsed.remove(&0);
    v.rebuild_folds();
    assert_eq!(v.visible, vec![0, 1, 4, 5]);
    b.move_to(&mut v, Pos::new(2, 0), false);
    assert!(v.collapsed.is_empty(), "jumping to a hidden result reveals it");
    v.collapsed.insert(0);
    v.rebuild_folds();
    b.insert(&mut v, "changed ");
    b.clamp_view(&mut v);
    assert!(v.collapsed.is_empty(), "editing inside hidden text reveals that block");
    assert!(b.undo(&mut v));
    assert_eq!(b.lines[2], "\t\twork()");
    b.clamp_view(&mut v);
    assert_eq!(v.fold_ends[0], Some(4));
}

#[test]
fn folded_blocks_survive_edits_line_moves_and_undo_in_both_views() {
    let mut b = buf("fn one() {\n    first();\n}\n\nfn two() {\n    second();\n}\nafter();");
    let mut v = View::default();
    b.clamp_view(&mut v);
    v.collapsed.extend([0, 4]);
    v.rebuild_folds();
    let mut other = v.clone();
    b.insert(&mut v, "// header\n");
    b.clamp_view(&mut v);
    b.clamp_view(&mut other);
    assert_eq!(v.collapsed.iter().copied().collect::<Vec<_>>(), vec![1, 5], "insertion at a folded header moves its identity");
    assert_eq!(other.collapsed, v.collapsed);
    assert!(b.undo(&mut v));
    b.clamp_view(&mut v);
    b.clamp_view(&mut other);
    assert_eq!(v.collapsed.iter().copied().collect::<Vec<_>>(), vec![0, 4]);
    v.cursor = Pos::new(7, 0);
    b.insert(&mut v, "// ");
    b.clamp_view(&mut v);
    b.clamp_view(&mut other);
    assert_eq!(v.collapsed.iter().copied().collect::<Vec<_>>(), vec![0, 4], "typing outside folds preserves them");
    assert_eq!(other.collapsed, v.collapsed, "a second view preserves its folds too");
    v.cursor = Pos::new(3, 0);
    b.insert(&mut v, "prefix\n");
    b.clamp_view(&mut v);
    b.clamp_view(&mut other);
    assert_eq!(v.collapsed.iter().copied().collect::<Vec<_>>(), vec![0, 5]);
    assert_eq!(other.collapsed, v.collapsed);
    assert!(v.hidden(1) && v.hidden(6));
    assert!(b.undo(&mut v));
    b.clamp_view(&mut v);
    assert_eq!(v.collapsed.iter().copied().collect::<Vec<_>>(), vec![0, 4]);
    assert!(b.redo(&mut v));
    b.clamp_view(&mut v);
    assert_eq!(v.collapsed.iter().copied().collect::<Vec<_>>(), vec![0, 5]);
    assert!(b.replace_lines(&mut v, 3, 5, &[]));
    b.clamp_view(&mut v);
    b.clamp_view(&mut other);
    assert_eq!(v.collapsed.iter().copied().collect::<Vec<_>>(), vec![0, 3], "deleting lines above a fold moves it");
    assert_eq!(other.collapsed, v.collapsed);
    assert!(b.replace_lines(&mut v, 3, 6, &[]));
    b.clamp_view(&mut v);
    assert_eq!(v.collapsed.iter().copied().collect::<Vec<_>>(), vec![0], "only the deleted block loses its fold");
}

#[test]
fn deleting_a_fold_header_never_folds_another_identical_header() {
    let mut b = buf("fn same() {\n    first();\n}\nfn same() {\n    second();\n}");
    let mut v = View::default();
    b.clamp_view(&mut v);
    v.collapsed.insert(0);
    v.rebuild_folds();
    assert!(b.replace_lines(&mut v, 0, 3, &[]));
    b.clamp_view(&mut v);
    assert!(v.collapsed.is_empty());
    assert_eq!(b.lines[1], "    second();");
}

#[test]
fn undo_keeps_only_the_latest_thousand_steps_and_noops_do_not_evict() {
    let mut b = buf("");
    let mut v = View::default();
    for _ in 0..1005 { b.insert(&mut v, "xx"); }
    b.delete(&mut v); // Delete at EOF does not consume history.
    for _ in 0..1000 { assert!(b.undo(&mut v)); }
    assert!(!b.undo(&mut v), "older steps were discarded");
    assert_eq!(b.text(), "x".repeat(10));
    for _ in 0..1000 { assert!(b.redo(&mut v)); }
    assert!(!b.redo(&mut v));
    assert_eq!(b.text(), "x".repeat(2010));
}

fn find_all(b: &Buffer, q: &str, case: bool, word: bool) -> Vec<(Pos, Pos)> {
    find_in(b.lines.iter().enumerate().map(|(i, s)| (i, s.as_str())), q, case, word)
}

fn buf(text: &str) -> Buffer {
    let mut b = Buffer::empty(None);
    b.set_text(text);
    b
}

#[test]
fn horizontal_range_counts_display_cells_and_updates_after_edit_undo_redo() {
    let mut b = buf("中e\u{301}\nlonger");
    let mut v = View::default();
    assert_eq!(b.max_display_width(), 6);
    b.insert(&mut v, "12345678");
    assert_eq!(b.max_display_width(), 11);
    b.undo(&mut v);
    assert_eq!(b.max_display_width(), 6);
    b.redo(&mut v);
    assert_eq!(b.max_display_width(), 11);
}

fn tmpdir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("termcode-ed-{tag}-{}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn insert_delete_undo_redo_with_grouping() {
    let mut b = buf("hello\n");
    let mut v = View::default();
    b.end_of_line(&mut v, false);
    for c in [" ", "w", "o"] {
        b.insert(&mut v, c);
    }
    b.newline(&mut v);
    b.insert(&mut v, "x");
    assert_eq!(b.text(), "hello wo\nx\n");
    assert!(b.dirty());
    b.backspace(&mut v);
    b.backspace(&mut v);
    assert_eq!(b.text(), "hello wo\n");
    b.undo(&mut v); // the two backspaces are one group
    assert_eq!(b.text(), "hello wo\nx\n");
    b.undo(&mut v); // typed "x"
    b.undo(&mut v); // newline
    assert_eq!(b.text(), "hello wo\n");
    b.undo(&mut v); // " wo" typed as one group
    assert_eq!(b.text(), "hello\n");
    assert!(!b.dirty(), "undo back to the saved text is clean");
    b.redo(&mut v);
    assert_eq!(b.text(), "hello wo\n");
    assert_eq!(v.cursor, Pos::new(0, 8));
    // Multi-line selection replaced by a paste.
    b.select_all(&mut v);
    b.insert(&mut v, "a\r\nb");
    assert_eq!(b.lines, vec!["a", "b"]);
    b.undo(&mut v);
    assert_eq!(b.text(), "hello wo\n");
}

#[test]
fn cjk_and_tab_columns() {
    let l = "a中b\tc";
    assert_eq!(display_col(l, 0), 0);
    assert_eq!(display_col(l, 1), 1);
    assert_eq!(display_col(l, 4), 3); // after the 2-cell 中
    assert_eq!(display_col(l, 5), 4); // tab spans 4..8
    assert_eq!(display_col(l, 6), 8);
    assert_eq!(byte_at_display(l, 2), 4); // right cell of 中 -> after it
    assert_eq!(byte_at_display(l, 1), 1);
    let mut b = buf("中文字\nab\n");
    let mut v = View::default();
    b.right(&mut v, false, false);
    assert_eq!(v.cursor, Pos::new(0, 3));
    b.right(&mut v, false, false);
    b.vertical(&mut v, 1, false); // display x 4 clamps to end of "ab"
    assert_eq!(v.cursor, Pos::new(1, 2));
    b.vertical(&mut v, -1, false); // sticky x returns to after 文
    assert_eq!(v.cursor, Pos::new(0, 6));
    b.backspace(&mut v);
    assert_eq!(b.lines[0], "中字");
}

#[test]
fn eol_and_final_newline_round_trip() {
    for t in ["a\r\nb\r\n", "a\r\nb", "a\nb\n", "a\nb", "", "\n", "x\r\n", "a\r\nb\r", "a\r"] {
        assert_eq!(buf(t).text(), t, "{t:?}");
    }
    let mut b = buf("a\r\nb\r\n");
    let mut v = View::default();
    b.end_of_line(&mut v, false);
    b.newline(&mut v);
    assert_eq!(b.text(), "a\r\n\r\nb\r\n");
}

#[test]
fn atomic_save_keeps_mode_and_detects_external_change() {
    let d = tmpdir("save");
    let p = d.join("f.sh");
    fs::write(&p, "echo hi\n").unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o750)).unwrap();
    let mut b = Buffer::open(&p);
    assert!(b.readonly.is_none());
    let mut v = View::default();
    b.insert(&mut v, "# ");
    b.save().unwrap();
    assert_eq!(fs::read_to_string(&p).unwrap(), "# echo hi\n");
    assert_eq!(fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o750);
    assert!(!b.dirty());
    assert_eq!(fs::read_dir(&d).unwrap().count(), 1, "no temp file left");
    // External change while dirty: first save refuses, second overwrites.
    std::thread::sleep(std::time::Duration::from_millis(20));
    fs::write(&p, "other\n").unwrap();
    b.insert(&mut v, "x");
    assert_eq!(b.check_disk(), Some(false));
    assert!(b.save().is_err());
    assert_eq!(fs::read_to_string(&p).unwrap(), "other\n");
    b.save().unwrap();
    assert_eq!(fs::read_to_string(&p).unwrap(), "# xecho hi\n");
    // Clean buffer reloads on external change.
    std::thread::sleep(std::time::Duration::from_millis(20));
    fs::write(&p, "new\n").unwrap();
    assert_eq!(b.check_disk(), Some(true));
    assert_eq!(b.lines[0], "new");
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_binary_file_or_a_bin_opens_as_a_hexdump() {
    let d = tmpdir("hex");
    let elf = d.join("prog");
    fs::write(&elf, b"\x7fELF\x02\x01\x01\0\0\0\0\0\0\0\0\0Hi!\n").unwrap();
    let b = Buffer::open(&elf);
    assert!(b.shows == Shows::Hex && b.readonly.as_deref() == Some("binary file: shown as a hexdump, cannot be edited"));
    assert_eq!(
        b.lines,
        [
            "00000000  7f 45 4c 46 02 01 01 00  00 00 00 00 00 00 00 00  |.ELF............|",
            "00000010  48 69 21 0a                                       |Hi!.|",
        ]
    );
    // A .bin is one whatever its bytes; an empty one has one blank line.
    fs::write(d.join("fw.bin"), "plain").unwrap();
    assert_eq!(Buffer::open(&d.join("fw.bin")).lines, ["00000000  70 6c 61 69 6e                                    |plain|"]);
    fs::write(d.join("empty.bin"), "").unwrap();
    assert_eq!(Buffer::open(&d.join("empty.bin")).lines, [""]);
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn only_what_from_lines_builds_is_generated() {
    use crate::media::Kind::Pdf;
    let generated = [Shows::Report, Shows::Size, Shows::PdfText];
    let own = [Shows::Text, Shows::Hex, Shows::Elf, Shows::Media(Pdf)];
    assert!(generated.iter().all(|s| s.generated()));
    assert!(!own.iter().any(|s| s.generated()));
}

#[test]
fn an_elf_file_opens_as_readelfs_report_and_toggles_to_its_bytes() {
    if std::process::Command::new("readelf").arg("--version").output().is_err() {
        return; // no binutils here
    }
    let exe = std::env::current_exe().unwrap();
    let b = Buffer::open(&exe);
    assert!(b.shows == Shows::Elf && b.readonly.is_some() && b.lines[0].starts_with("# ") && b.syntax_name() == "Markdown", "{:?}", &b.lines[..2]);
    let hex = Buffer::open_as(&exe, Some(true));
    assert!(hex.shows == Shows::Hex && hex.lines[0].starts_with("00000000  7f 45 4c 46"));
    assert!(Buffer::open_as(&exe, Some(false)).shows == Shows::Elf, "back to the report");
}

#[test]
fn truncated_non_utf8_and_binary_are_read_only() {
    let d = tmpdir("ro");
    let big = d.join("big.txt");
    fs::write(&big, "x".repeat(MAX_BYTES as usize + 10)).unwrap();
    let bad = d.join("bad.txt");
    fs::write(&bad, b"ok \xff\xfe\n").unwrap();
    let bin = d.join("bin");
    fs::write(&bin, b"a\0b").unwrap();
    for p in [&big, &bad, &bin] {
        let mut b = Buffer::open(p);
        assert!(b.readonly.is_some(), "{p:?}");
        let mut v = View::default();
        b.insert(&mut v, "z");
        b.backspace(&mut v);
        assert!(!b.dirty(), "{p:?} edited");
        assert!(b.save().is_err());
    }
    assert_eq!(fs::metadata(&big).unwrap().len(), MAX_BYTES + 10);
    assert_eq!(fs::read(&bad).unwrap(), b"ok \xff\xfe\n");
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn find_and_replace_all_is_one_undo() {
    let mut b = buf("Foo foo\nbar FOO 中foo\n");
    assert_eq!(find_all(&b, "foo", true, false).len(), 2);
    assert_eq!(find_all(&b, "foo", false, true).len(), 3); // 中foo: 中 is a word char
    let m = find_all(&b, "foo", false, false);
    assert_eq!(m.len(), 4);
    assert_eq!(m[3], (Pos::new(1, 11), Pos::new(1, 14)));
    let mut v = View::default();
    let each: Vec<_> = m.iter().map(|&(a, e)| (a, e, "x".to_string())).collect();
    assert_eq!(b.replace_each(&mut v, &each), 4);
    assert_eq!(b.text(), "x x\nbar x 中x\n");
    b.undo(&mut v);
    assert_eq!(b.text(), "Foo foo\nbar FOO 中foo\n");
}

#[test]
fn replace_lines_is_one_undo_step_at_every_edge() {
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    for (text, start, end, with, want) in [
        ("a\nX\nc\n", 1, 2, s(&["b"]), "a\nb\nc\n"),        // modified line
        ("a\nnew\nb\n", 1, 2, s(&[]), "a\nb\n"),             // added line removed
        ("a\nc\n", 1, 1, s(&["b"]), "a\nb\nc\n"),            // deleted line restored
        ("a\nb\nX\n", 2, 3, s(&["c", "d"]), "a\nb\nc\nd\n"), // at the end
        ("X\nY\n", 0, 2, s(&["a"]), "a\n"),                  // the whole buffer
        ("a\n", 1, 1, s(&["b"]), "a\nb\n"),                  // insert at the end
    ] {
        let mut b = buf(text);
        let mut v = View::default();
        assert!(b.replace_lines(&mut v, start, end, &with));
        assert_eq!(b.text(), want, "{text:?} {start}..{end}");
        b.undo(&mut v);
        assert_eq!(b.text(), text, "one undo restores {text:?}");
    }
}

#[test]
fn indent_outdent_and_word_moves() {
    let mut b = buf("a\nb\n");
    let mut v = View::default();
    b.select_all(&mut v);
    b.indent(&mut v);
    assert_eq!(b.lines, vec!["    a", "    b"]);
    b.outdent(&mut v);
    assert_eq!(b.lines, vec!["a", "b"]);
    let mut b = buf("let foo_bar = 1;");
    let mut v = View::default();
    b.right(&mut v, false, true);
    assert_eq!(v.cursor.col, 3);
    b.right(&mut v, true, true);
    assert_eq!(b.selected_text(&v).as_deref(), Some(" foo_bar"));
    b.left(&mut v, false, true);
    assert_eq!(v.cursor.col, 4);
}

/// A C file whose line 2500 opens a block comment that line 2600 closes: a parse that
/// starts fresh inside it colours the comment as code.
fn far_comment_c(n: usize) -> Buffer {
    let text: String = (0..n)
        .map(|i| match i {
            2500 => "/* a comment opened far above".to_string(),
            2600 => "*/".to_string(),
            _ => format!("int v{i} = {i};"),
        } + "\n")
        .collect();
    let mut b = buf(&text);
    b.set_syntax(syntaxes().find_syntax_by_extension("c"));
    b
}

/// Draws one frame's worth of highlighting for a view, with the frame already out of time.
fn starved_frame(b: &mut Buffer, start: usize, end: usize) {
    set_frame_budget(Some(Duration::ZERO));
    let _frame = FrameBudget::start();
    b.highlight_view(start, end);
}

#[test]
fn a_far_jump_is_highlighted_in_slices_and_settles_exactly() {
    let (start, end) = (2550, 2590); // a view inside the comment
    let mut exact = far_comment_c(3000);
    exact.highlight_upto(end); // outside a frame: no budget, all at once
    let mut b = far_comment_c(3000);
    starved_frame(&mut b, start, end);
    assert!(b.hl_pending(), "one frame does not tokenise 2500 lines");
    assert!((start..end).all(|l| b.segs(l).is_some()), "the view is coloured at once");
    assert_ne!(b.segs(2560), exact.segs(2560), "speculative: a fresh state cannot know the comment");
    let mut frames = 1;
    while b.hl_pending() {
        starved_frame(&mut b, start, end);
        frames += 1;
        assert!(frames < 10_000, "never settles");
    }
    for l in 0..end {
        assert_eq!(b.segs(l), exact.segs(l), "line {l} after {frames} frames");
    }
    set_frame_budget(Some(FRAME_BUDGET));
}

#[test]
fn states_are_kept_every_32_lines_and_edits_resume_exactly() {
    let mut b = far_comment_c(3000);
    b.highlight_upto(3000);
    let kept = b.hl.as_ref().unwrap().states.len();
    assert!(kept <= 3000 / 32 + 2, "{kept} parser states kept for 3000 lines");
    // Deleting the comment's opener (line 2500) recolours everything below it, from the
    // checkpoint under the edit; the result equals a buffer parsed fresh.
    let mut v = View { cursor: Pos::new(2500, 0), ..Default::default() };
    b.move_to(&mut v, Pos::new(2500, 2), true);
    b.insert(&mut v, "//");
    b.highlight_upto(3000);
    let mut fresh = buf(&b.lines.join("\n"));
    fresh.set_syntax(syntaxes().find_syntax_by_extension("c"));
    fresh.highlight_upto(3000);
    for l in 0..3000 {
        assert_eq!(b.segs(l), fresh.segs(l), "line {l}");
    }
}

/// hc-sup6's probe: typing in a far view before the exact pass reaches it.
#[test]
fn an_edit_beyond_the_pass_still_settles_exactly() {
    let text: String = (0..3000).map(|i| match i { 35 => "/* open".to_string(), 50 => "*/".to_string(), _ => format!("int v{i} = {i};") } + "\n").collect();
    let mut b = buf(&text);
    b.set_syntax(syntaxes().find_syntax_by_extension("c"));
    for _ in 0..40 {
        starved_frame(&mut b, 2550, 2590); // one exact line a frame: the pass is at 40
    }
    assert_eq!(b.hl.as_ref().unwrap().segs.len(), 40);
    let mut v = View { cursor: Pos::new(2560, 0), ..Default::default() };
    b.insert(&mut v, "x"); // typing in the far view
    set_frame_budget(Some(FRAME_BUDGET));
    b.highlight_upto(3000);
    let mut fresh = buf(&b.lines.join("\n"));
    fresh.set_syntax(syntaxes().find_syntax_by_extension("c"));
    fresh.highlight_upto(3000);
    let bad: Vec<usize> = (0..3000).filter(|&l| b.segs(l) != fresh.segs(l)).collect();
    assert!(bad.is_empty(), "{} lines differ from a fresh parse, first {:?}", bad.len(), &bad[..bad.len().min(5)]);
}

/// Random far views, starved frames and edits (comment openers and closers among
/// them, before and beyond the pass): settled, every line equals a fresh parse.
#[test]
fn random_edits_during_catch_up_settle_exactly() {
    for seed in 1..=12u64 {
        let mut rng = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut next = |n: usize| {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            (rng % n as u64) as usize
        };
        let text: String = (0..600).map(|i| format!("int v{i} = {i};\n")).collect();
        let mut b = buf(&text);
        b.set_syntax(syntaxes().find_syntax_by_extension("c"));
        let mut v = View::default();
        for _ in 0..60 {
            let n = b.lines.len();
            let start = next(n);
            for _ in 0..next(6) {
                starved_frame(&mut b, start, (start + 40).min(n));
            }
            let line = next(b.lines.len());
            let col = next(b.lines[line].len() + 1);
            v.cursor = Pos::new(line, col);
            v.anchor = None;
            let s = ["x", "/*", "*/", "\n", "\"", "int a;\n"][next(6)];
            b.insert(&mut v, s);
        }
        set_frame_budget(Some(FRAME_BUDGET));
        let n = b.lines.len();
        b.highlight_upto(n);
        let mut fresh = buf(&b.lines.join("\n"));
        fresh.set_syntax(syntaxes().find_syntax_by_extension("c"));
        fresh.highlight_upto(n);
        let bad: Vec<usize> = (0..n).filter(|&l| b.segs(l) != fresh.segs(l)).collect();
        assert!(bad.is_empty(), "seed {seed}: {} lines differ, first {:?}", bad.len(), &bad[..bad.len().min(5)]);
    }
}

/// The minimap (no view of its own) and a second view of the buffer (a split, the
/// peek) keep the first view's speculative lines instead of rebuilding them each frame.
#[test]
fn views_keep_their_speculative_lines() {
    let mut b = far_comment_c(3000);
    starved_frame(&mut b, 2550, 2590);
    let first = b.segs(2560).map(<[_]>::to_vec);
    assert!(first.is_some());
    SPEC_BUILDS.with(|c| c.set(0));
    for _ in 0..5 {
        starved_frame(&mut b, 2550, 2590); // the editor
        starved_frame(&mut b, 2620, 2620); // the minimap: no view
        starved_frame(&mut b, 1200, 1240); // a split elsewhere in the file
    }
    assert_eq!(SPEC_BUILDS.with(|c| c.get()), 1, "only the split's view was new");
    assert!((1200..1240).all(|l| b.segs(l).is_some()) && b.segs(2560).map(<[_]>::to_vec) == first);
    set_frame_budget(Some(FRAME_BUDGET));
}

#[test]
fn pending_ends_after_an_edit_mid_catch_up_and_on_truncated_buffers() {
    let mut b = far_comment_c(3000);
    let mut v = View::default();
    for frame in 0.. {
        starved_frame(&mut b, 2950, 2990);
        if frame == 50 {
            v.cursor = Pos::new(10, 0);
            b.insert(&mut v, "x\ny\n"); // an edit while catching up
        }
        if !b.hl_pending() {
            break;
        }
        assert!(frame < 10_000, "an edit kept it pending");
    }
    // Cut (as `open` cuts at MAX_LINES; a small cut keeps this quick): the pass ends at
    // the last line kept, and stays done.
    let cut = 2_500;
    let mut t = Buffer::from_text(&"int x;\n".repeat(cut + 500), "C", "test");
    t.truncate_lines(cut);
    assert!(t.readonly.is_some() && t.lines.len() == cut);
    for frame in 0.. {
        starved_frame(&mut t, cut - 30, cut + 400);
        if !t.hl_pending() {
            break;
        }
        assert!(frame < 100_000, "a truncated file kept it pending");
    }
    starved_frame(&mut t, cut - 30, cut + 400);
    assert!(!t.hl_pending(), "stays done");
    let mut ro = Buffer::from_text("a\nb\n", "C", "read-only view");
    for _ in 0..5 {
        starved_frame(&mut ro, 0, 50); // one line a frame at the least: done in three
    }
    assert!(!ro.hl_pending(), "a read-only view ends too");
    set_frame_budget(Some(FRAME_BUDGET));
}

#[test]
fn incremental_highlight_resumes_after_edit() {
    let mut b = buf("/* a\nb */\nint x;\n");
    b.set_syntax(syntaxes().find_syntax_by_extension("c"));
    b.highlight_upto(3);
    let comment = b.segs(1).unwrap()[0].1.foreground;
    assert_eq!((comment.r, comment.g, comment.b), (0x57, 0xA6, 0x4A));
    let mut v = View::default();
    b.insert(&mut v, "x"); // edits line 0; lines below must be recomputed lazily
    assert!(b.segs(1).is_none());
    b.highlight_upto(3);
    assert_eq!(b.segs(1).unwrap()[0].1.foreground, comment);
}
