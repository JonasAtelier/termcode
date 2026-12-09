//! The remote and `gh`: which GitHub repository the folder is (no network), `gh` run (it
//! keeps the token; termcode never holds one), and its JSON read into the view's data.

use super::*;
use std::os::unix::process::CommandExt;

// ---------------------------------------------------------------- the remote

/// The folder's repository on GitHub, "owner/name": its first remote on github.com (or a
/// host `gh` signed in to, GitHub Enterprise), after git's rewrites. No network.
pub fn detect(root: &Path) -> Option<String> {
    let o = crate::git::cmd(root).args(["remote", "-v"]).stderr(Stdio::null()).output().ok()?;
    let hosts = gh_hosts();
    let text = String::from_utf8_lossy(&o.stdout).into_owned();
    // origin first, as gh picks it.
    let mut remotes: Vec<(&str, &str)> = text.lines().filter_map(|l| {
        let mut w = l.split_whitespace();
        Some((w.next()?, w.next()?))
    }).collect();
    remotes.sort_by_key(|(name, _)| *name != "origin");
    remotes.into_iter().map(|(_, url)| url).find_map(|url| {
        let h = host(url)?;
        (h == "github.com" || h == "ssh.github.com" || hosts.contains(&h)).then(|| repo_path(url)).flatten()
    })
}

/// A remote URL's host: `scheme://[user@]host[:port]/path` or scp-like `[user@]host:path`;
/// None for a local path.
pub fn host(url: &str) -> Option<String> {
    let h = match url.split_once("://") {
        Some((_, rest)) => rest.split('/').next()?.rsplit('@').next()?.split(':').next()?,
        None => {
            let (before, _) = url.split_once(':')?;
            if before.contains('/') {
                return None;
            }
            before.rsplit('@').next()?
        }
    };
    (!h.is_empty()).then(|| h.to_ascii_lowercase())
}

/// A remote URL's "owner/name" (its path, without `.git`).
pub fn repo_path(url: &str) -> Option<String> {
    let path = match url.split_once("://") {
        Some((_, rest)) => rest.split_once('/')?.1,
        None => url.split_once(':')?.1,
    };
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    (path.matches('/').count() == 1).then(|| path.to_string())
}

/// The hosts `gh` is signed in to: hosts.yml's top-level keys.
fn gh_hosts() -> Vec<String> {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let dir = var("GH_CONFIG_DIR")
        .or_else(|| var("XDG_CONFIG_HOME").map(|d| d.join("gh")))
        .or_else(|| var("HOME").map(|h| h.join(".config/gh")));
    let text = dir.and_then(|d| std::fs::read_to_string(d.join("hosts.yml")).ok()).unwrap_or_default();
    text.lines()
        .filter(|l| !l.starts_with([' ', '\t', '#']))
        .filter_map(|l| l.strip_suffix(':'))
        .map(|h| h.trim().to_ascii_lowercase())
        .collect()
}

// ---------------------------------------------------------------- talking to gh

fn command(bin: &Path, root: &Path) -> Command {
    let mut c = Command::new(bin);
    c.current_dir(root)
        .stdin(Stdio::null())
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GH_SPINNER_DISABLED", "1")
        .env("NO_COLOR", "1")
        .env("CLICOLOR", "0");
    // Its own process group, as git's: Ctrl+C in a terminal never reaches it.
    c.process_group(0);
    c
}

/// `gh ARGS` in `root`: its output. Exit 4 is gh's "not signed in".
pub(super) fn gh(bin: &Path, root: &Path, args: &[&str]) -> Result<Vec<u8>, Fail> {
    // "Text file busy": gh (a script) still open for writing somewhere, e.g. in a child
    // another thread forked just then: a moment later it runs.
    let mut tries = 0;
    let run = loop {
        match command(bin, root).args(args).output() {
            Err(e) if e.raw_os_error() == Some(libc::ETXTBSY) && tries < 10 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(20));
            }
            r => break r,
        }
    };
    let out = match run {
        Ok(o) => o,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(Fail::NoGh),
        Err(e) => return Err(Fail::Other(e.to_string())),
    };
    if out.status.code() == Some(4) {
        return Err(Fail::SignedOut);
    }
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let line = err.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("gh failed");
        return Err(Fail::Other(line.to_string()));
    }
    Ok(out.stdout)
}

pub(super) fn gh_json(bin: &Path, root: &Path, args: &[&str]) -> Result<Value, Fail> {
    serde_json::from_slice(&gh(bin, root, args)?).map_err(|e| Fail::Other(format!("gh {}: {e}", args.first().unwrap_or(&""))))
}

