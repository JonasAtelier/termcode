//! The main page's lines under the root's files: ABOUT (the latest release, traffic
//! charts), the open pull requests, issues and latest runs, and INSIGHTS; the charts in pixels too.

use super::*;

/// GitHub's colour for merged pull requests and closed issues.
const DONE: Color = Color::Rgb(137, 87, 229);

/// A bar `w` cells wide split by `parts` (count, colour); the empty rest dim.
fn bar(parts: &[(u64, Color)], w: usize) -> Vec<Span<'static>> {
    let total: u64 = parts.iter().map(|p| p.0).sum();
    let block = if crate::theme::ascii() { "=" } else { "━" };
    let mut out = Vec::new();
    let mut used = 0;
    for (k, &(n, c)) in parts.iter().enumerate() {
        let cells = if total == 0 {
            0
        } else if k + 1 == parts.len() {
            w - used
        } else {
            ((n as f64 / total as f64) * w as f64).round() as usize
        };
        let cells = cells.min(w - used);
        used += cells;
        out.push(Span::styled(block.repeat(cells), Style::new().fg(c)));
    }
    if used < w {
        out.push(Span::styled(block.repeat(w - used), Style::new().fg(mix(P.editor_bg, P.editor_fg, 0.12))));
    }
    out
}

/// Heat level 0..=4 of `n` against the largest, `max`.
fn level(n: u64, max: u64) -> u8 {
    if n == 0 || max == 0 {
        0
    } else {
        (n * 4).div_ceil(max).clamp(1, 4) as u8
    }
}

