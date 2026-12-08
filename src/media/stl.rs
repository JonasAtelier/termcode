//! STL files (binary and ASCII): their triangles parsed from bytes (no I/O here), and a
//! small software rasterizer drawing them shaded (media/mod.rs shows the picture).

use image::{Rgba, RgbaImage};

/// The angle a model is first seen from (degrees): its front and right side, from above.
const YAW0: f32 = -45.0;
const PITCH0: f32 = 30.0;
/// The light a face turned away from the eye still gets; the light's direction (a unit
/// vector a little up and left of the eye: a cube's three faces in view all differ); the
/// model's colour (STL has none).
const AMBIENT: f32 = 0.25;
const LIGHT: [f32; 3] = [-0.183, 0.365, 0.913];
const MODEL: [f32; 3] = [176.0, 188.0, 208.0];

/// A model: its triangles (x, y, z three times) centred and scaled into the unit sphere,
/// its bounding box's size in the file's units (STL has none), the triangles dropped for a
/// NaN or infinite coordinate.
pub struct Mesh {
    pub tris: Vec<[f32; 9]>,
    pub size: [f64; 3],
    pub skipped: usize,
}

impl Mesh {
    /// "12 triangles · 2×3×4" (and how many were skipped).
    pub fn info(&self) -> String {
        let num = |v: f64| {
            if v >= 1e6 || (v > 0.0 && v < 1e-3) {
                return format!("{v:.2e}");
            }
            let s = format!("{v:.3}");
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        };
        let n = self.tris.len();
        let mut s = format!("{n} triangle{} · {}×{}×{}", if n == 1 { "" } else { "s" }, num(self.size[0]), num(self.size[1]), num(self.size[2]));
        if self.skipped > 0 {
            s.push_str(&format!(" · {} skipped (NaN or infinite)", self.skipped));
        }
        s
    }
}

/// A binary or an ASCII STL file's model. Binary when its length is exactly what its
/// header's triangle count makes it (many binary files start with "solid" too), else ASCII
/// when it starts with "solid"; anything else is an error, never a guess (bytes past the
/// triangles too: the length is what tells binary from ASCII).
pub fn parse(b: &[u8]) -> Result<Mesh, String> {
    let n = b.get(80..84).and_then(|h| h.try_into().ok()).map_or(0, |h| u64::from(u32::from_le_bytes(h)));
    let tris = if b.len() >= 84 && 84 + 50 * n == b.len() as u64 {
        // Each: a normal (not needed), three vertices, two bytes of attributes.
        b[84..].chunks_exact(50).map(|t| std::array::from_fn(|i| f32::from_le_bytes([t[12 + 4 * i], t[13 + 4 * i], t[14 + 4 * i], t[15 + 4 * i]]))).collect()
    } else if b.trim_ascii_start().get(..5).is_some_and(|s| s.eq_ignore_ascii_case(b"solid")) {
        ascii(b)?
    } else if b.len() < 84 {
        return Err("not an STL file: too short".into());
    } else {
        let (want, has) = (84 + 50 * n, b.len() as u64);
        let how = if has < want { "cut short" } else { "longer than its header says" };
        return Err(format!("not an STL file, or {how}: its header says {n} triangles ({want} bytes), the file has {has}"));
    };
    fit(tris)
}

/// An ASCII file's triangles: "vertex x y z" three times a loop; the rest (names, the
/// normals) is not needed.
fn ascii(b: &[u8]) -> Result<Vec<[f32; 9]>, String> {
    let mut words = b.split(u8::is_ascii_whitespace).filter(|w| !w.is_empty());
    let (mut out, mut t, mut k) = (Vec::new(), [0f32; 9], 0);
    while let Some(w) = words.next() {
        if w.eq_ignore_ascii_case(b"vertex") {
            for c in &mut t[k..k + 3] {
                *c = words.next().and_then(|w| std::str::from_utf8(w).ok()?.parse().ok()).ok_or("ASCII STL: a vertex without three numbers")?;
            }
            k += 3;
            if k == 9 {
                out.push(t);
                k = 0;
            }
        } else if w.eq_ignore_ascii_case(b"endloop") {
            k = 0;
        }
    }
    Ok(out)
}