const SEARCH_PR: &str = "number,title,author,repository,updatedAt,url,isDraft";
const SEARCH_ISSUE: &str = "number,title,author,repository,updatedAt,url";
/// Every repository the account owns, works on or sees through an organization, the last
/// pushed first, a page of 100 at a time; at most this many pages.
const REPOS: &str = "user/repos?per_page=100&sort=pushed&affiliation=owner,collaborator,organization_member";
const REPO_PAGES: usize = 5;

/// The account's repositories, page by page until one comes short.
fn all_repos(bin: &Path, root: &Path) -> Result<Value, Fail> {
    let mut all = Vec::new();
    for page in 1..=REPO_PAGES {
        let v = gh_json(bin, root, &["api", &format!("{REPOS}&page={page}")])?;
        let got = v.as_array().map_or(0, Vec::len);
        all.extend(v.as_array().cloned().unwrap_or_default());
        if got < 100 {
            break;
        }
    }
    Ok(Value::Array(all))
}

/// The contribution graph and the follower counts, in one GraphQL query.
pub(super) const ACTIVITY: &str =
    "query=query { viewer { followers { totalCount } following { totalCount } \
    contributionsCollection { contributionCalendar { totalContributions \
    weeks { contributionDays { contributionCount contributionLevel date weekday } } } } } }";

/// The account (`gh api user` first: it says whether gh is there and signed in), then side
/// by side its activity, repositories, searches and notifications.
pub(super) fn load(bin: &Path, root: &Path) -> Result<Data, Fail> {
    let user = gh_json(bin, root, &["api", "user"])?;
    let q = |args: &[&str]| gh_json(bin, root, args);
    std::thread::scope(|s| {
        let activity = s.spawn(|| q(&["api", "graphql", "-f", ACTIVITY]));
        let repos = s.spawn(|| all_repos(bin, root));
        let reviews = s.spawn(|| q(&["search", "prs", "--review-requested", "@me", "--state", "open", "--limit", "30", "--json", SEARCH_PR]));
        let mine = s.spawn(|| q(&["search", "prs", "--author", "@me", "--state", "open", "--limit", "30", "--json", SEARCH_PR]));
        let assigned = s.spawn(|| q(&["search", "issues", "--assignee", "@me", "--state", "open", "--limit", "30", "--json", SEARCH_ISSUE]));
        let unread = s.spawn(|| q(&["api", "notifications"]));
        let join = |h: std::thread::ScopedJoinHandle<'_, Result<Value, Fail>>| h.join().unwrap_or_else(|_| Err(Fail::Other("gh failed".into())));
        Ok(Data {
            login: str_of(&user, "login"),
            avatar_url: str_of(&user, "avatar_url"),
            activity: join(activity).ok().and_then(|v| activity_of(&v)),
            since: ymd(iso_time(&str_of(&user, "created_at"))).0,
            repos: repos_of(&join(repos)?),
            reviews: prs(&join(reviews)?, ""),
            mine: prs(&join(mine)?, ""),
            assigned: issues(&join(assigned)?, ""),
            notes: notes(&join(unread)?),
        })
    })
}

/// The chosen repository's runs, pull requests and issues, side by side.
pub(super) fn load_repo(bin: &Path, root: &Path, name: &str) -> Result<RepoData, String> {
    let q = |args: &[&str]| gh_json(bin, root, args).map_err(Fail::text);
    std::thread::scope(|s| {
        let p = s.spawn(|| q(&["pr", "list", "--repo", name, "--limit", "30", "--json", "number,title,author,isDraft,headRefName,statusCheckRollup,updatedAt,url"]));
        let i = s.spawn(|| q(&["issue", "list", "--repo", name, "--limit", "30", "--json", "number,title,author,updatedAt,url"]));
        let r = s.spawn(|| q(&["run", "list", "--repo", name, "--limit", "20", "--json", "databaseId,displayTitle,workflowName,headBranch,status,conclusion,updatedAt,url"]));
        let join = |h: std::thread::ScopedJoinHandle<'_, Result<Value, String>>| h.join().unwrap_or_else(|_| Err("gh failed".into()));
        // Its numbers: missing ones only leave their row out.
        let commits = s.spawn(|| q(&["api", &format!("repos/{name}/stats/commit_activity")]));
        let langs = s.spawn(|| q(&["api", &format!("repos/{name}/languages")]));
        let people = s.spawn(|| q(&["api", &format!("repos/{name}/contributors?per_page=5")]));
        let (p, i, r) = (join(p), join(i), join(r));
        let (commits, langs, people) = (join(commits), join(langs), join(people));
        Ok(RepoData {
            prs: prs(&p?, name),
            issues: issues(&i?, name),
            runs: runs(&r?),
            commits: commits.ok().and_then(|v| commits_of(&v)),
            languages: langs.ok().map(|v| languages_of(&v)).unwrap_or_default(),
            contributors: people.ok().map(|v| contributors_of(&v)).unwrap_or_default(),
        })
    })
}

