//! The tab drawn: its bar, the picture or the pages (composed, tiled, kept as Kitty pictures), the
//! scrollbar.

use super::*;

/// The picture of `src` (`ppu` of its pixels a unit, `units` big) at `scale` screen
/// pixels a unit around `center`, on a `w`×`h` canvas of `bg`.
pub(super) fn compose(src: &RgbaImage, ppu: f32, units: (f32, f32), scale: f32, center: (f32, f32), (w, h): (u32, u32), bg: Rgba<u8>) -> RgbaImage {
    let mut canvas = RgbaImage::from_pixel(w, h, bg);
    let (vw, vh) = (w as f32 / scale, h as f32 / scale);
    let start = |c: f32, total: f32, view: f32| if view >= total { 0.0 } else { (c * total - view / 2.0).clamp(0.0, total - view) };
    let (ux, uy) = (start(center.0, units.0, vw), start(center.1, units.1, vh));
    let (uw, uh) = (vw.min(units.0 - ux), vh.min(units.1 - uy));
    let (tw, th) = (((uw * scale).round() as u32).clamp(1, w), ((uh * scale).round() as u32).clamp(1, h));
    paste(&mut canvas, src, ppu, (ux, uy, uw, uh), ((w - tw) / 2, (h - th) / 2, tw, th));
    canvas
}

/// Units `(ux, uy, uw, uh)` of `src` (`ppu` pixels a unit) scaled onto `to` of `canvas`.
fn paste(canvas: &mut RgbaImage, src: &RgbaImage, ppu: f32, (ux, uy, uw, uh): (f32, f32, f32, f32), (tx, ty, tw, th): (u32, u32, u32, u32)) {
    if tw == 0 || th == 0 || src.width() == 0 || src.height() == 0 {
        return;
    }
    let (sx, sy) = (((ux * ppu) as u32).min(src.width() - 1), ((uy * ppu) as u32).min(src.height() - 1));
    let (sw, sh) = (((uw * ppu) as u32).clamp(1, src.width() - sx), ((uh * ppu) as u32).clamp(1, src.height() - sy));
    let part = imageops::crop_imm(src, sx, sy, sw, sh).to_image();
    // Pixel art enlarged stays crisp; otherwise a sharp filter (text on a page stays legible).
    let filter = if tw > sw * 2 { imageops::FilterType::Nearest } else { imageops::FilterType::CatmullRom };
    imageops::overlay(canvas, &imageops::resize(&part, tw, th, filter), i64::from(tx), i64::from(ty));
}

/// The pages (scaled; None: a blank page while it comes) on a `w`×`h` canvas whose top
/// left is the document's pixel `origin`, the boxes in `lit` tinted.
#[allow(clippy::too_many_arguments)]
fn compose_pages(pages: &[Shown], sizes: &[(f32, f32)], pos: &[(f32, f32)], scale: f32, origin: (i64, i64), (w, h): (u32, u32), bg: Rgba<u8>, lit: &[Lit]) -> RgbaImage {
    let mut canvas = RgbaImage::from_pixel(w, h, bg);
    let px = |u: f32| (u * scale).round() as i64;
    for (i, img) in pages {
        let (x0, y0) = (px(pos[*i].0) - origin.0, px(pos[*i].1) - origin.1);
        match img {
            Some(img) => imageops::replace(&mut canvas, &**img, x0, y0),
            None => tint_rect(&mut canvas, (x0, y0, px(sizes[*i].0), px(sizes[*i].1)), |p| *p = Rgba([255, 255, 255, 255])),
        }
        // The selection and Find's matches over their words.
        for (_, b, tint) in lit.iter().filter(|(p, ..)| p == i) {
            let r = (x0 + px(b[0]), y0 + px(b[1]), px(b[2]) - px(b[0]), px(b[3]) - px(b[1]));
            tint_rect(&mut canvas, r, |p| {
                for c in 0..3 {
                    p[c] = ((u16::from(p[c]) * 3 + u16::from(tint[c]) * 2) / 5) as u8;
                }
            });
        }
    }
    canvas
}

