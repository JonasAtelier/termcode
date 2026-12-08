//! Line, width and word helpers on plain `&str` lines: splitting text into lines, display
//! columns and wrapping, word boundaries, blanks to show. (Not `ui::text`, which draws the editor.)

use super::*;

/// Text as buffer lines, exactly as a file is loaded: (lines, crlf, final newline).
/// The EOL style is the first line's; in CRLF mode only the '\r' of a line break
/// is dropped, so a lone '\r' (mixed endings, an unterminated last line) is kept.
pub fn split_lines(text: &str) -> (Vec<String>, bool, bool) {
    let crlf = text.find('\n').is_some_and(|i| text[..i].ends_with('\r'));
    let final_newline = text.ends_with('\n');
    let body = text.strip_suffix('\n').unwrap_or(text);
    let pieces: Vec<&str> = body.split('\n').collect();
    let n = pieces.len();
    let lines = pieces
        .iter()
        .enumerate()
        .map(|(k, l)| {
            let ended = k + 1 < n || final_newline;
            if crlf && ended { l.strip_suffix('\r').unwrap_or(l) } else { l }.to_string()
        })
        .collect();
    (lines, crlf, final_newline)
}

/// Advance a display column over `c` (tabs to the next stop, wide chars = 2).
/// Display columns where each row of `line` wrapped at `w` cells starts (`[0]` for one
/// row): after the last blank that fits, else mid-word; a wide character never splits.
pub fn wrap_starts(line: &str, w: usize) -> Vec<usize> {
    let w = w.max(1);
    let (mut starts, mut x, mut blank) = (vec![0], 0, None);
    for c in line.chars() {
        let nx = advance(x, c);
        while let Some(&row) = starts.last().filter(|&&row| nx - row > w && x > row) {
            starts.push(blank.filter(|&b| b > row).unwrap_or(x));
            blank = None;
        }
        if c == ' ' || c == '\t' {
            blank = Some(nx);
        }
        x = nx;
    }
    starts
}

/// The wrapped row display column `x` is on.
pub fn wrap_row(starts: &[usize], x: usize) -> usize {
    starts.partition_point(|&s| s <= x).saturating_sub(1)
}

pub fn advance(x: usize, c: char) -> usize {
    match c {
        '\t' => (x / tab() + 1) * tab(),
        c if c.is_control() => x + 1,
        c => x + c.width().unwrap_or(0),
    }
}

/// Display column of byte offset `byte` in `line`.
pub fn display_col(line: &str, byte: usize) -> usize {
    line.char_indices().take_while(|(i, _)| *i < byte).fold(0, |x, (_, c)| advance(x, c))
}

/// Byte offset of the char boundary nearest to display column `target`.
pub fn byte_at_display(line: &str, target: usize) -> usize {
    let mut x = 0;
    for (i, c) in line.char_indices() {
        let nx = advance(x, c);
        if target < nx {
            return if (target - x) * 2 < nx - x { i } else { i + c.len_utf8() };
        }
        x = nx;
    }
    line.len()
}

pub(super) fn prev_boundary(s: &str, i: usize) -> usize {
    s[..i].char_indices().next_back().map_or(0, |(j, _)| j)
}

pub(super) fn next_boundary(s: &str, i: usize) -> usize {
    s[i..].chars().next().map_or(i, |c| i + c.len_utf8())
}

/// The byte range of the word (or run of spaces, or of punctuation) at byte `col` of
/// `l`, as a double-click selects it; None past the line's end.
pub fn word_at(l: &str, col: usize) -> Option<(usize, usize)> {
    let ch = l.get(col..)?.chars().next()?;
    let k = class(ch);
    let start = l[..col].char_indices().rev().take_while(|(_, c)| class(*c) == k).last().map_or(col, |(i, _)| i);
    let end = l[col..].char_indices().find(|(_, c)| class(*c) != k).map_or(l.len(), |(i, _)| col + i);
    Some((start, end))
}

/// `editor.renderWhitespace`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Whitespace {
    None,
    Boundary,
    Selection,
    Trailing,
    All,
}

/// The whitespace to draw on `line`: byte offset, and whether it is a tab.
pub fn whitespace_marks(line: &str, mode: Whitespace, selected: Option<(usize, usize)>) -> Vec<(usize, bool)> {
    let bytes = line.as_bytes();
    let content_end = line.trim_end_matches([' ', '\t']).len();
    let blank = |b: Option<&u8>| b.is_none_or(|c| *c == b' ' || *c == b'\t');
    let shown = |i: usize, tab: bool| match mode {
        Whitespace::None => false,
        Whitespace::All => true,
        Whitespace::Trailing => i >= content_end,
        Whitespace::Selection => selected.is_some_and(|(start, end)| (start..end).contains(&i)),
        Whitespace::Boundary => tab || blank(i.checked_sub(1).and_then(|p| bytes.get(p))) || blank(bytes.get(i + 1)),
    };
    bytes.iter().enumerate().filter(|&(i, &b)| (b == b' ' || b == b'\t') && shown(i, b == b'\t')).map(|(i, &b)| (i, b == b'\t')).collect()
}

/// The word the cursor is in, at the start of, or just after.
pub fn cursor_word(line: &str, col: usize) -> Option<&str> {
    let is_word = |&(start, _): &(usize, usize)| line[start..].chars().next().is_some_and(|c| class(c) == 1);
    let here = word_at(line, col).filter(is_word);
    let before = || line.get(..col)?.char_indices().next_back().and_then(|(at, _)| word_at(line, at)).filter(is_word);
    here.or_else(before).map(|(start, end)| &line[start..end])
}

pub(super) fn class(c: char) -> u8 {
    if c.is_whitespace() {
        0
    } else if c.is_alphanumeric() || c == '_' {
        1
    } else {
        2
    }
}
