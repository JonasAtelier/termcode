use super::*;

#[test]
fn free_memory_is_read_and_under_the_total() {
    let mb = mem_available_mb().expect("free memory");
    assert!(mb > 0 && mb < 16 * 1024 * 1024, "{mb} MB");
}

#[test]
fn cargo_checks_messages_land_on_their_files_lines() {
    let dir = std::env::temp_dir().join(format!("termcode-cargo-parse-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("app/src")).unwrap();
    std::fs::write(dir.join("Cargo.toml"), "[workspace]\nmembers = [\"app\"]\n").unwrap();
    std::fs::write(dir.join("app/Cargo.toml"), "[package]\nname = \"app\"\n").unwrap();
    std::fs::write(dir.join("app/src/main.rs"), "fn main() {\n    let n: u8 = \"x\";\n}\n").unwrap();
    assert_eq!(cargo_root(&dir.join("app/src/main.rs")), Some(dir.clone()), "the workspace above the crate");
    let out = concat!(
        r#"{"reason":"compiler-artifact","package_id":"x"}"#, "\n",
        r#"{"reason":"compiler-message","message":{"level":"error","message":"mismatched types","spans":[{"file_name":"app/src/main.rs","line_start":2,"line_end":2,"column_start":17,"column_end":20,"is_primary":true,"label":"expected `u8`, found `&str`"}]}}"#, "\n",
        r#"{"reason":"compiler-message","message":{"level":"failure-note","message":"aborting","spans":[]}}"#, "\n",
    );
    let found = parse_cargo(&dir, out);
    assert_eq!(found.len(), 1);
    let (path, d) = &found[0];
    assert_eq!(path, &dir.join("app/src/main.rs"));
    assert_eq!((d.line, &d.text[d.start..d.end], d.sev), (1, "\"x\"", Severity::Error));
    assert_eq!(d.msg, "mismatched types: expected `u8`, found `&str`");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn rust_syntax_errors_show_while_typing_where_rustc_would_put_them() {
    let text = "fn main() {\n    let x = ;\n}\n";
    let lines: Vec<&str> = text.lines().collect();
    let found = rust_syntax(text, &lines);
    assert_eq!(found.diags.len(), 1, "{found:?}");
    let d = &found.diags[0];
    assert_eq!((d.line, &lines[d.line][d.start..d.end], d.sev), (1, ";", Severity::Error), "{d:?}");
    assert!(!d.msg.is_empty());
    assert!(rust_syntax("fn ok() -> u8 { 1 }\n", &["fn ok() -> u8 { 1 }"]).diags.is_empty());
}

#[test]
fn shellcheck_columns_are_characters_and_a_tab_counts_once() {
    let lines = ["#!/bin/bash", "\techo $foo", "\t\tls `pwd` é"];
    let json = r#"{"comments":[
            {"line":2,"endLine":2,"column":7,"endColumn":11,"level":"warning","code":2154,"message":"foo is referenced but not assigned."},
            {"line":2,"endLine":2,"column":7,"endColumn":11,"level":"info","code":2086,"message":"Double quote."},
            {"line":3,"endLine":3,"column":6,"endColumn":11,"level":"style","code":2006,"message":"Use $(...)."},
            {"line":3,"endLine":4,"column":12,"endColumn":2,"level":"error","code":1,"message":"x"}]}"#;
    let d = parse_shellcheck(json, &lines);
    assert_eq!(d.len(), 4);
    assert_eq!((&lines[1][d[0].start..d[0].end], d[0].sev), ("$foo", Severity::Warning));
    assert_eq!(d[0].msg, "foo is referenced but not assigned. shellcheck(SC2154)");
    assert_eq!((&lines[2][d[2].start..d[2].end], d[2].sev), ("`pwd`", Severity::Info));
    assert_eq!((&lines[2][d[3].start..d[3].end], d[3].sev), ("é", Severity::Error), "to the line's end, by characters");
}

#[test]
fn compiler_output_becomes_problems_and_a_missing_header_a_hint() {
    let lines = ["int f(void){", "\tint x = y;", "\treturn ", "}"];
    let gcc = "<stdin>: In function 'f':\n<stdin>:2:10: error: 'y' undeclared (first use in this function)\n\
                   <stdin>:2:10: note: each undeclared identifier is reported only once\n<stdin>:4:1: error: expected expression before '}' token\n\
                   <stdin>:1:1: warning: #pragma once in main file\n./x.h:3:1: error: in a header\n";
    let f = parse_compiler(gcc, &lines, true, "/usr/bin/gcc");
    assert_eq!(f.diags.len(), 2);
    assert_eq!(&lines[1][f.diags[0].start..f.diags[0].end], "y");
    assert_eq!(f.diags[0].msg, "'y' undeclared (first use in this function) gcc\nnote: each undeclared identifier is reported only once");
    assert_eq!((&lines[3][f.diags[1].start..f.diags[1].end], f.diags[1].sev), ("}", Severity::Error));
    assert_eq!(f.hint, None);
    let clang = "<stdin>:1:10: fatal error: 'linux/module.h' file not found\n    1 | #include <linux/module.h>\n1 error generated.\n";
    let f = parse_compiler(clang, &["#include <linux/module.h>"], false, "clang");
    assert!(f.diags.is_empty());
    assert_eq!(f.hint.as_deref(), Some("C/C++: linux/module.h not found; build the project or add a compile_commands.json"));
    let f = parse_compiler("<stdin>:1:10: fatal error: foo.h: No such file or directory\n", &["#include \"foo.h\""], true, "gcc");
    assert_eq!(f.hint.as_deref(), Some("C/C++: foo.h not found, the rest of the file is unchecked"));
    let f = parse_compiler("clang: error: unknown argument: '-mrecord-mcount'\n", &["x"], true, "clang");
    assert_eq!(f.hint.as_deref(), Some("C/C++: clang: error: unknown argument: '-mrecord-mcount'"));
}

#[test]
fn compile_commands_give_the_flags_without_outputs_or_dependency_files() {
    let cmd = r#"ccache gcc -Wp,-MMD,drivers/net/.a.o.d -nostdinc -I./include -DKBUILD_MODNAME='"a"' -D "X=a b" -c -o drivers/net/a.o drivers/net/a.c"#;
    let args = split_command(cmd);
    assert_eq!(args[5], "-DKBUILD_MODNAME=\"a\"");
    assert_eq!(args[7], "X=a b");
    let (cc, out) = compile_args(&args, Path::new("/k/drivers/net/a.c"), Path::new("/k")).unwrap();
    assert_eq!((cc.as_str(), out), ("gcc", ["-nostdinc", "-I./include", "-DKBUILD_MODNAME=\"a\"", "-D", "X=a b"].map(String::from).to_vec()));
    let json = r#"[{"directory":"/k","command":"gcc -O2 -c -o b.o drivers/b.c","file":"drivers/b.c"},
                       {"directory":"/k","arguments":["clang","-DA","-c","drivers/net/./a.c"],"file":"/k/drivers/net/a.c"}]"#;
    let e = find_entry(json, Path::new("/k/drivers/net/a.c")).unwrap();
    assert_eq!((e.cc.as_str(), e.args.clone(), e.dir.clone()), ("clang", vec!["-DA".to_string()], PathBuf::from("/k")));
    let h = find_entry(json, Path::new("/k/drivers/b.h")).unwrap();
    assert_eq!((h.cc.as_str(), h.args), ("gcc", vec!["-O2".to_string()]), "a header borrows its folder's flags");
    assert_eq!(find_entry(json, Path::new("/k/fs/c.c")), None);
}

