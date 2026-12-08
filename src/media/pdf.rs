//! A PDF through poppler's tools (pdfinfo's page sizes, pdftoppm's pages, pdftotext's words and
//! outline), and as a document: its pages laid out, the word under the pointer, the selection.

use super::*;

/// `prog args` with its stdout, or why not (missing, failed, too slow).
fn output(prog: &Path, args: &[String]) -> Result<Vec<u8>, String> {
    let (tx, rx) = channel();
    let (run, args) = (prog.to_path_buf(), args.to_vec());
    std::thread::spawn(move || {
        let _ = tx.send(Command::new(&run).args(&args).stdin(Stdio::null()).stderr(Stdio::piped()).output());
    });
    let name = |p: &Path| p.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
    match rx.recv_timeout(WAIT) {
        Ok(Ok(o)) if o.status.success() => Ok(o.stdout),
        Ok(Ok(o)) => Err(format!("{}: {}", name(prog), String::from_utf8_lossy(&o.stderr).lines().next().unwrap_or("failed"))),
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => Err(format!("{} is not installed (sudo apt install poppler-utils)", name(prog))),
        Ok(Err(e)) => Err(format!("{}: {e}", name(prog))),
        Err(_) => Err(format!("{} took too long", name(prog))),
    }
}

/// A PDF's text, its pages as headings (the Outline lists them), for the text view.
pub fn pdf_text(app: &App, path: &Path) -> Vec<String> {
    let text = match output(&app.media.tool("pdftotext"), &["-layout".into(), path.display().to_string(), "-".into()]) {
        Ok(t) => String::from_utf8_lossy(&t).into_owned(),
        Err(e) => return vec![e],
    };
    let mut lines = vec!["## Page 1".to_string(), String::new()];
    for (i, page) in text.split('\u{c}').enumerate() {
        if i > 0 && !page.trim().is_empty() {
            lines.extend([String::new(), format!("## Page {}", i + 1), String::new()]);
        }
        lines.extend(page.lines().map(|l| l.trim_end().to_string()));
    }
    lines
}

/// pdfinfo: each page's size in points.
pub(super) fn pdf_info(prog: &Path, path: &Path) -> Info {
    let out = String::from_utf8_lossy(&output(prog, &["-f".into(), "1".into(), "-l".into(), "999999".into(), path.display().to_string()])?).into_owned();
    let sizes = parse_sizes(&out);
    if sizes.is_empty() {
        return Err("pdfinfo: no pages".into());
    }
    Ok(sizes)
}

/// "Page    1 size: 612 x 792 pts (letter)" for each page; one "Page size:" for all.
pub(super) fn parse_sizes(out: &str) -> Vec<(f32, f32)> {
    let size = |v: &str| {
        let mut it = v.split_whitespace();
        let w: f32 = it.next()?.parse().ok()?;
        it.next(); // "x"
        Some((w, it.next()?.parse::<f32>().ok()?))
    };
    let each: Vec<(f32, f32)> = out.lines().filter_map(|l| l.strip_prefix("Page")?.split_once("size:").filter(|(n, _)| !n.trim().is_empty()).and_then(|(_, v)| size(v))).collect();
    if !each.is_empty() {
        return each;
    }
    let pages: usize = out.lines().find_map(|l| l.strip_prefix("Pages:")).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
    let one = out.lines().find_map(|l| l.strip_prefix("Page size:")).and_then(size).unwrap_or((612.0, 792.0));
    vec![one; pages]
}

pub(super) fn render_page(prog: &Path, path: &Path, page: usize, dpi: u32) -> Result<RgbaImage, String> {
    let n = (page + 1).to_string();
    let png = output(prog, &["-f".into(), n.clone(), "-l".into(), n, "-r".into(), dpi.to_string(), "-png".into(), path.display().to_string()])?;
    image::load_from_memory_with_format(&png, image::ImageFormat::Png).map(|i| i.to_rgba8()).map_err(|e| format!("pdftoppm: {e}"))
}

/// pdftotext -bbox-layout: a page's words in reading order, each with its box and line.
pub(super) fn page_words(prog: &Path, path: &Path, page: usize) -> Words {
    let n = (page + 1).to_string();
    let html = output(prog, &["-bbox-layout".into(), "-f".into(), n.clone(), "-l".into(), n, path.display().to_string(), "-".into()])?;
    Ok(parse_words(&String::from_utf8_lossy(&html)))
}