/// `f` over the pixels of `(x, y, w, h)` on `canvas` (clipped to it).
fn tint_rect(canvas: &mut RgbaImage, (x, y, w, h): (i64, i64, i64, i64), f: impl Fn(&mut Rgba<u8>)) {
    let (cw, ch) = (i64::from(canvas.width()), i64::from(canvas.height()));
    for yy in y.max(0)..(y + h).min(ch) {
        for xx in x.max(0)..(x + w).min(cw) {
            f(canvas.get_pixel_mut(xx as u32, yy as u32));
        }
    }
}

fn size_label(n: u64) -> String {
    match n {
        n if n >= 1 << 20 => format!("{:.1} MB", n as f64 / (1 << 20) as f64),
        n if n >= 1 << 10 => format!("{} KB", n >> 10),
        n => format!("{n} bytes"),
    }
}

fn digest(parts: impl std::hash::Hash) -> u64 {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    parts.hash(&mut h);
    h.finish()
}

/// The tab: a bar (what it is, the zoom, a PDF's page, the views), then the picture or
/// the pages (with their scrollbar).
#[allow(clippy::too_many_arguments)]
pub fn draw(app: &mut App, f: &mut Frame, g: usize, key: &str, path: &Path, kind: Kind, body: Rect) {
    fill(f, body, P.editor_bg);
    if body.height < 3 || body.width < 20 {
        return;
    }
    let bar = Rect::new(body.x, body.y, body.width, 1);
    // A PDF keeps the last column for its scrollbar.
    let sb_w = u16::from(kind == Kind::Pdf);
    let area = Rect::new(body.x, body.y + 1, body.width - sb_w, body.height - 1);
    let gfx = app.media.gfx.get_or_insert_with(crate::ui::graphics::Graphics::new);
    gfx.refresh_size();
    let cell = gfx.cell();
    let (pw, ph) = (u32::from(area.width) * u32::from(cell.0), u32::from(area.height) * u32::from(cell.1));
    let tiles = kind == Kind::Pdf && gfx.tiles();
    let v = view(app, key, path, kind);
    let sizes = v.info.as_ref().and_then(|i| i.as_ref().ok()).cloned();
    let units = match (&v.img, &sizes) {
        (Some(Ok((_, s))), _) => Some((s.0 as f32, s.1 as f32)),
        (_, Some(s)) => Some(layout(s, false).1),
        _ => None,
    };
    // Fitted: a picture whole; a PDF's pages to the width (read by scrolling), or two
    // whole pages a row. Zoomed past that, two pages go back to one.
    let (two_fit, spread) = sizes.as_deref().map_or((None, false), |s| spread_state(v.two, s, (pw, ph), v.scale));
    let fit_scale = match (spread, units) {
        (true, _) => two_fit.unwrap_or(1.0),
        (_, Some((w, h))) => if kind == Kind::Pdf { pw as f32 / w } else { (pw as f32 / w).min(ph as f32 / h) }.max(0.001),
        _ => 1.0,
    };
    v.fit = fit_scale;
    let scale = v.scale.unwrap_or(fit_scale);
    let (center, turn, mtime) = (v.center, v.turn, v.mtime);
    let model = v.mesh.as_ref().and_then(|m| m.as_ref().ok()).cloned();
    let (pos, (doc_w, total)) = sizes.as_deref().map_or((Vec::new(), (0.0, 0.0)), |s| layout(s, spread));
    // One page or two a row: the view stays at its page (unless moved since).
    if spread != v.spread && !pos.is_empty() && v.geo.is_none_or(|g| g.scroll == v.scroll) {
        v.scroll = pos[v.now.min(pos.len() - 1)].1;
    }
    v.spread = spread;
    let view_h = ph as f32 / scale;
    let max_scroll = (total - view_h).max(0.0);
    v.scroll = v.scroll.clamp(0.0, max_scroll);
    let mut scroll = v.scroll;
    let mut left = left_of(doc_w, scale, pw, center.0);
    // The terminal's tiles move by whole cells.
    if tiles {
        let snap = |u: f32, c: u16| (u * scale / f32::from(c)).round() * f32::from(c) / scale;
        (left, scroll) = (snap(left, cell.0), snap(scroll, cell.1));
    }
    let n_pages = sizes.as_ref().map_or(0, Vec::len);
    let page = if pos.is_empty() { 0 } else { page_at(&pos, scroll + view_h * 0.3) };
    v.now = page;
    v.geo = Some(Geo { area, cell, scale, left, scroll });
    // The bar: name, size, kind, bytes, zoom (100%: a picture's own pixels, a page at 96 dpi).
    let name = path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
    let bytes = std::fs::metadata(path).map_or(String::new(), |m| size_label(m.len()));
    let pct = (scale * if kind == Kind::Pdf { 72.0 / 96.0 } else { 1.0 } * 100.0).round() as u32;
    let what = match (kind, units, &sizes) {
        (Kind::Image, Some((w, h)), _) => format!("{name} · {w}×{h} · {} · {bytes}", path.extension().map_or(String::new(), |e| e.to_string_lossy().to_uppercase())),
        (Kind::Pdf, _, Some(s)) if spread && page + 1 < n_pages => format!("{name} · pages {}–{} of {n_pages} · {bytes}", page + 1, page + 2),
        (Kind::Pdf, _, Some(s)) => format!("{name} · page {} of {n_pages} · {}×{} pt · {bytes}", page + 1, s[page].0, s[page].1),
        (Kind::Stl, ..) if model.is_some() => format!("{name} · {} · {bytes}", model.as_ref().map_or(String::new(), |m| m.info())),
        _ => format!("{name} · {bytes}"),
    };
    use crate::ui::kit::{self, Look};
    // A model has no size of its own: its zoom is to the view, and Reset turns it back too.
    let stl = kind == Kind::Stl;
    let mut buttons: Vec<(String, Option<Hit>)> = vec![("−".into(), Some(Hit::ZoomOut)), (format!(" {pct}% "), None), ("+".into(), Some(Hit::ZoomIn)), ((if stl { "Reset" } else { "Fit" }).into(), Some(Hit::Fit))];
    if !stl {
        buttons.push(("1:1".into(), Some(Hit::Actual)));
    }
    if kind == Kind::Pdf {
        buttons.extend([("‹".into(), Some(Hit::Prev)), ("›".into(), Some(Hit::Next)), ("2 pages".into(), Some(Hit::Two))]);
    }
    row(f, bar, P.widget_bg, vec![]);
    // How to show the file (the one shown in the main colours), then the tools left of it.
    let views = buttons_for(path);
    let items: Vec<(&str, Look)> = views.iter().map(|(l, how)| (*l, if *how == As::Main { Look::Primary } else { Look::Secondary })).collect();
    let (rects, mut x) = kit::button_row_end(f, Rect::new(bar.x, bar.y, bar.width.saturating_sub(1), 1), &items, P.widget_bg);
    app.ui.view_btns.extend(rects.into_iter().zip(views.iter()).filter(|(r, _)| !r.is_empty()).map(|(r, (_, how))| (r, *how)));
    x = x.saturating_sub(1);
    for (label, hit) in buttons.iter().rev() {
        let w = if hit.is_some() { kit::tool_w(label) } else { label.width() as u16 };
        if x < bar.x + w {
            break;
        }
        x -= w;
        let r = Rect::new(x, bar.y, w, 1);
        match hit {
            Some(h) => {
                let on = *h == Hit::Two && app.media.views.get(key).is_some_and(|v| v.two);
                kit::button(f, r, label, if on { Look::Primary } else { Look::Secondary }, P.widget_bg, false);
                app.media.hits.push((r, *h));
            }
            None => f.render_widget(Span::styled(label.clone(), Style::new().fg(P.editor_fg).bg(P.widget_bg)), r),
        }
        x = x.saturating_sub(1);
    }
    let room = x.saturating_sub(bar.x + 1) as usize;
    f.render_widget(Line::from(Span::styled(format!(" {}", fit(&what, room)), Style::new().fg(P.widget_fg))), Rect::new(bar.x, bar.y, (room + 1) as u16, 1));
    let bg = crate::ui::graphics::pixel(P.editor_bg);
    let slot = 10 + g % 4;
    match (kind, units, sizes) {
        (Kind::Image, Some(u), _) => {
            let Some(Some(Ok((src, size)))) = app.media.views.get(key).map(|v| v.img.clone()) else { return };
            let ppu = src.width() as f32 / size.0 as f32;
            // The file's mtime too: a picture decoded again may sit where the old one did.
            let key_d = digest((key, mtime, Arc::as_ptr(&src) as usize, scale.to_bits(), center.0.to_bits(), center.1.to_bits(), (pw, ph), bg.0));
            picture(app, f, area, slot, key_d, |w, h| compose(&src, ppu, u, scale, center, (w, h), bg));
        }
        (Kind::Pdf, Some(_), Some(sizes)) => {
            // The pages asked for at the resolution the view needs (in steps of 24 dpi,
            // 36 to 300), each as drawn so far meanwhile.
            let dpi = ((72.0 * scale / 24.0).ceil() as u32 * 24).clamp(36, 300);
            let mut lit = find_hits(app, g, key);
            let v = app.media.views.get(key).expect("started");
            if let Some(sel) = v.sel {
                let (a, b) = ordered(sel);
                let tint = crate::ui::graphics::pixel(P.focus_border);
                for p in a.0..=b.0 {
                    let words = v.words.get(&p).and_then(|w| w.as_ref().ok()).map_or(&[][..], Vec::as_slice);
                    let (lo, hi) = (if p == a.0 { a.1 } else { 0 }, if p == b.0 { b.1 } else { usize::MAX });
                    lit.extend(words.iter().enumerate().filter(|(i, _)| *i >= lo && *i <= hi).map(|(_, w)| (p, w.b, tint)));
                }
            }
            let origin = ((left * scale).round() as i64, (scroll * scale).round() as i64);
            if tiles {
                let doc_px = ((doc_w * scale).ceil() as i64, (total * scale).ceil() as i64);
                let made_for = digest((scale.to_bits(), spread, cell, bg.0));
                draw_tiles(app, f, area, (key, path), (&sizes, &pos), scale, (origin, doc_px), dpi, (&lit, bg), made_for);
            } else {
                // One picture of the view, made again as it moves (half-blocks are cheap).
                let seen: Vec<usize> = (0..n_pages).filter(|&i| pos[i].1 < scroll + view_h && pos[i].1 + sizes[i].1 > scroll).collect();
                let srcs: Vec<Source> = seen.iter().map(|&i| (i, want_page(app, key, path, i, dpi))).collect();
                let after = seen.last().map_or(0, |l| l + 1);
                for i in after..(after + if spread { 2 } else { 1 }).min(n_pages) {
                    want_page(app, key, path, i, dpi);
                }
                let v = app.media.views.get_mut(key).expect("started");
                let shown: Vec<Shown> = srcs.iter().map(|(i, s)| (*i, s.as_ref().map(|s| scaled(v, *i, s, sizes[*i], scale)))).collect();
                let ptrs: Vec<(usize, usize)> = shown.iter().map(|(i, s)| (*i, s.as_ref().map_or(0, |a| Arc::as_ptr(a) as usize))).collect();
                let key_d = digest((key, mtime, &ptrs, scale.to_bits(), origin, spread, (pw, ph), bg.0, lit.iter().map(|(p, b, t)| (*p, b.map(f32::to_bits), t.0)).collect::<Vec<_>>()));
                picture(app, f, area, slot, key_d, |w, h| compose_pages(&shown, &sizes, &pos, scale, origin, (w, h), bg, &lit));
            }
            // The scrollbar, in points.
            let track = Rect::new(area.right(), area.y, 1, area.height);
            let geo = crate::ui::decor::ScrollGeo { total: total.ceil() as usize, view: view_h as usize, off: scroll as usize, max_off: max_scroll as usize };
            crate::ui::scrollbar(app, f, track, ScrollTarget::Media(g), geo);
        }
        (Kind::Stl, ..) if model.is_some() => {
            let Some(mesh) = model else { return };
            // Drawn by a job, one at a time, the view as it is when it starts (turned on
            // while it draws: the last picture stays until the next comes). At most
            // MAX_SIDE long: the terminal stretches it.
            let k = (MAX_SIDE as f32 / pw.max(ph).max(1) as f32).min(1.0);
            let size = ((pw as f32 * k) as u32, (ph as f32 * k) as u32);
            // The file's mtime too: a model read again may sit where the old one did.
            let want = digest((key, mtime, Arc::as_ptr(&mesh) as usize, turn.0.to_bits(), turn.1.to_bits(), scale.to_bits(), size, bg.0));
            let enabled = app.media.gfx.as_ref().is_some_and(|g| g.enabled());
            let Some(v) = app.media.views.get_mut(key) else { return };
            if enabled && !app.media.drawing.contains(key) && !v.shots.iter().any(|s| s.0 == want) {
                app.media.drawing.insert(key.to_string());
                let (tx, k) = (app.media.tx.clone(), key.to_string());
                app.media.jobs += 1;
                std::thread::spawn(move || {
                    // A panic answers too (else the tab would wait for ever).
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| stl::render(&mesh, size, turn, scale, bg))).map_err(|_| "could not draw it (a bug in termcode)".to_string());
                    let _ = tx.send(Msg::Shot(k, want, r));
                });
            }
            // This view's picture, else the newest meanwhile; without pictures here: the
            // line pictures get.
            let shot = v.shots.iter().find(|s| s.0 == want).or(v.shots.last()).cloned();
            if shot.is_some() || !enabled {
                let at = shot.as_ref().map_or(0, |s| s.0);
                picture(app, f, area, slot, at, |w, h| shot.map_or_else(|| RgbaImage::new(w, h), |s| (*s.1).clone()));
            }
        }
        _ => {
            let e = match app.media.views.get(key) {
                Some(View { img: Some(Err(e)), .. }) | Some(View { info: Some(Err(e)), .. }) | Some(View { mesh: Some(Err(e)), .. }) => e.clone(),
                _ => "Loading…".into(),
            };
            let w = e.width() as u16;
            f.render_widget(Span::styled(fit(&e, area.width as usize), Style::new().fg(P.dim)), Rect::new(area.x + area.width.saturating_sub(w) / 2, area.y + area.height / 2, w.min(area.width), 1));
        }
    }
}