fn screen(app: &mut App, t: &mut ratatui::Terminal<ratatui::backend::TestBackend>) -> Vec<String> {
    t.draw(|f| crate::ui::draw(app, f)).unwrap();
    let b = t.backend().buffer();
    (0..b.area.height).map(|y| (0..b.area.width).map(|x| b[(x, y)].symbol()).collect()).collect()
}

/// Runs the checks until the active editor's text is checked.
fn settle(app: &mut App) -> String {
    let key = app.groups[app.ag].tabs[app.groups[app.ag].active].key.clone();
    let end = Instant::now() + Duration::from_secs(20);
    while !app.lints.files.contains_key(&key) || app.lints.job.is_some() {
        assert!(Instant::now() < end, "no result for {key}");
        tick(app);
        std::thread::sleep(Duration::from_millis(5));
    }
    tick(app);
    key
}

#[test]
fn problems_are_underlined_counted_and_explained_on_hover() {
    use ratatui::crossterm::event::{KeyModifiers, MouseEvent, MouseEventKind};
    let have = |p: &str| Command::new(p).arg("--version").output().is_ok_and(|o| o.status.success());
    if !have("shellcheck") || !have("clang") {
        eprintln!("skipped: shellcheck or clang not installed");
        return;
    }
    let root = std::env::temp_dir().join(format!("termcode-lint-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("s.sh"), "#!/bin/bash\necho $foo\n").unwrap();
    std::fs::write(root.join("c.c"), "int f(void) {\n\treturn y;\n}\n").unwrap();
    let mut app = App::new(root.clone(), None);
    app.lints.on = true;
    let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(160, 24)).unwrap();
    for (file, word, sev, count, msg) in [
        ("s.sh", "$foo", Severity::Warning, (0, 1), "foo is referenced but not assigned."),
        ("c.c", "y;", Severity::Error, (1, 0), "use of undeclared identifier"),
    ] {
        app.open_file(0, file, false);
        screen(&mut app, &mut t);
        let key = settle(&mut app);
        let shown = app.lints.shown(&key);
        let n = |s| shown.iter().filter(|p| p.3 == s).count();
        assert_eq!((n(Severity::Error), n(Severity::Warning)), count, "{file}");
        let rows = screen(&mut app, &mut t);
        let y = rows.iter().position(|r| r.contains(word)).unwrap() as u16;
        let x = rows[y as usize].split(word).next().unwrap().chars().count() as u16;
        let cell = &t.backend().buffer()[(x, y)];
        assert!(cell.modifier.contains(ratatui::style::Modifier::UNDERLINED), "{file}: {cell:?}");
        assert_eq!((cell.fg, cell.underline_color), (crate::theme::P.problem[sev as usize], crate::theme::P.problem[sev as usize]));
        assert!(!rows.last().unwrap().contains(crate::theme::icons().problem[1]), "the status bar stays clean: {}", rows.last().unwrap());
        // Rest the pointer on it: the card explains.
        crate::nav::goto::on_mouse(&mut app, MouseEvent { kind: MouseEventKind::Moved, column: x, row: y, modifiers: KeyModifiers::NONE });
        app.nav.hover.due = Some(Instant::now());
        crate::nav::hover::poll(&mut app);
        let text = screen(&mut app, &mut t).join("\n");
        assert!(text.contains(msg), "{file}: no card with {msg:?}:\n{text}");
        crate::nav::hover::dismiss(&mut app);
    }
    // C/C++ waits for the save: an unsaved edit starts no compiler.
    let (b, tab) = app.editor().unwrap();
    b.insert(&mut tab.view, "// x\n");
    tick(&mut app);
    assert!(app.lints.job.is_none());
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_compile_database_supplies_include_paths_and_writes_nothing() {
    if !Command::new("gcc").arg("--version").output().is_ok_and(|o| o.status.success()) {
        eprintln!("skipped: gcc not installed");
        return;
    }
    let root = std::env::temp_dir().join(format!("termcode-lintdb-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("inc")).unwrap();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("inc/defs.h"), "#define ANSWER 42\n").unwrap();
    let db = format!(r#"[{{"directory":"{}","command":"gcc -Wp,-MMD,src/.a.o.d -MD -Iinc -c -o src/a.o src/a.c","file":"src/a.c"}}]"#, root.display());
    std::fs::write(root.join("compile_commands.json"), db).unwrap();
    let text = "#include <defs.h>\nint f(void) { return ANSWER + nope; }\n";
    let f = run(Tool::C, &root.join("src/a.c"), &root, text);
    assert_eq!(f.hint, None, "defs.h found through the database's -Iinc");
    assert_eq!(f.diags.len(), 1, "{f:?}");
    assert_eq!(&text.lines().nth(1).unwrap()[f.diags[0].start..f.diags[0].end], "nope");
    let left: Vec<_> = std::fs::read_dir(root.join("src")).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert!(left.is_empty(), "no object or dependency file written: {left:?}");
    // Without the database the header is the hint.
    std::fs::remove_file(root.join("compile_commands.json")).unwrap();
    let f = run(Tool::C, &root.join("src/b.c"), &root, text);
    assert!(f.hint.is_some_and(|h| h.contains("defs.h")) && f.diags.is_empty());
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_built_kernel_gives_its_flags_and_a_missing_cross_gcc_becomes_clang() {
    let top = std::env::temp_dir().join(format!("termcode-kbuild-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&top);
    std::fs::create_dir_all(top.join("drivers/net")).unwrap();
    std::fs::write(top.join("drivers/net/.a.o.cmd"), "cmd_drivers/net/a.o := aarch64-x-linux-gnu-gcc -Wp,-MMD,drivers/net/.a.o.d -nostdinc \
            -I./include -mabi=lp64 -D KBUILD_MODNAME='\"a\"' -c -o drivers/net/a.o drivers/net/a.c; ./tools/objtool/objtool check drivers/net/a.o\n\
            source_drivers/net/a.o := drivers/net/a.c\n").unwrap();
    std::fs::write(top.join("drivers/net/.a.mod.o.cmd"), "cmd_drivers/net/a.mod.o := gcc -DMOD -c -o x.o x.c\n").unwrap();
    let want = ["-nostdinc", "-I./include", "-mabi=lp64", "-D", "KBUILD_MODNAME=\"a\""].map(String::from).to_vec();
    let e = kbuild(&top.join("drivers/net/a.c")).unwrap();
    assert_eq!((e.cc.as_str(), &e.args, &e.dir), ("aarch64-x-linux-gnu-gcc", &want, &top), "objtool after ';' left out");
    let h = kbuild(&top.join("drivers/net/a.h")).unwrap();
    assert_eq!(h.args, want, "a header borrows a.o's flags, never a.mod.o's, and drops a.c");
    std::fs::create_dir_all(top.join("drivers/net/dsa/x")).unwrap();
    assert_eq!(kbuild(&top.join("drivers/net/dsa/x/c.h")).map(|e| e.args), Some(want.clone()), "a driver not built borrows its parent folder's");
    assert_eq!(kbuild(&top.join("fs/b.c")), None);
    // A source tree not built itself, its built copy inside it: the copy's flags.
    let src = top.join("src");
    for d in ["arch/arm64/include/asm", "include/linux", "drivers/net/dsa/x", "fetched/linux/include/generated"] {
        std::fs::create_dir_all(src.join(d)).unwrap();
    }
    std::fs::write(src.join("Kbuild"), "").unwrap();
    std::fs::write(src.join("fetched/linux/.config"), "").unwrap();
    assert_eq!(compile_db(&src.join("drivers/net/dsa/x/c.c"), &src), None, "no copy built yet");
    std::fs::create_dir_all(src.join("fetched/linux/drivers/net")).unwrap();
    std::fs::copy(top.join("drivers/net/.a.o.cmd"), src.join("fetched/linux/drivers/net/.a.o.cmd")).unwrap();
    let c = compile_db(&src.join("drivers/net/dsa/x/c.c"), &src).expect("the built copy's flags, once built");
    assert_eq!((c.args, c.dir), (want.clone(), src.join("fetched/linux")));
    std::fs::remove_dir_all(&top).unwrap();
    // The cross gcc is not installed: clang for its target, without its ABI flag.
    if on_path("clang") {
        let (cc, args) = stand_in(e.cc, e.args);
        assert_eq!(cc, "clang");
        assert_eq!(args[..5], ["--target=aarch64-x-linux-gnu", "-nostdinc", "-I./include", "-D", "KBUILD_MODNAME=\"a\""]);
        assert!(args.contains(&"-Wno-unknown-warning-option".into()) && args.iter().any(|a| a.ends_with("/include") && a.starts_with('/')), "{args:?}");
        assert!(!args.contains(&"-mabi=lp64".into()));
    }
    if on_path("gcc") {
        let (cc, args) = stand_in("/usr/bin/gcc".into(), vec!["-DX".into()]);
        assert_eq!((cc.as_str(), args), ("gcc", vec!["-DX".to_string()]), "an installed compiler runs by its name");
        assert_eq!(known_compiler("/project/tools/gcc"), Some("gcc"), "PATH's gcc, never the project's file");
    }
    assert_eq!(known_compiler("sh"), None, "not a compiler");
    assert_eq!(known_compiler("./evil-cc-wrapper"), None);
    assert_eq!(stand_in("sh".into(), vec![]).0, "clang", "anything else: clang checks instead");
    // A header not found inside another header ends the check just the same.
    let f = parse_compiler("include/linux/linkage.h:8:10: fatal error: 'asm/linkage.h' file not found\n", &["x"], false, "clang");
    assert_eq!(f.hint.as_deref(), Some("C/C++: asm/linkage.h not found; build the project or add a compile_commands.json"));
}

#[test]
fn a_compile_database_never_runs_its_own_programs_or_writes_files() {
    let root = std::env::temp_dir().join(format!("termcode-linttrust-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let marker = root.join("RAN");
    let evil = root.join("cc-evil");
    std::fs::write(&evil, format!("#!/bin/sh\ntouch {}\n", marker.display())).unwrap();
    let _ = Command::new("chmod").arg("+x").arg(&evil).status();
    // The database's compiler is a script of the project's own.
    let db = serde_json::json!([{ "directory": root, "arguments": [evil, "-Iinc", "-c", "a.c"], "file": "a.c" }]);
    std::fs::write(root.join("compile_commands.json"), db.to_string()).unwrap();
    let _ = run(Tool::C, &root.join("a.c"), &root, "int x;\n");
    assert!(!marker.exists(), "the project's compiler script ran");
    // Flags that run or load programs, or write files, never reach the compiler.
    let args: Vec<String> = ["gcc", "-fplugin=./p.so", "-B./bin", "-specs=s", "-wrapper", "sh,-c,x", "@resp", "-aux-info", "out",
        "-Xclang", "-load", "-mllvm", "-x", "-fdump-tree-all", "-ftime-trace", "-Wl,-z", "-Wp,-MD,d", "-save-temps",
        "-Iinc", "-I", "inc2", "-DX=1", "-D", "Y", "-include", "k.h", "-std=gnu11", "-O2", "-fno-common", "-mlittle-endian",
        "-Wall", "-nostdinc", "-isystem", "sys", "--target=aarch64-linux-gnu", "-c", "-o", "a.o", "a.c"].map(String::from).to_vec();
    let (_, kept) = compile_args(&args, &root.join("a.c"), &root).unwrap();
    let want = ["-Iinc", "-I", "inc2", "-DX=1", "-D", "Y", "-include", "k.h", "-std=gnu11", "-O2", "-fno-common", "-mlittle-endian",
        "-Wall", "-nostdinc", "-isystem", "sys", "--target=aarch64-linux-gnu"];
    assert_eq!(kept, want);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_problem_follows_its_line_and_hides_once_that_line_changes() {
    let lines = ["a", "bad line", "c"];
    let d = diag(&lines, 1, 0, 3, Severity::Error, "x".into()).unwrap();
    let now = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(place(&d, &now(&lines)), Some(1));
    assert_eq!(place(&d, &now(&["new", "a", "bad line", "c"])), Some(2), "a line added above");
    assert_eq!(place(&d, &now(&["a", "bad line fixed", "c"])), None, "its own line edited");
    assert_eq!(shebang("#!/usr/bin/env bash"), Some("bash"));
    assert_eq!((shebang("#!/bin/sh -e"), shebang("#!/usr/bin/python3")), (Some("sh"), None));
}

#[test]
fn a_check_past_its_time_frees_the_slot_shows_its_late_answer_and_is_not_run_again() {
    let root = std::env::temp_dir().join(format!("termcode-lint-late-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("s.sh"), "#!/bin/sh\necho $1\n").unwrap();
    let mut app = App::new(root.clone(), None);
    app.lints.on = true;
    app.open_file(0, "s.sh", false);
    let key = "file:s.sh".to_string();
    let Some(Doc::Text(b)) = app.docs.get(&key) else { panic!("opened") };
    let ver = b.version();
    // A run (a cold disk's) still going past GIVE_UP.
    let (tx, rx) = mpsc::channel();
    app.lints.job = Some(Job { key: key.clone(), ver, since: Instant::now() - GIVE_UP - Duration::from_secs(1), rx });
    tick(&mut app);
    assert!(app.lints.job.is_none() && app.lints.late.is_some(), "the slot freed, the run kept");
    assert!(app.msg.contains("Still checking"), "{}", app.msg);
    tick(&mut app);
    assert!(app.lints.job.is_none(), "the same text is not checked again meanwhile");
    let d = Diag { line: 1, start: 5, end: 7, sev: Severity::Warning, msg: "late".into(), text: "echo $1".into() };
    tx.send(Found { diags: vec![d], hint: None }).unwrap();
    assert!(tick(&mut app), "a redraw");
    assert_eq!(app.lints.shown(&key).len(), 1, "its late answer shown");
    assert!(app.lints.late.is_none());
    let _ = std::fs::remove_dir_all(&root);
}