/// The main page's insights as lines, `w` wide.
pub(super) fn insights(st: &Stats, w: usize) -> Vec<Line<'static>> {
    let dim = Style::new().fg(P.dim);
    let label = |t: &str| Span::styled(format!("  {t:<14}"), Style::new().fg(P.editor_fg).bold());
    let ic = icons();
    let sq = if crate::theme::ascii() { "#" } else { "■" };
    let mut v = Vec::new();
    v.push(Line::from(vec![
        Span::styled("  INSIGHTS  ".to_string(), Style::new().fg(P.sidebar_title).bold()),
        Span::styled(format!("{} {} stars · {} {} forks · {} watching", ic.gh[STAR], st.stars, ic.gh[FORK], st.forks, st.watchers), dim),
    ]));
    v.push(Line::raw(""));
    let room = w.saturating_sub(18 + 32).clamp(10, 40);
    let [open, merged, closed] = st.prs;
    let mut l = vec![label("Pull requests")];
    l.extend(bar(&[(open, P.gh_green), (merged, DONE), (closed, P.error_fg)], room));
    l.push(Span::styled(format!("  {open} open · {merged} merged · {closed} closed"), dim));
    v.push(Line::from(l));
    let [iopen, iclosed] = st.issues;
    let mut l = vec![label("Issues")];
    l.extend(bar(&[(iopen, P.gh_green), (iclosed, DONE)], room));
    l.push(Span::styled(format!("  {iopen} open · {iclosed} closed"), dim));
    v.push(Line::from(l));
    if !st.languages.is_empty() {
        let total: u64 = st.languages.iter().map(|l| l.1).sum::<u64>().max(1);
        let mut l = vec![label("Languages")];
        l.extend(bar(&st.languages.iter().map(|x| (x.1, x.2)).collect::<Vec<_>>(), room));
        v.push(Line::from(l));
        let mut legend = vec![Span::raw(" ".repeat(16))];
        for (name, size, c) in st.languages.iter().take(5) {
            legend.push(Span::styled(format!("{sq} "), Style::new().fg(*c)));
            legend.push(Span::styled(format!("{name} {:.0}%  ", *size as f64 * 100.0 / total as f64), dim));
        }
        v.push(Line::from(legend));
    }
    // The past year's commits, a column a week (as many weeks as fit), a row a weekday.
    if !st.weeks.is_empty() {
        let fit_weeks = (w.saturating_sub(18) / 2).min(st.weeks.len());
        let weeks = &st.weeks[st.weeks.len() - fit_weeks..];
        let max = weeks.iter().flatten().copied().max().unwrap_or(0);
        let total: u64 = st.weeks.iter().flatten().sum();
        v.push(Line::raw(""));
        v.push(Line::from(vec![label("Commits"), Span::styled(format!("{total} in the past year"), dim)]));
        for (d, name) in ["", "Mon", "", "Wed", "", "Fri", ""].iter().enumerate() {
            let mut l = vec![Span::styled(format!("  {name:<14}"), dim)];
            for wk in weeks {
                l.push(Span::styled(format!("{sq} "), Style::new().fg(level_color(level(wk[d], max)))));
            }
            v.push(Line::from(l));
        }
    }
    // When the commits land: a row a weekday, a column an hour.
    if st.punch.iter().flatten().any(|&n| n > 0) && w >= 18 + 48 {
        let max = st.punch.iter().flatten().copied().max().unwrap_or(0);
        v.push(Line::raw(""));
        v.push(Line::from(vec![label("When"), Span::styled("commits by weekday and hour (UTC)".to_string(), dim)]));
        let hours: String = (0..24).map(|h| if h % 3 == 0 { format!("{h:<2}") } else { "  ".into() }).collect();
        v.push(Line::styled(format!("  {:<14}{hours}", ""), dim));
        for (d, name) in ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"].iter().enumerate() {
            let mut l = vec![Span::styled(format!("  {name:<14}"), dim)];
            for h in 0..24 {
                l.push(Span::styled(format!("{sq} "), Style::new().fg(level_color(level(st.punch[d][h], max)))));
            }
            v.push(Line::from(l));
        }
    }
    // Lines added and removed a week on the label's line: two sparklines (a column a
    // week, as many weeks as fit), each with its total.
    if st.churn.iter().any(|&(a, d)| a + d > 0) {
        let all = st.churn.iter().fold((0u64, 0u64), |(a, d), w| (a + w.0, d + w.1));
        let texts = format!(" +{} added", all.0).width() + format!(" -{} removed", all.1).width();
        let n = (w.saturating_sub(16 + texts + 3 + 1) / 2).min(st.churn.len());
        let weeks = &st.churn[st.churn.len() - n..];
        let max = weeks.iter().map(|&(a, d)| a.max(d)).max().unwrap_or(0).max(1);
        let ticks: Vec<char> = if crate::theme::ascii() { " .:-=+*#".chars().collect() } else { " ▁▂▃▄▅▆▇█".chars().collect() };
        let spark = |x: u64| ticks[((x as f64 / max as f64) * (ticks.len() - 1) as f64).round() as usize];
        let (added, removed): (u64, u64) = weeks.iter().fold((0, 0), |(a, d), w| (a + w.0, d + w.1));
        v.push(Line::raw(""));
        v.push(Line::from(vec![
            label("Code changes"),
            Span::styled(weeks.iter().map(|w| spark(w.0)).collect::<String>(), Style::new().fg(P.gh_green)),
            Span::styled(format!(" +{added} added   "), dim),
            Span::styled(weeks.iter().map(|w| spark(w.1)).collect::<String>(), Style::new().fg(P.error_fg)),
            Span::styled(format!(" -{removed} removed"), dim),
        ]));
    }
    if !st.people.is_empty() {
        let max = st.people.iter().map(|p| p.1).max().unwrap_or(1).max(1);
        v.push(Line::raw(""));
        v.push(Line::from(vec![label("Contributors")]));
        for (who, n) in &st.people {
            let cells = ((*n as f64 / max as f64) * room as f64).round().max(1.0) as usize;
            v.push(Line::from(vec![
                Span::styled(format!("  {:<14}", fit(who, 13)), Style::new().fg(P.editor_fg)),
                Span::styled(if crate::theme::ascii() { "=" } else { "━" }.repeat(cells), Style::new().fg(P.gh_green)),
                Span::styled(format!(" {n}"), dim),
            ]));
        }
    }
    v
}

