use super::*;
use crate::git::graph::Lanes;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

/// A scratch dir, removed on drop.
struct Tmp(PathBuf);

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn tmp(name: &str) -> Tmp {
    let d = std::env::temp_dir().join(format!("termcode-gitops-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    Tmp(d)
}

/// Run a `sh -e` script in `dir`; panics with its stderr on failure.
fn sh(dir: &Path, script: &str) -> String {
    let o = Command::new("sh").arg("-ec").arg(script).current_dir(dir).output().unwrap();
    assert!(o.status.success(), "{script}\n{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).into_owned()
}

const IDENT: &str = "git config user.name Tester; git config user.email t@example.com; git config commit.gpgsign false";

/// `<tmp>/r`: an empty repo on `main` with an identity.
fn repo(t: &Tmp) -> PathBuf {
    sh(&t.0, &format!("git init -q -b main r; cd r; {IDENT}"));
    t.0.join("r")
}

fn index_of(r: &Path, path: &str) -> Vec<u8> {
    Command::new("git").arg("-C").arg(r).args(["cat-file", "blob", &format!(":0:{path}")]).output().unwrap().stdout
}

#[test]
fn commit_graph_is_written_once_when_missing() {
    let t = tmp("cgraph");
    let r = repo(&t);
    sh(&r, "git commit -q --allow-empty -m a; git commit -q --allow-empty -m b");
    let file = r.join(".git/objects/info/commit-graph");
    assert!(!file.exists());
    assert_eq!(ensure_commit_graph(&r), Ok(true));
    assert!(file.exists());
    let before = fs::metadata(&file).unwrap().modified().unwrap();
    sh(&r, "git commit -q --allow-empty -m c");
    assert_eq!(ensure_commit_graph(&r), Ok(false), "an existing one is kept");
    assert_eq!(fs::metadata(&file).unwrap().modified().unwrap(), before);
    assert_eq!(log_page(&r, 0, PAGE).unwrap().items.len(), 3, "a partial graph still lists all");
    // A split graph (gc with writeCommitGraph, fetch.writeCommitGraph) counts too.
    let t2 = tmp("cgraph-split");
    let r2 = repo(&t2);
    sh(&r2, "git commit -q --allow-empty -m a; git commit-graph write --reachable --split");
    assert!(r2.join(".git/objects/info/commit-graphs/commit-graph-chain").exists());
    assert_eq!(ensure_commit_graph(&r2), Ok(false));
}

#[test]
fn log_pages_100_100_50_with_refs() {
    let t = tmp("log");
    let r = repo(&t);
    sh(
        &r,
        "i=1; while [ $i -le 250 ]; do git commit -q --allow-empty -m c$i -m \"body $i\"
             if [ $i = 10 ]; then git tag -a v1 -m v1; fi; if [ $i = 20 ]; then git branch old; fi; i=$((i+1)); done
             git update-ref refs/remotes/origin/main HEAD~1",
    );
    let (mut all, mut sizes) = (Vec::new(), Vec::new());
    loop {
        let p = log_page(&r, all.len(), PAGE).unwrap();
        sizes.push((p.items.len(), p.more));
        all.extend(p.items);
        if !p.more {
            break;
        }
    }
    assert_eq!(sizes, [(100, true), (100, true), (50, false)]);
    let want: Vec<String> = sh(&r, "git rev-list --topo-order HEAD").lines().map(String::from).collect();
    assert_eq!(all.iter().map(|c| c.hash.clone()).collect::<Vec<_>>(), want);
    let top = &all[0];
    assert_eq!((top.subject.as_str(), top.body.as_str(), top.author_name.as_str()), ("c250", "body 250", "Tester"));
    assert_eq!(top.author_email, "t@example.com");
    assert!(top.author_time > 0 && top.commit_time >= top.author_time);
    assert_eq!(top.parents, [all[1].hash.clone()]);
    assert!(top.short.len() >= 7 && top.hash.starts_with(&top.short));
    assert_eq!(top.refs, [RefLabel::Current("main".into())]);
    assert_eq!(all[1].refs, [RefLabel::Remote("origin/main".into())]);
    assert_eq!(all[240].refs, [RefLabel::Tag("v1".into())]);
    assert_eq!(all[230].refs, [RefLabel::Branch("old".into())]);
    assert!(all[249].parents.is_empty());
    sh(&r, "git checkout -q --detach HEAD~3");
    assert_eq!(log_page(&r, 0, 1).unwrap().items[0].refs, [RefLabel::Head]);
}

#[test]
fn graph_lanes_survive_page_boundaries() {
    let t = tmp("graph");
    let r = repo(&t);
    sh(
        &r,
        "c() { git commit -q --allow-empty -m $1; }; c A; c B; git checkout -q -b side; c D; c E
             git checkout -q main; c C; git merge -q --no-edit -m M side
             git checkout -q -b f2 HEAD~1; c F; git checkout -q main; git merge -q --no-edit -m M2 f2",
    );
    let whole = log_page(&r, 0, PAGE).unwrap().items;
    let one = Lanes::default().rows(&whole);
    for size in 1..whole.len() {
        let (mut lanes, mut rows) = (Lanes::default(), Vec::new());
        loop {
            let p = log_page(&r, rows.len(), size).unwrap();
            rows.extend(lanes.rows(&p.items));
            if !p.more {
                break;
            }
        }
        // The shape; a branch's colour reaches across pages once the GRAPH lays out all
        // of them again (scm), so colours are not compared here.
        let shape = |rows: &[crate::git::graph::GraphRow]| rows.iter().map(|r| (r.node, r.cells.iter().map(|c| c.glyph).collect::<String>())).collect::<Vec<_>>();
        assert_eq!(shape(&rows), shape(&one), "page size {size}");
    }
    let text: Vec<String> = one.iter().map(|r| r.cells.iter().map(|c| c.glyph).collect()).collect();
    assert!(text[0].starts_with("●─╮"), "{text:?}");
    assert!(text.iter().filter(|l| l.contains('╯')).count() >= 2, "{text:?}");
}

#[test]
fn commit_files_rename_add_delete_root_and_merge() {
    let t = tmp("files");
    let r = repo(&t);
    sh(
        &r,
        "printf 'one\\ntwo\\nthree\\nfour\\n' > keep.txt; echo gone > gone.txt; printf '\\0\\1' > bin.dat
             git add .; git commit -qm root
             git mv keep.txt moved.txt; echo five >> moved.txt; git rm -q gone.txt; echo new > 新檔.txt
             git add .; git commit -qm second",
    );
    let files = commit_files(&r, "HEAD").unwrap();
    let get = |p: &str| files.iter().find(|f| f.path == p).cloned().unwrap();
    let mv = get("moved.txt");
    assert_eq!((mv.status, mv.orig_path.as_deref(), mv.additions, mv.deletions), ('R', Some("keep.txt"), Some(1), Some(0)));
    assert_eq!((get("gone.txt").status, get("gone.txt").deletions), ('D', Some(1)));
    assert_eq!((get("新檔.txt").status, get("新檔.txt").additions), ('A', Some(1)));
    assert_eq!(files.len(), 3);
    let root = commit_files(&r, "HEAD~1").unwrap();
    assert_eq!(root.len(), 3);
    assert!(root.iter().all(|f| f.status == 'A'), "{root:?}");
    let bin = root.iter().find(|f| f.path == "bin.dat").unwrap();
    assert_eq!((bin.additions, bin.deletions), (None, None));
    let (old, new) = commit_sides(&r, "HEAD", &mv).unwrap();
    assert_eq!((old.bytes.as_slice(), new.bytes.as_slice()), (&b"one\ntwo\nthree\nfour\n"[..], &b"one\ntwo\nthree\nfour\nfive\n"[..]));

    sh(
        &r,
        "git checkout -q -b side; echo s > s.txt; git add .; git commit -qm s
             git checkout -q main; echo m > m.txt; git add .; git commit -qm m; git merge -q --no-edit side",
    );
    let m = commit_files(&r, "HEAD").unwrap();
    assert_eq!(m.iter().map(|f| (f.status, f.path.as_str())).collect::<Vec<_>>(), [('A', "s.txt")]);
    let h = commit_hover(&r, "main~2").unwrap();
    assert_eq!((h.commit.subject.as_str(), h.files, h.insertions, h.deletions), ("second", 3, 2, 1));
    assert_eq!(commit_hover(&r, "HEAD").unwrap().commit.refs, [RefLabel::Current("main".into())]);
    assert!(commit_files(&r, "nope").is_err());
}

#[test]
fn file_at_root_binary_missing_and_cap() {
    let t = tmp("fileat");
    let r = repo(&t);
    sh(&r, "printf 'a\\r\\nb' > t.txt; printf 'x\\0y' > b.bin; git add .; git commit -qm root; echo c > c.txt; git add .; git commit -qm two");
    let root = commit_files(&r, "HEAD~1").unwrap();
    let tf = root.iter().find(|f| f.path == "t.txt").unwrap();
    let (old, new) = commit_sides(&r, "HEAD~1", tf).unwrap();
    assert_eq!(old, Blob::default(), "a root commit's parent side is empty");
    assert_eq!((new.bytes.as_slice(), new.binary), (&b"a\r\nb"[..], false));
    let b = file_at(&r, "HEAD", "b.bin").unwrap();
    assert_eq!((b.bytes.as_slice(), b.binary), (&b"x\0y"[..], true));
    assert_eq!(file_at(&r, "HEAD~1", "c.txt").unwrap(), Blob::default());
    assert!(file_at(&r, "nope", "t.txt").is_err());
    assert!(file_at(&r, "--output=x", "t.txt").is_err());
    sh(&r, "head -c 1100000 /dev/zero | tr '\\0' a > big.txt; git add big.txt; git commit -qm big");
    let big = file_at(&r, "HEAD", "big.txt").unwrap();
    assert_eq!((big.truncated, big.bytes.len()), (true, CAP));
}

#[test]
fn branch_create_checkout_delete() {
    let t = tmp("branch");
    let r = repo(&t);
    sh(&r, "git commit -q --allow-empty -m one; git tag -a v1 -m v1");
    create_branch(&r, "feat", None).unwrap();
    assert_eq!(head(&r).unwrap(), Head::Branch("feat".into()));
    sh(&r, "git commit -q --allow-empty -m two");
    checkout(&r, "main").unwrap();
    let e = delete_branch(&r, "feat", false).unwrap_err();
    assert!(e.contains("not fully merged"), "{e}");
    create_branch(&r, "from-tag", Some("v1")).unwrap();
    checkout(&r, "main").unwrap();
    delete_branch(&r, "feat", true).unwrap();
    delete_branch(&r, "from-tag", false).unwrap();
    checkout(&r, "v1").unwrap();
    assert!(matches!(head(&r).unwrap(), Head::Detached(_)));
    let all = refs(&r).unwrap();
    let v1 = sh(&r, "git rev-parse v1^{commit}");
    assert_eq!(
        all.iter().map(|x| (x.kind, x.name.as_str(), x.current)).collect::<Vec<_>>(),
        [(RefKind::Branch, "main", false), (RefKind::Tag, "v1", false)]
    );
    assert_eq!(all[1].hash, v1.trim(), "annotated tags are peeled");
    assert!(create_branch(&r, "-x", None).is_err());
    assert!(checkout(&r, "-f").is_err());
}

#[test]
fn stash_round_trip_with_untracked() {
    let t = tmp("stash");
    let r = repo(&t);
    sh(&r, "echo a > a.txt; echo b > b.txt; git add .; git commit -qm one; echo a2 >> a.txt; echo u > new.txt");
    let u = StashOpts { include_untracked: true, ..Default::default() };
    stash_push(&r, "-m wip", u).unwrap();
    assert!(!r.join("new.txt").exists());
    assert_eq!(fs::read(r.join("a.txt")).unwrap(), b"a\n");
    let l = stash_list(&r).unwrap();
    assert_eq!((l.len(), l[0].index, l[0].message.as_str()), (1, 0, "On main: -m wip"));
    stash_apply(&r, 0).unwrap();
    assert!(r.join("new.txt").exists());
    assert_eq!(stash_list(&r).unwrap().len(), 1);
    sh(&r, "git reset -q --hard; git clean -qfd");
    stash_pop(&r, 0).unwrap();
    assert_eq!(fs::read(r.join("new.txt")).unwrap(), b"u\n");
    assert!(stash_list(&r).unwrap().is_empty());
    stash_push(&r, "", u).unwrap();
    assert!(stash_list(&r).unwrap()[0].message.starts_with("WIP on main:"));
    stash_drop(&r, 0).unwrap();
    assert!(stash_list(&r).unwrap().is_empty());
    assert!(stash_push(&r, "", StashOpts::default()).unwrap_err().contains("No local changes"));
    sh(&r, "echo s >> a.txt; git add a.txt; echo w >> b.txt");
    stash_push(&r, "staged", StashOpts { staged_only: true, ..Default::default() }).unwrap();
    assert_eq!(sh(&r, "git status --porcelain"), " M b.txt\n");
}

#[test]
fn commit_dialog() {
    let t = tmp("commit");
    let r = repo(&t);
    assert_eq!(log_page(&r, 0, PAGE).unwrap(), Page { items: vec![], more: false });
    assert_eq!(head(&r).unwrap(), Head::Unborn("main".into()));
    assert!(commit(&r, " \n\t", CommitOpts::default()).unwrap_err().contains("Empty"));
    assert_eq!(commit(&r, "x", CommitOpts::default()).unwrap_err(), "Nothing staged to commit");
    sh(&r, "echo a > a.txt; git add a.txt");
    let msg = "-n --amend subject\n\nline two\n  indented";
    commit(&r, msg, CommitOpts::default()).unwrap();
    assert_eq!(last_commit_message(&r).unwrap(), msg);
    assert_eq!(commit(&r, "again", CommitOpts::default()).unwrap_err(), "Nothing staged to commit");
    commit(&r, "amended", CommitOpts { amend: true, signoff: true, all: false }).unwrap();
    assert_eq!(last_commit_message(&r).unwrap(), "amended\n\nSigned-off-by: Tester <t@example.com>");
    assert_eq!(log_page(&r, 0, PAGE).unwrap().items.len(), 1);
    sh(&r, "echo b >> a.txt");
    assert_eq!(commit(&r, "x", CommitOpts::default()).unwrap_err(), "Nothing staged to commit");
    commit(&r, "all", CommitOpts { all: true, ..Default::default() }).unwrap();
    assert_eq!(sh(&r, "git status --porcelain"), "");
}

#[test]
fn undo_last_commit_root_normal_merge() {
    let t = tmp("undo");
    let r = repo(&t);
    sh(&r, "echo a > a.txt; git add .; git commit -qm root");
    assert!(undo_last_commit(&r, false).unwrap_err().contains("initial"));
    sh(&r, "echo b > b.txt; git add .; git commit -qm two");
    undo_last_commit(&r, false).unwrap();
    assert_eq!(last_commit_message(&r).unwrap(), "root");
    assert_eq!(sh(&r, "git status --porcelain"), "A  b.txt\n");
    sh(
        &r,
        "git commit -qm two; git checkout -q -b side HEAD~1; echo s > s.txt; git add .; git commit -qm s
             git checkout -q main; git merge -q --no-edit side",
    );
    assert!(undo_last_commit(&r, false).unwrap_err().contains("merge"));
    undo_last_commit(&r, true).unwrap();
    assert_eq!(last_commit_message(&r).unwrap(), "two");
    assert_eq!(sh(&r, "git status --porcelain"), "A  s.txt\n");
}

#[test]
fn stage_one_hunk_byte_exact() {
    let t = tmp("hunk");
    let r = repo(&t);
    let name = "資料 *.txt";
    let mut base: Vec<u8> = (1..=12).map(|i| format!("l{i}\r\n")).collect::<String>().into_bytes();
    base.extend_from_slice(b"end");
    let swap = |b: &[u8], from: &str, to: &str| String::from_utf8(b.to_vec()).unwrap().replacen(from, to, 1).into_bytes();
    let work = swap(&swap(&swap(&base, "l2\r\n", "L2\r\n"), "l4\r\n", "L4\r\nx\r\n"), "end", "END\n");
    fs::write(r.join(name), &base).unwrap();
    sh(&r, "echo same > '資料 a.txt'; git add -A; git commit -qm base");
    fs::write(r.join(name), &work).unwrap();
    let hs = hunks(&base, &work);
    assert_eq!(hs.len(), 3, "{hs:?}");
    stage_hunk(&r, name, &hs[1]).unwrap();
    assert_eq!(index_of(&r, name), swap(&base, "l4\r\n", "L4\r\nx\r\n"));
    stage_hunk(&r, name, &hs[2]).unwrap_err();
    let rest = hunks(&index_of(&r, name), &work);
    assert_eq!(rest.len(), 2);
    stage_hunk(&r, name, &rest[1]).unwrap();
    stage_hunk(&r, name, &hunks(&index_of(&r, name), &work)[0]).unwrap();
    assert_eq!(index_of(&r, name), work);
    assert!(stage_hunk(&r, "untracked.txt", &hs[0]).is_err());
}

#[test]
fn hunks_cover_edges() {
    assert_eq!(hunks(b"", b"a\n"), [Hunk { old_start: 0, old_len: 0, new_start: 0, new_len: 1 }]);
    assert_eq!(hunks(b"a\nb", b"a\nb\n"), [Hunk { old_start: 1, old_len: 1, new_start: 1, new_len: 1 }]);
    assert_eq!(hunks(b"a\r\n", b"a\n").len(), 1);
    assert!(hunks(b"same\n", b"same\n").is_empty());
    assert_eq!(quote("a/資 \"q\"\\\t"), "\"a/\\350\\263\\207 \\\"q\\\"\\\\\\t\"");
}

#[test]
fn hunk_patch_on_empty_and_emptied_files() {
    let t = tmp("hunk0");
    let r = repo(&t);
    sh(&r, "touch e.txt; printf 'x\\ny\\n' > f.txt; git add .; git commit -qm base; printf 'new' > e.txt; : > f.txt");
    stage_hunk(&r, "e.txt", &hunks(b"", b"new")[0]).unwrap();
    stage_hunk(&r, "f.txt", &hunks(b"x\ny\n", b"")[0]).unwrap();
    assert_eq!((index_of(&r, "e.txt"), index_of(&r, "f.txt")), (b"new".to_vec(), Vec::new()));
}

#[test]
fn blame_dirty_buffer() {
    let t = tmp("blame");
    let r = repo(&t);
    sh(&r, "printf 'one\\ntwo\\n' > f.txt; git add .; git commit -qm first");
    let buf = b"one\nnew line\ntwo\n";
    let b0 = blame_line(&r, "f.txt", 0, buf).unwrap();
    assert_eq!((b0.summary.as_str(), b0.author.as_str(), b0.author_email.as_str()), ("first", "Tester", "t@example.com"));
    assert!(b0.hash.is_some() && b0.author_time > 0);
    assert_eq!(blame_line(&r, "f.txt", 1, buf).unwrap().hash, None);
    assert_eq!(blame_line(&r, "f.txt", 2, buf).unwrap().summary, "first");
    assert!(blame_line(&r, "f.txt", 9, buf).is_err());
}

#[test]
fn conflict_markers_with_diff3() {
    let t = tmp("conflict");
    let r = repo(&t);
    sh(
        &r,
        "git config merge.conflictStyle diff3; printf 'a\\nb\\nc\\n' > f.txt; echo x > d.txt; git add .; git commit -qm base
             git checkout -q -b side; printf 'a\\nTHEIRS\\nc\\n' > f.txt; git rm -q d.txt; git commit -qam theirs
             git checkout -q main; printf 'a\\nOURS\\nc\\n' > f.txt; echo y > d.txt; git commit -qam ours",
    );
    let e = merge(&r, "side").unwrap_err();
    assert!(e.contains("CONFLICT"), "{e}");
    let text = fs::read_to_string(r.join("f.txt")).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let g = parse_conflict_markers(&text);
    assert_eq!(g.len(), 1, "{text}");
    assert_eq!((&lines[g[0].current.clone()], &lines[g[0].base.clone().unwrap()], &lines[g[0].incoming.clone()]), (&["OURS"][..], &["b"][..], &["THEIRS"][..]));
    assert_eq!((g[0].start, g[0].end, g[0].current_label.as_str(), g[0].incoming_label.as_str()), (1, 7, "HEAD", "side"));
    merge_abort(&r).unwrap();
    assert_eq!(sh(&r, "git ls-files -u"), "");

    let two_way = "x\r\n<<<<<<< ours\r\n1\r\n2\r\n=======\r\n3\r\n>>>>>>> theirs\r\ny\n<<<<<<< open\nz\n";
    let g = parse_conflict_markers(two_way);
    assert_eq!(g.len(), 1);
    assert_eq!((g[0].start, g[0].end, g[0].current.clone(), g[0].base.clone(), g[0].incoming.clone()), (1, 6, 2..4, None, 5..6));
    assert_eq!((g[0].current_label.as_str(), g[0].incoming_label.as_str()), ("ours", "theirs"));
    assert!(parse_conflict_markers("<<<<<<<< not a marker\n=======\n>>>>>>>\n").is_empty());
}

#[test]
fn fetch_pull_push_sync_publish_against_bare_remote() {
    let t = tmp("remote");
    sh(
        &t.0,
        &format!(
            "git init -q --bare -b main remote.git
                 git init -q -b main a; cd a; {IDENT}; git remote add origin ../remote.git
                 git commit -q --allow-empty -m one; git push -q -u origin main 2>/dev/null; cd ..
                 git clone -q remote.git b; cd b; {IDENT}; git config pull.rebase true"
        ),
    );
    let (a, b) = (t.0.join("a"), t.0.join("b"));
    sh(&a, "git commit -q --allow-empty -m two");
    let s = sync_status(&a).unwrap();
    assert_eq!((s.head, s.upstream.as_deref(), s.ahead, s.behind), (Head::Branch("main".into()), Some("origin/main"), 1, 0));
    push(&a).unwrap();
    assert_eq!(sync_status(&a).unwrap().ahead, 0);

    sh(&b, "git commit -q --allow-empty -m local");
    fetch(&b, false).unwrap();
    let s = sync_status(&b).unwrap();
    assert_eq!((s.ahead, s.behind), (1, 1));
    sync(&b).unwrap();
    let s = sync_status(&b).unwrap();
    assert_eq!((s.ahead, s.behind), (0, 0));
    assert_eq!(parents(&b, "HEAD").unwrap().len(), 1, "pull.rebase=true must not merge");
    pull(&a).unwrap();
    assert_eq!(last_commit_message(&a).unwrap(), "local");

    create_branch(&a, "feature", None).unwrap();
    let s = sync_status(&a).unwrap();
    assert_eq!((s.head, s.upstream), (Head::Branch("feature".into()), None));
    assert!(push(&a).unwrap_err().contains("no upstream"));
    assert_eq!(default_remote(&a).as_deref(), Some("origin"));
    publish(&a, "origin").unwrap();
    assert_eq!(sync_status(&a).unwrap().upstream.as_deref(), Some("origin/feature"));

    let remote = |r: &Path| refs(r).unwrap().into_iter().filter(|x| x.kind == RefKind::Remote).map(|x| x.name).collect::<Vec<_>>();
    fetch(&b, false).unwrap();
    assert_eq!(remote(&b), ["origin/feature", "origin/main"]);
    checkout_remote(&b, "origin/feature").unwrap();
    assert_eq!(sync_status(&b).unwrap().upstream.as_deref(), Some("origin/feature"));
    checkout(&b, "main").unwrap();
    sh(&a, "git push -q origin --delete feature");
    fetch(&b, true).unwrap();
    assert_eq!(remote(&b), ["origin/main"]);
}

/// Staging a hunk compares and patches in git's clean form: an `eol=crlf`
/// file with an LF index, and a `tr a-z A-Z` clean filter.
#[test]
fn stage_hunk_applies_clean_conversion() {
    let t = tmp("clean");
    let r = repo(&t);
    sh(
        &r,
        "printf 'c.txt text eol=crlf\nu.txt filter=up\n' > .gitattributes; git config filter.up.clean 'tr a-z A-Z'
             printf 'l1\nl2\nl3\nl4\nl5\nl6\n' > c.txt; printf 'a\nb\nc\nd\ne\n' > u.txt
             git add .; git commit -qm base; rm c.txt; git checkout -- c.txt",
    );
    assert_eq!(fs::read(r.join("c.txt")).unwrap(), b"l1\r\nl2\r\nl3\r\nl4\r\nl5\r\nl6\r\n", "CRLF working tree");
    assert_eq!(index_of(&r, "c.txt"), b"l1\nl2\nl3\nl4\nl5\nl6\n", "LF index");
    fs::write(r.join("c.txt"), "L1\r\nl2\r\nl3\r\nl4\r\nl5\r\nL6\r\n").unwrap();
    let (index, work) = stage_sides(&r, "c.txt").unwrap();
    let hs = hunks(&index, &work);
    assert_eq!(hs.len(), 2, "two hunks, not the whole file: {hs:?}");
    stage_hunk(&r, "c.txt", &hs[0]).unwrap();
    assert_eq!(index_of(&r, "c.txt"), b"L1\nl2\nl3\nl4\nl5\nl6\n", "still LF, one line changed");

    assert_eq!(index_of(&r, "u.txt"), b"A\nB\nC\nD\nE\n");
    fs::write(r.join("u.txt"), "a\nx\nc\nd\ny\n").unwrap();
    let (index, work) = stage_sides(&r, "u.txt").unwrap();
    assert_eq!(work, b"A\nX\nC\nD\nY\n", "the clean filter ran");
    let hs = hunks(&index, &work);
    assert_eq!(hs.len(), 2, "{hs:?}");
    stage_hunk(&r, "u.txt", &hs[1]).unwrap();
    assert_eq!(index_of(&r, "u.txt"), b"A\nB\nC\nD\nY\n");
}

/// The user's own ssh (no BatchMode) reading /dev/tty fails at once: git
/// runs in its own session, without a controlling tty.
#[test]
#[cfg(target_os = "linux")] // reads the child's session and fds from /proc
fn user_ssh_cannot_prompt_on_the_tty() {
    let t = tmp("tty");
    let r = repo(&t);
    let probe = t.0.join("ssh-probe");
    let script = t.0.join("fake-ssh.sh");
    fs::write(
        &script,
        format!("#!/bin/sh\nawk '{{print $6}}' /proc/$$/stat > '{}'\nif read -r x < /dev/tty; then echo read-tty >> '{}'; fi\nexit 1\n", probe.display(), probe.display()),
    )
    .unwrap();
    sh(&t.0, &format!("chmod +x '{}'", script.display()));
    sh(&r, &format!("git remote add origin fakehost:repo.git; git config core.sshCommand '{}'", script.display()));
    let t0 = Instant::now();
    let e = fetch(&r, false).unwrap_err();
    assert!(t0.elapsed() < Duration::from_secs(10), "returned quickly");
    assert!(e.contains("Could not read from remote") || e.contains("fatal"), "{e}");
    let got = fs::read_to_string(&probe).unwrap();
    let sid: i64 = got.lines().next().unwrap().trim().parse().unwrap();
    // SAFETY: getsid(0) only reads this process's session id.
    let ours = unsafe { libc::getsid(0) } as i64;
    assert_ne!(sid, ours, "ssh ran in another session (git's own)");
    assert!(!got.contains("read-tty"), "no tty to prompt on");
}

#[test]
fn branch_names_are_checked_by_git() {
    let t = tmp("refname");
    let r = repo(&t);
    assert!(valid_branch_name(&r, "feature/x-1").is_ok());
    for bad in ["", "-x", "a..b", "a b", "x.lock", "@{u}"] {
        assert!(valid_branch_name(&r, bad).is_err(), "{bad:?}");
    }
}

/// A `+` refspec in remote.*.push must never force: push sends an explicit, plain refspec.
#[test]
fn push_never_forces_even_with_a_plus_refspec() {
    let t = tmp("force");
    sh(
        &t.0,
        &format!(
            "git init -q --bare -b main remote.git; git init -q -b main a; cd a; {IDENT}; git remote add origin ../remote.git
                 git commit -q --allow-empty -m one; git push -q -u origin main 2>/dev/null; git commit -q --allow-empty -m two
                 git push -q origin main 2>/dev/null; git reset -q --hard HEAD~1; git commit -q --allow-empty -m diverged
                 git config remote.origin.push '+refs/heads/*:refs/heads/*'"
        ),
    );
    let a = t.0.join("a");
    let before = sh(&t.0, "git -C remote.git rev-parse main");
    assert!(push(&a).is_err(), "a non-fast-forward is refused");
    assert_eq!(sh(&t.0, "git -C remote.git rev-parse main"), before, "remote untouched");
    assert_eq!(default_remote(&t.0.join("a")).as_deref(), Some("origin"));
}

/// A write's git outlives this process safely: its output goes to (unlinked) files,
/// not pipes, and it has its own session, so Ctrl+C in our terminal never reaches it.
#[test]
#[cfg(target_os = "linux")] // reads the child's session and fds from /proc
fn write_calls_need_no_pipes_and_no_terminal() {
    let t = tmp("detach");
    let r = repo(&t);
    let probe = t.0.join("probe");
    sh(
        &r,
        &format!(
            "mkdir hooks; printf '#!/bin/sh\\nreadlink /proc/self/fd/2 > {p}\\nawk \"{{print \\$6}}\" /proc/self/stat >> {p}\\nstat -L -c %%a /proc/self/fd/2 >> {p}\\n' > hooks/pre-commit; \
                 chmod +x hooks/pre-commit; git config core.hooksPath hooks; echo a > a.txt; git add a.txt",
            p = probe.display()
        ),
    );
    commit(&r, "probe", CommitOpts::default()).unwrap();
    let got = fs::read_to_string(&probe).unwrap();
    let mut lines = got.lines();
    let fd2 = lines.next().unwrap();
    assert!(!fd2.starts_with("pipe:") && fd2.contains(".termcode-git-") && fd2.ends_with("(deleted)"), "{fd2}");
    let sid: i64 = lines.next().unwrap().trim().parse().unwrap();
    // SAFETY: getsid(0) only reads this process's session id.
    assert_ne!(sid, unsafe { libc::getsid(0) } as i64, "its own session");
    assert_eq!(lines.next(), Some("600"), "only we can read its output");
}

#[test]
#[cfg(target_os = "linux")] // reads the child's session and fds from /proc
fn read_calls_get_their_own_process_group_but_no_session() {
    let t = tmp("pgrp");
    let r = repo(&t);
    let out = read(&r, &["-c", "alias.pg=!cat /proc/self/stat", "pg"]).unwrap().text();
    // /proc/<pid>/stat after the name: state, ppid, pgrp, session.
    let f: Vec<i64> = out.rsplit_once(')').unwrap().1.split_whitespace().skip(2).take(2).map(|x| x.parse().unwrap()).collect();
    // SAFETY: getpgrp and getsid(0) only read this process's ids.
    let (pg, sid) = unsafe { (libc::getpgrp() as i64, libc::getsid(0) as i64) };
    assert!(f[0] != pg && f[1] == sid, "pgrp {} (ours {pg}), session {} (ours {sid})", f[0], f[1]);
}

#[test]
fn network_calls_cannot_prompt_or_stall() {
    let t = tmp("net");
    let r = repo(&t);
    let envs = |c: &Command| -> HashMap<String, Option<String>> {
        c.get_envs().map(|(k, v)| (k.to_string_lossy().into(), v.map(|v| v.to_string_lossy().into()))).collect()
    };
    let c = git(&r, Mode::Net);
    let args: Vec<String> = c.get_args().map(|a| a.to_string_lossy().into()).collect();
    assert_eq!(args[0], "--literal-pathspecs");
    for kv in ["http.lowSpeedLimit=1000", "http.lowSpeedTime=30"] {
        assert!(args.windows(2).any(|w| w[0] == "-c" && w[1] == kv), "{args:?}");
    }
    let e = envs(&c);
    assert_eq!((e["GIT_TERMINAL_PROMPT"].as_deref(), e["LC_ALL"].as_deref(), e["GIT_EDITOR"].as_deref()), (Some("0"), Some("C"), Some("true")));
    if std::env::var_os("GIT_SSH_COMMAND").is_none() && std::env::var_os("GIT_SSH").is_none() {
        assert_eq!(e["GIT_SSH_COMMAND"].as_deref(), Some(SSH));
    }
    sh(&r, "git config core.sshCommand 'ssh -i mykey'");
    assert!(!envs(&git(&r, Mode::Net)).contains_key("GIT_SSH_COMMAND"), "core.sshCommand wins");
    assert_eq!(envs(&git(&r, Mode::Read))["GIT_OPTIONAL_LOCKS"].as_deref(), Some("0"));
    // Every call, writes too (git::cmd): a write still takes its mandatory locks.
    assert_eq!(envs(&git(&r, Mode::Write))["GIT_OPTIONAL_LOCKS"].as_deref(), Some("0"));
}

#[test]
fn star_dot_c_is_a_file_name_and_timeline_follows_renames() {
    let t = tmp("star");
    let r = repo(&t);
    sh(&r, "echo star > '*.c'; echo a > a.c; git add -A; git commit -qm both; echo a2 >> a.c; git commit -qam 'only a.c'");
    let h = file_history(&r, "*.c", 0, PAGE).unwrap();
    assert_eq!(h.items.iter().map(|f| f.commit.subject.as_str()).collect::<Vec<_>>(), ["both"]);
    assert_eq!(file_at(&r, "HEAD", "*.c").unwrap().bytes, b"star\n");
    assert_eq!(blame_line(&r, "*.c", 0, b"star\n").unwrap().summary, "both");
    sh(&r, "echo more >> '*.c'; echo more >> a.c");
    stage_hunk(&r, "*.c", &hunks(b"star\n", b"star\nmore\n")[0]).unwrap();
    assert_eq!(sh(&r, "git diff --cached --name-only"), "*.c\n");

    sh(&r, "git commit -qm more; git mv '*.c' 'new name.c'; git commit -qm rename");
    let h = file_history(&r, "new name.c", 0, PAGE).unwrap();
    let got: Vec<(&str, char, &str)> = h.items.iter().map(|f| (f.commit.subject.as_str(), f.status, f.path.as_str())).collect();
    assert_eq!(got, [("rename", 'R', "new name.c"), ("more", 'M', "*.c"), ("both", 'A', "*.c")]);
    assert!(!h.more);
    let p = file_history(&r, "new name.c", 1, 1).unwrap();
    assert_eq!((p.items[0].commit.subject.as_str(), p.more), ("more", true));
}
