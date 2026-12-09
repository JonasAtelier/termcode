use super::*;
use std::os::unix::fs::PermissionsExt;

#[test]
fn api_options_abbreviate() {
    let a = |v: &[&str]| cli(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    assert_eq!(a(&["--he"]), Ok(()), "the usage, not a method");
    assert_eq!(a(&["--t"]), Err("--to: a pid or a folder".into()));
}

#[test]
fn procargs_give_argv_without_the_executable_path_or_environment() {
    let mut buf = 3i32.to_ne_bytes().to_vec();
    buf.extend_from_slice(b"/usr/local/bin/termcode\0\0\0\0termcode\0api\0a b\0HOME=/h\0");
    assert_eq!(parse_procargs(&buf), ["termcode", "api", "a b"]);
    assert!(parse_procargs(&buf[..2]).is_empty());
    #[cfg(target_os = "macos")]
    assert_eq!(cmdline(std::process::id() as i32).first(), std::env::args().next().as_ref());
}

#[test]
fn api_refuses_an_unknown_option_before_asking_any_termcode() {
    let a = |v: &[&str]| cli_args(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    for bad in ["--help=x", "--bogus", "-x"] {
        assert_eq!(a(&[bad]), Err(format!("unknown option {bad:?}\n{CLI_HELP}")));
    }
    assert_eq!(a(&["hello", "--bogus"]), Err(format!("unknown option \"--bogus\"\n{CLI_HELP}")), "after the method too");
    assert_eq!((a(&["--he"]), a(&["--sk"]), a(&["-h"])), (Ok(CliArgs::Help), Ok(CliArgs::Skill), Ok(CliArgs::Help)), "abbreviated");
    assert_eq!(a(&["--t", "-7", "hello", "{}"]), Ok(CliArgs::Call { to: Some("-7".into()), rest: vec!["hello".into(), "{}".into()] }), "a value is never an option");
}

#[test]
fn socket_peer_identity_and_process_liveness_are_preserved() {
    let dir = std::env::temp_dir().join(format!("termcode-peer-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let listener = UnixListener::bind(dir.join("peer.sock")).unwrap();
    let _client = UnixStream::connect(dir.join("peer.sock")).unwrap();
    let (server, _) = listener.accept().unwrap();
    assert_eq!(peer(&server), Some((std::process::id() as i32, unsafe { libc::geteuid() })));
    assert!(process_alive(std::process::id()));
    assert!(process_alive(1));
    assert!(!process_alive(u32::MAX));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_watching_connection_gets_each_change_as_an_event() {
    let dir = std::env::temp_dir().join(format!("termcode-api-watch-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("run")).unwrap();
    fs::set_permissions(dir.join("run"), fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(dir.join("a.txt"), "hello\n").unwrap();
    fs::write(dir.join("b.txt"), "other\n").unwrap();
    let mut app = App::new(fs::canonicalize(&dir).unwrap(), None);
    app.open_file(0, "a.txt", false);
    app.api = start(&dir.join("run"));
    let sock = dir.join(format!("run/{}.sock", std::process::id()));
    let s = UnixStream::connect(&sock).unwrap();
    (&s).write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"events.watch\",\"params\":{\"topics\":[\"buffer.changed\",\"file.saved\"]}}\n").unwrap();
    let mut lines = BufReader::new(s.try_clone().unwrap());
    lines.get_ref().set_read_timeout(Some(Duration::from_millis(20))).unwrap();
    let mut next = |app: &mut App| -> Value {
        for _ in 0..300 {
            tick(app);
            let mut line = String::new();
            if lines.read_line(&mut line).is_ok_and(|n| n > 0) {
                return serde_json::from_str(&line).unwrap();
            }
        }
        panic!("nothing came");
    };
    let first = next(&mut app);
    assert_eq!(first["result"]["watching"], json!(["buffer.changed", "file.saved"]), "{first}");
    // An edit, then a save: an event each, on the same connection.
    methods::call(&mut app, "buffer.edit", &json!({"path": "a.txt", "changes": [{"start": {"line": 1}, "text": "say "}]})).ok();
    let ev = next(&mut app);
    assert_eq!((ev["method"].as_str(), ev["params"]["topic"].as_str(), ev["params"]["path"].as_str()), (Some("event"), Some("buffer.changed"), Some("a.txt")), "{ev}");
    app.save_doc("file:a.txt").unwrap();
    let ev = next(&mut app);
    assert_eq!(ev["params"]["topic"], "file.saved", "{ev}");
    // An edit on a file not open yet: changed too (not only opened).
    methods::call(&mut app, "buffer.edit", &json!({"path": "b.txt", "changes": [{"start": {"line": 1}, "text": "x"}]})).ok();
    let ev = next(&mut app);
    assert_eq!((ev["params"]["topic"].as_str(), ev["params"]["path"].as_str()), (Some("buffer.changed"), Some("b.txt")), "{ev}");
    // An unknown topic is refused.
    assert!(methods::call(&mut app, "events.watch", &json!({"topics": ["nope"]})).is_err());
    drop(app);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn clients_notify_ask_the_user_and_mark_lines() {
    let dir = std::env::temp_dir().join(format!("termcode-api-ui-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("run")).unwrap();
    fs::set_permissions(dir.join("run"), fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(dir.join("a.c"), "int main() {\n    return 0;\n}\n").unwrap();
    let mut app = App::new(fs::canonicalize(&dir).unwrap(), None);
    app.api = start(&dir.join("run"));
    let sock = dir.join(format!("run/{}.sock", std::process::id()));
    let ask = |app: &mut App, req: &str, pick: Option<usize>| -> Value {
        let s = UnixStream::connect(&sock).unwrap();
        (&s).write_all(format!("{req}\n").as_bytes()).unwrap();
        let mut lines = BufReader::new(s.try_clone().unwrap());
        lines.get_ref().set_read_timeout(Some(Duration::from_millis(20))).unwrap();
        for _ in 0..300 {
            tick(app);
            // The user's click on the question's window.
            if let (Some(b), Some(p)) = (pick, app.prompt.as_ref()) {
                if let Some(crate::panel::PromptAction::ApiPick(n, i)) = p.buttons.get(b).map(|x| x.1.clone()) {
                    app.prompt = None;
                    app.api_gate.picked = Some((n, i));
                }
            }
            let mut line = String::new();
            if lines.read_line(&mut line).is_ok_and(|n| n > 0) {
                return serde_json::from_str(&line).unwrap();
            }
        }
        panic!("no reply to {req}");
    };
    // notify: on the status bar, with who said it.
    let r = ask(&mut app, r#"{"jsonrpc":"2.0","id":1,"method":"ui.notify","params":{"text":"tests passed"}}"#, None);
    assert_eq!(r["result"]["shown"], true);
    assert!(app.msg.ends_with(": tests passed"), "{}", app.msg);
    // prompt: a window with the buttons; the one clicked is the answer.
    let r = ask(&mut app, r#"{"jsonrpc":"2.0","id":2,"method":"ui.prompt","params":{"text":"Flash the board?","buttons":["Flash","Not now"]}}"#, Some(1));
    assert_eq!((r["result"]["button"].as_str(), r["result"]["index"].as_u64()), (Some("Not now"), Some(1)), "{r}");
    // Closed with Esc: no answer.
    let s = UnixStream::connect(&sock).unwrap();
    (&s).write_all(b"{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"ui.prompt\",\"params\":{\"text\":\"Sure?\"}}\n").unwrap();
    for _ in 0..50 {
        tick(&mut app);
        if app.prompt.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(app.prompt.as_ref().is_some_and(|p| p.text.iter().any(|t| t == "Sure?")));
    app.prompt = None; // Esc
    let mut lines = BufReader::new(s);
    lines.get_ref().set_read_timeout(Some(Duration::from_millis(20))).unwrap();
    let mut line = String::new();
    for _ in 0..100 {
        tick(&mut app);
        if lines.read_line(&mut line).is_ok_and(|n| n > 0) {
            break;
        }
    }
    assert!(line.contains("\"button\":null"), "{line}");
    // decorate: marks on lines, as problems (underline, hover, scrollbar); clear.
    let r = methods::call(&mut app, "ui.decorate", &json!({"path": "a.c", "marks": [{"line": 2, "severity": "warning", "note": "always 0"}]}));
    assert!(r.is_ok());
    let marks = app.lints.all("file:a.c");
    assert_eq!(marks.len(), 1);
    assert_eq!((marks[0].0, marks[0].1, marks[0].3, marks[0].4), (1, 4, crate::lint::Severity::Warning, "always 0"), "the line's text, past its indent");
    assert_eq!(app.lints.at("file:a.c", 1, 6).map(|h| h.1[0].1.clone()).as_deref(), Some("always 0"), "its note on hover");
    assert!(methods::call(&mut app, "ui.clear", &json!({})).is_ok());
    assert!(app.lints.all("file:a.c").is_empty());
    drop(app);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_gate_reads_freely_asks_before_changes_and_keeps_the_answers() {
    let agent = Client { key: (42, 7), label: "agent (pid 42)".into(), ..Client::default() };
    let mut g = Gate::default();
    assert_eq!(g.check("ask", &agent, Tier::Read), Some(true));
    assert_eq!(g.check("ask", &agent, Tier::Edit), None, "asked");
    g.answers.insert(((42, 7), Tier::Edit), true);
    g.answers.insert(((42, 7), Tier::Run), false);
    assert_eq!(g.check("ask", &agent, Tier::Edit), Some(true));
    assert_eq!(g.check("ask", &agent, Tier::Run), Some(false), "a no stays");
    let same_pid_later = Client { key: (42, 8), ..agent.clone() };
    assert_eq!(g.check("ask", &same_pid_later, Tier::Edit), None, "another process with that pid: asked again");
    assert_eq!(g.check("read-only", &agent, Tier::Edit), Some(false));
    assert_eq!(g.check("read-only", &agent, Tier::Read), Some(true));
    assert_eq!(g.check("off", &agent, Tier::Read), Some(false));
    let own = Client { key: (1, 0), label: String::new(), own: true, ..Client::default() };
    assert_eq!(g.check("ask", &own, Tier::Run), Some(true), "the user's own terminal");
    assert_eq!(g.check("off", &own, Tier::Read), Some(false));
    let g = Gate { allowed: vec![Tier::Edit], ..Gate::default() };
    assert_eq!((g.check("ask", &agent, Tier::Edit), g.check("ask", &agent, Tier::Run)), (Some(true), None));
}

#[test]
fn a_client_is_the_process_behind_shells_and_termcode_api() {
    assert!(client_of(std::process::id() as i32).own, "this termcode itself");
    // A shell this process started: its parent (here, this termcode) is behind it.
    let mut sh = std::process::Command::new("sh").args(["-c", "sleep 0.5; true"]).spawn().unwrap();
    std::thread::sleep(Duration::from_millis(100));
    assert!(client_of(sh.id() as i32).own, "a shell of termcode's own");
    let _ = sh.wait();
    let mut other = std::process::Command::new("sleep").arg("0.5").spawn().unwrap();
    std::thread::sleep(Duration::from_millis(100));
    let c = client_of(other.id() as i32);
    assert!(!c.own && c.label.starts_with("sleep 0.5 (pid "), "{c:?}");
    let _ = other.wait(); // (both end by themselves: termcode sends no signals)
}

#[test]
fn a_forwarded_open_reaches_the_event_loop_and_its_answer_comes_back() {
    let dir = std::env::temp_dir().join(format!("termcode-api-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("run")).unwrap();
    fs::set_permissions(dir.join("run"), fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(dir.join("run/999999999.sock"), "").unwrap(); // a termcode long gone
    fs::write(dir.join("run/1.sock"), "").unwrap(); // pid 1 runs: not ours to judge
    let srv = start(&dir.join("run")).expect("a socket");
    assert!(!dir.join("run/999999999.sock").exists() && dir.join("run/1.sock").exists(), "only the dead's");
    let sock = dir.join(format!("run/{}.sock", std::process::id()));
    assert_eq!(fs::metadata(&sock).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(fs::metadata(dir.join("run")).unwrap().permissions().mode() & 0o777, 0o700);
    // The event loop's side: answer what comes.
    let loop_side = std::thread::spawn(move || {
        let (req, reply, _) = srv.rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!((req["method"].as_str(), req["file"].as_str(), req["line"].as_u64()), (Some("open"), Some("/w/a.c"), Some(7)));
        reply.send(json!({"ok": true, "note": "opened /w/a.c"})).unwrap();
    });
    let got = forward(&sock, Path::new("/w"), Some(&(PathBuf::from("/w/a.c"), 7, 1)));
    loop_side.join().unwrap();
    assert_eq!(got, Forward::Done("opened /w/a.c".into()));
    assert_eq!(forward(&dir.join("none.sock"), Path::new("/w"), None), Forward::Unreachable, "a stale variable: start one here");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn open_opens_here_switches_folders_and_refuses_what_would_be_lost() {
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let dir = std::env::temp_dir().join(format!("termcode-api-open-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let (here, there) = (dir.join("here"), dir.join("there"));
    fs::create_dir_all(&here).unwrap();
    fs::create_dir_all(&there).unwrap();
    fs::write(here.join("a.c"), "int a;\n").unwrap();
    let mut app = App::new(fs::canonicalize(&here).unwrap(), None);
    let root = app.root.clone();
    let req = |root: &Path, file: Option<&Path>| {
        let mut v = json!({"method": "open", "root": root, "line": 1, "col": 1});
        if let Some(f) = file {
            v["file"] = json!(f);
        }
        v
    };
    // This folder: the file opens in place.
    let r = handle(&mut app, &req(&root, Some(&root.join("a.c"))));
    assert_eq!(r["ok"], true);
    assert!(app.groups[app.ag].tabs.iter().any(|t| t.key == "file:a.c"));
    assert_eq!(handle(&mut app, &req(&root, None))["note"], "already open here");
    // A file of this workspace whose own root would be a subfolder: here too.
    fs::create_dir_all(root.join("main")).unwrap();
    fs::write(root.join("main/b.c"), "int b;\n").unwrap();
    assert_eq!(handle(&mut app, &req(&root.join("main"), Some(&root.join("main/b.c"))))["ok"], true);
    assert!(app.reroot.is_none() && app.groups[app.ag].tabs.iter().any(|t| t.key == "file:main/b.c"));
    // Another folder with an unsaved file: refused, termcode stays.
    app.focus = crate::panel::Focus::Editor;
    app.on_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
    let r = handle(&mut app, &req(&there, None));
    assert!(r["error"].as_str().unwrap().contains("1 unsaved file: save it first") && app.reroot.is_none() && !app.quit, "{r}");
    app.on_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
    // Saved: the switch, as a launch there.
    let r = handle(&mut app, &req(&there, None));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!((app.reroot.as_deref(), app.reload, app.quit), (Some(there.to_str().unwrap()), true, true));
    // A herdr Code tab: that folder's own tab instead.
    let mut tab = App::new(fs::canonicalize(&here).unwrap(), None);
    tab.tab = true;
    assert_eq!(handle(&mut tab, &req(&there, None))["tab"], true);
    assert_eq!(handle(&mut tab, &json!({"method": "bogus"}))["ok"], false);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_socket_folder_others_can_enter_is_refused() {
    let dir = std::env::temp_dir().join(format!("termcode-api-shared-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(start(&dir).is_none());
    fs::remove_dir_all(&dir).unwrap();
}