pub(super) fn str_of(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").to_string()
}

/// The activity from the GraphQL answer.
pub fn activity_of(v: &Value) -> Option<Activity> {
    let viewer = &v["data"]["viewer"];
    let cal = &viewer["contributionsCollection"]["contributionCalendar"];
    let level = |l: &str| match l {
        "FIRST_QUARTILE" => 1,
        "SECOND_QUARTILE" => 2,
        "THIRD_QUARTILE" => 3,
        "FOURTH_QUARTILE" => 4,
        _ => 0,
    };
    let weeks = cal["weeks"].as_array()?;
    Some(Activity {
        total: cal["totalContributions"].as_u64().unwrap_or(0),
        weeks: weeks
            .iter()
            .map(|w| {
                let days = w["contributionDays"].as_array().cloned().unwrap_or_default();
                days.iter()
                    .map(|d| Day {
                        weekday: d["weekday"].as_u64().unwrap_or(0).min(6) as u8,
                        date: str_of(d, "date"),
                        count: d["contributionCount"].as_u64().unwrap_or(0),
                        level: level(d["contributionLevel"].as_str().unwrap_or("")),
                    })
                    .collect()
            })
            .collect(),
        followers: viewer["followers"]["totalCount"].as_u64().unwrap_or(0),
        following: viewer["following"]["totalCount"].as_u64().unwrap_or(0),
    })
}

/// A repository's commits a day from its weekly commit activity (52 weeks of 7 days from
/// Sunday); None while GitHub is still counting (it answers `{}` with 202 meanwhile).
pub fn commits_of(v: &Value) -> Option<Activity> {
    let weeks = v.as_array().filter(|a| !a.is_empty())?;
    let counts = |w: &Value| w["days"].as_array().cloned().unwrap_or_default().iter().map(|d| d.as_u64().unwrap_or(0)).collect::<Vec<u64>>();
    let max = weeks.iter().flat_map(counts).max().unwrap_or(0).max(1);
    // Levels as GitHub's graph has them: four steps up to the busiest day.
    let level = |c: u64| if c == 0 { 0 } else { (4 * c).div_ceil(max).clamp(1, 4) as u8 };
    let weeks: Vec<Vec<Day>> = weeks
        .iter()
        .map(|w| {
            let start = w["week"].as_i64().unwrap_or(0);
            counts(w)
                .into_iter()
                .enumerate()
                .map(|(i, count)| {
                    let (y, m, d) = ymd(start + i as i64 * 86_400);
                    Day { weekday: i as u8, date: format!("{y}-{m:02}-{d:02}"), count, level: level(count) }
                })
                .collect()
        })
        .collect();
    let total = weeks.iter().flatten().map(|d| d.count).sum();
    Some(Activity { total, weeks, ..Activity::default() })
}

/// A repository's languages by bytes, the most first.
pub fn languages_of(v: &Value) -> Vec<(String, u64)> {
    let mut l: Vec<(String, u64)> = v.as_object().into_iter().flatten().map(|(k, n)| (k.clone(), n.as_u64().unwrap_or(0))).collect();
    l.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    l
}

pub fn contributors_of(v: &Value) -> Vec<(String, u64)> {
    v.as_array().into_iter().flatten().map(|c| (str_of(c, "login"), c["contributions"].as_u64().unwrap_or(0))).collect()
}

/// The account's repositories from the REST API's JSON.
pub fn repos_of(v: &Value) -> Vec<RepoInfo> {
    let list = v.as_array().cloned().unwrap_or_default();
    list.iter()
        .map(|r| RepoInfo {
            name: str_of(r, "full_name"),
            description: str_of(r, "description"),
            private: r["private"].as_bool().unwrap_or(false),
            fork: r["fork"].as_bool().unwrap_or(false),
            archived: r["archived"].as_bool().unwrap_or(false),
            pushed: iso_time(&str_of(r, "pushed_at")),
            stars: r["stargazers_count"].as_u64().unwrap_or(0),
            forks: r["forks_count"].as_u64().unwrap_or(0),
            language: str_of(r, "language"),
            branch: str_of(r, "default_branch"),
            open: r["open_issues_count"].as_u64().unwrap_or(0),
            url: str_of(r, "html_url"),
        })
        .collect()
}

/// Pull requests from gh's JSON: a search's carry their repository, a repository's own
/// list (`repo`) its branch and checks.
pub fn prs(v: &Value, repo: &str) -> Vec<Pr> {
    let list = v.as_array().cloned().unwrap_or_default();
    list.iter()
        .map(|p| Pr {
            repo: if repo.is_empty() { str_of(&p["repository"], "nameWithOwner") } else { repo.to_string() },
            number: p["number"].as_u64().unwrap_or(0),
            title: str_of(p, "title"),
            author: str_of(&p["author"], "login"),
            draft: p["isDraft"].as_bool().unwrap_or(false),
            branch: str_of(p, "headRefName"),
            checks: rollup(&p["statusCheckRollup"]),
            updated: iso_time(&str_of(p, "updatedAt")),
            url: str_of(p, "url"),
        })
        .collect()
}

