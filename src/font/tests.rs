use super::*;

const MONO: &[u8] = include_bytes!("../../assets/fonts/TermcodeMonoDraft-Regular.ttf");

#[test]
fn font_options_abbreviate() {
    let a = |v: &[&str]| cli(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    assert_eq!(a(&["--he"]), Ok(()), "the usage");
    assert_eq!(a(&["set", "x", "--term", "foot"]), Err("--terminal foot: ghostty or kitty".into()));
    assert_eq!(a(&["set", "x", "--te", "--y"]), Err("--terminal --y: ghostty or kitty".into()), "a value is never expanded");
    assert!(a(&["--bogus"]).unwrap_err().starts_with("unknown option \"--bogus\""));
    // --size: checked before any config is read; a dot, whatever the locale; 6 to 72.
    let bad = |v: &str| Err(format!("--size {v}: a size in points from 6 to 72, like 13 or 13.5"));
    assert_eq!(a(&["set", "--si", "13,5"]), bad("13,5"));
    assert_eq!(a(&["set", "x", "--s", "73"]), bad("73"));
    assert_eq!(a(&["set", "--size", "--y"]), bad("--y"), "a value is never expanded");
    assert_eq!(a(&["set"]), Err(USAGE.into()), "a font, a size or both");
}

/// `edit` as `set` makes it for the font alone: `text` with its font line set to `family`.
fn edit(text: &str, term: Term, family: &str) -> (String, Option<String>) {
    put(text, font_line(&[text], term).map(|l| l.1), &term.line(family))
}

#[test]
fn a_cell_heights_adjustment_reads_as_each_terminal_writes_it() {
    let cfg = |t: &str| vec![(PathBuf::from("c"), t.to_string())];
    let g = cfg("font-size = 10.5\nadjust-cell-height = 10%\nadjust-cell-height = 20%\n");
    assert_eq!(cell_height(&g, Term::Ghostty), Some((1.2, 0.0)), "the last one");
    assert_eq!(cell_height(&cfg("adjust-cell-height = 2\nadjust-cell-height =\n"), Term::Ghostty), None, "an empty one resets it");
    assert_eq!((cell_adj(Term::Ghostty, "-3"), cell_adj(Term::Ghostty, "2.5")), (Some((1.0, -3.0)), None), "whole pixels, as Ghostty takes them");
    let k = cfg("modify_font underline_position 2\nmodify_font cell_height 110%\n");
    assert_eq!(cell_height(&k, Term::Kitty), Some((1.1, 0.0)), "of the height, the cell_height one");
    assert_eq!([cell_adj(Term::Kitty, "2px"), cell_adj(Term::Kitty, "3pt"), cell_adj(Term::Kitty, "3")], [Some((1.0, 2.0)), Some((1.0, 4.0)), Some((1.0, 4.0))]);
    assert_eq!([cell_height(&cfg("font-size = 12\n"), Term::Ghostty), cell_adj(Term::Ghostty, "x%")], [None, None]);
}

#[test]
fn sizes_are_tenths_of_a_point_written_with_a_dot() {
    assert_eq!([tenths("13"), tenths("13.5"), tenths(" 12.0 "), tenths("10.25"), tenths("1e1")], [Some(130), Some(135), Some(120), Some(103), Some(100)]);
    for bad in ["13,5", "abc", "", "NaN", "inf", "-5", "0"] {
        assert_eq!(tenths(bad), None, "{bad:?}");
    }
    assert_eq!((points(130), points(135), points(60)), ("13".to_string(), "13.5".to_string(), "6".to_string()));
    assert_eq!((Term::Ghostty.size_line(135), Term::Kitty.size_line(120)), ("font-size = 13.5".to_string(), "font_size 12".to_string()));
    // Each platform's, tested on any (Ghostty's on Linux from `ghostty +show-config
    // --default`, 1.4.0; on macOS unverified); the platform's own is one of them.
    assert_eq!([Term::Ghostty, Term::Kitty].map(|t| [t.default_size_for(false), t.default_size_for(true)]), [[120, 130], [110, 110]]);
    assert_eq!(Term::Ghostty.default_size(), Term::Ghostty.default_size_for(cfg!(target_os = "macos")));
}

#[test]
fn the_size_is_changed_where_it_counts_with_the_font_in_one_go() {
    // Ghostty's two configs, in its order (none there: the first takes what is added).
    let cfgs = |a: &str, b: &str| vec![(PathBuf::from("/nonexistent-termcode-test/config"), a.to_string()), (PathBuf::from("/nonexistent-termcode-test/config.ghostty"), b.to_string())];
    let g = Term::Ghostty;
    // The last font-size counts (the first font-family): each changed where it is.
    let c = cfgs("font-family = A\nfont-size = 10\n", "font-size = 11\n");
    assert_eq!(size(&c, g), Some(110));
    let (files, lines) = changes(&c, g, Some("B"), Some(140));
    assert_eq!(files, [(0, "font-family = B\nfont-size = 10\n".to_string()), (1, "font-size = 14\n".to_string())]);
    assert_eq!(lines, [(0, Some("font-family = A".to_string()), "font-family = B".to_string()), (1, Some("font-size = 11".to_string()), "font-size = 14".to_string())]);
    // In one file: one new text with both.
    let (files, lines) = changes(&cfgs("font-family = A\nfont-size = 10.5\n", ""), g, Some("B"), Some(140));
    assert_eq!((files, lines.len()), (vec![(0, "font-family = B\nfont-size = 14\n".to_string())], 2));
    // The same size written otherwise, or the font already: nothing.
    assert_eq!(changes(&cfgs("font-family = A\nfont-size = 14.0\n", ""), g, Some("A"), Some(140)), (vec![], vec![]));
    // Unset: the terminal's default, which is nothing to write; another size is added.
    let c = cfgs("font-family = A\n", "");
    assert_eq!(size(&c, g), None);
    assert!(changes(&c, g, None, Some(g.default_size())).1.is_empty());
    let other = if g.default_size() == 140 { 150 } else { 140 };
    assert_eq!(changes(&c, g, None, Some(other)), (vec![(0, format!("font-family = A\n{}\n", g.size_line(other)))], vec![(0, None, g.size_line(other))]));
    // An empty one resets it; what is not a number is no size.
    assert_eq!(size(&cfgs("font-size = 10\n", "font-size =\n"), g), None);
    assert_eq!(size(&cfgs("font-size = big\n", ""), g), None);
    // kitty: its own syntax, the last one counts.
    let k = vec![(PathBuf::from("/nonexistent-termcode-test/kitty.conf"), "font_size 11.0\nfont_family X\nfont_size 10\n".to_string())];
    assert_eq!(size(&k, Term::Kitty), Some(100));
    assert_eq!(changes(&k, Term::Kitty, None, Some(135)).0, [(0, "font_size 11.0\nfont_family X\nfont_size 13.5\n".to_string())]);
}

#[test]
fn set_writes_a_size_alone_keeping_the_old_config() {
    let home = tmp("setsize");
    let v = vars(&[("HOME", home.to_str().unwrap())]);
    let conf = home.join(".config/kitty/kitty.conf");
    std::fs::create_dir_all(conf.parent().unwrap()).unwrap();
    std::fs::write(&conf, "font_family X\nfont_size 11.0\n").unwrap();
    assert_eq!(set(&home.join("fonts"), None, Some(135), Ok(Term::Kitty), &v, true), Ok(()));
    assert_eq!(std::fs::read_to_string(&conf).unwrap(), "font_family X\nfont_size 13.5\n");
    assert_eq!(std::fs::read_to_string(home.join(".config/kitty/kitty.conf.bak")).unwrap(), "font_family X\nfont_size 11.0\n");
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_write_that_fails_part_way_says_what_it_wrote_before_it() {
    // Ghostty's font in config, its size in config.ghostty, whose backup cannot be made
    // (a folder where its .bak goes): config is written, then config.ghostty fails.
    let d = tmp("partway");
    let cfgs = vec![(d.join("config"), "font-family = A\n".to_string()), (d.join("config.ghostty"), "font-size = 11\n".to_string())];
    for (p, t) in &cfgs {
        std::fs::write(p, t).unwrap();
    }
    std::fs::create_dir(d.join("config.ghostty.bak")).unwrap();
    let (files, _) = changes(&cfgs, Term::Ghostty, Some("B"), Some(140));
    let (written, done) = apply_all(&cfgs, &files);
    let e = done.unwrap_err();
    assert!(e.starts_with(&format!("{}: ", d.join("config.ghostty").display())), "{e}");
    assert_eq!(written, [format!("Written: {} (the old one kept as config.bak).", d.join("config").display())], "as Settings › Fonts says it");
    assert_eq!(std::fs::read_to_string(d.join("config")).unwrap(), "font-family = B\n");
    assert_eq!(std::fs::read_to_string(d.join("config.ghostty")).unwrap(), "font-size = 11\n");
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn how_to_see_a_new_size_is_the_platform_s() {
    // Both platforms' text, tested on any: Linux's key, elsewhere the action named.
    assert!(reload_size_for(Term::Ghostty, true).contains("ctrl+0"));
    assert!(reload_size_for(Term::Ghostty, false).contains("Ghostty's reset_font_size action"));
    assert!([true, false].iter().all(|&l| reload_size_for(Term::Kitty, l).contains("kitty's change_font_size all 0 action")));
    for t in [Term::Ghostty, Term::Kitty] {
        assert_eq!(reload_size(t), reload_size_for(t, cfg!(target_os = "linux")), "the platform's own");
    }
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("termcode-font-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn vars(v: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let m: std::collections::HashMap<String, String> = v.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    move |k: &str| m.get(k).cloned()
}

#[test]
fn a_font_is_checked_for_its_kind_its_widths_and_its_family() {
    assert_eq!(check(MONO), Ok("Termcode Mono Draft".to_string()));
    assert!(check(b"not a font at all").unwrap_err().contains("not a TrueType or OpenType font"));
    assert!(check(b"ttcf\0\x01\0\0").unwrap_err().contains(".ttc"));
    assert!(check(b"wOF2\0\x01\0\0").unwrap_err().contains(".woff"));
    // Not marked fixed-pitch (post.isFixedPitch 0): a Nerd Font's Propo or non-Mono face,
    // whose ASCII is monospace but whose icons are wider.
    let mut propo = MONO.to_vec();
    let tables = usize::from(u16::from_be_bytes([propo[4], propo[5]]));
    let post = (0..tables).map(|i| 12 + 16 * i).find(|&r| &propo[r..r + 4] == b"post").map(|r| u32::from_be_bytes(propo[r + 8..r + 12].try_into().unwrap()) as usize).unwrap();
    propo[post + 12..post + 16].fill(0);
    assert!(check(&propo).unwrap_err().contains("fixed-pitch"));
    assert_eq!(mono(|_| Some(600)), Ok(()));
    assert!(mono(|c| Some(if c == 'i' { 300 } else { 600 })).unwrap_err().contains("not monospace"));
    assert!(mono(|c| (c != '~').then_some(600)).unwrap_err().contains("'~'"));
    assert!(mono(|_| Some(0)).is_err(), "no width is no glyph");
}

#[test]
fn fontconfig_s_monospace_fonts_are_one_entry_a_family_from_its_regular_face() {
    // Latin text only: without :lang=en, Noto Color Emoji and Noto Sans SignWriting list too.
    assert!(FC_MONO.contains(&":spacing=mono:scalable=true:lang=en"), "{FC_MONO:?}");
    let root = Path::new("/home/u/.local/share/fonts/termcode");
    let jb = |f: &str| format!("{}/jetbrainsmono/{f}", root.display());
    let out = [
        "DejaVu Sans Mono\tBold\t0\t/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf".to_string(),
        "DejaVu Sans Mono\tBook\t0\t/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf".into(),
        "Courier 10 Pitch\tRegular\t0\t/usr/share/fonts/X11/Type1/c0419bt_.pfb".into(),
        "JetBrains Mono\tItalic\t0\t/usr/share/fonts/truetype/jetbrains-mono/JetBrainsMono-Italic.ttf".into(),
        "JetBrains Mono\tRegular\t0\t/usr/share/fonts/truetype/jetbrains-mono/JetBrainsMono-Regular.ttf".into(),
        format!("JetBrainsMono Nerd Font\tBold\t0\t{}", jb("JetBrainsMonoNerdFont-Bold.ttf")),
        format!("JetBrainsMono Nerd Font\tRegular\t0\t{}", jb("JetBrainsMonoNerdFont-Regular.ttf")),
        format!("JetBrainsMono Nerd Font Mono\tRegular\t0\t{}", jb("JetBrainsMonoNerdFontMono-Regular.ttf")),
        format!("JetBrainsMonoNL Nerd Font\tRegular\t0\t{}", jb("JetBrainsMonoNLNerdFont-Regular.ttf")),
        format!("JetBrainsMonoNL Nerd Font Mono\tRegular\t0\t{}", jb("JetBrainsMonoNLNerdFontMono-Regular.ttf")),
        "Liberation Mono\tRegular\t0\t/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf".into(),
        "Nimbus Mono PS\tRegular\t0\t/usr/share/fonts/opentype/urw-base35/NimbusMonoPS-Regular.otf".into(),
        "Noto Mono\tRegular\t0\t/usr/share/fonts/truetype/noto/NotoMono-Regular.ttf".into(),
        "Ubuntu Mono\tRegular\t0\t/usr/share/fonts/truetype/ubuntu/UbuntuMono-R.ttf".into(),
        // A variable font's named instance: its face is the index's low 16 bits.
        "Ubuntu Sans Mono\tRegular\t196608\t/usr/share/fonts/truetype/ubuntu/UbuntuSansMono[wght].ttf".into(),
        // A family no config line takes, and a line that is not fc-list's.
        "Quote\"d Mono\tRegular\t0\t/x.ttf".into(),
        "garbage".into(),
    ]
    .join("\n");
    let got = parse_mono(&out, root);
    let names: Vec<&str> = got.iter().map(|m| m.family.as_str()).collect();
    assert_eq!(names, ["Courier 10 Pitch", "DejaVu Sans Mono", "JetBrains Mono", "JetBrainsMono Nerd Font", "JetBrainsMono Nerd Font Mono", "JetBrainsMonoNL Nerd Font", "JetBrainsMonoNL Nerd Font Mono", "Liberation Mono", "Nimbus Mono PS", "Noto Mono", "Ubuntu Mono", "Ubuntu Sans Mono"]);
    let of = |n: &str| got.iter().find(|m| m.family == n).unwrap();
    assert_eq!(of("DejaVu Sans Mono").file, Path::new("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"), "Book is its regular face");
    assert!(of("JetBrains Mono").file.ends_with("JetBrainsMono-Regular.ttf"), "not the italic listed first");
    assert_eq!((of("Ubuntu Sans Mono").index, of("Ubuntu Mono").index), (0, 0));
    let ours: Vec<&str> = got.iter().filter(|m| m.ours).map(|m| m.family.as_str()).collect();
    assert_eq!(ours, ["JetBrainsMono Nerd Font", "JetBrainsMono Nerd Font Mono", "JetBrainsMonoNL Nerd Font", "JetBrainsMonoNL Nerd Font Mono"], "installed by termcode");
    assert!(parse_mono("", root).is_empty(), "no fontconfig: none");
}

#[test]
fn how_to_reload_is_the_platform_s() {
    // Both platforms' text, tested on any: Linux's keys, elsewhere the actions named.
    assert!(reload_for(Term::Ghostty, true).contains("ctrl+shift+,") && reload_for(Term::Kitty, true).contains("ctrl+shift+F5"));
    assert!(reload_for(Term::Ghostty, false).contains("Ghostty's reload_config action") && reload_for(Term::Kitty, false).contains("kitty's reload_config_file action"));
}

#[test]
fn ghostty_on_linux_reloads_after_a_write_else_how_to_is_said() {
    // Said before the write: Ghostty on Linux only.
    assert!(will_reload(Term::Ghostty, true).is_some_and(|l| l.contains("Ghostty reload its config now")));
    assert_eq!([will_reload(Term::Ghostty, false), will_reload(Term::Kitty, true), will_reload(Term::Kitty, false)], [None; 3]);
    // After it: reloaded, or not (how to, as before).
    assert_eq!(after_write(Term::Ghostty, true, || true), "Ghostty reloaded its config: the change shows now.");
    let failed = after_write(Term::Ghostty, true, || false);
    assert!(failed.starts_with("Ghostty did not reload") && failed.ends_with(reload_for(Term::Ghostty, true)), "{failed}");
    // Elsewhere: how to, never asked.
    for (t, linux) in [(Term::Ghostty, false), (Term::Kitty, true), (Term::Kitty, false)] {
        assert_eq!(after_write(t, linux, || unreachable!("{t:?} {linux}: asked")), reload_for(t, linux));
    }
    // A test never reaches the bus.
    assert!(!reload_ghostty());
}

#[test]
fn a_family_that_could_add_a_config_line_is_refused() {
    assert_eq!(safe("JetBrainsMono Nerd Font Mono"), Ok("JetBrainsMono Nerd Font Mono"));
    let long = "x".repeat(65);
    for bad in ["", " Padded", "Two\nlines", "X\rcommand = sh", "Quote\"d", "Back\\slash", "Tab\tbed", "Line\u{2028}sep", long.as_str()] {
        assert!(safe(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn names_are_made_safe_before_they_reach_the_disk() {
    assert_eq!(slug(Path::new("/d/JetBrainsMono.zip")), Some("jetbrainsmono".into()));
    assert_eq!(slug(Path::new("/d/Fira Code_v6.2.zip")), Some("fira-code-v6-2".into()));
    assert_eq!(slug(Path::new("/d/....zip")), None);
    assert!(named("termcode-mono") && !named("..") && !named("a/b") && !named("") && !named("Upper"));
    // Fonts and licenses, by their name's last part in safe characters; nothing else.
    assert_eq!(member("fonts/ttf/A-Regular.ttf"), Some(("A-Regular.ttf".into(), FONT_CAP)));
    assert_eq!(member("../../evil.OTF"), Some(("evil.OTF".into(), FONT_CAP)));
    assert_eq!(member("x/a b$.ttf"), Some(("a_b_.ttf".into(), FONT_CAP)));
    assert_eq!(member(".hidden.ttf"), Some(("_hidden.ttf".into(), FONT_CAP)));
    assert_eq!(member("LICENSE"), Some(("LICENSE".into(), LICENSE_CAP)));
    assert_eq!(member("OFL.txt"), Some(("OFL.txt".into(), LICENSE_CAP)));
    for none in ["README.md", "fonts/", "a.woff2", "a.ttc", "a.tar.xz"] {
        assert_eq!(member(none), None, "{none}");
    }
    // What unzip would read as a pattern or an option is left out of a zip.
    assert_eq!(zip_member("fonts/A.ttf"), Some(("A.ttf".into(), FONT_CAP)));
    for none in ["-d.ttf", "x[wght].ttf", "a*.ttf", "a?.ttf", "a\\b.ttf"] {
        assert_eq!(zip_member(none), None, "{none}");
    }
}

#[test]
fn what_is_read_stays_within_its_caps() {
    let head = |n: &str, cap| capped(Command::new("head").args(["-c", n, "/dev/zero"]), cap);
    assert_eq!(head("100", 100).map(|b| b.len()), Ok(100));
    assert!(head("100", 10).unwrap_err().contains("bigger"));
    assert!(capped(&mut Command::new("false"), 10).is_err());
    assert!(fits("big.ttf", FONT_CAP + 1, FONT_CAP).is_err() && fits("ok.ttf", FONT_CAP, FONT_CAP).is_ok());
    // What is kept counts towards all of it, not what is skipped (a family's other faces).
    let mut p = Pack { total: TOTAL_CAP - 10, ..Pack::default() };
    assert_eq!(p.take("Junk.ttf".into(), vec![0; 100]), Ok(()), "skipped, so not counted");
    assert!(p.take("Mono.ttf".into(), MONO.to_vec()).unwrap_err().contains("in all"));
}

#[test]
fn install_takes_a_folder_s_monospace_fonts_and_licenses_and_remove_takes_them_away() {
    let (root, src) = (tmp("root"), tmp("src"));
    std::fs::create_dir_all(src.join("ttf")).unwrap();
    std::fs::write(src.join("ttf/Mono-Regular.ttf"), MONO).unwrap();
    std::fs::write(src.join("Junk.ttf"), b"not a font").unwrap();
    std::fs::write(src.join("OFL.txt"), b"license").unwrap();
    std::fs::write(src.join("README.md"), b"readme").unwrap();
    // Not a regular file (a FIFO would never end): passed over in a folder, refused alone.
    assert!(Command::new("mkfifo").arg(src.join("Pipe.ttf")).status().unwrap().success());
    assert!(gather(src.join("Pipe.ttf").to_str().unwrap()).err().unwrap_or_default().contains("not a regular file"));
    let (name, pack) = gather(src.to_str().unwrap()).unwrap();
    assert_eq!(name, format!("termcode-font-src-{}", std::process::id()));
    assert_eq!(pack.fonts.iter().map(|f| (f.0.as_str(), f.2.as_str())).collect::<Vec<_>>(), [("Mono-Regular.ttf", "Termcode Mono Draft")]);
    assert_eq!(pack.licenses.iter().map(|l| l.0.as_str()).collect::<Vec<_>>(), ["OFL.txt"]);
    assert_eq!(pack.skipped.len(), 1, "{:?}", pack.skipped);
    assert!(pack.skipped[0].starts_with("Junk.ttf: not a TrueType"), "{:?}", pack.skipped);
    let dest = place(&root, "mine", &pack).unwrap();
    assert!(dest.join("Mono-Regular.ttf").is_file() && dest.join("OFL.txt").is_file() && !dest.join("Junk.ttf").exists());
    assert_eq!(installed(&root), [("mine".to_string(), vec!["Termcode Mono Draft".to_string()], 1)]);
    assert_eq!(resolve(&root, "mine"), Ok("Termcode Mono Draft".into()));
    assert_eq!(resolve(&root, "Some Family"), Ok("Some Family".into()), "else a family's name");
    assert!(resolve(&root, "termcode-mono").unwrap_err().contains("not installed"));
    // Not the terminal's font, nothing outside the root.
    let now = [(Term::Kitty, "Other Mono".to_string()), (Term::Ghostty, "termcode mono draft".to_string())];
    assert!(removable(&root, "mine", &now).unwrap_err().contains("Ghostty's font"));
    assert!(removable(&root, "..", &[]).is_err() && removable(&root, "other", &[]).is_err());
    assert_eq!(removable(&root, "mine", &now[..1]), Ok(dest));
    // No monospace font in it, or a kind of file not taken: an error.
    std::fs::remove_file(src.join("ttf/Mono-Regular.ttf")).unwrap();
    assert!(gather(src.to_str().unwrap()).err().unwrap_or_default().contains("no monospace"));
    for f in ["a.woff2", "a.ttc", "a.tar.xz"] {
        std::fs::write(src.join(f), b"x").unwrap();
        assert!(gather(src.join(f).to_str().unwrap()).err().unwrap_or_default().contains(".woff2, .ttc or .tar.xz"), "{f}");
    }
    // Built in: the font and its license, from termcode itself.
    let (name, pack) = gather("termcode-mono").unwrap();
    assert_eq!((name.as_str(), pack.fonts.len(), pack.licenses[0].0.as_str()), ("termcode-mono", 1, "OFL.txt"));
    for d in [root, src] {
        std::fs::remove_dir_all(d).unwrap();
    }
}

#[test]
fn the_terminal_is_found_through_herdr_but_not_over_ssh() {
    let d = |v: &[(&str, &str)]| detect(&vars(v));
    assert_eq!(d(&[("TERM_PROGRAM", "ghostty")]), Ok(Term::Ghostty));
    assert_eq!(d(&[("TERM", "xterm-ghostty")]), Ok(Term::Ghostty));
    assert_eq!(d(&[("TERM", "xterm-kitty"), ("KITTY_WINDOW_ID", "1")]), Ok(Term::Kitty));
    // herdr (as on the machine termcode is made on) and tmux: the terminal's variables.
    let herdr = [("TERM_PROGRAM", "herdr"), ("TERM", "xterm-256color"), ("HERDR_ENV", "1"), ("GHOSTTY_RESOURCES_DIR", "/snap/ghostty/current/share/ghostty")];
    assert_eq!(d(&herdr), Ok(Term::Ghostty));
    assert_eq!(d(&[("TERM_PROGRAM", "tmux"), ("KITTY_PID", "7")]), Ok(Term::Kitty));
    // Another terminal started from a Ghostty shell keeps Ghostty's variables.
    assert_eq!(d(&[("TERM_PROGRAM", "WezTerm"), ("GHOSTTY_BIN_DIR", "/x")]), Err("WezTerm".into()));
    assert_eq!(d(&[("TERM_PROGRAM", "termcode")]), Err("termcode".into()), "termcode's terminal hides the outer one's");
    assert!(d(&[("TERM_PROGRAM", "ghostty"), ("SSH_CONNECTION", "a b c d")]).unwrap_err().contains("SSH"));
    assert!(d(&[]).is_err());
}

#[test]
fn configs_are_found_where_the_terminals_read_them() {
    let p = |t, v: &[(&str, &str)]| configs(t, &vars(v)).unwrap().into_iter().map(|c| c.0).collect::<Vec<_>>();
    let none = "/nonexistent-termcode-test";
    assert_eq!(p(Term::Ghostty, &[("HOME", none)]), [Path::new(none).join(".config/ghostty/config"), Path::new(none).join(".config/ghostty/config.ghostty")], "in Ghostty's order");
    assert_eq!(p(Term::Kitty, &[("HOME", none), ("XDG_CONFIG_HOME", "/nonexistent-x")]), [Path::new("/nonexistent-x/kitty/kitty.conf")]);
    assert_eq!(p(Term::Kitty, &[("HOME", none), ("KITTY_CONFIG_DIRECTORY", "/nonexistent-k")]), [Path::new("/nonexistent-k/kitty.conf")]);
}

#[test]
fn ghostty_s_two_configs_are_read_in_its_order_and_the_font_changed_where_it_is_set() {
    let home = tmp("both");
    let v = vars(&[("HOME", home.to_str().unwrap())]);
    let dir = home.join(".config/ghostty");
    std::fs::create_dir_all(&dir).unwrap();
    // The font now, the file set changes and its new text, the line it replaces.
    let case = |config: Option<&str>, ghostty: Option<&str>| {
        for (f, t) in [("config", config), ("config.ghostty", ghostty)] {
            match t {
                Some(t) => std::fs::write(dir.join(f), t).unwrap(),
                None => {
                    let _ = std::fs::remove_file(dir.join(f));
                }
            }
        }
        let cfgs = configs(Term::Ghostty, &v).unwrap();
        let (files, lines) = changes(&cfgs, Term::Ghostty, Some("Gamma Mono"), None);
        let ((f, new), old) = (files[0].clone(), lines[0].1.clone());
        (font(&cfgs, Term::Ghostty), cfgs[f].0.file_name().unwrap().to_string_lossy().into_owned(), new, old)
    };
    // Ghostty reads config, then config.ghostty: the first font-family is the font.
    let (now, file, new, old) = case(Some("font-family = Alpha Mono\n"), Some("font-family = Beta Mono\n"));
    assert_eq!((now.as_deref(), file.as_str(), new.as_str(), old.as_deref()), (Some("Alpha Mono"), "config", "font-family = Gamma Mono\n", Some("font-family = Alpha Mono")));
    let (now, file, ..) = case(Some("font-family = Alpha Mono\n"), Some("font-size = 10\n"));
    assert_eq!((now.as_deref(), file.as_str()), (Some("Alpha Mono"), "config"));
    let (now, file, ..) = case(Some("font-size = 10\n"), Some("font-family = Beta Mono\n"));
    assert_eq!((now.as_deref(), file.as_str()), (Some("Beta Mono"), "config.ghostty"));
    // An empty one in the second empties the list: the one after it is the font.
    let (now, file, ..) = case(Some("font-family = Alpha Mono\n"), Some("font-family = \"\"\nfont-family = Beta Mono\n"));
    assert_eq!((now.as_deref(), file.as_str()), (Some("Beta Mono"), "config.ghostty"));
    // In neither: added to config.ghostty if it is there, else to config (made if need be).
    assert_eq!(case(Some(""), Some("")).1, "config.ghostty");
    assert_eq!(case(Some(""), None).1, "config");
    let (now, file, new, _) = case(None, None);
    assert_eq!((now, file.as_str(), new.as_str()), (None, "config", "font-family = Gamma Mono\n"));
    // The font already: nothing to change.
    std::fs::write(dir.join("config"), "font-family = Gamma Mono\n").unwrap();
    assert!(changes(&configs(Term::Ghostty, &v).unwrap(), Term::Ghostty, Some("Gamma Mono"), None).1.is_empty());
    // No terminal known (as in termcode's own terminal): Ghostty's and kitty's fonts both count.
    std::fs::create_dir_all(home.join(".config/kitty")).unwrap();
    std::fs::write(home.join(".config/kitty/kitty.conf"), "font_family Delta Mono\n").unwrap();
    let both = [(Term::Ghostty, "Gamma Mono".to_string()), (Term::Kitty, "Delta Mono".to_string())];
    assert_eq!(in_use(&Err("termcode".into()), &v), both);
    assert_eq!(in_use(&Ok(Term::Kitty), &v), both[1..]);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn set_changes_the_font_line_and_nothing_else() {
    let ghostty = "# font-family = Commented\nfont-size = 10.5\nfont-family = JetBrainsMono Nerd Font\nfont-family-bold = X Bold\nfont-family = Noto Color Emoji\n";
    let (new, old) = edit(ghostty, Term::Ghostty, "Termcode Mono Draft");
    assert_eq!(new, ghostty.replace("font-family = JetBrainsMono Nerd Font\n", "font-family = Termcode Mono Draft\n"));
    assert_eq!(old.as_deref(), Some("font-family = JetBrainsMono Nerd Font"));
    assert_eq!(font_line(&[&new], Term::Ghostty).map(|l| l.2), Some("Termcode Mono Draft"), "the first one is the font, the rest fallbacks");
    // Ghostty's reset (an empty value) is not the font; quotes are not part of it.
    let quoted = "font-family = \"\"\nfont-family=\"A B\"\r\n";
    assert_eq!(font_line(&[quoted], Term::Ghostty).map(|l| l.2), Some("A B"));
    assert_eq!(edit(quoted, Term::Ghostty, "C").0, "font-family = \"\"\nfont-family = C\r\n");
    // None: added at the end, after the newline the file lacked.
    assert_eq!(edit("font-size = 12", Term::Ghostty, "C"), ("font-size = 12\nfont-family = C\n".into(), None));
    assert_eq!(edit("", Term::Kitty, "C"), ("font_family C\n".into(), None));
    // kitty: the last one counts.
    let (new, old) = edit("font_family A\nbold_font auto\n  font_family   B  \nfont_size 11\n", Term::Kitty, "C");
    assert_eq!(new, "font_family A\nbold_font auto\nfont_family C\nfont_size 11\n");
    assert_eq!(old.as_deref(), Some("font_family   B"));
}

#[test]
fn the_config_is_written_in_place_its_old_text_kept_beside_it() {
    let d = tmp("cfg");
    let (real, link) = (d.join("dotfiles-config"), d.join("config"));
    std::fs::write(&real, "font-family = A\n").unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    assert_eq!(apply(&link, "font-family = B\n"), Ok(Some(d.join("config.bak"))));
    assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink(), "a dotfiles link stays a link");
    assert_eq!(std::fs::read_to_string(&real).unwrap(), "font-family = B\n");
    assert_eq!(std::fs::read_to_string(d.join("config.bak")).unwrap(), "font-family = A\n");
    // No file yet: made, with its folder; nothing to keep.
    assert_eq!(apply(&d.join("new/kitty.conf"), "font_family C\n"), Ok(None));
    assert_eq!(std::fs::read_to_string(d.join("new/kitty.conf")).unwrap(), "font_family C\n");
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn the_old_copy_of_a_read_only_config_does_not_stop_the_next_one() {
    use std::os::unix::fs::PermissionsExt;
    let d = tmp("readonly");
    let (cfg, bak) = (d.join("config"), d.join("config.bak"));
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    // A read-only config: its old copy is the owner's to write (not read-only as it is).
    std::fs::write(&cfg, "font-family = A\n").unwrap();
    std::fs::set_permissions(&cfg, std::fs::Permissions::from_mode(0o444)).unwrap();
    let _ = apply(&cfg, "font-family = B\n");
    assert_eq!((std::fs::read_to_string(&bak).unwrap().as_str(), mode(&bak) & 0o200), ("font-family = A\n", 0o200));
    // An old copy left read-only (as `font set` made them until now) is replaced all the
    // same, once the config may be written.
    std::fs::set_permissions(&bak, std::fs::Permissions::from_mode(0o444)).unwrap();
    std::fs::set_permissions(&cfg, std::fs::Permissions::from_mode(0o644)).unwrap();
    std::fs::write(&cfg, "font-family = C\n").unwrap();
    assert_eq!(apply(&cfg, "font-family = D\n"), Ok(Some(bak.clone())));
    assert_eq!(std::fs::read_to_string(&bak).unwrap(), "font-family = C\n");
    // A private config's copy stays private.
    std::fs::set_permissions(&cfg, std::fs::Permissions::from_mode(0o600)).unwrap();
    apply(&cfg, "font-family = E\n").unwrap();
    assert_eq!(mode(&bak), 0o600);
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn a_zip_whose_path_unzip_would_read_as_a_pattern_is_refused() {
    let d = tmp("zipname");
    // unzip would open Font1.zip for Font[1].zip.
    std::fs::write(d.join("Font[1].zip"), b"PK").unwrap();
    std::fs::write(d.join("Font1.zip"), b"PK").unwrap();
    let e = gather(d.join("Font[1].zip").to_str().unwrap()).err().unwrap_or_default();
    assert!(e.contains("pattern"), "{e}");
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn a_failed_install_leaves_the_installed_font_as_it_was() {
    let root = tmp("place");
    let (_, pack) = gather("termcode-mono").unwrap();
    let dest = place(&root, "mine", &pack).unwrap();
    // The new copy is written beside it first: a file that cannot be written fails it.
    let (_, mut bad) = gather("termcode-mono").unwrap();
    bad.licenses.push(("no-such-folder/OFL.txt".into(), Vec::new()));
    assert!(place(&root, "mine", &bad).is_err());
    assert!(dest.join("TermcodeMonoDraft-Regular.ttf").is_file(), "the old copy is still there");
    place(&root, "mine", &pack).unwrap();
    assert!(dest.join("OFL.txt").is_file());
    let names = |root: &Path| {
        let mut n: Vec<String> = std::fs::read_dir(root).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        n.sort();
        n
    };
    assert_eq!(names(&root), ["mine"], "no temporary folder left");
    // Left by an install cut short (fontconfig lists them): gone with its next install,
    // even an .old of this same process; another font's are not touched.
    std::fs::create_dir_all(root.join(".mine.new-1/x")).unwrap();
    std::fs::create_dir_all(root.join(format!(".mine.old-{}", std::process::id()))).unwrap();
    std::fs::write(root.join(format!(".mine.old-{}/a.ttf", std::process::id())), b"x").unwrap();
    std::fs::create_dir_all(root.join(".other.new-1")).unwrap();
    place(&root, "mine", &pack).unwrap();
    assert_eq!(names(&root), [".other.new-1", "mine"]);
    // And with its removal, even when it never got installed.
    std::fs::create_dir_all(root.join(".gone.old-7")).unwrap();
    let none = vars(&[("HOME", "/nonexistent-termcode-test")]);
    assert!(remove(&root, "gone", &Ok(Term::Kitty), &none, true).is_err(), "not installed");
    assert_eq!(names(&root), [".other.new-1", "mine"]);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn an_unreadable_config_leaves_the_other_terminal_s_hint() {
    let home = tmp("hint");
    std::fs::create_dir_all(home.join(".config/kitty")).unwrap();
    std::fs::write(home.join(".config/kitty/kitty.conf"), b"font_family \xff\xfe\n").unwrap();
    let v = vars(&[("HOME", home.to_str().unwrap())]);
    let h = hint(Some("termcode-mono"), Some("Termcode Mono Draft"), None, &v);
    assert_eq!(h.len(), 3, "{h:?}");
    assert!(h[0].starts_with("  Ghostty: `font-family = Termcode Mono Draft` in ") && h[0].ends_with("--terminal ghostty)"), "{h:?}");
    assert!(h[1].contains("kitty.conf") && h[1].contains("cannot be read"), "{h:?}");
    // A size alone: its line, and the command with --size.
    let h = hint(None, None, Some(140), &v);
    assert!(h[0].starts_with("  Ghostty: `font-size = 14` in ") && h[0].ends_with("(or: termcode font set --size 14 --terminal ghostty)"), "{h:?}");
    assert!(h[1].contains("`font_size 14`") && h[1].contains("cannot be read"), "{h:?}");
    assert_eq!(h[2], "  another terminal: pick 14 pt in its font settings.");
    std::fs::remove_dir_all(home).unwrap();
}
