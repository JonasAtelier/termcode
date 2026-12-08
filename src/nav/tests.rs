use super::*;
use std::fs;
use std::time::{Duration, Instant};

fn live() -> Arc<AtomicUsize> {
    Arc::default()
}

fn fixture(tag: &str, files: &[(&str, &str)]) -> PathBuf {
    let d = std::env::temp_dir().join(format!("termcode-nav-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    for (p, text) in files {
        let f = d.join(p);
        fs::create_dir_all(f.parent().unwrap()).unwrap();
        fs::write(f, text).unwrap();
    }
    d
}

fn top(v: &[Location]) -> Vec<(&str, usize, Kind)> {
    v.iter().map(|l| (l.path.as_str(), l.line, l.kind)).collect()
}

fn until(done: impl Fn() -> bool) -> bool {
    let t = Instant::now();
    while !done() && t.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(10));
    }
    done()
}

const DSA_H: &str = "#ifndef DSA_H\n#define DSA_H\nstruct dsa_port;\n#define DSA_MAX_PORTS 12\nstruct dsa_port {\n\tint index;\n};\n\
        typedef struct {\n\tint a;\n} dsa_cfg_t;\nstruct brace_next\n{\n\tint b;\n};\nenum dsa_tag {\n\tDSA_TAG_NONE = 0,\n\tDSA_TAG_MXL,\n};\n\
        int dsa_port_change_master(struct dsa_port *dp,\n\t\t\t   int x);\n#endif\n";
const PORT_C: &str = "#include \"dsa.h\"\n\nint\ndsa_port_change_master(struct dsa_port *dp,\n\t\t       int x)\n{\n\
        \treturn dsa_call(x,\n\t\t\tDSA_TAG_MXL,\n\t\t\t0);\n}\n";
const USER_C: &str = "#include \"dsa.h\"\nstatic int helper(struct dsa_port *dp)\n{\n\treturn dsa_port_change_master(dp, DSA_MAX_PORTS);\n}\n";

fn c_tree(tag: &str) -> PathBuf {
    fixture(tag, &[("c/dsa.h", DSA_H), ("c/port.c", PORT_C), ("c/user.c", USER_C)])
}

#[test]
fn symbol_at_takes_byte_offsets_with_cjk_and_tabs() {
    // Bytes: tab 0, 中 1..4, 文 4..7, space 7, foo_bar 8..15, ( 15, x0 16..18, ) 18.
    let l = "\t中文 foo_bar(x0)";
    assert_eq!(symbol_at(l, 10), Some(("foo_bar".into(), 8..15)));
    assert_eq!(symbol_at(l, 8), Some(("foo_bar".into(), 8..15)));
    assert_eq!(symbol_at(l, 15), Some(("foo_bar".into(), 8..15)), "just past the word");
    assert_eq!(symbol_at(l, 16), Some(("x0".into(), 16..18)));
    assert_eq!(symbol_at(l, 1), None, "CJK is not an identifier");
    assert_eq!(symbol_at(l, 2), None, "inside a CJK char");
    assert_eq!(symbol_at(l, 0), None, "tab");
    assert_eq!(symbol_at(l, 99), None, "past the line");
    assert_eq!(symbol_at("a = 0x1f;", 5), None, "number");
    assert_eq!(symbol_at("", 0), None);
    assert_eq!((lang_for("a/b.c"), lang_for("x.hpp"), lang_for("m.rs")), (Lang::C, Lang::C, Lang::Rust));
    assert_eq!((lang_for("p.py"), lang_for("g.go"), lang_for("s.sh"), lang_for("t.tsx")), (Lang::Python, Lang::Go, Lang::Shell, Lang::Js));
    assert_eq!(lang_for("Makefile"), Lang::Other);
}