/// The triangles with finite coordinates only, centred and scaled into the unit sphere (the
/// renderer never meets a huge or infinite number; any angle fits).
fn fit(mut tris: Vec<[f32; 9]>) -> Result<Mesh, String> {
    let all = tris.len();
    tris.retain(|t| t.iter().all(|c| c.is_finite()));
    let skipped = all - tris.len();
    if tris.is_empty() {
        return Err(if skipped > 0 { "no triangle with finite coordinates" } else { "no triangles" }.into());
    }
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for t in &tris {
        for (i, &c) in t.iter().enumerate() {
            (lo[i % 3], hi[i % 3]) = (lo[i % 3].min(f64::from(c)), hi[i % 3].max(f64::from(c)));
        }
    }
    let size: [f64; 3] = std::array::from_fn(|i| hi[i] - lo[i]);
    let mid: [f64; 3] = std::array::from_fn(|i| (hi[i] + lo[i]) / 2.0);
    let r = (size.iter().map(|s| s * s).sum::<f64>().sqrt() / 2.0).max(f64::MIN_POSITIVE);
    for t in &mut tris {
        for (i, c) in t.iter_mut().enumerate() {
            *c = ((f64::from(*c) - mid[i % 3]) / r) as f32;
        }
    }
    Ok(Mesh { tris, size, skipped })
}

