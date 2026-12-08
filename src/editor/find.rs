//! Find: a query's matches, plain or as a regular expression, line by line.

use super::*;

/// Literal find over numbered lines, also used by either side of a diff.
/// Find's query as a regular expression, honouring its case and whole-word toggles.
pub(crate) fn find_regex(q: &str, case: bool, word: bool) -> Result<Regex, String> {
    let body = if word { format!(r"\b(?:{q})\b") } else { q.to_string() };
    Regex::new(&format!("{}{body}", if case { "" } else { "(?i)" })).map_err(|e| e.to_string())
}

/// Every non-empty match of `re`, line by line: a match never spans lines.
pub(crate) fn find_re<'a>(lines: impl IntoIterator<Item = (usize, &'a str)>, re: &Regex) -> Vec<(Pos, Pos)> {
    let mut out = Vec::new();
    for (li, l) in lines {
        let mut at = 0;
        while let Ok(Some(m)) = re.find_from_pos(l, at) {
            if m.end() > m.start() {
                out.push((Pos::new(li, m.start()), Pos::new(li, m.end())));
                if out.len() >= 10_000 {
                    return out;
                }
                at = m.end();
            } else {
                let Some(c) = l[m.end()..].chars().next() else { break };
                at = m.end() + c.len_utf8();
            }
        }
    }
    out
}

/// The replacement for the match of `re` at byte `at` of `line`: `$1`, `${name}`, `$$`.
pub(crate) fn expand(re: &Regex, line: &str, at: usize, with: &str) -> String {
    let mut out = String::new();
    match re.captures_from_pos(line, at) {
        Ok(Some(c)) => fancy_regex::Expander::default().append_expansion(&mut out, with, &c),
        _ => out.push_str(with),
    }
    out
}

pub(crate) fn find_in<'a>(lines: impl IntoIterator<Item = (usize, &'a str)>, q: &str, case: bool, word: bool) -> Vec<(Pos, Pos)> {
    let mut out = Vec::new();
    if q.is_empty() || q.contains('\n') {
        return out;
    }
    let qb = q.as_bytes();
    let is_word = |s: &str, i: usize| s[i..].chars().next().is_some_and(|c| class(c) == 1);
    let before_word = |s: &str, i: usize| s[..i].chars().next_back().is_some_and(|c| class(c) == 1);
    for (li, l) in lines {
        let lb = l.as_bytes();
        let mut i = 0;
        while i + qb.len() <= lb.len() {
            let e = i + qb.len();
            let hit = l.is_char_boundary(i)
                && l.is_char_boundary(e)
                && if case { &lb[i..e] == qb } else { lb[i..e].eq_ignore_ascii_case(qb) }
                && (!word || (!before_word(l, i) && !is_word(l, e)));
            if hit {
                out.push((Pos::new(li, i), Pos::new(li, i + qb.len())));
                if out.len() >= 10_000 {
                    return out;
                }
                i += qb.len();
            } else {
                i += 1;
            }
        }
    }
    out
}
