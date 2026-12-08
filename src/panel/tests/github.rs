use super::*;

#[test]
fn github_sign_in_offers_a_qr_code_for_a_phone() {
    use crate::github::{device_code, QrSignIn, State};
    assert_eq!(device_code("! First copy your one-time code: 1A2B-3C4D\nPress Enter"), Some("1A2B-3C4D".into()));
    assert_eq!(device_code("one-time code: 1A2B"), None, "not whole yet");
    let root = repo("gh-qr");
    let mut app = App::new(root.clone(), None);
    app.side_w = Some(40);
    app.show_side(Side::GITHUB, false);
    app.gh.state = State::SignedOut;
    let mut t = Terminal::new(TestBackend::new(120, 50)).unwrap();
    let s = screen(&mut app, &mut t);
    assert!(s.contains("Sign in with GitHub") && s.contains("Sign in with a QR code"), "both ways: {s}");
    assert_eq!(app.gh.hits.btns.iter().map(|b| b.1).collect::<Vec<_>>(), [crate::github::Btn::SignIn, crate::github::Btn::SignInQr]);
    // Signing in by QR: gh's code, and the device page as a QR code, black on white.
    app.gh.signing_in = true;
    app.gh.qr = Some(QrSignIn { term: 0, code: Some("1A2B-3C4D".into()), entered: true });
    let s = screen(&mut app, &mut t);
    assert!(s.contains("1A2B-3C4D") && s.contains("Scan this with your phone"), "{s}");
    let buf = t.backend().buffer();
    let (x, y) = (0..buf.area.height).flat_map(|y| (0..buf.area.width).map(move |x| (x, y))).find(|&(x, y)| buf[(x, y)].symbol() == "▀").expect("the QR code");
    let (black, white) = (ratatui::style::Color::Rgb(0, 0, 0), ratatui::style::Color::Rgb(255, 255, 255));
    // The finder pattern's corner, after the two modules of quiet zone: its first column
    // dark in both halves, its first row dark above the light ring.
    assert_eq!((buf[(x, y)].fg, buf[(x, y)].bg), (white, white), "quiet zone");
    assert_eq!((buf[(x + 2, y + 1)].fg, buf[(x + 2, y + 1)].bg), (black, black));
    assert_eq!((buf[(x + 3, y + 1)].fg, buf[(x + 3, y + 1)].bg), (black, white));
}

/// A fake GitHub CLI in `dir`: signed out until `auth login` runs, then an account with
/// two repositories (tester/proj and o/lib), one of each list, and for a repository (named
/// by --repo) two pull requests, an issue and two runs; it logs every command to `dir/gh.log`.
fn fake_gh(dir: &Path) -> PathBuf {
    let bin = dir.join("gh");
    let script = r#"#!/bin/sh
d=$(dirname "$0")
echo "$*" >> "$d/gh.log"
case "$1 $2" in
  "auth login") rm -f "$d/signed-out"; echo "Logged in as tester"; exit 0 ;;
esac
if [ -e "$d/signed-out" ]; then echo "To get started with GitHub CLI, please run:  gh auth login" >&2; exit 4; fi
repo=""; prev=""
for a in "$@"; do [ "$prev" = "--repo" ] && repo="$a"; prev="$a"; done
# A repository page: a folder (its entries, then their last commits and the README), a file.
case "$*" in
  *'/contents/'*) echo 'iVBORw0KGgoAAAANSUhEUgAAAFAAAAAoCAIAAADmAupWAAAATklEQVR42u3PQREAIAwEsYIQlFQM0hCGGGTcg6yBnYzbXYn2OpHvrM8CBgYGBgYGBgYGBgYGBgYGBgYGBgYGBgYGBgYGBgYGBgYGBk73AJfTAsJ0lPxIAAAAAElFTkSuQmCC' | base64 -d; exit 0 ;;
  *homepageUrl*) printf '%s\n' '{"data":{"repository":{"description":"A small editor for the terminal","homepageUrl":"https://proj.example","visibility":"PUBLIC","isArchived":false,"parent":null,"diskUsage":2048,"createdAt":"2024-11-01T00:00:00Z","pushedAt":"2026-11-12T00:00:00Z","licenseInfo":{"spdxId":"MIT","name":"MIT License"},"repositoryTopics":{"nodes":[{"topic":{"name":"rust"}},{"topic":{"name":"tui"}}]},"branches":{"totalCount":2},"tags":{"totalCount":4},"releases":{"totalCount":3,"nodes":[{"name":"First","tagName":"v1.0.0","publishedAt":"2026-11-11T00:00:00Z","isPrerelease":false,"url":"https://github.com/tester/proj/releases/tag/v1.0.0"}]},"rev":{"history":{"totalCount":42},"statusCheckRollup":{"state":"FAILURE"}}}}}'; exit 0 ;;
  *isBinary*) printf '%s\n' '{"data":{"repository":{"object":{"text":"fn main() {}\n","isBinary":false,"byteSize":13}}}}'; exit 0 ;;
  *'history('*) printf '%s\n' '{"data":{"repository":{"object":{"e0":{"nodes":[{"messageHeadline":"Add the sources","committedDate":"2026-11-10T00:00:00Z"}]},"e1":{"nodes":[{"messageHeadline":"Say hello","committedDate":"2026-11-12T00:00:00Z"}]}},"readme":{"text":"Proj\n====\n\nHello **world** from the README.\n\n![shot](docs/shot.png)\n\n<p align=\"center\"><img src=\"https://raw.githubusercontent.com/tester/proj/main/logo.png\" width=\"200\"></p>\n\n![badge](https://img.shields.io/badge/x-y-green)\n"}}}}'; exit 0 ;;
  *stargazerCount*) printf '%s\n' '{"data":{"repository":{"stargazerCount":7,"forkCount":2,"watchers":{"totalCount":3},"open":{"totalCount":2},"merged":{"totalCount":30},"closed":{"totalCount":5},"openIssues":{"totalCount":1},"closedIssues":{"totalCount":9},"languages":{"edges":[{"size":900,"node":{"name":"Rust","color":"\u0023dea584"}},{"size":100,"node":{"name":"Shell","color":"\u002389e051"}}]}}}}'; exit 0 ;;
  *'refs('*) echo '{"data":{"repository":{"refs":{"nodes":[{"name":"main"},{"name":"dev"}]}}}}'; exit 0 ;;
  *'"dev:"'*) echo '{"data":{"repository":{"defaultBranchRef":{"name":"main"},"head":{"oid":"abcdef1234567","messageHeadline":"Say hello","committedDate":"2026-11-12T00:00:00Z","author":{"name":"Ann","user":{"login":"ann"}}},"object":{"entries":[{"name":"src","type":"tree","path":"src"},{"name":"DEV.md","type":"blob","path":"DEV.md"}]}}}}'; exit 0 ;;
  *'"HEAD:src"'*) echo '{"data":{"repository":{"defaultBranchRef":{"name":"main"},"head":{"oid":"abcdef1234567","messageHeadline":"Say hello","committedDate":"2026-11-12T00:00:00Z","author":{"name":"Ann","user":{"login":"ann"}}},"object":{"entries":[{"name":"main.rs","type":"blob","path":"src/main.rs"}]}}}}'; exit 0 ;;
  *'"HEAD:"'*) echo '{"data":{"repository":{"defaultBranchRef":{"name":"main"},"head":{"oid":"abcdef1234567","messageHeadline":"Say hello","committedDate":"2026-11-12T00:00:00Z","author":{"name":"Ann","user":{"login":"ann"}}},"object":{"entries":[{"name":"README.md","type":"blob","path":"README.md"},{"name":"src","type":"tree","path":"src"}]}}}}'; exit 0 ;;