/// A PDF as tiles the terminal keeps (Kitty): each made and sent once (PNG), the view
/// then placeholder cells pointing into them, so scrolling sends cells, not pixels. The
/// tiles over the view first, then a row above and below ahead (two a frame).
#[allow(clippy::too_many_arguments)]
fn draw_tiles(app: &mut App, f: &mut Frame, area: Rect, (key, path): (&str, &Path), (sizes, pos): Pages, scale: f32, (origin, doc_px): ((i64, i64), (i64, i64)), dpi: u32, (lit, bg): (&[Lit], Rgba<u8>), made_for: u64) {
    let Some(cell) = app.media.gfx.as_ref().map(|g| g.cell()) else { return };
    let (cw, ch) = (i64::from(cell.0), i64::from(cell.1));
    let (tw, th) = (i64::from(TILE.0) * cw, i64::from(TILE.1) * ch);
    let (x0, x1) = (origin.0.max(0), (origin.0 + i64::from(area.width) * cw).min(doc_px.0));
    let (y0, y1) = (origin.1.max(0), (origin.1 + i64::from(area.height) * ch).min(doc_px.1));
    if let Some(v) = app.media.views.get_mut(key) {
        if v.tiles_of != made_for {
            app.media.trash.extend(v.tiles.drain().map(|(_, (id, _))| id));
            (v.tiles_of, v.scaled) = (made_for, Vec::new());
        }
    }
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let (cols, rows) = (x0 / tw..=(x1 - 1) / tw, y0 / th..=(y1 - 1) / th);
    let mut want: Vec<(i64, i64, bool)> = rows.clone().flat_map(|ty| cols.clone().map(move |tx| (tx, ty, true))).collect();
    for ty in [rows.end() + 1, rows.start() - 1] {
        if ty >= 0 && ty * th < doc_px.1 {
            want.extend(cols.clone().map(|tx| (tx, ty, false)));
        }
    }
    let px = |u: f32| (u * scale).round() as i64;
    let meets = |a: (i64, i64, i64, i64), b: (i64, i64, i64, i64)| a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3;
    let (mut seq, mut ahead) = (String::new(), 0);
    for (tx, ty, needed) in want {
        let r = (tx * tw, ty * th, tw, th);
        let pages: Vec<usize> = (0..pos.len()).filter(|&i| meets(r, (px(pos[i].0), px(pos[i].1), px(sizes[i].0), px(sizes[i].1)))).collect();
        let srcs: Vec<Source> = pages.iter().map(|&i| (i, want_page(app, key, path, i, dpi))).collect();
        // Ahead only what is ready (a blank page made now would be made again soon).
        if !needed && (ahead >= 2 || srcs.iter().any(|(_, s)| s.is_none())) {
            continue;
        }
        let Some(v) = app.media.views.get_mut(key) else { return };
        let shown: Vec<Shown> = srcs.iter().map(|(i, s)| (*i, s.as_ref().map(|s| scaled(v, *i, s, sizes[*i], scale)))).collect();
        let here: Vec<Lit> = lit
            .iter()
            .filter(|(p, b, _)| pages.contains(p) && meets(r, (px(pos[*p].0) + px(b[0]), px(pos[*p].1) + px(b[1]), px(b[2]) - px(b[0]) + 1, px(b[3]) - px(b[1]) + 1)))
            .copied()
            .collect();
        let k = digest((shown.iter().map(|(i, s)| (*i, s.as_ref().map_or(0, |a| Arc::as_ptr(a) as usize))).collect::<Vec<_>>(), here.iter().map(|(p, b, t)| (*p, b.map(f32::to_bits), t.0)).collect::<Vec<_>>()));
        if v.tiles.get(&(tx, ty)).is_some_and(|t| t.1 == k) {
            continue;
        }
        let img = compose_pages(&shown, sizes, pos, scale, (r.0, r.1), (tw as u32, th as u32), bg, &here);
        let id = app.media.new_id();
        let Some(gfx) = app.media.gfx.as_ref() else { return };
        seq.push_str(&gfx.transmit(id, &img, TILE.0, TILE.1));
        let Some(v) = app.media.views.get_mut(key) else { return };
        if let Some((old, _)) = v.tiles.insert((tx, ty), (id, k)) {
            app.media.trash.push(old);
        }
        ahead += usize::from(!needed);
    }
    let Some(v) = app.media.views.get_mut(key) else { return };
    // The farthest go past TILES_KEPT.
    if v.tiles.len() > TILES_KEPT {
        let mid = ((x0 + x1) / 2 / tw, (y0 + y1) / 2 / th);
        let mut far: Vec<((i64, i64), u32)> = v.tiles.iter().map(|(k, t)| (*k, t.0)).collect();
        far.sort_by_key(|(k, _)| std::cmp::Reverse((k.0 - mid.0).abs() + (k.1 - mid.1).abs()));
        for (k, id) in far.into_iter().take(v.tiles.len() - TILES_KEPT) {
            v.tiles.remove(&k);
            app.media.trash.push(id);
        }
    }
    // The cells: each a placeholder for its part of its tile.
    let buf = f.buffer_mut();
    for y in 0..area.height {
        for x in 0..area.width {
            let (dx, dy) = (origin.0 + i64::from(x) * cw, origin.1 + i64::from(y) * ch);
            if dx < 0 || dy < 0 || dx >= doc_px.0 || dy >= doc_px.1 {
                continue;
            }
            let Some(&(id, _)) = v.tiles.get(&(dx / tw, dy / th)) else { continue };
            let (sym, fg) = crate::ui::graphics::placeholder(id, ((dy % th) / ch) as u16, ((dx % tw) / cw) as u16);
            buf[(area.x + x, area.y + y)].set_symbol(&sym).set_fg(fg);
        }
    }
    // The new tiles go out ahead of the cells showing them.
    if !seq.is_empty() {
        let c = &mut buf[(area.x, area.y)];
        let sym = format!("{seq}{}", c.symbol());
        c.set_symbol(&sym);
    }
    crate::ui::graphics::mark_drawn(area);
}

