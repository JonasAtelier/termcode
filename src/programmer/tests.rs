use super::*;
use crate::panel::Side;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::Terminal;

#[test]
fn the_tools_output_reads_as_text_progress_and_fields() {
    assert_eq!(plain("\x1b[39;49m\x1b[0m\x1b[00;32m[=====     ] 50% \x1b[0m"), "[=====     ] 50%");
    assert_eq!(progress("[==================================================] 100%"), Some(100));
    assert_eq!(progress("[x] 50 cats"), None);
    assert_eq!(progress("Read progress:"), None);
    let out: Vec<String> = ["ST-LINK FW  : V2J45M31", "Board       : NUCLEO-F767ZI", "Device ID   : 0x451", "Device name : STM32F76x/STM32F77x", "NVM size    : 2 MBytes", "Device ID   : 0x999", "Size          : 16384 Bytes"].map(String::from).to_vec();
    let info = parse_info(&out);
    assert_eq!(info.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["ST-LINK FW", "Board", "Device ID", "Device name", "NVM size"], "known keys, first value, in order");
    assert_eq!(info[3].1, "STM32F76x/STM32F77x");
    let out: Vec<String> = ["-------- Connected ST-LINK Probes List --------", "ST-Link Probe 0 :", "   ST-LINK SN  : 0001", "   ST-LINK FW  : V2J45M31", "   Board Name  : NUCLEO-F767ZI", "ST-Link Probe 1 :", "   ST-LINK SN  : 0002", "   ST-LINK FW  : V3J7"].map(String::from).to_vec();
    assert_eq!(parse_probes(&out), vec![Probe { sn: "0001".into(), fw: "V2J45M31".into(), board: "NUCLEO-F767ZI".into() }, Probe { sn: "0002".into(), fw: "V3J7".into(), board: String::new() }]);
    let out: Vec<String> = ["Size          : 8 Bytes", "OPTION BYTES BANK: 0", "   Read Out Protection:", "     RDP          : 0xAA (Level 0, no protection) ", "   Boot address Option Bytes:", "     BOOT_ADD0    : 0x80  (0x200000) ", "     nWRP0        : 0x1"].map(String::from).to_vec();
    assert_eq!(
        parse_ob(&out),
        vec![
            OptionBytesRow::Group("Bank 0".into()),
            OptionBytesRow::Group("Read Out Protection".into()),
            OptionBytesRow::Field("RDP".into(), "0xAA".into(), "Level 0, no protection".into()),
            OptionBytesRow::Group("Boot address Option Bytes".into()),
            OptionBytesRow::Field("BOOT_ADD0".into(), "0x80".into(), "0x200000".into()),
            OptionBytesRow::Field("nWRP0".into(), "0x1".into(), String::new()),
        ]
    );
    assert_eq!(elapsed(&["Time elapsed during read operation is: 00:00:00.107".to_string()]).as_deref(), Some("0.1 s"));
    assert_eq!(elapsed(&["Time elapsed during download operation: 00:02:05.000".to_string()]).as_deref(), Some("2:05"));
}

#[test]
fn typed_values_become_the_tools_arguments() {
    assert_eq!((num("0x08000000"), num("1024"), num("16K"), num("2m"), num("0x"), num("zz")), (Some(0x0800_0000), Some(1024), Some(16384), Some(2 << 20), None, None));
    assert_eq!(sector_args("0-3"), Some(vec!["[0".to_string(), "3]".to_string()]));
    assert_eq!(sector_args("0, 1 2"), Some(vec!["0".to_string(), "1".into(), "2".into()]));
    assert_eq!((sector_args("3-1"), sector_args(""), sector_args("a")), (None, None, None));
    let mut s = Programmer { file: Some("/w/build/fw.bin".into()), mode: 2, ..Default::default() };
    let (args, what, _) = build(&s, Op::Program).unwrap();
    assert_eq!(args.join(" "), "-c port=SWD mode=HOTPLUG -d /w/build/fw.bin 0x08000000 -v -rst");
    assert_eq!(what, "Programming fw.bin");
    (s.file, s.full_erase, s.verify, s.run_after, s.port) = (Some("/w/fw.elf".into()), true, false, false, 1);
    s.probes = Some(vec![Probe { sn: "A".into(), ..Default::default() }, Probe { sn: "B".into(), ..Default::default() }]);
    s.probe = 1;
    assert_eq!(build(&s, Op::Program).unwrap().0.join(" "), "-c port=JTAG mode=HOTPLUG sn=B -e all -d /w/fw.elf", "an .elf has its own address; the chosen probe of two");
    assert_eq!(build(&Programmer::default(), Op::Program).unwrap_err(), "Choose a file to program first");
    assert_eq!(build(&Programmer::default(), Op::Probes).unwrap().0.join(" "), "-l stlink-only", "listing touches no target");
    assert_eq!(shown_cmd(CLI, &["-d".into(), "/a b/fw.hex".into()]), "STM32_Programmer_CLI -d '/a b/fw.hex'");
    let root = Path::new("/w");
    assert_eq!(typed_path(root, " ~/fw/a.bin "), home().join("fw/a.bin"));
    assert_eq!(typed_path(root, "'/a b/c.bin'"), PathBuf::from("/a b/c.bin"), "a pasted, quoted path");
    assert_eq!(typed_path(root, "file:///x/y.hex"), PathBuf::from("/x/y.hex"));
    assert_eq!((typed_path(root, "build/z.elf"), typed_path(root, "~x.bin")), (PathBuf::from("/w/build/z.elf"), PathBuf::from("/w/~x.bin")));
}