/// The model turned `turn` degrees (yaw, pitch) from its first angle, `zoom` times its
/// fitted size, on a `w`×`h` canvas of `bg`: seen straight on (orthographic), the nearest
/// face over each pixel (a z-buffer), lit from near the eye (Lambert) plus some ambient.
// ponytail: one thread scanning each triangle's box, no way to stop it: slivers across the
// view or a hostile file (millions of view-sized triangles) keep a core busy for minutes,
// that tab's next picture waiting. Split rows across threads and check a cancel flag per
// triangle batch if that bites.
pub fn render(m: &Mesh, (w, h): (u32, u32), turn: (f32, f32), zoom: f32, bg: Rgba<u8>) -> RgbaImage {
    let mut img = RgbaImage::from_pixel(w, h, bg);
    if !zoom.is_finite() || zoom <= 0.0 {
        return img;
    }
    let (wu, hu) = (w as usize, h as usize);
    let mut depth = vec![f32::NEG_INFINITY; wu * hu];
    let (sy, cy) = (turn.0 + YAW0).to_radians().sin_cos();
    let (sp, cp) = (turn.1 + PITCH0).to_radians().sin_cos();
    // STL's z is up; the eye's x goes right, y up, z towards it.
    let eye = |p: &[f32]| {
        let (x, y, z) = (p[0], p[2], -p[1]);
        let (x, z) = (x * cy + z * sy, z * cy - x * sy);
        [x, y * cp - z * sp, y * sp + z * cp]
    };
    let s = 0.45 * w.min(h) as f32 * zoom;
    let (ox, oy) = (w as f32 / 2.0, h as f32 / 2.0);
    let px: &mut [u8] = &mut img;
    for t in &m.tris {
        let [a, b, c] = [eye(&t[0..3]), eye(&t[3..6]), eye(&t[6..9])];
        // The face's normal, turned to the eye (STL's winding is often wrong): its light.
        let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if !len.is_normal() {
            continue;
        }
        let len = if n[2] < 0.0 { -len } else { len };
        let light = AMBIENT + (1.0 - AMBIENT) * ((n[0] * LIGHT[0] + n[1] * LIGHT[1] + n[2] * LIGHT[2]) / len).max(0.0);
        let rgb = MODEL.map(|c| (c * light) as u8);
        let q = [a, b, c].map(|p| (ox + p[0] * s, oy - p[1] * s, p[2]));
        let area = (q[1].0 - q[0].0) * (q[2].1 - q[0].1) - (q[1].1 - q[0].1) * (q[2].0 - q[0].0);
        // The pixel centres in the triangle's box and on the canvas.
        let (x0, x1) = (q[0].0.min(q[1].0).min(q[2].0), q[0].0.max(q[1].0).max(q[2].0));
        let (y0, y1) = (q[0].1.min(q[1].1).min(q[2].1), q[0].1.max(q[1].1).max(q[2].1));
        let (xa, xb) = ((x0 - 0.5).ceil().max(0.0), (x1 - 0.5).floor().min(w as f32 - 1.0));
        let (ya, yb) = ((y0 - 0.5).ceil().max(0.0), (y1 - 0.5).floor().min(h as f32 - 1.0));
        if area == 0.0 || xa > xb || ya > yb {
            continue;
        }
        let edge = |i: usize, j: usize, x: f32, y: f32| ((q[j].0 - q[i].0) * (y - q[i].1) - (q[j].1 - q[i].1) * (x - q[i].0)) / area;
        for y in ya as usize..=yb as usize {
            let fy = y as f32 + 0.5;
            for x in xa as usize..=xb as usize {
                let fx = x as f32 + 0.5;
                let (w0, w1, w2) = (edge(1, 2, fx, fy), edge(2, 0, fx, fy), edge(0, 1, fx, fy));
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let z = w0 * q[0].2 + w1 * q[1].2 + w2 * q[2].2;
                let i = y * wu + x;
                if z > depth[i] {
                    depth[i] = z;
                    px[i * 4..i * 4 + 3].copy_from_slice(&rgb);
                }
            }
        }
    }
    img
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A `w`×`d`×`h` box's 12 triangles, from the origin.
    pub(crate) fn boxed([w, d, h]: [f32; 3]) -> Vec<[f32; 9]> {
        let p = |i: usize| [if i & 1 > 0 { w } else { 0.0 }, if i & 2 > 0 { d } else { 0.0 }, if i & 4 > 0 { h } else { 0.0 }];
        let quads = [[0, 1, 3, 2], [4, 5, 7, 6], [0, 1, 5, 4], [2, 3, 7, 6], [0, 2, 6, 4], [1, 3, 7, 5]];
        quads
            .iter()
            .flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]])
            .map(|t| {
                let mut o = [0.0; 9];
                for (k, &i) in t.iter().enumerate() {
                    o[3 * k..3 * k + 3].copy_from_slice(&p(i));
                }
                o
            })
            .collect()
    }

    /// Triangles as a binary STL whose 80-byte header starts with `head`.
    pub(crate) fn binary(head: &[u8], tris: &[[f32; 9]]) -> Vec<u8> {
        let mut b = head.to_vec();
        b.resize(80, 0);
        b.extend((tris.len() as u32).to_le_bytes());
        for t in tris {
            b.extend([0u8; 12]); // the normal: not read
            for c in t {
                b.extend(c.to_le_bytes());
            }
            b.extend([0u8; 2]);
        }
        b
    }

    #[test]
    fn binary_ascii_and_binary_starting_with_solid_all_parse() {
        let m = parse(&binary(b"", &boxed([2.0, 3.0, 4.0]))).unwrap();
        assert_eq!((m.tris.len(), m.size, m.skipped), (12, [2.0, 3.0, 4.0], 0));
        assert_eq!(m.info(), "12 triangles · 2×3×4");
        // Centred and scaled into the unit sphere: the corners on it.
        let far = m.tris.iter().flat_map(|t| t.chunks(3)).map(|p| p.iter().map(|c| c * c).sum::<f32>().sqrt()).fold(0.0, f32::max);
        assert!((far - 1.0).abs() < 1e-5, "{far}");
        // Many binary files start with "solid" too: the length decides.
        let m = parse(&binary(b"solid made by a CAD program", &boxed([1.0; 3]))).unwrap();
        assert_eq!(m.tris.len(), 12);
        let text = "solid t\n facet normal 0 0 1\n  outer loop\n   vertex 0 0 0\n   vertex 1.5 0 0\n   vertex 0 2e0 0\n  endloop\n endfacet\nendsolid t\n";
        let m = parse(text.as_bytes()).unwrap();
        assert_eq!((m.tris.len(), m.size), (1, [1.5, 2.0, 0.0]));
        assert_eq!(m.info(), "1 triangle · 1.5×2×0");
        // Leading blanks, any case.
        assert_eq!(parse(b"  \nSOLID x\nFACET NORMAL 0 0 1\nOUTER LOOP\nVERTEX 0 0 0\nVERTEX 1 0 0\nVERTEX 0 0 1\nENDLOOP\n").map(|m| m.tris.len()), Ok(1));
        let big = Mesh { tris: Vec::new(), size: [12.5, 0.125, 3.0e7], skipped: 0 };
        assert_eq!(big.info(), "0 triangles · 12.5×0.125×3.00e7");
        let small = Mesh { tris: Vec::new(), size: [0.0004, 0.001, 0.0], skipped: 0 };
        assert_eq!(small.info(), "0 triangles · 4.00e-4×0.001×0", "small sizes do not read as 0");
    }

    #[test]
    fn cut_short_bogus_and_empty_files_are_errors() {
        let good = binary(b"", &boxed([1.0; 3]));
        let cut = parse(&good[..good.len() - 10]).map(|m| m.tris.len()).unwrap_err();
        assert!(cut.contains("cut short") && cut.contains("12 triangles (684 bytes)") && cut.contains("674"), "{cut}");
        // Bytes past the triangles: refused too, and said so.
        let long = parse(&[&good[..], b"padding"].concat()).map(|m| m.tris.len()).unwrap_err();
        assert!(long.contains("longer than its header says") && long.contains("the file has 691"), "{long}");
        // A header claiming 4 billion triangles over one triangle's bytes.
        let mut bogus = binary(b"", &boxed([1.0; 3])[..1]);
        bogus[80..84].copy_from_slice(&u32::MAX.to_le_bytes());
        let e = parse(&bogus).map(|m| m.tris.len()).unwrap_err();
        assert!(e.contains("4294967295 triangles"), "{e}");
        for b in [&b""[..], b"\x00\x01", b"solid x\nendsolid x\n", b"solid\nvertex 1 2\n", b"solid\nvertex 1 2 x\n"] {
            assert!(parse(b).is_err(), "{:?}", String::from_utf8_lossy(b));
        }
    }

    #[test]
    fn nan_and_infinite_triangles_are_skipped() {
        let mut tris = boxed([1.0; 3]);
        (tris[0][4], tris[1][0]) = (f32::NAN, f32::INFINITY);
        let m = parse(&binary(b"", &tris)).unwrap();
        assert_eq!((m.tris.len(), m.skipped, m.size), (10, 2, [1.0; 3]));
        assert!(m.tris.iter().flatten().all(|c| c.is_finite()));
        assert_eq!(m.info(), "10 triangles · 1×1×1 · 2 skipped (NaN or infinite)");
        let text = b"solid\nouter loop\nvertex nan 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\n";
        assert_eq!(parse(text).map(|m| (m.tris.len(), m.skipped)), Ok((1, 1)));
        let all = binary(b"", &[[f32::NAN; 9]]);
        assert!(parse(&all).is_err());
        // Huge but finite: still inside the unit sphere, nothing infinite.
        let huge = parse(&binary(b"", &[[-3.0e38, 0.0, 0.0, 3.0e38, 0.0, 0.0, 0.0, 3.0e38, 0.0]])).unwrap();
        assert!(huge.tris[0].iter().all(|c| c.is_finite() && c.abs() <= 1.0));
    }

    #[test]
    fn the_model_fills_the_middle_turns_and_draws_the_same_each_time() {
        let m = parse(&binary(b"", &boxed([1.0; 3]))).unwrap();
        let bg = Rgba([10, 20, 30, 255]);
        let a = render(&m, (64, 48), (0.0, 0.0), 1.0, bg);
        assert_ne!(a.get_pixel(32, 24), &bg, "the model in the middle");
        for (x, y) in [(0, 0), (63, 0), (0, 47), (63, 47)] {
            assert_eq!(a.get_pixel(x, y), &bg, "the background at ({x}, {y})");
        }
        // Its faces lit differently (three seen at the first angle).
        let shades: std::collections::HashSet<_> = a.pixels().filter(|p| **p != bg).collect();
        assert!(shades.len() >= 3, "{shades:?}");
        assert_eq!(a, render(&m, (64, 48), (0.0, 0.0), 1.0, bg), "the same picture again");
        assert_ne!(a, render(&m, (64, 48), (30.0, 0.0), 1.0, bg), "turned: another picture");
        assert_ne!(a, render(&m, (64, 48), (0.0, 30.0), 1.0, bg), "tilted: another picture");
        // Zoomed far in: model everywhere; no canvas or a bad zoom: no panic.
        assert!(render(&m, (64, 48), (0.0, 0.0), 16.0, bg).pixels().all(|p| *p != bg));
        assert_eq!(render(&m, (0, 0), (0.0, 0.0), 1.0, bg).len(), 0);
        assert!(render(&m, (8, 8), (0.0, 0.0), f32::NAN, bg).pixels().all(|p| *p == bg));
    }

    /// Parse and render times: `cargo test --release -j2 stl::tests::render_speed --
    /// --ignored --nocapture`.
    #[test]
    #[ignore = "measurement, prints numbers"]
    fn render_speed() {
        use std::f32::consts::PI;
        use std::time::{Duration, Instant};
        for n in [100_000f32, 1_000_000.0] {
            // A UV sphere of about n triangles.
            let k = (n / 4.0).sqrt() as usize;
            let (rows, cols) = (k, 2 * k);
            let p = |i: usize, j: usize| {
                let (t, f) = (PI * i as f32 / rows as f32, 2.0 * PI * j as f32 / cols as f32);
                [t.sin() * f.cos(), t.sin() * f.sin(), t.cos()]
            };
            let tris: Vec<[f32; 9]> = (0..rows)
                .flat_map(|i| (0..cols).flat_map(move |j| [[p(i, j), p(i + 1, j), p(i + 1, j + 1)], [p(i, j), p(i + 1, j + 1), p(i, j + 1)]]))
                .map(|t| std::array::from_fn(|c| t[c / 3][c % 3]))
                .collect();
            let bytes = binary(b"", &tris);
            let t0 = Instant::now();
            let m = parse(&bytes).unwrap();
            let parsed = t0.elapsed();
            let best = |size: (u32, u32)| {
                (0..5)
                    .map(|i| {
                        let t = Instant::now();
                        std::hint::black_box(render(&m, size, (i as f32 * 10.0, 0.0), 1.0, Rgba([0, 0, 0, 255])));
                        t.elapsed()
                    })
                    .min()
                    .unwrap_or(Duration::ZERO)
            };
            println!("{} triangles ({} MB): parse {parsed:?}, render 1000×700 {:?}, 500×350 {:?}", m.tris.len(), bytes.len() >> 20, best((1000, 700)), best((500, 350)));
        }
    }
}