/// A cell's size in pixels where pictures go to the terminal as Kitty images; None
/// elsewhere (their stand-ins are drawn in cells).
pub fn pixel_cell(app: &mut App) -> Option<(u16, u16)> {
    let gfx = app.media.gfx.get_or_insert_with(crate::ui::graphics::Graphics::new);
    gfx.refresh_size();
    gfx.tiles().then(|| gfx.cell())
}

/// `img` (`area`'s cells' pixels) shown in `area` as slot `slot`'s picture: sent when its
/// pixels changed (a new image id; the one before goes a frame later, so nothing blinks),
/// then placeholder cells over `row_bg` (what its clear pixels show).
pub fn show_pixels(app: &mut App, f: &mut Frame, slot: &str, area: Rect, img: &RgbaImage, row_bg: &dyn Fn(u16) -> ratatui::style::Color) {
    let d = digest(img.as_raw());
    let (id, seq) = match app.media.swaps.get(slot) {
        Some(&(id, had)) if had == d => (id, String::new()),
        old => {
            let old = old.map(|o| o.0);
            let id = app.media.new_id();
            let Some(gfx) = app.media.gfx.as_ref() else { return };
            let seq = gfx.transmit(id, img, area.width, area.height);
            app.media.trash.extend(old);
            app.media.swaps.insert(slot.to_string(), (id, d));
            (id, seq)
        }
    };
    let buf = f.buffer_mut();
    for y in 0..area.height {
        for x in 0..area.width {
            let (sym, fg) = crate::ui::graphics::placeholder(id, y, x);
            buf[(area.x + x, area.y + y)].set_symbol(&sym).set_fg(fg).set_bg(row_bg(y));
        }
    }
    if !seq.is_empty() {
        let c = &mut buf[(area.x, area.y)];
        let sym = format!("{seq}{}", c.symbol());
        c.set_symbol(&sym);
    }
    crate::ui::graphics::mark_drawn(area);
}