/// Prints what STM32_Programmer_CLI prints, in its colours, for the arguments used.
fn fake_cli(dir: &Path) -> PathBuf {
    let bin = dir.join(CLI);
    let script = concat!(
        "#!/bin/sh\n",
        "d=$(dirname \"$0\")\n",
        "echo \"$*\" >> \"$d/cli.log\"\n",
        "printf '\\033[36m      -------------------\\n        STM32CubeProgrammer v2.23.0\\n      -------------------\\033[0m\\n\\n'\n",
        "case \"$*\" in *stlink-only*) printf 'ST-Link Probe 0 :\\n   ST-LINK SN  : 0001TEST\\n   ST-LINK FW  : V2J45M31\\n   Board Name  : NUCLEO-TEST\\n'; exit 0 ;; esac\n",
        "case \"$*\" in *fail*) printf '\\033[31mError: No STM32 target found!\\033[0m\\n'; exit 1 ;; esac\n",
        "printf 'ST-LINK FW  : V2J45M31\\nBoard       : NUCLEO-TEST\\nDevice ID   : 0x451\\nDevice name : STM32F76x/STM32F77x\\nNVM size    : 2 MBytes\\nDevice CPU  : Cortex-M7\\n'\n",
        "case \"$*\" in\n",
        "  *' -u '*) for a; do last=$a; done; printf 'ABCDEFGHIJKLMNOPQR' > \"$last\"; printf 'Read progress:\\n\\033[32m[=====     ] 50%% \\r[==========] 100%% \\n\\nData read successfully\\nTime elapsed during read operation is: 00:00:00.107\\n' ;;\n",
        "  *' -d '*) printf 'Download in Progress:\\n[====      ] 40%% \\r[==========] 100%% \\n\\nFile download complete\\nTime elapsed during download operation: 00:00:01.250\\n'; case \"$*\" in *' -v'*) printf 'Download verified successfully \\n' ;; esac ;;\n",
        "  *'-e all'*) printf 'Mass erase ...\\nMass erase successfully achieved\\n' ;;\n",
        "  *'-ob displ'*) printf 'OPTION BYTES BANK: 0\\n   Read Out Protection:\\n     RDP          : 0xAA (Level 0, no protection) \\n   BOR Level:\\n     BOR_LEV      : 0x0 (BOR Level 3) \\n' ;;\n",
        "esac\n",
    );
    fs::write(&bin, script).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    bin
}