esac
case "$1 $2" in
  "api user") echo '{"login":"tester","avatar_url":"https://avatars.example/u/1?v=4"}' ;;
  "api graphql") echo '{"data":{"viewer":{"followers":{"totalCount":4},"following":{"totalCount":2},"contributionsCollection":{"contributionCalendar":{"totalContributions":13,"weeks":[
      {"contributionDays":[{"contributionCount":0,"contributionLevel":"NONE","date":"2026-11-01","weekday":0},{"contributionCount":3,"contributionLevel":"SECOND_QUARTILE","date":"2026-11-02","weekday":1}]},
      {"contributionDays":[{"contributionCount":10,"contributionLevel":"FOURTH_QUARTILE","date":"2026-11-08","weekday":0}]}]}}}}}' ;;
  "api https://avatars.example/u/1?v=4&s=64") echo 'iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAEUlEQVR4nGM4YWPzH4QZYAwAT6QI/d3jAgwAAAAASUVORK5CYII=' | base64 -d ;;
  "api user/repos"*"page=2"*) echo '[]' ;;
  "api user/repos"*) echo '[{"full_name":"tester/proj","description":"The project","private":true,"fork":false,"archived":false,"pushed_at":"2026-11-13T00:00:00Z","stargazers_count":7,"forks_count":2,"language":"Rust","default_branch":"main","open_issues_count":3,"html_url":"https://github.com/tester/proj"},
                            {"full_name":"o/lib","description":"","private":false,"fork":true,"archived":false,"pushed_at":"2026-11-01T00:00:00Z","stargazers_count":0,"forks_count":0,"language":"C","default_branch":"master","open_issues_count":0,"html_url":"https://github.com/o/lib"}]' ;;
  "search prs") case "$3" in
      --review-requested) echo '[{"number":3,"title":"Review me","author":{"login":"dee"},"repository":{"name":"lib","nameWithOwner":"o/lib"},"isDraft":false,"updatedAt":"2026-11-13T00:00:00Z","url":"https://github.com/o/lib/pull/3"}]' ;;
      *) echo '[]' ;;
    esac ;;
  "search issues") echo '[]' ;;
  "api notifications") echo '[{"reason":"mention","updated_at":"2026-11-13T00:00:00Z","subject":{"title":"You were mentioned","type":"Issue","url":"https://api.github.com/repos/o/lib/issues/4"},"repository":{"full_name":"o/lib","html_url":"https://github.com/o/lib"}}]' ;;
  "pr list") echo '[{"number":12,"title":"Fix the thing in '"$repo"'","author":{"login":"ann"},"isDraft":false,"headRefName":"fix","updatedAt":"2026-11-13T00:00:00Z","url":"https://github.com/'"$repo"'/pull/12","statusCheckRollup":[{"status":"COMPLETED","conclusion":"SUCCESS"}]},
                    {"number":13,"title":"Draft work","author":{"login":"bob"},"isDraft":true,"headRefName":"wip","updatedAt":"2026-11-12T00:00:00Z","url":"https://github.com/'"$repo"'/pull/13","statusCheckRollup":[]}]' ;;
  "issue list") echo '[{"number":8,"title":"It breaks","author":{"login":"cy"},"updatedAt":"2026-11-10T00:00:00Z","url":"https://github.com/'"$repo"'/issues/8","labels":[{"name":"bug","color":"d73a4a"}]}]' ;;
  "run list") echo '[{"databaseId":71,"displayTitle":"Fix the thing","workflowName":"CI","headBranch":"fix","status":"completed","conclusion":"failure","updatedAt":"2026-11-13T00:00:00Z","url":"https://github.com/'"$repo"'/actions/runs/71"},
                     {"databaseId":72,"displayTitle":"nightly","workflowName":"Nightly","headBranch":"main","status":"in_progress","conclusion":"","updatedAt":"2026-11-13T00:00:00Z","url":"https://github.com/'"$repo"'/actions/runs/72"}]' ;;
  "api repos/"*"/stats/commit_activity") echo '[{"days":[0,2,0,0,0,0,0],"total":2,"week":1793491200},{"days":[1,0,0,0,0,0,0],"total":1,"week":1794096000}]' ;;
  "api repos/"*"/stats/punch_card") echo '[[1,9,4],[1,10,2],[3,14,7]]' ;;
  "api repos/"*"/stats/code_frequency") echo '[[1793491200,120,-30],[1794096000,40,-80]]' ;;
  "api repos/"*"/languages") echo '{"Rust":900,"Shell":100}' ;;
  "api repos/"*"/traffic/views") echo '{"count":120,"uniques":34,"views":[{"timestamp":"2026-11-10T00:00:00Z","count":3,"uniques":1},{"timestamp":"2026-11-11T00:00:00Z","count":8,"uniques":2},{"timestamp":"2026-11-12T00:00:00Z","count":5,"uniques":2},{"timestamp":"2026-11-13T00:00:00Z","count":0,"uniques":0},{"timestamp":"2026-11-14T00:00:00Z","count":12,"uniques":4},{"timestamp":"2026-11-15T00:00:00Z","count":22,"uniques":6},{"timestamp":"2026-11-16T00:00:00Z","count":18,"uniques":5},{"timestamp":"2026-11-17T00:00:00Z","count":9,"uniques":3},{"timestamp":"2026-11-18T00:00:00Z","count":4,"uniques":1},{"timestamp":"2026-11-19T00:00:00Z","count":0,"uniques":0},{"timestamp":"2026-11-20T00:00:00Z","count":6,"uniques":2},{"timestamp":"2026-11-21T00:00:00Z","count":15,"uniques":4},{"timestamp":"2026-11-22T00:00:00Z","count":10,"uniques":3},{"timestamp":"2026-11-23T00:00:00Z","count":8,"uniques":2}]}' ;;
  "api repos/"*"/traffic/clones") echo '{"count":15,"uniques":9,"clones":[{"timestamp":"2026-11-10T00:00:00Z","count":1,"uniques":1},{"timestamp":"2026-11-11T00:00:00Z","count":0,"uniques":0},{"timestamp":"2026-11-12T00:00:00Z","count":2,"uniques":1},{"timestamp":"2026-11-13T00:00:00Z","count":0,"uniques":0},{"timestamp":"2026-11-14T00:00:00Z","count":0,"uniques":0},{"timestamp":"2026-11-15T00:00:00Z","count":5,"uniques":3},{"timestamp":"2026-11-16T00:00:00Z","count":1,"uniques":1},{"timestamp":"2026-11-17T00:00:00Z","count":0,"uniques":0},{"timestamp":"2026-11-18T00:00:00Z","count":3,"uniques":2},{"timestamp":"2026-11-19T00:00:00Z","count":0,"uniques":0},{"timestamp":"2026-11-20T00:00:00Z","count":0,"uniques":0},{"timestamp":"2026-11-21T00:00:00Z","count":2,"uniques":1},{"timestamp":"2026-11-22T00:00:00Z","count":1,"uniques":1},{"timestamp":"2026-11-23T00:00:00Z","count":0,"uniques":0}]}' ;;
  "api repos/"*"/contributors"*) echo '[{"login":"ann","contributions":12}]' ;;
  *) exit 0 ;;