/// A cell's size in pixels (pictures are sized by it).
pub fn cell(app: &mut App) -> (u16, u16) {
    let gfx = app.media.gfx.get_or_insert_with(crate::ui::graphics::Graphics::new);
    gfx.refresh_size();
    gfx.cell()
}

/// A picture kept in the terminal whole by `key` (Kitty), `cols`×`rows` cells: its image
/// id, and the sequence sending it when new (to go out with this frame); its pixels from
/// `make(w, h)`, once. None: no Kitty graphics here.
pub fn kept(app: &mut App, key: u64, cells: (u16, u16), make: impl FnOnce((u32, u32)) -> Option<RgbaImage>) -> Option<(u32, String)> {
    keep(app, key, cells, make, false)
}

/// A frame of a moving picture (an animated GIF), kept as `kept` keeps a picture but
/// apart: its frames come round again, and must not push the still ones out.
pub fn kept_frame(app: &mut App, key: u64, cells: (u16, u16), make: impl FnOnce((u32, u32)) -> Option<RgbaImage>) -> Option<(u32, String)> {
    keep(app, key, cells, make, true)
}

fn keep(app: &mut App, key: u64, (cols, rows): (u16, u16), make: impl FnOnce((u32, u32)) -> Option<RgbaImage>, frame: bool) -> Option<(u32, String)> {
    let (tiles, cell) = app.media.gfx.as_ref().map(|g| (g.tiles(), g.cell()))?;
    if !tiles {
        return None;
    }
    let held = if frame { &app.media.frames } else { &app.media.kept };
    if let Some(&(id, _)) = held.get(&key) {
        return Some((id, String::new()));
    }
    let img = make((u32::from(cols) * u32::from(cell.0), u32::from(rows) * u32::from(cell.1)))?;
    // ponytail: all go at once past 128 pictures or 8M pixels (32 MB in the terminal); the
    // chrome's icons and caps are a few dozen small ones, a README has a few big ones.
    // Frames: 2048 or 48M pixels (a few moving pictures' every frame).
    let (most, budget) = if frame { (2048, 48u64 << 20) } else { (128, 8 << 20) };
    let px = img.width() * img.height();
    let store = if frame { &mut app.media.frames } else { &mut app.media.kept };
    let sum: u64 = store.values().map(|&(_, n)| u64::from(n)).sum();
    if store.len() >= most || sum + u64::from(px) > budget {
        let old: Vec<u32> = store.drain().map(|(_, (id, _))| id).collect();
        app.media.trash.extend(old);
    }
    let id = app.media.new_id();
    let seq = app.media.gfx.as_ref()?.transmit(id, &img, cols, rows);
    let store = if frame { &mut app.media.frames } else { &mut app.media.kept };
    store.insert(key, (id, px));
    Some((id, seq))
}