#[test]
fn non_identifiers_are_rejected_before_rg() {
    let root = std::env::temp_dir();
    for bad in [".*", "", "a b", "9x", "a|b", "foo$", "x;rm", "名前"] {
        assert!(definitions(&root, bad, Lang::C, "", 0, "", &live()).is_err(), "{bad:?}");
        assert!(references(&root, bad, Lang::Other, &live()).is_err(), "{bad:?}");
    }
    assert_eq!(regex_escape("a.b*"), r"a\.b\*");
}

#[test]
fn c_definitions() {
    let root = c_tree("c");
    let d = |s: &str| definitions(&root, s, Lang::C, "c/user.c", 4, USER_C, &live()).unwrap();
    // Forward declaration (line 3) excluded.
    assert_eq!(top(&d("dsa_port")), [("c/dsa.h", 5, Kind::Type)]);
    assert_eq!(top(&d("dsa_cfg_t")), [("c/dsa.h", 10, Kind::Type)]);
    assert_eq!(top(&d("brace_next")), [("c/dsa.h", 11, Kind::Type)]);
    assert_eq!(top(&d("DSA_MAX_PORTS")), [("c/dsa.h", 4, Kind::Macro)]);
    // The call argument `DSA_TAG_MXL,` in port.c is not an enumerator.
    assert_eq!(top(&d("DSA_TAG_MXL")), [("c/dsa.h", 17, Kind::Value)]);
    // Kernel-style two-line definition first, the multi-line prototype after it.
    let v = d("dsa_port_change_master");
    assert_eq!(top(&v), [("c/port.c", 4, Kind::Function), ("c/dsa.h", 19, Kind::Decl)]);
    assert_eq!(v[0].col, 1);
    assert!(v[0].score < v[1].score);
    // A parameter above the cursor wins outright.
    assert_eq!(top(&d("dp")), [("c/user.c", 2, Kind::Local)]);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn kernel_macros_labels_and_long_enums() {
    let big = format!("enum big {{\n{}\tLATE_ONE,\n}};\n", (0..300).map(|i| format!("\tE_{i},\n")).collect::<String>());
    let root = fixture(
        "kmac",
        &[
            ("k/lock.c", "static DEFINE_MUTEX(foo_lock);\nDEFINE_SPINLOCK(bar_lock);\nDEFINE_PER_CPU(int, pcpu_cnt);\n"),
            ("k/lock.h", "DECLARE_PER_CPU(int, pcpu_cnt);\nextern struct mutex foo_lock;\n"),
            ("k/big.h", &big),
        ],
    );
    let d = |s: &str| top(&definitions(&root, s, Lang::C, "k/user.c", 1, "", &live()).unwrap()).into_iter().map(|(p, n, k)| (p.to_string(), n, k)).collect::<Vec<_>>();
    let v = |x: &[(&str, usize, Kind)]| x.iter().map(|&(p, n, k)| (p.to_string(), n, k)).collect::<Vec<_>>();
    assert_eq!(d("foo_lock"), v(&[("k/lock.c", 1, Kind::Value), ("k/lock.h", 2, Kind::Decl)]));
    assert_eq!(d("bar_lock"), v(&[("k/lock.c", 2, Kind::Value)]));
    assert_eq!(d("pcpu_cnt"), v(&[("k/lock.c", 3, Kind::Value), ("k/lock.h", 1, Kind::Decl)]));
    assert_eq!(d("LATE_ONE"), v(&[("k/big.h", 302, Kind::Value)]), "301 lines below its enum line");
    // A label and a local of the same name: the label on its `goto` line, the local elsewhere.
    let buf = "int f(int x)\n{\n\tint out = 0;\n\tif (x)\n\t\tgoto out;\n\treturn 0;\nout:\n\treturn out;\n}\n";
    let at = |line: usize| top(&definitions(&root, "out", Lang::C, "k/f.c", line, buf, &live()).unwrap()).into_iter().map(|(_, n, k)| (n, k)).collect::<Vec<_>>();
    assert_eq!(at(5), [(7, Kind::Label)]);
    assert_eq!(at(8), [(3, Kind::Local)]);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn context_reads_are_capped_and_unread_context_keeps_the_candidate() {
    let root = fixture("ctx", &[("huge.c", &"abcdefghi\n".repeat(200_000))]);
    let n = read_lines(&root.join("huge.c")).len();
    assert!((100_000..110_000).contains(&n), "{n} lines from a 2 MB file");
    assert_eq!(settle(Kind::Function, 1, Need::FuncEnd, &[] as &[&str], 5), Some(Kind::Function));
    assert_eq!(settle(Kind::Value, 0, Need::InEnum, &["x(a,", "\tFOO,"], 1), None);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn other_language_definitions() {
    let rs = "pub fn rust_fn(x: u32) -> u32 {\n    x\n}\npub struct RustStruct {\n    a: u8,\n}\nmacro_rules! rust_macro {\n    () => {};\n}\n";
    let py = "class PyClass:\n    def py_method(self, arg):\n        return arg\n";
    let root = fixture(
        "langs",
        &[
            ("rs/lib.rs", rs),
            ("rs/use.rs", "fn main() { rust_fn(1); rust_macro!(); let s: RustStruct; }\n"),
            ("py/mod.py", py),
            ("go/main.go", "package main\n\nfunc (s *Server) Serve(addr string) error {\n\treturn nil\n}\n"),
            ("sh/run.sh", "do_build() {\n  :\n}\nfunction do_test {\n  do_build\n}\n"),
        ],
    );
    let d = |s: &str, l: Lang| top(&definitions(&root, s, l, "", 0, "", &live()).unwrap()).into_iter().map(|(p, n, k)| (p.to_string(), n, k)).collect::<Vec<_>>();
    let one = |p: &str, n: usize, k: Kind| vec![(p.to_string(), n, k)];
    assert_eq!(d("rust_fn", Lang::Rust), one("rs/lib.rs", 1, Kind::Function));
    assert_eq!(d("RustStruct", Lang::Rust), one("rs/lib.rs", 4, Kind::Type));
    assert_eq!(d("rust_macro", Lang::Rust), one("rs/lib.rs", 7, Kind::Macro));
    assert_eq!(d("PyClass", Lang::Python), one("py/mod.py", 1, Kind::Type));
    assert_eq!(d("py_method", Lang::Python), one("py/mod.py", 2, Kind::Function));
    assert_eq!(d("Serve", Lang::Go), one("go/main.go", 3, Kind::Function));
    assert_eq!(d("do_build", Lang::Shell), one("sh/run.sh", 1, Kind::Function));
    assert_eq!(d("do_test", Lang::Shell), one("sh/run.sh", 4, Kind::Function));
    // Parameters from the buffer.
    let local = |s: &str, l: Lang, f: &str, line: usize, buf: &str| top(&definitions(&root, s, l, f, line, buf, &live()).unwrap())[0].1;
    assert_eq!(local("x", Lang::Rust, "rs/lib.rs", 2, rs), 1);
    assert_eq!(local("arg", Lang::Python, "py/mod.py", 3, py), 2);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn ranking_buffer_dir_pair_shallow_then_declarations() {
    let root = fixture(
        "rank",
        &[
            ("r/a/foo.c", "int rank_me = 0;\n"), // stale on disk: the buffer wins
            ("r/a/other.c", "int rank_me = 2;\n"),
            ("r/a/decl.h", "extern int rank_me;\n"),
            ("r/b/foo.h", "int rank_me = 3;\n"),
            ("r/c/d/e.c", "int rank_me = 5;\n"),
            ("r/z.c", "int rank_me = 4;\n"),
        ],
    );
    let v = definitions(&root, "rank_me", Lang::C, "r/a/foo.c", 1, "\n\nint rank_me = 1;\n", &live()).unwrap();
    let paths: Vec<_> = v.iter().map(|l| (l.path.as_str(), l.line)).collect();
    assert_eq!(paths, [("r/a/foo.c", 3), ("r/a/other.c", 1), ("r/b/foo.h", 1), ("r/z.c", 1), ("r/c/d/e.c", 1), ("r/a/decl.h", 1)]);
    assert_eq!(v.last().unwrap().kind, Kind::Decl);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn references_are_whole_words_sorted_and_capped() {
    let root = c_tree("refs");
    let v = references(&root, "dsa_port", Lang::C, &live()).unwrap();
    let want = [("c/dsa.h", 3, Kind::Word), ("c/dsa.h", 5, Kind::Word), ("c/dsa.h", 19, Kind::Word), ("c/port.c", 4, Kind::Word), ("c/user.c", 2, Kind::Word)];
    assert_eq!(top(&v), want);
    fs::remove_dir_all(&root).unwrap();
    // ~150 KiB of rg output, over a pipe buffer: rg must end on the closed pipe.
    let root = fixture("cap", &[("big.c", &"cap_word x;\n".repeat(5000))]);
    let v = references(&root, "cap_word", Lang::C, &live()).unwrap();
    assert_eq!(v.len(), MAX_REFS);
    assert!(v.windows(2).all(|w| w[0].line < w[1].line));
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn cancel_closes_the_pipe_reaps_rg_and_ends_the_worker() {
    let root = fixture("cancel", &[("big.c", &"cap_word x;\n".repeat(5000))]);
    // Stop after the first hit while rg still has ~150 KiB to write: the reaper's
    // wait() returns (and counts it out) only because the pipe was closed.
    let (stop, count, mut n) = (AtomicBool::new(false), live(), 0);
    rg(&root, &["-F", "-e", "cap_word"], Ctl { stop: &stop, live: &count }, |_| {
        n += 1;
        stop.store(true, Ordering::Relaxed);
        true
    })
    .unwrap();
    assert_eq!(n, 1);
    assert!(until(|| count.load(Ordering::SeqCst) == 0), "rg was not reaped after the reader stopped");
    // Background query: cancelled sends nothing and its worker ends.
    let p = spawn(root.clone(), "cap_word".into(), Lang::C, Query::References, live());
    p.cancel();
    assert!(until(|| p.worker.is_finished()), "worker thread leaked");
    assert!(p.rx.try_recv().is_err());
    // Not cancelled: the ranked result arrives.
    let p = spawn(root.clone(), "cap_word".into(), Lang::C, Query::References, live());
    assert_eq!(p.rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap().len(), MAX_REFS);
    assert!(until(|| p.worker.is_finished()));
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn queries_wait_for_a_free_rg_slot() {
    let root = fixture("queue", &[("a.c", "q_word\n")]);
    let live = Arc::new(AtomicUsize::new(MAX_LIVE_RG)); // two abandoned rg still running
    let run = |stop: Arc<AtomicBool>| {
        let (r, l) = (root.clone(), live.clone());
        std::thread::spawn(move || {
            let mut n = 0;
            rg(&r, &["-F", "-e", "q_word"], Ctl { stop: &stop, live: &l }, |_| {
                n += 1;
                true
            })
            .unwrap();
            n
        })
    };
    let h = run(Arc::new(AtomicBool::new(false)));
    std::thread::sleep(Duration::from_millis(100));
    assert!(!h.is_finished(), "rg started without a free slot");
    live.fetch_sub(1, Ordering::SeqCst); // one of them ended
    assert!(until(|| h.is_finished()));
    assert_eq!(h.join().unwrap(), 1);
    assert!(until(|| live.load(Ordering::SeqCst) == MAX_LIVE_RG - 1), "finished rg counted out");
    // Cancelled while waiting: gives up without starting rg or taking a slot.
    live.fetch_add(1, Ordering::SeqCst);
    let stop = Arc::new(AtomicBool::new(false));
    let h = run(stop.clone());
    std::thread::sleep(Duration::from_millis(50));
    stop.store(true, Ordering::Relaxed);
    assert!(until(|| h.is_finished()));
    assert_eq!((h.join().unwrap(), live.load(Ordering::SeqCst)), (0, MAX_LIVE_RG));
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn take_slot_is_atomic_under_concurrent_takers() {
    let (count, peak) = (live(), live());
    let takers: Vec<_> = (0..8)
        .map(|_| {
            let (count, peak) = (count.clone(), peak.clone());
            std::thread::spawn(move || {
                let mut got = 0;
                for _ in 0..20_000 {
                    if take_slot(&count) {
                        peak.fetch_max(count.load(Ordering::SeqCst), Ordering::SeqCst);
                        got += 1;
                        count.fetch_sub(1, Ordering::SeqCst);
                    }
                }
                got
            })
        })
        .collect();
    let got: usize = takers.into_iter().map(|h| h.join().unwrap()).sum();
    assert!(got > 0);
    assert!(peak.load(Ordering::SeqCst) <= MAX_LIVE_RG, "{} rg at once", peak.load(Ordering::SeqCst));
    assert_eq!(count.load(Ordering::SeqCst), 0);
}

/// nav/mod.rs never signals a process: kill, killpg, raise, sigqueue and pthread_kill
/// appear nowhere in its code (comments aside), as identifiers, methods or commands.
#[test]
fn nav_sends_no_signals() {
    let text = include_str!("mod.rs");
    let forbidden = [["ki", "ll"].concat(), ["ki", "llpg"].concat(), ["rai", "se"].concat(), ["sig", "queue"].concat(), ["pthread_k", "ill"].concat()];
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    for (n, line) in text.lines().enumerate() {
        let code = line.split("//").next().unwrap_or("").as_bytes();
        for f in &forbidden {
            let hit = (0..code.len().saturating_sub(f.len() - 1)).any(|i| {
                code[i..].starts_with(f.as_bytes()) && (i == 0 || !word(code[i - 1])) && code.get(i + f.len()).is_none_or(|b| !word(*b))
            });
            assert!(!hit, "nav/mod.rs:{}: {f:?} in {line:?}", n + 1);
        }
    }
}

#[test]
fn history_back_forward_like_vscode() {
    let m = |l: usize| ("f.c".to_string(), l, 1);
    let mut h = NavHistory::default();
    h.push(m(1)); // jump 1 -> 2
    h.push(m(2)); // jump 2 -> 3
    assert_eq!(h.back(m(3)), Some(m(2)));
    assert_eq!(h.back(m(2)), Some(m(1)));
    assert_eq!(h.back(m(1)), None);
    assert_eq!(h.forward(m(1)), Some(m(2)));
    h.push(m(2)); // a new jump 2 -> 9 drops Forward (3)
    assert_eq!(h.forward(m(9)), None);
    assert_eq!(h.back(m(9)), Some(m(2)));
    let mut h = NavHistory::default();
    h.push(m(5));
    h.push(m(5));
    assert_eq!(h.back.len(), 1, "repeated jumps from one spot are one entry");
    for i in 0..60 {
        h.push(m(i));
    }
    assert_eq!(h.back.len(), MAX_HISTORY);
    let mut last = None;
    while let Some(x) = h.back(m(99)) {
        last = Some(x);
    }
    assert_eq!(last, Some(m(10)), "the oldest 10 fell off");
}

/// `NAV_TREE=/path/to/linux cargo test kernel_timing -- --ignored --nocapture`
#[test]
#[ignore = "needs a kernel tree in NAV_TREE"]
fn kernel_timing() {
    let root = PathBuf::from(std::env::var("NAV_TREE").unwrap());
    let from = "net/dsa/slave.c";
    let buf = fs::read_to_string(root.join(from)).unwrap();
    // NULL: thousands of candidates, bounded by MAX_RAW_HITS and the 1 MB context reads.
    for sym in ["dsa_port_change_master", "dsa_port", "dsa2_mutex", "NULL"] {
        let t = Instant::now();
        let v = definitions(&root, sym, Lang::C, from, 1, &buf, &live()).unwrap();
        println!("{sym}: {:?}, {} results", t.elapsed(), v.len());
        for l in v.iter().take(3) {
            println!("  {}:{}:{} {:?} {}", l.path, l.line, l.col, l.kind, l.preview.trim());
        }
    }
}