/// A rule across the page (`w` columns), as the README's and the files' boundary.
pub(super) fn rule(w: usize) -> Line<'static> {
    Line::styled(format!("  {}", (if crate::theme::ascii() { "-" } else { "─" }).repeat(w.saturating_sub(4))), Style::new().fg(P.group_border))
}

/// A chip: `text` on `bg`, in black or white, whichever reads.
fn chip(text: &str, bg: Color) -> Span<'static> {
    let fg = match bg {
        Color::Rgb(r, g, b) if u32::from(r) * 299 + u32::from(g) * 587 + u32::from(b) * 114 > 150_000 => Color::Rgb(0, 0, 0),
        _ => Color::Rgb(255, 255, 255),
    };
    Span::styled(format!(" {text} "), Style::new().fg(fg).bg(bg))
}

/// `text` in lines of at most `w` columns, cut at spaces.
fn wrap(text: &str, w: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match out.last_mut() {
            Some(l) if l.width() + 1 + word.width() <= w => {
                l.push(' ');
                l.push_str(word);
            }
            _ => out.push(fit(word, w)),
        }
    }
    out
}

/// One row of a list: its icon, its title (cut to fit), what it carries after the title
/// (chips), its meta on the right; a click opens `url`.
fn list_row(icon: (&str, Color), title: &str, chips: Vec<Span<'static>>, meta: &str, url: &str, w: usize) -> (Line<'static>, Option<Target>) {
    let used: usize = chips.iter().map(|c| c.content.width() + 1).sum();
    let room = w.saturating_sub(4 + icon.0.width() + used + meta.width() + 3);
    let title = fit(title, room);
    let pad = room.saturating_sub(title.width());
    let mut spans = vec![Span::raw("  "), Span::styled(icon.0.to_string(), Style::new().fg(icon.1)), Span::raw(" "), Span::styled(title, Style::new().fg(P.editor_fg))];
    for c in chips {
        spans.push(Span::raw(" "));
        spans.push(c);
    }
    spans.push(Span::raw(" ".repeat(pad + 2)));
    spans.push(Span::styled(format!("{meta} "), Style::new().fg(P.dim)));
    (Line::from(spans), (!url.is_empty()).then(|| Target::Url(url.to_string())))
}

/// A traffic chart: its rows of bars, a day's columns (a two-cell bar and a gap), the
/// y axis' columns before the bars; its lines: a title, the bars, the dates.
pub(super) const CHART_ROWS: u16 = 5;
pub(super) const DAY_W: u16 = 3;
const AXIS_W: usize = 7;
const CHART_LINES: usize = CHART_ROWS as usize + 2;

/// Where a traffic chart's bars are among the page's lines: the first bar row, the first
/// column, the days drawn (`chart_px` draws them again in pixels).
pub struct ChartAt {
    pub line: usize,
    pub x: u16,
    pub t: Traffic,
}

/// The unique part of a bar, solid; the rest of all, light.
pub(super) fn chart_colors() -> (Color, Color) {
    (P.gh_green, crate::ui::pixels::opaque(P.gh_green).alpha(0.4).over(P.editor_bg))
}

/// A bar's height in eighths of a cell for `n` of `max` (one at least when there is any).
fn eighths(n: u64, max: u64) -> u16 {
    let full = u64::from(CHART_ROWS) * 8;
    if n == 0 { 0 } else { ((n * full + max / 2) / max.max(1)).clamp(1, full) as u16 }
}