/// The tiles replaced a frame ago leave the terminal (ui::draw, each frame).
pub fn flush(app: &mut App, f: &mut Frame) {
    let ids = std::mem::replace(&mut app.media.trash_old, std::mem::take(&mut app.media.trash));
    let Some(gfx) = app.media.gfx.as_ref().filter(|_| !ids.is_empty()) else { return };
    let seq: String = ids.iter().map(|&id| gfx.delete(id)).collect();
    let area = f.area();
    let c = &mut f.buffer_mut()[(area.x, area.y)];
    let sym = format!("{seq}{}", c.symbol());
    c.set_symbol(&sym);
    crate::ui::graphics::mark_drawn(Rect::new(area.x, area.y, 1, 1));
}

/// `make(w, h)` drawn into `area` (a graphics slot), remade only when `key` changes.
fn picture(app: &mut App, f: &mut Frame, area: Rect, slot: usize, key: u64, make: impl FnOnce(u32, u32) -> RgbaImage) {
    let gfx = app.media.gfx.as_mut().expect("made in draw");
    if gfx.enabled() {
        gfx.raw(f, area, slot, key, make);
    } else {
        f.render_widget(Line::styled(" Pictures do not show in this terminal (TERMCODE_GRAPHICS=text).", Style::new().fg(P.dim)), area);
    }
}

fn buttons_for(path: &Path) -> Vec<(&'static str, As)> {
    buttons(path, false)
}