esac
"#;
    fs::write(&bin, script).unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    bin
}

/// Runs the GitHub view's background work until `done`.
fn gh_settle(app: &mut App, done: &dyn Fn(&App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(app) {
        assert!(Instant::now() < deadline, "github work never finished");
        crate::github::tick(app);
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn the_github_view_signs_in_first_then_lists_and_edits_a_title_only_once_confirmed() {
    use crate::github::{Row, Sec, BOTTOM, TOP};
    let root = repo("github");
    Command::new("git").arg("-C").arg(&root).args(["remote", "add", "origin", "https://github.com/tester/proj.git"]).status().unwrap();
    let fake = std::env::temp_dir().join(format!("termcode-fake-gh-{}", std::process::id()));
    let _ = fs::remove_dir_all(&fake); // a run with this pid may have left its gh.log
    fs::create_dir_all(&fake).unwrap();
    fs::write(fake.join("signed-out"), "").unwrap();
    let bin = fake_gh(&fake);
    let log = || fs::read_to_string(fake.join("gh.log")).unwrap_or_default();
    let mut app = App::new(root.clone(), None);
    assert_eq!((app.gh.here.as_deref(), app.gh.chosen.as_deref()), (Some("tester/proj"), Some("tester/proj")), "the folder's repository, first");
    app.gh.bin = bin.clone();
    app.side_w = Some(70); // whole titles in the rows
    app.refresh();
    wait(&mut app);
    let mut t = Terminal::new(TestBackend::new(160, 76)).unwrap();
    // Signed out: only the sign-in shows.
    app.show_side(Side::GITHUB, false);
    crate::github::tick(&mut app);
    gh_settle(&mut app, &|a| !a.gh.loading);
    let s = screen(&mut app, &mut t);
    assert_eq!(app.gh.state, crate::github::State::SignedOut);
    assert!(s.contains("Sign in to GitHub") && s.contains("Sign in with GitHub") && !s.contains("REPOSITORIES"), "{s}");
    // Signing in runs gh auth login in the terminal; the view then fills by itself.
    let b = app.gh.hits.btns[0].0;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), b.x + 1, b.y);
    assert!(app.gh.signing_in && app.term_open && app.focus == Focus::Term);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !log().contains("auth login --web") {
        assert!(Instant::now() < deadline, "the terminal ran gh auth login: {}", log());
        app.term_pump();
        std::thread::sleep(Duration::from_millis(20));
    }
    crate::github::fetch(&mut app);
    gh_settle(&mut app, &|a| a.gh.state == crate::github::State::Ready && a.gh.avatar_ready() && !a.gh.repo_loading);
    app.hide_terminal();
    app.terms.clear();
    app.focus = Focus::Side;
    let s = screen(&mut app, &mut t);
    for want in ["tester", "2 repositories", "ACTIVITY · 13 in the past year", "‹  past year  ›", "2 repos · ", " 7 · 4 followers · 2 following", "REPOSITORIES", "proj", "o/lib", "REVIEW REQUESTS", "#3 Review me", "NOTIFICATIONS", "You were mentioned",
                 "tester/proj", "The project", "private · main · Rust", "ACTIONS", "nightly", "PULL REQUESTS", "#12 Fix the thing in tester/proj", "ISSUES", "#8 It breaks"] {
        assert!(s.contains(want), "{want}: {s}");
    }
    assert!(app.msg.contains("signed in to GitHub as tester"), "{}", app.msg);
    // The repository's stats above its lists: its commit graph, languages, contributors.
    for want in ["STATS · 3 commits in the past year", "Rust 90.0%", "Shell 10.0%", "Contributors: ann 12"] {
        assert!(s.contains(want), "{want}: {s}");
    }
    let repo_day = app.gh.hits.act_cells.iter().find(|(_, d, _, w)| d == "2026-11-02" && *w == 1).map(|c| c.0).expect("the repository's graph");
    app.on_mouse(MouseEvent { kind: MouseEventKind::Moved, column: repo_day.x, row: repo_day.y, modifiers: KeyModifiers::NONE });
    assert!(screen(&mut app, &mut t).contains("STATS · Nov 2: 2 commits"));
    // GitHub's graph: a green block a day, a row a weekday, the newest week at the right.
    let cell = |app: &App, date: &str| app.gh.hits.act_cells.iter().find(|(_, d, _, w)| d == date && *w == 0).unwrap().0;
    let (sun, mon, last) = (cell(&app, "2026-11-01"), cell(&app, "2026-11-02"), cell(&app, "2026-11-08"));
    assert_eq!((mon.x, mon.y, last.x, last.y), (sun.x, sun.y + 1, sun.x + 2, sun.y), "Monday under Sunday; the next week two cells right");
    // Centred: the two weeks (and the weekday names before them) in the middle of the pane.
    let pane = app.gh.hits.lists[crate::github::TOP];
    let (left, right) = (sun.x - 2 - pane.x, pane.right() - (last.x + 2));
    assert!(left.abs_diff(right) <= 1, "{left} | {right}");
    let b = t.backend().buffer();
    assert_eq!((b[(last.x, last.y)].symbol(), b[(last.x, last.y)].fg), ("■", crate::theme::P.gh_green), "the busiest day: the full green");
    assert_ne!(b[(sun.x, sun.y)].fg, b[(mon.x, mon.y)].fg, "none and some differ");
    // The day under the pointer, in the header; a click on it opens its month.
    app.on_mouse(MouseEvent { kind: MouseEventKind::Moved, column: last.x, row: last.y, modifiers: KeyModifiers::NONE });
    assert!(screen(&mut app, &mut t).contains("Nov 8: 10 contributions"));
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), last.x, last.y);
    assert_eq!((app.gh.act_month, app.gh.act_ym), (true, (2026, 11)));
    screen(&mut app, &mut t);
    gh_settle(&mut app, &|a| !a.gh.busy());
    let s = screen(&mut app, &mut t);
    assert!(s.contains("ACTIVITY · 13 in Nov 2026") && s.contains("Less") && s.contains("More"), "{s}");
    let (sun, mon) = (cell(&app, "2026-11-01"), cell(&app, "2026-11-02"));
    assert_eq!((mon.x, mon.y), (sun.x + 2, sun.y), "a month: a row a week, a column a weekday, blocks as the year's");
    // Centred in the pane: as much room left of Sunday as right of Saturday.
    let pane = app.gh.hits.lists[crate::github::TOP];
    let (left, right) = (sun.x - pane.x, pane.right() - (sun.x + 7 * 2));
    assert!(left.abs_diff(right) <= 1, "{left} | {right}");
    // Year again, then ‹ goes to this calendar year; the header folds it all.
    let btn = |app: &App, b: crate::github::Btn| app.gh.hits.btns.iter().find(|(_, x)| *x == b).unwrap().0;
    let year = btn(&app, crate::github::Btn::ActMode(false));
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), year.x + 1, year.y);
    screen(&mut app, &mut t);
    let back = btn(&app, crate::github::Btn::ActStep(-1));
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), back.x, back.y);
    assert_eq!((app.gh.act_month, app.gh.act_year), (false, Some(crate::github::ymd(crate::scm::now()).0)));
    let head = btn(&app, crate::github::Btn::Activity);
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), head.x + 2, head.y);
    let s = screen(&mut app, &mut t);
    assert!(app.gh.activity_folded && !s.contains("Less") && s.contains("ACTIVITY"), "{s}");
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), head.x + 2, head.y);
    // Edit a title in the bottom pane: e, type, Enter asks; Cancel goes back, Enter, confirm.
    app.gh.pane = BOTTOM;
    app.gh.sel[BOTTOM] = crate::github::rows(&app.gh, BOTTOM).iter().position(|r| *r == Row::Pr(Sec::RepoPrs, 0)).unwrap();
    key(&mut app, KeyCode::Char('e'), KeyModifiers::NONE);
    typ(&mut app, "Fix it properly");
    screen(&mut app, &mut t);
    assert!(app.gh.hits.field.0.width > 0, "the title field shows in the row");
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    let text = app.prompt.as_ref().map(|p| p.text.join(" ")).unwrap_or_default();
    assert!(text.contains("Change the title of pull request #12 in tester/proj?") && text.contains("becomes \"Fix it properly\""), "{text}");
    assert!(!log().contains("pr edit"), "nothing changes before it is confirmed");
    app.run_prompt(PromptAction::Cancel);
    assert!(app.gh.edit.is_some(), "Cancel goes back to the field");
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE); // the prompt's first button: Change Title
    gh_settle(&mut app, &|a| a.gh.acting.is_none() && log().contains("pr edit 12 --repo tester/proj --title Fix it properly"));
    assert!(app.gh.edit.is_none() && app.msg.contains("#12 is now \"Fix it properly\""), "{}", app.msg);
    // The folder's repository: its pull requests check out (asked first; Esc leaves it).
    key(&mut app, KeyCode::Char('c'), KeyModifiers::NONE);
    assert!(app.prompt.as_ref().is_some_and(|p| p.text[0] == "Check out pull request #12?"));
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert!(app.prompt.is_none() && !log().contains("pr checkout"));
    // The failed run offers Re-run of its failed jobs.
    app.gh.sel[BOTTOM] = crate::github::rows(&app.gh, BOTTOM).iter().position(|r| *r == Row::Run(0)).unwrap();
    key(&mut app, KeyCode::Char('r'), KeyModifiers::NONE);
    assert_eq!(app.prompt.as_ref().map(|p| p.text[1].as_str()), Some("Only its failed jobs run again."));
    app.run_prompt(app.prompt.as_ref().unwrap().buttons[0].1.clone());
    gh_settle(&mut app, &|a| a.gh.acting.is_none() && log().contains("run rerun 71 --repo tester/proj --failed"));
    // Tab to the top pane; Enter on another repository shows it below (no checkout there).
    key(&mut app, KeyCode::Tab, KeyModifiers::NONE);
    assert_eq!(app.gh.pane, TOP);
    app.gh.sel[TOP] = crate::github::rows(&app.gh, TOP).iter().position(|r| *r == Row::Repo(1)).unwrap();
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    gh_settle(&mut app, &|a| !a.gh.repo_loading);
    let s = screen(&mut app, &mut t);
    assert_eq!(app.gh.chosen.as_deref(), Some("o/lib"));
    assert!(log().contains("pr list --repo o/lib") && s.contains("#12 Fix the thing in o/lib") && s.contains("fork · master · C"), "{s}");
    let pr = Row::Pr(Sec::RepoPrs, 0);
    assert!(!crate::github::keys_of(&app.gh, pr).contains(&crate::github::Key::Checkout), "not the folder's repository");
    fs::remove_dir_all(&root).unwrap();
    // Best-effort: the view's fetches (the reload after the rerun, o/lib's page) may still
    // be running the fake gh, which logs into `fake`; sweep_test_dirs takes what is left.
    let _ = fs::remove_dir_all(&fake);
}