/// Every page's words (Find searches the whole document).
pub(super) fn all_words(prog: &Path, path: &Path) -> Result<Vec<Vec<Word>>, String> {
    let html = output(prog, &["-bbox-layout".into(), path.display().to_string(), "-".into()])?;
    Ok(parse_pages(&String::from_utf8_lossy(&html)))
}

pub(super) fn parse_words(html: &str) -> Vec<Word> {
    parse_pages(html).into_iter().next().unwrap_or_default()
}

pub(super) fn parse_pages(html: &str) -> Vec<Vec<Word>> {
    let attr = |tag: &str, k: &str| -> f32 { tag.split(&format!("{k}=\"")).nth(1).and_then(|r| r.split('"').next()).and_then(|v| v.parse().ok()).unwrap_or(0.0) };
    let mut line = 0u32;
    let mut pages: Vec<Vec<Word>> = Vec::new();
    for l in html.lines() {
        let l = l.trim();
        if l.starts_with("<page ") {
            pages.push(Vec::new());
        } else if l.starts_with("<line ") {
            line += 1;
        } else if let Some(rest) = l.strip_prefix("<word ") {
            let (tag, after) = rest.split_once('>').unwrap_or((rest, ""));
            let text = after.strip_suffix("</word>").unwrap_or(after);
            if pages.is_empty() {
                pages.push(Vec::new());
            }
            pages.last_mut().expect("pushed").push(Word { line, b: [attr(tag, "xMin"), attr(tag, "yMin"), attr(tag, "xMax"), attr(tag, "yMax")], text: unescape(text) });
        }
    }
    pages
}

/// pdftohtml -xml: the PDF's outline (bookmarks), as headings at their pages.
pub(super) fn pdf_toc(prog: &Path, path: &Path) -> Vec<Symbol> {
    let args = ["-xml", "-i", "-q", "-stdout", "-f", "1", "-l", "1"].map(String::from);
    let xml = output(prog, &[&args[..], &[path.display().to_string()]].concat()).unwrap_or_default();
    parse_toc(&String::from_utf8_lossy(&xml))
}

pub(super) fn parse_toc(xml: &str) -> Vec<Symbol> {
    let (mut out, mut depth, mut page, mut rest) = (Vec::new(), 0usize, 0usize, xml);
    while let Some(i) = rest.find('<') {
        rest = &rest[i..];
        if let Some(r) = rest.strip_prefix("<outline>") {
            depth += 1;
            rest = r;
        } else if let Some(r) = rest.strip_prefix("</outline>") {
            depth = depth.saturating_sub(1);
            rest = r;
        } else if let Some(r) = rest.strip_prefix("<item") {
            let (tag, after) = r.split_once('>').unwrap_or((r, ""));
            let (text, after) = after.split_once("</item>").unwrap_or((after, ""));
            // An item without a page goes where the one before it does.
            if let Some(n) = tag.split("page=\"").nth(1).and_then(|v| v.split('"').next()).and_then(|v| v.parse::<usize>().ok()) {
                page = n.saturating_sub(1);
            }
            let mut name = String::new();
            let mut in_tag = false;
            for c in text.chars() {
                match c {
                    '<' => in_tag = true,
                    '>' => in_tag = false,
                    c if !in_tag => name.push(c),
                    _ => {}
                }
            }
            let name = unescape(name.split_whitespace().collect::<Vec<_>>().join(" ").as_str());
            if depth > 0 && !name.is_empty() {
                out.push(Symbol { line: page, name, kind: "heading", level: depth });
            }
            rest = after;
        } else {
            rest = &rest[1..];
        }
    }
    out
}

fn unescape(t: &str) -> String {
    t.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&apos;", "'").replace("&amp;", "&")
}

/// The pages one under another, or two a row (side by side), centered.
pub(super) fn layout(sizes: &[(f32, f32)], two: bool) -> Layout {
    let rows: Vec<&[(f32, f32)]> = sizes.chunks(if two { 2 } else { 1 }).collect();
    let row_w = |r: &[(f32, f32)]| r.iter().map(|p| p.0).sum::<f32>() + GAP * r.len().saturating_sub(1) as f32;
    let width = rows.iter().map(|r| row_w(r)).fold(0.0, f32::max);
    let (mut pos, mut y) = (Vec::with_capacity(sizes.len()), 0.0);
    for r in rows {
        let mut x = (width - row_w(r)) / 2.0;
        for (w, _) in r {
            pos.push((x, y));
            x += w + GAP;
        }
        y += r.iter().map(|p| p.1).fold(0.0, f32::max) + GAP;
    }
    (pos, (width, (y - GAP).max(0.0)))
}