pub fn issues(v: &Value, repo: &str) -> Vec<Issue> {
    let list = v.as_array().cloned().unwrap_or_default();
    list.iter()
        .map(|i| Issue {
            repo: if repo.is_empty() { str_of(&i["repository"], "nameWithOwner") } else { repo.to_string() },
            number: i["number"].as_u64().unwrap_or(0),
            title: str_of(i, "title"),
            author: str_of(&i["author"], "login"),
            updated: iso_time(&str_of(i, "updatedAt")),
            url: str_of(i, "url"),
        })
        .collect()
}

pub fn runs(v: &Value) -> Vec<Run> {
    let list = v.as_array().cloned().unwrap_or_default();
    list.iter()
        .map(|r| Run {
            id: r["databaseId"].as_u64().unwrap_or(0),
            title: str_of(r, "displayTitle"),
            workflow: str_of(r, "workflowName"),
            branch: str_of(r, "headBranch"),
            state: run_state(&str_of(r, "status"), &str_of(r, "conclusion")),
            updated: iso_time(&str_of(r, "updatedAt")),
            url: str_of(r, "url"),
        })
        .collect()
}

/// Unread notifications, each with a link to its page (from the API's).
pub fn notes(v: &Value) -> Vec<Note> {
    let list = v.as_array().cloned().unwrap_or_default();
    list.iter()
        .map(|n| {
            let repo = &n["repository"];
            Note {
                repo: str_of(repo, "full_name"),
                title: str_of(&n["subject"], "title"),
                kind: str_of(&n["subject"], "type"),
                updated: iso_time(&str_of(n, "updated_at")),
                url: page_url(&str_of(&n["subject"], "url")).unwrap_or_else(|| str_of(repo, "html_url")),
            }
        })
        .collect()
}

/// The web page of an API URL: `https://api.github.com/repos/o/r/pulls/12` ->
/// `https://github.com/o/r/pull/12` (GitHub Enterprise: `HOST/api/v3/repos/…`).
pub fn page_url(api: &str) -> Option<String> {
    let (host, rest) = if let Some(rest) = api.strip_prefix("https://api.github.com/repos/") {
        ("https://github.com".to_string(), rest)
    } else {
        let (base, rest) = api.split_once("/api/v3/repos/")?;
        (base.to_string(), rest)
    };
    Some(format!("{host}/{}", rest.replacen("/pulls/", "/pull/", 1).replacen("/commits/", "/commit/", 1)))
}

/// A pull request's checks as one: any failed, else any still running, else passed.
fn rollup(v: &Value) -> Checks {
    let Some(checks) = v.as_array().filter(|a| !a.is_empty()) else { return Checks::None };
    let word = |c: &Value, k: &str| c[k].as_str().unwrap_or("").to_ascii_uppercase();
    let failed = |c: &Value| {
        matches!(word(c, "conclusion").as_str(), "FAILURE" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED" | "STARTUP_FAILURE")
            || matches!(word(c, "state").as_str(), "FAILURE" | "ERROR")
    };
    let pending = |c: &Value| {
        let status = word(c, "status");
        (!status.is_empty() && status != "COMPLETED") || matches!(word(c, "state").as_str(), "PENDING" | "EXPECTED")
    };
    if checks.iter().any(failed) {
        Checks::Fail
    } else if checks.iter().any(pending) {
        Checks::Pending
    } else {
        Checks::Pass
    }
}

fn run_state(status: &str, conclusion: &str) -> RunState {
    match (status, conclusion) {
        ("completed", "success") => RunState::Pass,
        ("completed", "failure" | "timed_out" | "startup_failure" | "action_required") => RunState::Fail,
        ("completed", _) => RunState::Skipped,
        ("in_progress", _) => RunState::Running,
        _ => RunState::Queued,
    }
}

/// Unix seconds for an ISO 8601 UTC time ("2026-11-13T03:04:05Z"); 0 when it is not one.
pub fn iso_time(s: &str) -> i64 {
    let num = |a: usize, b: usize| s.get(a..b).and_then(|t| t.parse::<i64>().ok());
    let (Some(y), Some(m), Some(d), Some(hh), Some(mm), Some(ss)) = (num(0, 4), num(5, 7), num(8, 10), num(11, 13), num(14, 16), num(17, 19)) else { return 0 };
    // Days from the civil date (Howard Hinnant's algorithm).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    (era * 146_097 + doe - 719_468) * 86_400 + hh * 3600 + mm * 60 + ss
}