#[test]
fn the_github_item_sits_above_settings_and_shows_the_account_in_any_repository() {
    let root = repo("not-github");
    let mut app = App::new(root.clone(), None);
    assert_eq!((app.gh.here.as_deref(), app.gh.chosen.as_deref()), (None, None), "no GitHub remote, nothing chosen");
    app.side_w = Some(70);
    let mut t = Terminal::new(TestBackend::new(160, 56)).unwrap();
    screen(&mut app, &mut t);
    let gh = app.ui.activity.iter().find(|(_, s)| *s == Side::GITHUB).map(|(r, _)| *r).expect("always there");
    // Settings, the Extensions view's + right above it, then GitHub.
    let plus = app.ui.activity.iter().find(|(_, s)| *s == Side::View(crate::ext::EXTENSIONS)).map(|(r, _)| *r).expect("+ always there");
    assert_eq!((plus.bottom(), gh.bottom()), (app.ui.settings_btn.y, plus.y), "+ right above Settings, GitHub above it");
    assert!(app.ui.activity.iter().filter(|(_, s)| !matches!(s, Side::View(crate::ext::GITHUB | crate::ext::EXTENSIONS))).all(|(r, _)| r.bottom() <= gh.y), "the views above it");
    // Lit exactly as a view is: the same rows around its icon, in both spacings.
    for compact in [false, true] {
        app.settings.compact = compact;
        let shape = |app: &mut App, t: &mut Terminal<TestBackend>, side: Side| {
            app.show_side(side, false);
            screen(app, t);
            let r = app.ui.activity.iter().find(|(_, s)| *s == side).unwrap().0;
            let icon = r.y + u16::from(!compact);
            let b = t.backend().buffer();
            (icon.saturating_sub(2)..icon + 3).map(|y| (b[(r.x + 2, y)].symbol().to_string(), b[(r.x + 2, y)].bg)).collect::<Vec<_>>()
        };
        let (explorer, github) = (shape(&mut app, &mut t, Side::EXPLORER), shape(&mut app, &mut t, Side::GITHUB));
        let lit = |v: &[(String, ratatui::style::Color)]| v.iter().map(|(s, bg)| (s.as_str() == "▄" || s.as_str() == "▀" || *bg != crate::theme::P.activity_bg) as u8).collect::<Vec<_>>();
        // Comfortable: half a row above, the icon's, half below; compact: the icon's and below.
        let rows = if compact { 2..4 } else { 1..4 };
        assert_eq!(lit(&github)[rows.clone()], lit(&explorer)[rows], "compact {compact}: {github:?} vs {explorer:?}");
    }
    app.settings.compact = false;
    // The account and all its repositories in a folder not on GitHub; the bottom pane waits
    // for a choice, then shows the chosen one (by --repo, from here).
    let fake = std::env::temp_dir().join(format!("termcode-fake-gh2-{}", std::process::id()));
    let _ = fs::remove_dir_all(&fake); // a run with this pid may have left its gh.log
    fs::create_dir_all(&fake).unwrap();
    app.gh.bin = fake_gh(&fake);
    app.show_side(Side::GITHUB, false);
    crate::github::tick(&mut app);
    gh_settle(&mut app, &|a| !a.gh.loading);
    let s = screen(&mut app, &mut t);
    assert!(s.contains("REPOSITORIES") && s.contains("o/lib") && s.contains("Choose a repository above"), "{s}");
    let log = || fs::read_to_string(fake.join("gh.log")).unwrap();
    assert!(log().contains("api user/repos") && !log().contains("pr list"), "{}", log());
    let row = app.gh.hits.rows.iter().find(|(_, pane, i)| *pane == crate::github::TOP && crate::github::rows(&app.gh, crate::github::TOP)[*i] == crate::github::Row::Repo(0)).unwrap().0;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), row.x + 4, row.y);
    gh_settle(&mut app, &|a| !a.gh.repo_loading);
    let s = screen(&mut app, &mut t);
    assert!(s.contains("The project") && s.contains("#12 Fix the thing in tester/proj") && log().contains("pr list --repo tester/proj"), "{s}");
    // The choice and the panes' split are kept with the layout.
    let file = std::env::temp_dir().join(format!("termcode-gh-layout-{}.json", std::process::id()));
    app.layout_file = Some(file.clone());
    app.save_layout();
    let again = App::new(root.clone(), Some(file.clone()));
    assert_eq!(again.gh.chosen.as_deref(), Some("tester/proj"));
    let _ = fs::remove_file(file);
    // Best-effort: the chosen repository's page is still fetching through the fake gh,
    // which logs into `fake`; sweep_test_dirs takes what is left.
    let _ = fs::remove_dir_all(&fake);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn every_page_of_repositories_is_read_until_one_comes_short() {
    let dir = std::env::temp_dir().join(format!("termcode-fake-gh-pages-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let bin = dir.join("gh");
    // Page 1 and 2 full (100 each), page 3 with 7: 207 repositories, three calls.
    let script = r#"#!/bin/sh
echo "$*" >> "$(dirname "$0")/gh.log"
case "$*" in
  "api user") echo '{"login":"t","avatar_url":""}' ;;
  *"page=3") n=7 ;;
  *"page="*) n=100 ;;
  "api notifications"|"search "*) echo '[]' ;;
