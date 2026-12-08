use super::*;

#[test]
fn kinds_and_buttons_go_by_the_extension() {
    assert_eq!((kind(Path::new("a/b.PNG")), kind(Path::new("x.jpeg")), kind(Path::new("m.pdf")), kind(Path::new("x.svg"))), (Some(Kind::Image), Some(Kind::Image), Some(Kind::Pdf), None));
    assert_eq!(buttons(Path::new("m.pdf"), false).iter().map(|b| b.0).collect::<Vec<_>>(), ["pages", "text", "hexdump"]);
    assert_eq!((kind(Path::new("a.stl")), kind(Path::new("d/B.STL")), kind(Path::new("stl"))), (Some(Kind::Stl), Some(Kind::Stl), None));
    assert_eq!(buttons(Path::new("a.stl"), false).iter().map(|b| b.0).collect::<Vec<_>>(), ["model", "hexdump"]);
    assert_eq!(buttons(Path::new("t.so"), true).iter().map(|b| b.0).collect::<Vec<_>>(), ["size", "readelf", "hexdump"]);
}

#[test]
fn an_stl_file_past_the_limit_is_refused_unread() {
    let dir = std::env::temp_dir().join(format!("termcode-media-stl-big-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // Sparse: as long as the limit and a byte, nothing written.
    let big = dir.join("big.stl");
    std::fs::File::create(&big).unwrap().set_len(MAX_STL_BYTES + 1).unwrap();
    assert_eq!(load_stl(&big).map(|m| m.tris.len()), Err("too big to show: over 256 MB".to_string()));
    assert!(load_stl(&dir.join("gone.stl")).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_picture_is_fitted_centered_and_zoomed_around_its_middle() {
    // 4x2: left half red, right half blue.
    let src = RgbaImage::from_fn(4, 2, |x, _| if x < 2 { Rgba([255, 0, 0, 255]) } else { Rgba([0, 0, 255, 255]) });
    let bg = Rgba([0, 0, 0, 255]);
    // Fitted into 8x8: 8x4 in the middle, black above and below.
    let c = compose(&src, 1.0, (4.0, 2.0), 2.0, (0.5, 0.5), (8, 8), bg);
    assert_eq!((c.get_pixel(0, 0), c.get_pixel(0, 3)[0], c.get_pixel(7, 3)[2]), (&bg, 255, 255));
    // Zoomed 4x around the right half's middle: all blue.
    let c = compose(&src, 1.0, (4.0, 2.0), 4.0, (0.75, 0.5), (8, 8), bg);
    assert!(c.pixels().all(|p| p[2] == 255 && p[0] == 0), "only the right half in view");
}

#[test]
fn pages_stack_with_gaps_and_words_read_with_their_boxes() {
    let sizes = parse_sizes("Pages:          3\nPage    1 size: 612 x 792 pts (letter)\nPage    2 size: 612 x 792 pts\nPage    3 size: 300 x 400 pts\n");
    assert_eq!(sizes, [(612.0, 792.0), (612.0, 792.0), (300.0, 400.0)]);
    assert_eq!(parse_sizes("Pages: 2\nPage size: 100 x 200 pts\n"), [(100.0, 200.0); 2], "one size for all");
    // One a row, centered on the widest; two a row, side by side.
    let (pos, size) = layout(&sizes, false);
    assert_eq!((pos, size), (vec![(0.0, 0.0), (0.0, 800.0), (156.0, 1600.0)], (612.0, 2000.0)));
    let (pos, size) = layout(&sizes, true);
    assert_eq!((&pos[..], size), (&[(0.0, 0.0), (620.0, 0.0), (466.0, 800.0)][..], (1232.0, 1200.0)));
    assert_eq!((page_at(&pos, 799.0), page_at(&pos, 100.0), page_at(&pos, 800.0)), (0, 0, 2), "a row's first page");
    // Two whole pages on a 2464×800 canvas: the height decides.
    assert_eq!(spread_fit(&sizes[..2], (2464, 792)), 1.0);
    let toc = parse_toc("<pdf2xml><page><text>x</text></page>\n<outline>\n<item page=\"3\">Intro &amp; more</item>\n<outline>\n<item page=\"5\">Part <b>A</b></item>\n<item>No page</item>\n</outline>\n<item page=\"9\">End</item>\n</outline>");
    assert_eq!(toc.iter().map(|s| (s.line, s.level, s.name.as_str())).collect::<Vec<_>>(), [(2, 1, "Intro & more"), (4, 2, "Part A"), (4, 2, "No page"), (8, 1, "End")]);
    let pages = parse_pages("<page width=\"1\">\n<line>\n<word xMin=\"1\">a</word>\n<page width=\"1\">\n<page width=\"1\">\n<line>\n<word xMin=\"1\">b</word>\n");
    assert_eq!(pages.iter().map(|p| p.iter().map(|w| w.text.as_str()).collect::<Vec<_>>()).collect::<Vec<_>>(), [vec!["a"], vec![], vec!["b"]], "an empty page keeps its place");
    let words = parse_words("<line xMin=\"1\">\n<word xMin=\"10.5\" yMin=\"20\" xMax=\"30\" yMax=\"28\">Tom&amp;Jerry</word>\n<word xMin=\"32\" yMin=\"20\" xMax=\"40\" yMax=\"28\">said</word>\n</line>\n<line xMin=\"1\">\n<word xMin=\"10\" yMin=\"40\" xMax=\"20\" yMax=\"48\">&lt;hi&gt;</word>\n");
    assert_eq!(words.iter().map(|w| (w.line, w.text.as_str())).collect::<Vec<_>>(), [(1, "Tom&Jerry"), (1, "said"), (2, "<hi>")]);
    assert_eq!(words[0].b, [10.5, 20.0, 30.0, 28.0]);
    let mut v = View::default();
    v.words.insert(0, Ok(words.clone()));
    v.words.insert(1, Ok(words));
    v.sel = Some(((1, 0), (0, 1))); // dragged backwards, over a page break
    assert_eq!(selected_text(&v), "said\n<hi>\n\nTom&Jerry");
}