/// Views or clones as GitHub's traffic graph: a title with its totals, a bar a day (its
/// unique part solid) over a y axis to the busiest day, the first and last dates under
/// it. CHART_LINES lines, each `width` columns.
fn chart(name: &str, t: &Traffic) -> (Vec<Vec<Span<'static>>>, usize) {
    let (solid, light) = chart_colors();
    let dim = Style::new().fg(P.dim);
    let sq = if crate::theme::ascii() { "#" } else { "■" };
    let width = 2 + AXIS_W + t.days.len() * DAY_W as usize;
    let mut out = vec![vec![
        Span::styled(format!("  {name}  "), Style::new().fg(P.editor_fg).bold()),
        Span::styled(format!("{sq} "), Style::new().fg(light)),
        Span::styled(format!("{} total  ", t.all), dim),
        Span::styled(format!("{sq} "), Style::new().fg(solid)),
        Span::styled(format!("{} unique", t.unique), dim),
    ]];
    let max = t.days.iter().map(|d| d.1).max().unwrap_or(0);
    let blocks: Vec<char> = if crate::theme::ascii() { " .:-=+*##".chars().collect() } else { " ▁▂▃▄▅▆▇█".chars().collect() };
    for row in (0..CHART_ROWS).rev() {
        let tick = match row {
            r if r == CHART_ROWS - 1 => max.to_string(),
            0 => "0".into(),
            _ => String::new(),
        };
        let mut l = vec![Span::styled(format!("  {tick:>w$} ", w = AXIS_W - 1), dim)];
        for (_, all, unique) in &t.days {
            let lo = row * 8;
            let (a, u) = (eighths(*all, max).saturating_sub(lo).min(8), eighths(*unique, max).saturating_sub(lo).min(8));
            let c = if u > 0 && u * 2 >= a { solid } else { light };
            let g = blocks[a as usize];
            l.push(Span::styled(format!("{g}{g} "), Style::new().fg(c)));
        }
        out.push(l);
    }
    // The first and last days' dates, under their bars.
    let mut axis = format!("  {:w$}", "", w = AXIS_W);
    if let (Some(first), Some(last)) = (t.days.first(), t.days.last()) {
        let span = t.days.len() * DAY_W as usize;
        let gap = span.saturating_sub(first.0.width() + last.0.width() + 1);
        axis.push_str(&format!("{}{}{}", first.0, " ".repeat(gap), if t.days.len() > 1 { last.0.as_str() } else { "" }));
    }
    out.push(vec![Span::styled(axis, dim)]);
    (out, width)
}

/// The bars of `t` in pixels, `cell` (w, h) a cell: as `chart` draws them, to the pixel,
/// their tops rounded, over a faint line at the busiest day's height and the baseline.
pub(super) fn chart_px(t: &Traffic, cell: (u16, u16)) -> image::RgbaImage {
    let (cw, ch) = (u32::from(cell.0), u32::from(cell.1));
    let (w, h) = (t.days.len() as u32 * u32::from(DAY_W) * cw, u32::from(CHART_ROWS) * ch);
    let mut img = image::RgbaImage::new(w.max(1), h.max(1));
    let px = |c: Color| {
        let crate::theme::Rgba(r, g, b, a) = crate::ui::pixels::opaque(c);
        image::Rgba([r, g, b, a])
    };
    let (solid, light) = chart_colors();
    let (solid, light, grid) = (px(solid), px(light), px(P.guide));
    for x in 0..w {
        img.put_pixel(x, 0, grid);
        img.put_pixel(x, h - 1, grid);
    }
    let max = t.days.iter().map(|d| d.1).max().unwrap_or(0).max(1);
    let tall = |n: u64| if n == 0 { 0 } else { ((n * u64::from(h) + max / 2) / max).clamp(2, u64::from(h)) as u32 };
    for (i, (_, all, unique)) in t.days.iter().enumerate() {
        let x0 = i as u32 * u32::from(DAY_W) * cw + 1;
        let bw = 2 * cw - 2;
        let (ha, hu) = (tall(*all), tall(*unique).min(tall(*all)));
        for y in h - ha..h {
            for x in x0..x0 + bw {
                // The top corners cut: a rounded bar.
                let corner = y == h - ha && (x == x0 || x == x0 + bw - 1);
                if !corner {
                    img.put_pixel(x, y, if y >= h - hu { solid } else { light });
                }
            }
        }
    }
    img
}