esac
if [ -n "$n" ]; then printf '['; i=0; while [ $i -lt $n ]; do [ $i -gt 0 ] && printf ','; printf '{"full_name":"t/r%s"}' "$i"; i=$((i+1)); done; echo ']'; fi
"#;
    fs::write(&bin, script).unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    let root = repo("gh-pages");
    let mut app = App::new(root.clone(), None);
    app.gh.bin = bin;
    crate::github::fetch(&mut app);
    gh_settle(&mut app, &|a| !a.gh.loading);
    assert_eq!(app.gh.data.as_ref().map(|d| d.repos.len()), Some(207), "{:?}", app.gh.state);
    let log = fs::read_to_string(dir.join("gh.log")).unwrap();
    assert_eq!(log.matches("user/repos").count(), 3, "{log}");
    fs::remove_dir_all(&dir).unwrap();
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn the_wheel_scrolls_the_github_panes_and_keys_bring_the_selection_back() {
    let dir = std::env::temp_dir().join(format!("termcode-fake-gh-wheel-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let bin = dir.join("gh");
    // 60 repositories: more than the top pane shows.
    let script = r#"#!/bin/sh
case "$*" in
  "api user") echo '{"login":"t","avatar_url":""}' ;;
  *"page=1") printf '['; i=0; while [ $i -lt 60 ]; do [ $i -gt 0 ] && printf ','; printf '{"full_name":"t/repo%s"}' "$i"; i=$((i+1)); done; echo ']' ;;
  *) echo '[]' ;;