fn settle(app: &mut App) {
    for _ in 0..400 {
        tick(app);
        if app.prog.job.is_none() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the job never ended");
}

fn screen(app: &mut App, t: &mut Terminal<TestBackend>) -> String {
    t.draw(|f| crate::ui::draw(app, f)).unwrap();
    let b = t.backend().buffer();
    (0..b.area.height).map(|y| (0..b.area.width).map(|x| b[(x, y)].symbol()).collect::<String>()).collect::<Vec<_>>().join("\n")
}

/// A click on the button (or row) showing `label`, as drawn.
fn press(app: &mut App, t: &mut Terminal<TestBackend>, label: &str) {
    let s = screen(app, t);
    // A button's text is its icon and label between round caps.
    let hit = app.prog.hits.iter().find(|(r, _)| {
        let line = s.lines().nth(r.y as usize).unwrap_or("");
        let text: String = line.chars().skip(r.x as usize).take(r.width as usize).collect();
        let t = text.trim_matches(|c: char| c.is_whitespace() || c == '\u{e0b6}' || c == '\u{e0b4}');
        t == label.trim() || t.ends_with(&format!(" {}", label.trim()))
    });
    let r = hit.unwrap_or_else(|| panic!("no {label:?}\n{s}")).0;
    for kind in [MouseEventKind::Down(MouseButton::Left), MouseEventKind::Up(MouseButton::Left)] {
        app.on_mouse(MouseEvent { kind, column: r.x, row: r.y, modifiers: KeyModifiers::NONE });
    }
}

fn setup(tag: &str) -> (App, Terminal<TestBackend>, PathBuf) {
    let dir = std::env::temp_dir().join(format!("termcode-stm32-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("build")).unwrap();
    fs::create_dir_all(dir.join("tool")).unwrap();
    let mut app = App::new(dir.clone(), None);
    app.prog.cli = Some(fake_cli(&dir.join("tool")));
    app.prog.checked = true;
    app.side_w = Some(36);
    (app, Terminal::new(TestBackend::new(160, 64)).unwrap(), dir)
}

#[test]
fn device_page_lists_the_probe_connects_and_shows_the_log_below() {
    let (mut app, mut t, dir) = setup("device");
    app.show_side(Side::PROGRAMMER, false);
    settle(&mut app);
    let s = screen(&mut app, &mut t);
    assert!(s.contains("PROGRAMMER") && s.contains("Option Bytes") && s.contains("NUCLEO-TEST · ST-LINK V2J45M31 · SN 0001TEST"), "{s}");
    assert!(s.contains(" Terminal ") && s.contains(" Programmer ") && s.contains("✓ Found an ST-LINK probe"), "the log under the page\n{s}");
    assert!(s.contains("$ STM32_Programmer_CLI -l stlink-only"), "{s}");
    press(&mut app, &mut t, "Hot plug");
    press(&mut app, &mut t, "Connect");
    settle(&mut app);
    let s = screen(&mut app, &mut t);
    assert!(s.contains("Device name") && s.contains("STM32F76x/STM32F77x") && s.contains("Cortex-M7"), "{s}");
    assert!(s.contains("✓ Connecting: done"), "{s}");
    let log = fs::read_to_string(dir.join("tool/cli.log")).unwrap();
    assert!(log.lines().last() == Some("-c port=SWD mode=HOTPLUG"), "{log}");
    assert!(s.contains("● Connected") && s.contains(" Disconnect"), "{s}");
    press(&mut app, &mut t, "Disconnect");
    let s = screen(&mut app, &mut t);
    assert!(s.contains("○ Not connected") && s.contains(" Connect") && s.contains("reads the target") && app.prog.info.is_empty(), "the target forgotten\n{s}");
    // The Terminal tab: a shell's; the Programmer tab back.
    press(&mut app, &mut t, "Terminal");
    assert!(!app.prog.log_shown && app.focus == Focus::Term && !app.terms.is_empty());
    press(&mut app, &mut t, "Programmer");
    assert!(app.prog.log_shown && app.focus != Focus::Term);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn program_shows_progress_then_the_result_and_erase_asks_first() {
    let (mut app, mut t, dir) = setup("program");
    fs::write(dir.join("build/fw.bin"), [0u8; 64]).unwrap();
    app.show_side(Side::PROGRAMMER, false);
    settle(&mut app);
    press(&mut app, &mut t, "Program");
    assert!(screen(&mut app, &mut t).contains("No file chosen"), "no file yet");
    // The browser (here from the workspace, not the home folder): into build/, fw.bin.
    app.prog.browsed = Some(dir.clone());
    press(&mut app, &mut t, "Browse…");
    let labels = |app: &App| app.gitui.cmds.picker.as_ref().unwrap().items.iter().map(|i| i.label.clone()).collect::<Vec<_>>();
    assert_eq!(labels(&app), ["Type a path…", ".. (up)", "build/", "tool/"], "folders to go into");
    crate::git::actions::pick(&mut app, 2);
    assert_eq!(labels(&app), ["Type a path…", ".. (up)", "The workspace", "fw.bin"]);
    assert_eq!(app.gitui.cmds.picker.as_ref().unwrap().sel, 3, "the first file ready for Enter");
    crate::git::actions::pick(&mut app, 3);
    assert_eq!(app.prog.file.as_deref(), Some(dir.join("build/fw.bin").as_path()));
    let s = screen(&mut app, &mut t);
    assert!(s.contains("fw.bin") && s.contains("Command") && s.contains("$ STM32_Programmer_CLI -c port=SWD mode=NORMAL -d") && s.contains(" -v") && s.contains("-rst"), "the command it runs\n{s}");
    press(&mut app, &mut t, "Start Programming");
    assert!(screen(&mut app, &mut t).contains("▶ Programming fw.bin"), "running");
    settle(&mut app);
    let s = screen(&mut app, &mut t);
    assert!(s.contains("✓ Programming fw.bin: done in 1.2 s, verified") && s.contains("Download verified successfully"), "{s}");
    let log = fs::read_to_string(dir.join("tool/cli.log")).unwrap();
    assert!(log.lines().last().unwrap().ends_with("/build/fw.bin 0x08000000 -v -rst"), "{log}");
    // A typed file must be one the tool takes.
    fs::write(dir.join("notes.txt"), "x").unwrap();
    assert!(entered(&mut app, Field::File, "notes.txt").is_err() && entered(&mut app, Field::File, "nope.bin").is_err());
    // Erase asks first; Cancel runs nothing.
    press(&mut app, &mut t, "Erase");
    press(&mut app, &mut t, "Erase Full Chip");
    assert!(app.prompt.is_some());
    let runs = app.prog.runs;
    app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert_eq!((app.prompt.is_none(), app.prog.runs), (true, runs));
    press(&mut app, &mut t, "Erase Full Chip");
    app.run_prompt(PromptAction::Prog(Op::EraseChip));
    settle(&mut app);
    assert!(screen(&mut app, &mut t).contains("✓ Erasing the full chip: done"));
    // The page's × : back to the code (the Explorer, no Programmer panel).
    let (g, i) = (app.ag, app.groups[app.ag].tabs.iter().position(|t| t.key == KEY).unwrap());
    app.close_tab(g, i, false);
    let s = screen(&mut app, &mut t);
    assert!(app.side == Side::EXPLORER && !app.prog.log_shown && !app.term_open && s.contains("EXPLORER") && !s.contains("STM32 PROGRAMMER"), "{s}");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn memory_reads_into_a_hex_dump_and_option_bytes_into_a_table() {
    let (mut app, mut t, dir) = setup("memory");
    app.show_side(Side::PROGRAMMER, false);
    settle(&mut app);
    press(&mut app, &mut t, "Memory");
    let typed = |app: &mut App, text: &str| {
        for c in text.chars() {
            app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
    };
    let key = |app: &mut App, k: KeyCode| app.on_key(KeyEvent::new(k, KeyModifiers::NONE));
    // Size typed in place: it starts empty; a bad value says why in red and stays.
    press(&mut app, &mut t, "0x00000400");
    assert!(!screen(&mut app, &mut t).contains("0x00000400"), "the old value cleared while typing");
    typed(&mut app, "1G");
    key(&mut app, KeyCode::Enter);
    let s = screen(&mut app, &mut t);
    assert!(s.contains("Type a size from 1 byte to 4 MB") && s.contains("▎1G"), "{s}");
    let (x, y) = s.lines().enumerate().find_map(|(y, l)| l.find("Type a size").map(|x| (l[..x].chars().count() as u16, y as u16))).unwrap();
    assert_eq!(t.backend().buffer()[(x, y)].fg, P.error_fg);
    // A click elsewhere with a bad value does nothing but keep it; Esc keeps the old one.
    press(&mut app, &mut t, "Read");
    assert!(app.prog.job.is_none() && app.prog.editing.is_some());
    key(&mut app, KeyCode::Esc);
    let s = screen(&mut app, &mut t);
    assert!(s.contains("0x00000400") && !s.contains("Type a size"), "{s}");
    // Enter with a good value reads there.
    press(&mut app, &mut t, "0x00000400");
    app.paste_text("0x12\n");
    key(&mut app, KeyCode::Enter);
    assert!(app.prog.job.is_some() && app.prog.size == 0x12, "Enter reads the new range");
    settle(&mut app);
    let s = screen(&mut app, &mut t);
    assert!(s.contains("Address      0         4         8         C") && s.contains("│ ASCII"), "{s}");
    assert!(s.contains("0x08000000   44434241  48474645  4C4B4A49  504F4E4D  │ ABCDEFGHIJKLMNOP") && s.contains("0x08000010       5251"), "32-bit values as the target reads them\n{s}");
    press(&mut app, &mut t, "8-bit");
    assert!(screen(&mut app, &mut t).contains("0x08000000   41 42 43 44 45 46 47 48 49 4A 4B 4C 4D 4E 4F 50  │ ABCDEFGHIJKLMNOP"));
    assert!(s.contains("✓ Reading 18 bytes at 0x08000000: done in 0.1 s"), "{s}");
    assert!(!std::env::temp_dir().join(format!("termcode-stm32-{}-{}.bin", std::process::id(), app.prog.runs)).exists(), "the upload's file is gone");
    entered(&mut app, Field::SaveAs, "dump.bin").unwrap();
    assert_eq!(fs::read(dir.join("dump.bin")).unwrap(), b"ABCDEFGHIJKLMNOPQR");
    assert!(entered(&mut app, Field::SaveAs, "dump.bin").is_err(), "never over a file");
    press(&mut app, &mut t, "Option Bytes");
    press(&mut app, &mut t, "Read Option Bytes");
    settle(&mut app);
    let s = screen(&mut app, &mut t);
    assert!(s.contains("Read Out Protection") && s.contains("RDP") && s.contains("0xAA") && s.contains("Level 0, no protection"), "{s}");
    // A failing job says why.
    app.prog.file = Some(dir.join("fail.bin"));
    run(&mut app, Op::Program);
    settle(&mut app);
    assert!(screen(&mut app, &mut t).contains("✗ Programming fail.bin failed: No STM32 target found!"));
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn memory_rows_read_as_the_target_does() {
    let b = b"ABCDEFGHIJKLMNOPQR";
    assert_eq!(grid_row(0x0800_0000, &b[..16], 4).1, "44434241  48474645  4C4B4A49  504F4E4D");
    assert_eq!(grid_row(0x0800_0010, &b[16..], 4), ("0x08000010".into(), format!("    5251{}", " ".repeat(30)), "QR".into()));
    assert_eq!(grid_row(0, &b[..4], 2).1.trim_end(), "4241 4443");
    assert_eq!(grid_header(4), "0         4         8         C       ");
    assert_eq!(grid_header(1).split_whitespace().last(), Some("F"));
}

#[test]
fn the_serial_console_shows_the_targets_output_and_sends_lines() {
    let (mut app, mut t, dir) = setup("serial");
    let (mut m, mut sl) = (0, 0);
    // SAFETY: valid out pointers; name, termios and winsize may be null.
    assert_eq!(unsafe { libc::openpty(&mut m, &mut sl, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) }, 0);
    // SAFETY: openpty opened both; each File owns one.
    let (mut board, _slave) = unsafe { (<fs::File as std::os::unix::io::FromRawFd>::from_raw_fd(m), <fs::File as std::os::unix::io::FromRawFd>::from_raw_fd(sl)) };
    let mut name = [0i8; 1024];
    // SAFETY: sl is an open PTY and name is a writable buffer.
    assert_eq!(unsafe { libc::ttyname_r(sl, name.as_mut_ptr(), name.len()) }, 0);
    app.prog.tty = Some(PathBuf::from(unsafe { std::ffi::CStr::from_ptr(name.as_ptr()) }.to_str().unwrap()));
    app.show_side(Side::PROGRAMMER, false);
    settle(&mut app);
    press(&mut app, &mut t, "Serial Console");
    assert!(entered(&mut app, Field::Baud, "12345").is_err());
    let baud = if cfg!(target_os = "macos") { "230400" } else { "921600" };
    entered(&mut app, Field::Baud, baud).unwrap();
    app.on_key(KeyEvent::new(KeyCode::F(5), KeyModifiers::NONE)); // the page's main action
    assert!(app.prog.serial.is_some() && app.prog.serial_tab);
    use std::io::Write as _;
    board.write_all(b"\x1b[32mboot ok\x1b[0m\r\ntemp=21").unwrap();
    let shown = |app: &mut App, t: &mut Terminal<TestBackend>, what: &str| {
        for _ in 0..200 {
            tick(app);
            if screen(app, t).contains(what) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("no {what:?}\n{}", screen(app, t));
    };
    shown(&mut app, &mut t, "temp=21");
    let s = screen(&mut app, &mut t);
    assert!(s.contains(" Serial ") && s.contains(" boot ok") && s.contains(&format!("at {baud} baud")) && !s.contains("[32m"), "colours dropped, the coming line shown\n{s}");
    entered(&mut app, Field::Send, "led on").unwrap();
    assert!(app.gitui.cmds.picker.is_some(), "ready for the next line");
    let mut got = [0u8; 7];
    std::io::Read::read_exact(&mut board, &mut got).unwrap();
    assert_eq!(&got, b"led on\n");
    app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    press(&mut app, &mut t, "Disconnect");
    assert!(app.prog.serial.is_none());
    shown(&mut app, &mut t, "disconnected from");
    assert!(entered(&mut app, Field::Send, "x").is_err());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn output_without_newlines_stays_in_bounded_lines() {
    let mut s = Programmer::default();
    serial_data(&mut s, &"x".repeat(10_000));
    assert!(s.serial_out.iter().all(|l| l.len() <= 4096) && s.serial_out.concat().len() == 10_000);
    assert_eq!(progress("[99999999999/1] Linking"), Some(100), "no overflow on a strange count");
}

#[test]
fn an_install_runs_in_a_new_terminal_never_one_in_use() {
    let dir = std::env::temp_dir().join(format!("termcode-install-term-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let mut app = App::new(dir.clone(), None);
    app.new_terminal();
    let first = app.terms.len();
    // (Never the real install here: its command would run in that shell.)
    assert!(app.run_in_new_terminal(": a harmless no-op"));
    assert_eq!((app.terms.len(), app.term_at), (first + 1, first), "its own terminal");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn arduino_boards_read_from_either_json_shape() {
    let new = r#"{"detected_ports":[{"port":{"address":"/dev/ttyUSB7","protocol":"serial"}},{"port":{"address":"/dev/ttyACM9","protocol":"serial"},"matching_boards":[{"name":"Arduino Uno","fqbn":"arduino:avr:uno"}]}]}"#;
    let old = r#"[{"port":{"address":"COM3","protocol":"serial"},"boards":[{"name":"ESP32 Dev Module","fqbn":"esp32:esp32:esp32"}]}]"#;
    let b = arduino::parse_boards(new);
    assert_eq!((b.len(), b[1].name.as_str(), b[1].fqbn.as_str(), b[0].name.as_str()), (2, "Arduino Uno", "arduino:avr:uno", ""));
    assert_eq!(arduino::parse_boards(old)[0].fqbn, "esp32:esp32:esp32");
    assert!(arduino::parse_boards("not json").is_empty());
    let mut a = arduino::Arduino::default();
    assert_eq!(arduino::boards_came(&mut a, &[new.to_string()]), "Found an Arduino board");
    assert_eq!(a.chosen().map(|b| b.port.as_str()), Some("/dev/ttyACM9"), "boards first, the board chosen");
}

#[test]
fn the_switch_shows_arduino_boards_and_the_console_takes_the_chosen_port() {
    let (mut app, mut t, dir) = setup("arduino");
    let bin = dir.join("tool/arduino-cli");
    let json = r#"{"detected_ports":[{"port":{"address":"/dev/ttyUSB7","protocol":"serial"}},{"port":{"address":"/dev/ttyACM9","protocol":"serial"},"matching_boards":[{"name":"Arduino Uno","fqbn":"arduino:avr:uno"}]}]}"#;
    fs::write(&bin, format!("#!/bin/sh\necho \"$*\" >> \"$(dirname \"$0\")/ard.log\"\nprintf '%s\\n' '{json}'\n")).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    (app.prog.ard.cli, app.prog.ard.checked) = (Some(bin), true);
    app.show_side(Side::PROGRAMMER, false);
    settle(&mut app);
    press(&mut app, &mut t, "Arduino");
    settle(&mut app);
    let s = screen(&mut app, &mut t);
    assert!(s.contains("Arduino Uno") && s.contains("arduino:avr:uno") && s.contains("/dev/ttyUSB7") && s.contains("Found an Arduino board"), "{s}");
    assert!(!s.contains("Option Bytes"), "Arduino's own features\n{s}");
    assert_eq!(default_tty(&app.prog), Some(PathBuf::from("/dev/ttyACM9")), "the console opens the board's port");
    // A row chooses: here the bare port.
    let r = app.prog.hits.iter().find(|(_, h)| *h == Hit::Board(1)).unwrap().0;
    for kind in [MouseEventKind::Down(MouseButton::Left), MouseEventKind::Up(MouseButton::Left)] {
        app.on_mouse(MouseEvent { kind, column: r.x + 2, row: r.y, modifiers: KeyModifiers::NONE });
    }
    assert_eq!(app.prog.ard.chosen().map(|b| b.port.as_str()), Some("/dev/ttyUSB7"));
    press(&mut app, &mut t, "Serial Console");
    assert!(screen(&mut app, &mut t).contains("ttyUSB7"), "the chosen port");
    assert!(fs::read_to_string(dir.join("tool/ard.log")).unwrap().contains("board list --format json"));
    assert!(app.prog.log.iter().any(|l| l == "$ arduino-cli board list --format json"), "the log names the tool run");
    // Back to STM32: its pages again.
    press(&mut app, &mut t, "STM32Cube");
    let s = screen(&mut app, &mut t);
    assert!(s.contains("Option Bytes") && s.contains("NUCLEO-TEST"), "{s}");
    // No arduino-cli: Arduino's side offers to install it.
    app.prog.ard.cli = None;
    press(&mut app, &mut t, "Arduino");
    let s = screen(&mut app, &mut t);
    assert!(s.contains("arduino-cli is not") && s.contains("Check Again"), "{s}");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn build_and_flash_tools_progress_and_errors_read_as_such() {
    assert_eq!(progress("[123/1024] Building C object esp-idf/main.c.obj"), Some(12));
    assert_eq!(progress("Writing at 0x00010000... (45 %)"), Some(45));
    assert_eq!(progress("Writing | ################################################## | 100% 0.29s"), Some(100));
    assert_eq!(progress("Sketch uses 924 bytes (2%) of program storage space."), None, "a size is no progress");
    assert_eq!(progress("[x] 50%"), Some(50));
    let out: Vec<String> = ["Compiling sketch...", "/w/blink/blink.ino:5:3: error: 'foo' was not declared in this scope", "Error during build: exit status 1"].map(String::from).to_vec();
    assert_eq!(first_error(&out).as_deref(), Some("/w/blink/blink.ino:5:3: error: 'foo' was not declared in this scope"), "the compiler's first");
    assert_eq!(arduino::summary(&["Sketch uses 924 bytes (2%) of program storage space. Maximum is 32256 bytes.".to_string()]).as_deref(), Some("924 bytes (2%) of flash"));
    assert_eq!(idf::summary(&["hello.bin binary size 0x2c5d0 bytes. Smallest app partition is 0x100000 bytes. 0xd3a30 bytes (83%) free.".to_string()]).as_deref(), Some("83% of the app partition free"));
}

fn script(path: &Path, body: &str) {
    fs::write(path, format!("#!/bin/sh\n{body}")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn an_arduino_sketch_compiles_and_uploads_for_the_chosen_board() {
    let (mut app, mut t, dir) = setup("sketch");
    fs::write(dir.join("blink.ino"), "void setup() {}\nvoid loop() {}\n").unwrap();
    let json = r#"{"detected_ports":[{"port":{"address":"/dev/ttyACM9","protocol":"serial"},"matching_boards":[{"name":"Arduino Uno","fqbn":"arduino:avr:uno"}]}]}"#;
    let bin = dir.join("tool/arduino-cli");
    script(&bin, &format!("echo \"$*\" >> \"$(dirname \"$0\")/ard.log\"\ncase \"$1\" in board) printf '%s\\n' '{json}'; exit 0 ;; esac\necho 'Sketch uses 924 bytes (2%) of program storage space. Maximum is 32256 bytes.'\ncase \"$*\" in *--upload*) echo 'Writing | ################################################## | 100% 0.20s' ;; esac\n"));
    (app.prog.ard.cli, app.prog.ard.checked, app.prog.family) = (Some(bin), true, Family::Arduino);
    app.show_side(Side::PROGRAMMER, false);
    settle(&mut app);
    press(&mut app, &mut t, "Sketch");
    let s = screen(&mut app, &mut t);
    assert!(s.contains("arduino:avr:uno") && s.contains("/dev/ttyACM9"), "the board's FQBN and port, the workspace the sketch\n{s}");
    // A bad FQBN says why in red; Esc keeps the board's.
    press(&mut app, &mut t, "arduino:avr:uno");
    for c in "uno".chars() {
        app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
    app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert!(screen(&mut app, &mut t).contains("Type an FQBN"));
    app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    press(&mut app, &mut t, "Compile");
    settle(&mut app);
    assert!(screen(&mut app, &mut t).contains("Compiling termcode-stm32-sketch-"), "named for the sketch folder");
    let last = app.prog.last.clone().unwrap();
    assert!(last.0 && last.1.ends_with("done · 924 bytes (2%) of flash"), "{last:?}");
    app.on_key(KeyEvent::new(KeyCode::F(5), KeyModifiers::NONE)); // Upload
    settle(&mut app);
    let log = fs::read_to_string(dir.join("tool/ard.log")).unwrap();
    let root = dir.display().to_string();
    assert!(log.contains(&format!("compile -b arduino:avr:uno {root}")) && log.contains(&format!("compile --upload -p /dev/ttyACM9 -b arduino:avr:uno {root}")), "{log}");
    assert!(app.prog.last.as_ref().unwrap().1.starts_with("Uploading"));
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn an_esp_idf_project_builds_flashes_around_the_console_and_sets_its_target() {
    let (mut app, mut t, dir) = setup("idf");
    fs::write(dir.join("CMakeLists.txt"), "cmake_minimum_required(VERSION 3.16)\ninclude($ENV{IDF_PATH}/tools/cmake/project.cmake)\nproject(hello)\n").unwrap();
    fs::write(dir.join("sdkconfig"), "CONFIG_IDF_TARGET=\"esp32\"\n").unwrap();
    // A framework: its export.sh puts idf.py on PATH.
    let fw = dir.join("tool/esp-idf");
    fs::create_dir_all(fw.join("bin")).unwrap();
    fs::write(fw.join("export.sh"), "PATH=\"$(dirname \"${BASH_SOURCE[0]}\")/bin:$PATH\"; export PATH\n").unwrap();
    script(&fw.join("bin/idf.py"), concat!(
        "echo \"$*\" >> \"$(dirname \"$0\")/../idf.log\"\n",
        "case \"$*\" in *set-target*) printf 'CONFIG_IDF_TARGET=\"%s\"\\n' \"$4\" > \"$2/sdkconfig\"; exit 0 ;; esac\n",
        "printf '[1/4] Building C object main.c.obj\\n[4/4] Linking\\nProject build complete.\\nhello.bin binary size 0x2c5d0 bytes. Smallest app partition is 0x100000 bytes. 0xd3a30 bytes (83%%) free.\\n'\n",
        "case \"$*\" in *' flash'*) printf 'Writing at 0x00010000... (50 %%)\\nWriting at 0x00020000... (100 %%)\\nHard resetting via RTS pin...\\n' ;; esac\n",
    ));
    // The board: a pseudo-terminal, the console on it.
    let (mut m, mut sl) = (0, 0);
    // SAFETY: valid out pointers; name, termios and winsize may be null.
    assert_eq!(unsafe { libc::openpty(&mut m, &mut sl, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) }, 0);
    // SAFETY: openpty opened both; each File owns one.
    let _board = unsafe { (<fs::File as std::os::unix::io::FromRawFd>::from_raw_fd(m), <fs::File as std::os::unix::io::FromRawFd>::from_raw_fd(sl)) };
    let mut name = [0i8; 1024];
    // SAFETY: sl is an open PTY and name is a writable buffer.
    assert_eq!(unsafe { libc::ttyname_r(sl, name.as_mut_ptr(), name.len()) }, 0);
    let tty = PathBuf::from(unsafe { std::ffi::CStr::from_ptr(name.as_ptr()) }.to_str().unwrap());
    (app.prog.idf.root, app.prog.idf.checked, app.prog.tty) = (Some(fw.clone()), true, Some(tty.clone()));
    app.show_side(Side::PROGRAMMER, false);
    settle(&mut app);
    press(&mut app, &mut t, "ESP-IDF");
    let s = screen(&mut app, &mut t);
    assert!(s.contains("hello") && s.contains("esp32") && s.contains("Erase Flash"), "the workspace's project\n{s}");
    press(&mut app, &mut t, "Build");
    settle(&mut app);
    assert!(app.prog.last.as_ref().unwrap().1.ends_with("done · 83% of the app partition free"), "{:?}", app.prog.last);
    // Flash: the console lets go of the port meanwhile, then has it again.
    serial_toggle(&mut app);
    assert!(app.prog.serial.is_some());
    press(&mut app, &mut t, "Flash");
    assert!(app.prog.serial.is_none() && app.prog.job.is_some(), "the port free for the flash");
    settle(&mut app);
    assert!(app.prog.serial.is_some(), "the console back after it");
    let log = fs::read_to_string(fw.join("idf.log")).unwrap();
    assert!(log.contains(&format!("-C {} -p {} flash", dir.display(), tty.display())), "{log}");
    assert!(app.prog.log.iter().any(|l| l.starts_with("$ idf.py -C ")), "the log shows idf.py, not the shell");
    // set-target asks first, then the chip is read again.
    picked(&mut app, Browse::Target("esp32s3".into()));
    assert!(app.prog.job.is_none() && app.prompt.is_some());
    app.run_prompt(PromptAction::Prog(Op::IdfTarget));
    settle(&mut app);
    assert_eq!(app.prog.idf.target.as_deref(), Some("esp32s3"));
    // No framework: ESP-IDF's side offers to install it.
    app.prog.serial = None;
    app.prog.idf.root = None;
    let s = screen(&mut app, &mut t);
    assert!(s.contains("ESP-IDF is not installed") && s.contains("Check Again"), "{s}");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn without_the_tool_the_view_offers_to_install_it() {
    let (mut app, mut t, dir) = setup("install");
    app.prog.cli = None;
    app.show_side(Side::PROGRAMMER, false);
    let s = screen(&mut app, &mut t);
    assert!(s.contains("STM32CubeProgrammer is not") && s.contains(" Install ") && s.contains("Check Again"), "{s}");
    assert!(!app.groups.iter().any(|g| g.tabs.iter().any(|t| t.key == KEY)), "no page");
    command(&mut app, Op::Connect);
    assert!(app.prog.job.is_none() && app.side == Side::PROGRAMMER);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_field_typed_in_moves_its_caret() {
    let (mut app, mut t, dir) = setup("caret");
    app.show_side(Side::PROGRAMMER, false);
    settle(&mut app);
    press(&mut app, &mut t, "Memory");
    press(&mut app, &mut t, "0x00000400");
    let keys = [(KeyCode::Char('4'), KeyModifiers::NONE), (KeyCode::Char('0'), KeyModifiers::NONE), (KeyCode::Home, KeyModifiers::NONE), (KeyCode::Char('x'), KeyModifiers::NONE), (KeyCode::Left, KeyModifiers::NONE), (KeyCode::Char('0'), KeyModifiers::NONE), (KeyCode::End, KeyModifiers::NONE), (KeyCode::Left, KeyModifiers::NONE), (KeyCode::Delete, KeyModifiers::NONE)];
    for (code, m) in keys {
        app.on_key(KeyEvent::new(code, m));
    }
    assert_eq!(app.prog.editing.as_ref().map(|e| e.1.as_str()), Some("0x4"));
    app.paste_text("2");
    assert_eq!(app.prog.editing.as_ref().map(|e| e.1.as_str()), Some("0x42"), "a paste at the caret");
    fs::remove_dir_all(&dir).unwrap();
}