/// The main page's ABOUT (with the latest release and the traffic), then its open pull
/// requests and issues and its latest runs: each row of a list opens it in the browser.
pub(super) fn about_lines(a: &About, open: (u64, u64), w: usize, link: Color, now: i64) -> (Vec<(Line<'static>, Option<Target>)>, Vec<ChartAt>) {
    let dim = Style::new().fg(P.dim);
    let title = |t: &str| Span::styled(format!("  {t}  "), Style::new().fg(P.sidebar_title).bold());
    let label = |t: &str| Span::styled(format!("  {t:<14}"), Style::new().fg(P.editor_fg).bold());
    let ic = icons();
    let mut v: Vec<(Line<'static>, Option<Target>)> = Vec::new();
    let mut head = vec![title("ABOUT")];
    if !a.visibility.is_empty() {
        let vis = a.visibility[..1].to_string() + &a.visibility[1..].to_lowercase();
        head.push(chip(&vis, if a.visibility == "PUBLIC" { P.gh_green } else { P.gh_yellow }));
    }
    if a.archived {
        head.push(Span::raw(" "));
        head.push(chip("Archived", P.error_fg));
    }
    if !a.parent.is_empty() {
        head.push(Span::styled(format!("  {} forked from {}", ic.gh[FORK], a.parent), dim));
    }
    v.push((Line::from(head), None));
    if a.description.is_empty() {
        v.push((Line::styled("  No description.", dim), None));
    }
    for l in wrap(&a.description, w.saturating_sub(4)) {
        v.push((Line::styled(format!("  {l}"), Style::new().fg(P.editor_fg)), None));
    }
    if !a.homepage.is_empty() {
        v.push((Line::from(vec![Span::styled(format!("  {} ", ic.gh[OPEN]), dim), Span::styled(fit(&a.homepage, w.saturating_sub(6)), Style::new().fg(link).underlined())]), Some(Target::Url(a.homepage.clone()))));
    }
    // The topics as GitHub's pills, as many rows as they take.
    let mut row: Vec<Span<'static>> = vec![Span::raw("  ")];
    let mut used = 2;
    for t in &a.topics {
        if used + t.width() + 3 > w && used > 2 {
            v.push((Line::from(std::mem::replace(&mut row, vec![Span::raw("  ")])), None));
            used = 2;
        }
        row.push(Span::styled(format!(" {t} "), Style::new().fg(link).bg(P.widget_bg)));
        row.push(Span::raw(" "));
        used += t.width() + 3;
    }
    if row.len() > 1 {
        v.push((Line::from(row), None));
    }
    let mut facts = Vec::new();
    if !a.license.is_empty() {
        facts.push(format!("{} license", a.license));
    }
    facts.push(crate::look::size::human(a.size_kb * 1024));
    facts.push(format!("created {}", crate::scm::ago(a.created, now)));
    facts.push(format!("pushed {}", crate::scm::ago(a.pushed, now)));
    v.push((Line::styled(format!("  {}", facts.join(" · ")), dim), None));
    // The latest release.
    v.push((Line::raw(""), None));
    match &a.release {
        Some((name, tag, t, pre, url)) => {
            let shown = if name.is_empty() || name == tag { tag.clone() } else { format!("{name} ({tag})") };
            let mut l = vec![label("Releases"), Span::styled(format!("{} ", a.releases), dim), Span::styled(shown, Style::new().fg(P.editor_fg).bold()), Span::raw(" ")];
            l.push(if *pre { chip("Pre-release", P.gh_yellow) } else { chip("Latest", P.gh_green) });
            l.push(Span::styled(format!("  {}", crate::scm::ago(*t, now)), dim));
            v.push((Line::from(l), (!url.is_empty()).then(|| Target::Url(url.clone()))));
        }
        None => v.push((Line::from(vec![label("Releases"), Span::styled("none published", dim)]), None)),
    }
    // Views and clones over two weeks, where the account may see them: side by side
    // when they fit, else one under the other.
    let mut charts = Vec::new();
    let shown: Vec<(&str, &Traffic)> = [("Views", &a.views), ("Clones", &a.clones)].into_iter().filter_map(|(n, t)| Some((n, t.as_ref()?))).collect();
    if !shown.is_empty() {
        v.push((Line::raw(""), None));
        v.push((Line::from(vec![title("TRAFFIC"), Span::styled("past 14 days".to_string(), dim)]), None));
        let built: Vec<_> = shown.iter().map(|(n, t)| chart(n, t)).collect();
        let together = built.iter().map(|b| b.1 + 4).sum::<usize>() <= w;
        let groups: Vec<Vec<usize>> = if together { vec![(0..built.len()).collect()] } else { (0..built.len()).map(|i| vec![i]).collect() };
        for group in groups {
            let first = v.len();
            let mut x = 0usize;
            let mut rows: Vec<Vec<Span<'static>>> = vec![Vec::new(); CHART_LINES];
            for &i in &group {
                let (lines, width) = &built[i];
                for (row, l) in rows.iter_mut().zip(lines) {
                    let used: usize = row.iter().map(|s| s.content.width()).sum();
                    row.push(Span::raw(" ".repeat(x.saturating_sub(used))));
                    row.extend(l.iter().cloned());
                }
                charts.push(ChartAt { line: first + 1, x: (x + 2 + AXIS_W) as u16, t: shown[i].1.clone() });
                x += width + 4;
            }
            v.extend(rows.into_iter().map(|r| (Line::from(r), None)));
        }
    }
    // The open pull requests and issues, the latest runs.
    let green = P.gh_green;
    v.push((Line::raw(""), None));
    v.push((Line::from(vec![title("PULL REQUESTS"), Span::styled(format!("{} open", open.0.max(a.prs.len() as u64)), dim)]), None));
    if a.prs.is_empty() {
        v.push((Line::styled("  None open.", dim), None));
    }
    for p in &a.prs {
        let icon = if p.draft { (ic.gh[PR_DRAFT], P.dim) } else { (ic.gh[PR], green) };
        let check = match p.checks {
            Checks::Pass => vec![Span::styled(ic.gh[PASS].to_string(), Style::new().fg(green))],
            Checks::Fail => vec![Span::styled(ic.gh[FAIL].to_string(), Style::new().fg(P.error_fg))],
            Checks::Pending => vec![Span::styled(ic.gh[RUNNING].to_string(), Style::new().fg(P.gh_yellow))],
            Checks::None => Vec::new(),
        };
        let mut chips = check;
        if p.draft {
            chips.push(chip("Draft", P.dim));
        }
        v.push(list_row(icon, &format!("#{} {}", p.number, p.title), chips, &format!("{} · {}", p.author, crate::scm::ago_short(p.updated, now)), &p.url, w));
    }
    v.push((Line::raw(""), None));
    v.push((Line::from(vec![title("ISSUES"), Span::styled(format!("{} open", open.1.max(a.issues.len() as u64)), dim)]), None));
    if a.issues.is_empty() {
        v.push((Line::styled("  None open.", dim), None));
    }
    for (i, labels) in &a.issues {
        let chips = labels.iter().take(3).map(|(n, c)| chip(n, *c)).collect();
        v.push(list_row((ic.gh[ISSUE], green), &format!("#{} {}", i.number, i.title), chips, &format!("{} · {}", i.author, crate::scm::ago_short(i.updated, now)), &i.url, w));
    }
    v.push((Line::raw(""), None));
    v.push((Line::from(vec![title("ACTIONS"), Span::styled("latest runs".to_string(), dim)]), None));
    if a.runs.is_empty() {
        v.push((Line::styled("  No runs.", dim), None));
    }
    for r in &a.runs {
        let meta = format!("{} · {}", r.branch, crate::scm::ago_short(r.updated, now));
        v.push(list_row(crate::github::draw::run_icon(r.state), &format!("{} · {}", r.workflow, r.title), Vec::new(), &meta, &r.url, w));
    }
    (v, charts)
}