esac
"#;
    fs::write(&bin, script).unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    let root = repo("gh-wheel");
    let mut app = App::new(root.clone(), None);
    app.gh.bin = bin;
    app.show_side(Side::GITHUB, false);
    crate::github::fetch(&mut app);
    gh_settle(&mut app, &|a| !a.gh.loading);
    let mut t = Terminal::new(TestBackend::new(110, 30)).unwrap();
    screen(&mut app, &mut t);
    let list = app.gh.hits.lists[crate::github::TOP];
    let first = |t: &Terminal<TestBackend>| (list.x..list.right()).map(|x| t.backend().buffer()[(x, list.y)].symbol()).collect::<String>();
    assert!(first(&t).contains("REPOSITORIES"));
    for _ in 0..3 {
        mouse(&mut app, MouseEventKind::ScrollDown, list.x + 3, list.y + 2);
    }
    screen(&mut app, &mut t);
    assert!(first(&t).contains("repo8"), "scrolled 9 rows: {:?}", first(&t));
    screen(&mut app, &mut t);
    assert!(first(&t).contains("repo8"), "and stays there: {:?}", first(&t));
    // A key brings the selection (moved from the header to repo0) back into view.
    key(&mut app, KeyCode::Down, KeyModifiers::NONE);
    screen(&mut app, &mut t);
    assert!(first(&t).contains("repo0 "), "{:?}", first(&t));
    fs::remove_dir_all(&dir).unwrap();
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn dragging_the_github_divider_follows_the_pointer_and_keeps_the_stats_header() {
    let root = repo("gh-short");
    Command::new("git").arg("-C").arg(&root).args(["remote", "add", "origin", "https://github.com/tester/proj.git"]).status().unwrap();
    let fake = std::env::temp_dir().join(format!("termcode-fake-gh-short-{}", std::process::id()));
    fs::create_dir_all(&fake).unwrap();
    let mut app = App::new(root.clone(), None);
    app.gh.bin = fake_gh(&fake);
    app.side_w = Some(70);
    app.show_side(Side::GITHUB, false);
    crate::github::fetch(&mut app);
    gh_settle(&mut app, &|a| !a.gh.loading && !a.gh.repo_loading && !a.gh.busy());
    let mut t = Terminal::new(TestBackend::new(160, 46)).unwrap();
    screen(&mut app, &mut t);
    // The line between the panes dragged down, row by row: wherever the bottom pane still
    // has room for its facts and a header, the stats header shows.
    // The line follows the pointer row for row, whatever comes and goes above it.
    let sash = app.gh.hits.sash;
    mouse(&mut app, MouseEventKind::Down(MouseButton::Left), sash.x + 5, sash.y);
    let mut s = String::new();
    for y in sash.y + 1..app.gh.hits.area.bottom() - 6 {
        mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), sash.x + 5, y);
        s = screen(&mut app, &mut t);
        assert_eq!(app.gh.hits.sash.y, y, "the line is where the pointer is");
        // Under the facts (3 rows): the header, and the lists' rows.
        let room = app.gh.hits.panes[crate::github::BOTTOM].height.saturating_sub(3);
        if room > crate::github::LIST_ROWS {
            assert!(s.contains("STATS · 3 commits in the past year"), "the header shows while it fits (line at {y}): {s}");
        }
    }
    mouse(&mut app, MouseEventKind::Up(MouseButton::Left), sash.x + 5, sash.y);
    assert!(s.contains("Rust") || s.contains("Contributors") || s.contains("█") || s.contains("▪"), "and what fits under it: {s}");
    fs::remove_dir_all(&fake).unwrap();
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_repository_page_has_a_main_page_a_tree_a_files_code_and_a_branch_to_switch() {
    use crate::github::page::Target;
    use crate::github::{Row, TOP};
    let root = repo("gh-page");
    let fake = std::env::temp_dir().join(format!("termcode-fake-gh-page-{}", std::process::id()));
    fs::create_dir_all(&fake).unwrap();
    let mut app = App::new(root.clone(), None);
    app.gh.bin = fake_gh(&fake);
    app.side_w = Some(50);
    app.outline_open = true;
    let mut t = Terminal::new(TestBackend::new(170, 90)).unwrap();
    app.show_side(Side::GITHUB, false);
    crate::github::tick(&mut app);
    gh_settle(&mut app, &|a| a.gh.data.is_some());
    // Enter on a repository: its page opens beside, as a preview tab, on its main page.
    app.gh.sel[TOP] = crate::github::rows(&app.gh, TOP).iter().position(|r| matches!(r, Row::Repo(_))).unwrap();
    app.focus = Focus::Side;
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    let tab = &app.groups[app.ag].tabs[app.groups[app.ag].active];
    assert!(tab.key == "repo:tester/proj" && tab.preview, "{}", tab.key);
    gh_settle(&mut app, &|a| a.gh.pages.get("tester/proj").is_some_and(|p| p.dirs.contains_key("")));
    let s = screen(&mut app, &mut t);
    for want in ["tester/proj", " main ", "ann", "Say hello", "abcdef1", "FILES", "src", "Add the sources", "README.md", "Hello world from the README."] {
        assert!(s.contains(want), "{want}: {s}");
    }
    assert!(app.ui.outline.is_empty() && app.ui.outline_btns.is_empty(), "the page has its own outline");
    let hit = |app: &App, want: &Target| app.gh.hits.page.iter().rev().find(|(_, t)| t == want).map(|(r, _)| *r).unwrap_or_else(|| panic!("{want:?}"));
    let press = |app: &mut App, r: Rect| mouse(app, MouseEventKind::Down(MouseButton::Left), r.x + 1, r.y);
    let text = app.ui.groups[app.ag].text;
    let (list_src, tree_src) = (hit(&app, &Target::Into("src".into())), hit(&app, &Target::Folder("src".into())));
    assert!(list_src.x < text.right() && tree_src.x > text.right(), "the list in the middle, the tree on the right");
    // Under the files, the insights: counts, the year's commits, when they land, churn.
    gh_settle(&mut app, &|a| a.gh.pages["tester/proj"].stats.is_some());
    let s = screen(&mut app, &mut t);
    for want in ["INSIGHTS", "7 stars", "2 open · 30 merged · 5 closed", "1 open · 9 closed", "Rust 90%", "Commits", "When", "Code changes", "+160 added", "-110 removed", "Contributors"] {
        assert!(s.contains(want), "{want}: {s}");
    }
    // Over the files: the counts; under them: About, the latest release, traffic, then
    // the open pull requests and issues and the latest runs; the branch's checks failed.
    gh_settle(&mut app, &|a| a.gh.pages["tester/proj"].about.is_some());
    let s = screen(&mut app, &mut t);
    for want in [
        "42 commits", "2 branches", "4 tags", "ABOUT", " Public ", "A small editor for the terminal", "proj.example", " rust ", " tui ", "MIT license",
        "2.0 MB", "First (v1.0.0)", " Latest ", "TRAFFIC", "Views", "120 total", "34 unique", "Clones", "15 total", "9 unique", "Nov 10", "Nov 23", "PULL REQUESTS", "#12 Fix the thing in tester/proj", " Draft ",
        "ISSUES", "#8 It breaks", " bug ", "ACTIONS", "CI · Fix the thing", "Nightly · nightly",
    ] {
        assert!(s.contains(want), "{want}: {s}");
    }
    if let Some(d) = std::env::var_os("TERMCODE_SHOTS") {
        screenshot(&mut app, &mut t, &Path::new(&d).join("repo-page.png"));
    }
    // The README's pictures: fetched through gh from the repository (beside it, and by a
    // raw address), drawn as half blocks here; another site's (a badge) only named.
    gh_settle(&mut app, &|_| fs::read_to_string(fake.join("gh.log")).unwrap_or_default().contains("contents/logo.png?ref=main"));
    let log = fs::read_to_string(fake.join("gh.log")).unwrap();
    assert!(log.contains("repos/tester/proj/contents/docs/shot.png") && !log.contains("shields"), "{log}");
    gh_settle(&mut app, &|a| a.gh.pictures.join("tester_proj/HEAD/docs/shot.png").is_file() && a.gh.pictures.join("tester_proj/main/logo.png").is_file());
    crate::github::tick(&mut app);
    let scroll = |app: &mut App, to: usize| {
        let a = app.groups[app.ag].active;
        app.groups[app.ag].tabs[a].view.scroll = to;
    };
    scroll(&mut app, usize::MAX / 2);
    let s = screen(&mut app, &mut t);
    let readme = s.lines().position(|l| l.contains("Hello world from the README.")).unwrap();
    let after: Vec<&str> = s.lines().skip(readme).collect();
    assert!(after.iter().filter(|l| l.contains("▀▀▀")).count() >= 6 && after.iter().any(|l| l.contains("badge")), "{s}");
    scroll(&mut app, 0);
    let s = screen(&mut app, &mut t);
    // A rule between the files and ABOUT.
    let about = s.lines().position(|l| l.contains("ABOUT")).unwrap() as u16;
    let ruled = |s: &str, y: u16| s.lines().nth(y as usize).unwrap().matches('─').count() > 40;
    assert!(ruled(&s, about - 2) && s.lines().nth(about as usize - 4).unwrap().contains("README.md"), "{s}");
    // With Kitty graphics the bars are a picture over their cells, the rule a pixel line.
    let views = s.lines().position(|l| l.contains("Views") && l.contains("total")).unwrap() as u16;
    app.media.kitty_cells_for_tests((10, 22));
    screen(&mut app, &mut t);
    let b = t.backend().buffer();
    let pic = |y: u16| (0..b.area.width).any(|x| b[(x, y)].symbol().contains('\u{10EEEE}'));
    assert!(pic(views + 1) && pic(views + 5) && !pic(views) && !pic(views + 6), "the bar rows only");
    assert!(pic(about - 2) && !pic(about - 1), "the rule's row");
    scroll(&mut app, usize::MAX / 2);
    let s2 = screen(&mut app, &mut t);
    let shot = s2.lines().position(|l| l.contains("Hello world from the README.")).unwrap() as u16 + 2;
    let b = t.backend().buffer();
    let pic = |y: u16| (0..b.area.width).any(|x| b[(x, y)].symbol().contains('\u{10EEEE}'));
    assert!(pic(shot) && pic(shot + 2) && !pic(shot - 1), "the README's picture in pixels, from its first row");
    scroll(&mut app, 0);
    screen(&mut app, &mut t);
    let commit = s.lines().find(|l| l.contains("abcdef1")).unwrap();
    assert!(commit.contains(&format!("{} abcdef1", crate::theme::icons().gh[5])), "the failed checks' mark: {commit}");
    // A pull request's row opens it (here, with no browser, its link is copied).
    let r = hit(&app, &Target::Url("https://github.com/tester/proj/pull/12".into()));
    press(&mut app, r);
    assert_eq!(app.clip, "https://github.com/tester/proj/pull/12");
    // The list's src: listed in the middle (with ..), and opened in the tree.
    press(&mut app, list_src);
    gh_settle(&mut app, &|a| a.gh.pages["tester/proj"].dirs.contains_key("src"));
    let s = screen(&mut app, &mut t);
    assert!(s.contains("tester/proj / src") && s.contains(" ..") && app.gh.pages["tester/proj"].open.contains("src"), "{s}");
    // main.rs: its code in the middle, an editor's (it copies), its outline on the right.
    let r = hit(&app, &Target::File("src/main.rs".into()));
    press(&mut app, r);
    gh_settle(&mut app, &|a| a.docs.contains_key("repo:tester/proj"));
    let s = screen(&mut app, &mut t);
    assert!(s.contains("fn main() {}") && s.contains("tester/proj / src / main.rs") && s.contains("OUTLINE"), "{s}");
    app.focus = Focus::Editor;
    key(&mut app, KeyCode::Char('a'), KeyModifiers::CONTROL);
    key(&mut app, KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert_eq!(app.clip, "fn main() {}");
    let r = hit(&app, &Target::Symbol(0));
    press(&mut app, r);
    assert_eq!(app.groups[app.ag].tabs[app.groups[app.ag].active].view.cursor, Pos::new(0, 0));
    // The button over FILES: the main page again.
    let button = app.gh.hits.page.iter().find(|(r, t)| *t == Target::Main && r.x > text.right()).map(|(r, _)| *r).expect("the main page button");
    press(&mut app, button);
    assert!(!app.docs.contains_key("repo:tester/proj") && screen(&mut app, &mut t).contains("Hello world from the README."));
    // The branch: a pick of the branches; dev shows its own files.
    let r = hit(&app, &Target::Branches);
    press(&mut app, r);
    gh_settle(&mut app, &|a| a.gitui.cmds.picker.is_some());
    let labels: Vec<String> = app.gitui.cmds.picker.as_ref().unwrap().items.iter().map(|i| i.label.clone()).collect();
    assert_eq!(labels, ["main", "dev"], "the shown one first");
    key(&mut app, KeyCode::Down, KeyModifiers::NONE);
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    gh_settle(&mut app, &|a| a.gh.pages["tester/proj"].dirs.contains_key(""));
    let s = screen(&mut app, &mut t);
    assert!(s.contains("DEV.md") && s.contains(" dev ") && app.gh.pages["tester/proj"].branch.as_deref() == Some("dev"), "{s}");
    let _ = fs::remove_dir_all(&fake);
    let _ = fs::remove_dir_all(&app.gh.pictures);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_repository_pages_refresh_fetches_it_again_on_its_branch_and_keeps_the_file_shown() {
    use crate::github::page::Target;
    let root = repo("gh-refresh");
    let fake = std::env::temp_dir().join(format!("termcode-fake-gh-refresh-{}", std::process::id()));
    fs::create_dir_all(&fake).unwrap();
    let mut app = App::new(root.clone(), None);
    app.gh.bin = fake_gh(&fake);
    app.gh.pictures = fake.join("pictures"); // its own: the other page test's are in use
    let mut t = Terminal::new(TestBackend::new(170, 40)).unwrap();
    crate::github::page::open(&mut app, "tester/proj", true);
    gh_settle(&mut app, &|a| a.gh.pages.get("tester/proj").is_some_and(|p| p.dirs.contains_key("")));
    crate::github::page::switch_branch(&mut app, "tester/proj", "dev");
    gh_settle(&mut app, &|a| a.gh.pages["tester/proj"].dirs.contains_key(""));
    screen(&mut app, &mut t);
    let hit = |app: &App, want: &Target| app.gh.hits.page.iter().rev().find(|(_, t)| t == want).map(|(r, _)| *r).unwrap_or_else(|| panic!("{want:?}"));
    let press = |app: &mut App, r: Rect| mouse(app, MouseEventKind::Down(MouseButton::Left), r.x + 1, r.y);
    let r = hit(&app, &Target::File("DEV.md".into()));
    press(&mut app, r);
    gh_settle(&mut app, &|a| a.docs.contains_key("repo:tester/proj"));
    let s = screen(&mut app, &mut t);
    // Right of the branch, a cell between.
    let (branch, refresh) = (hit(&app, &Target::Branches), hit(&app, &Target::Refresh));
    assert!(refresh.y == branch.y && refresh.x == branch.right() + 1, "{branch:?} {refresh:?}: {s}");
    // src opened in the tree: still open after, and fetched again.
    let r = hit(&app, &Target::Folder("src".into()));
    press(&mut app, r);
    gh_settle(&mut app, &|a| a.gh.pages["tester/proj"].dirs.contains_key("src"));
    let log = || fs::read_to_string(fake.join("gh.log")).unwrap();
    fs::write(fake.join("gh.log"), "").unwrap();
    press(&mut app, refresh);
    let page = &app.gh.pages["tester/proj"];
    assert!(!app.docs.contains_key("repo:tester/proj") && !page.dirs.contains_key(""), "fetched again, not kept");
    assert_eq!((page.branch.as_deref(), page.file.as_deref()), (Some("dev"), Some("DEV.md")), "its branch and file kept");
    assert!(page.open.contains("src"), "the tree's open folders stay open");
    let dirs = |a: &App| ["", "src"].iter().all(|d| a.gh.pages["tester/proj"].dirs.contains_key(*d));
    gh_settle(&mut app, &|a| a.docs.contains_key("repo:tester/proj") && dirs(a));
    let l = log();
    assert!(l.contains("\"dev:\"") && l.contains("\"dev:src\"") && l.contains("\"dev:DEV.md\""), "{l}");
    let s = screen(&mut app, &mut t);
    assert!(s.contains("tester/proj / DEV.md") && s.contains(" dev ") && s.contains("fn main() {}"), "{s}");
    // A folder shown: shown after it too, fetched again.
    let r = hit(&app, &Target::Main);
    press(&mut app, r);
    screen(&mut app, &mut t);
    let r = hit(&app, &Target::Into("src".into()));
    press(&mut app, r);
    gh_settle(&mut app, &|a| a.gh.pages["tester/proj"].stats.is_some() && a.gh.pages["tester/proj"].about.is_some());
    screen(&mut app, &mut t);
    fs::write(fake.join("gh.log"), "").unwrap();
    press(&mut app, refresh);
    let page = &app.gh.pages["tester/proj"];
    assert_eq!((page.folder.as_str(), page.file.as_deref()), ("src", None), "its folder kept");
    gh_settle(&mut app, &dirs);
    let s = screen(&mut app, &mut t);
    assert!(log().contains("\"dev:src\"") && s.contains("tester/proj / src"), "{s}");
    // A file shown over src: the root's About and insights not asked for while it comes.
    let r = hit(&app, &Target::File("DEV.md".into()));
    press(&mut app, r);
    gh_settle(&mut app, &|a| a.docs.contains_key("repo:tester/proj"));
    fs::write(fake.join("gh.log"), "").unwrap();
    press(&mut app, refresh);
    screen(&mut app, &mut t); // "Loading DEV.md…"
    let page = &app.gh.pages["tester/proj"];
    assert!(!page.stats_asked && page.about_asked.is_none(), "the root's About and insights not asked for");
    gh_settle(&mut app, &|a| a.docs.contains_key("repo:tester/proj"));
    let page = &app.gh.pages["tester/proj"];
    assert_eq!((page.folder.as_str(), page.file.as_deref()), ("src", Some("DEV.md")));
    let l = log();
    assert!(l.contains("\"dev:DEV.md\""), "{l}");
    let _ = fs::remove_dir_all(&fake);
    fs::remove_dir_all(&root).unwrap();
}