/// The first page of the row at `y` (points from the top).
pub(super) fn page_at(pos: &[(f32, f32)], y: f32) -> usize {
    let mut i = pos.iter().rposition(|p| p.1 <= y).unwrap_or(0);
    while i > 0 && pos[i - 1].1 == pos[i].1 {
        i -= 1;
    }
    i
}

/// The document's x at the canvas's left: centered when narrower, panned when wider.
pub(super) fn left_of(doc_w: f32, scale: f32, width: u32, center_x: f32) -> f32 {
    let view = width as f32 / scale;
    if doc_w <= view {
        -(view - doc_w) / 2.0
    } else {
        center_x * (doc_w - view)
    }
}

/// The scale showing two pages a row whole on a `w`×`h` canvas.
pub(super) fn spread_fit(sizes: &[(f32, f32)], (w, h): (u32, u32)) -> f32 {
    let (_, (dw, _)) = layout(sizes, true);
    let row_h = sizes.chunks(2).map(|r| r.iter().map(|p| p.1).fold(0.0, f32::max)).fold(0.0, f32::max);
    (w as f32 / dw.max(1.0)).min(h as f32 / row_h.max(1.0))
}

/// Two pages a row asked for and whole pages fitting at `scale` (fitted when None): the
/// scale fitting them, and whether they show so.
pub(super) fn spread_state(two: bool, sizes: &[(f32, f32)], canvas: (u32, u32), scale: Option<f32>) -> (Option<f32>, bool) {
    let fit = (two && sizes.len() > 1).then(|| spread_fit(sizes, canvas));
    (fit, fit.is_some_and(|t| scale.is_none_or(|s| s <= t * 1.001)))
}

/// The most a PDF zooms: its largest page MAX_PAGE_PX big.
pub(super) fn max_scale(sizes: &[(f32, f32)]) -> f32 {
    (MAX_PAGE_PX / sizes.iter().map(|(w, h)| w * h).fold(1.0, f32::max)).sqrt()
}

pub(super) fn ordered((a, b): (At, At)) -> (At, At) {
    if a <= b { (a, b) } else { (b, a) }
}

/// The selection's text: words joined by spaces, lines by newlines, pages by a blank line.
pub(super) fn selected_text(v: &View) -> String {
    let Some(sel) = v.sel else { return String::new() };
    let (a, b) = ordered(sel);
    let mut out = String::new();
    for page in a.0..=b.0 {
        let Some(Ok(words)) = v.words.get(&page) else { continue };
        let from = if page == a.0 { a.1 } else { 0 };
        let to = if page == b.0 { b.1.min(words.len().saturating_sub(1)) } else { words.len().saturating_sub(1) };
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        let mut last = None;
        for w in words.get(from..=to).unwrap_or_default() {
            match last {
                Some(l) if l == w.line => out.push(' '),
                Some(_) => out.push('\n'),
                None => {}
            }
            out.push_str(&w.text);
            last = Some(w.line);
        }
    }
    out
}

/// The word under (or nearest) screen cell `p`.
pub(super) fn word_at(v: &View, p: Position) -> Option<At> {
    let geo = v.geo?;
    let sizes = v.info.as_ref()?.as_ref().ok()?;
    let (pos, _) = layout(sizes, v.spread);
    let px = f32::from(p.x.saturating_sub(geo.area.x)) * f32::from(geo.cell.0) + f32::from(geo.cell.0) / 2.0;
    let py = f32::from(p.y.saturating_sub(geo.area.y)) * f32::from(geo.cell.1) + f32::from(geo.cell.1) / 2.0;
    let (x, y) = (geo.left + px / geo.scale, geo.scroll + py / geo.scale);
    let gap = |lo: f32, hi: f32, at: f32| (lo - at).max(at - hi).max(0.0);
    // The page under it, or the nearest.
    let page = (0..pos.len()).min_by(|&a, &b| {
        let d = |i: usize| gap(pos[i].0, pos[i].0 + sizes[i].0, x) + gap(pos[i].1, pos[i].1 + sizes[i].1, y);
        d(a).total_cmp(&d(b))
    })?;
    let words = v.words.get(&page)?.as_ref().ok()?;
    let (xu, yu) = (x - pos[page].0, y - pos[page].1);
    let best = words.iter().enumerate().min_by(|(_, a), (_, b)| {
        let d = |w: &Word| gap(w.b[1], w.b[3], yu) * 4.0 + gap(w.b[0], w.b[2], xu);
        d(a).total_cmp(&d(b))
    })?;
    Some((page, best.0))
}
