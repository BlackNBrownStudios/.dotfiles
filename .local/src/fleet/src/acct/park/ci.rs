//! A park's PR and CI: the pr park's open-PR check, and cancel-ci, which cancels a stopped
//! session's unstarted CI runs. The commands it runs (git, gh, schedules-sync) and what it says sit
//! behind `Sh`, so a test needs neither a PATH nor a stream.

use super::sys::{self, Env};
use crate::json::{self, Value};
use agent_core::parked;
use std::path::Path;
use std::process::{Command, Stdio};

pub trait Sh {
    fn out(&self, line: &str);
    fn err(&self, line: &str);
    /// `git -C <cwd> <args>`: its stdout when it exits 0.
    fn git(&self, cwd: &str, args: &[&str]) -> Option<String>;
    /// `gh <args>`: its stdout when it exits 0.
    fn gh(&self, args: &[&str]) -> Option<String>;
    /// The default branch of the repo at `cwd`.
    fn default_branch(&self, cwd: &str) -> Option<String>;
    /// `schedules-sync <args>`: its exit code and stdout.
    fn prs(&self, args: &[&str]) -> (i32, String);
    fn audit(&self, key: &str, msg: &str);
}

/// The commands as they run on this machine.
pub struct Real<'a>(pub &'a Env);

fn run_out(cmd: &mut Command) -> Option<String> {
    let out = cmd
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status.success().then(|| {
        String::from_utf8_lossy(&out.stdout)
            .trim_end_matches('\n')
            .to_string()
    })
}

impl Sh for Real<'_> {
    fn out(&self, line: &str) {
        println!("{line}");
    }
    fn err(&self, line: &str) {
        eprintln!("{line}");
    }
    fn git(&self, cwd: &str, args: &[&str]) -> Option<String> {
        run_out(Command::new("git").arg("-C").arg(cwd).args(args))
    }
    fn gh(&self, args: &[&str]) -> Option<String> {
        run_out(Command::new("gh").args(args))
    }
    fn default_branch(&self, cwd: &str) -> Option<String> {
        sys::merge_proof_branch(self.0, cwd)
    }
    fn prs(&self, args: &[&str]) -> (i32, String) {
        let out = Command::new("schedules-sync")
            .arg("prs")
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output();
        match out {
            Ok(o) => (
                o.status.code().unwrap_or(1),
                String::from_utf8_lossy(&o.stdout)
                    .trim_end_matches('\n')
                    .to_string(),
            ),
            Err(_) => (127, String::new()),
        }
    }
    fn audit(&self, key: &str, msg: &str) {
        sys::audit_append(self.0, &sys::pwd_base(), "park.ci_cancelled", key, msg);
    }
}

/// A pr park names the PR it waits on, and only a pr park does; that PR must be open now, read
/// from the PR store like every other PR reader (never a live gh call). `--cancel-ci` is a park's,
/// never a pr park's, which waits on those runs. `Err(2)` for a bad call, `Err(1)` for a PR that is
/// not open; the reason is said on stderr.
pub fn pr_park_ok(
    sh: &dyn Sh,
    verb: &str,
    why: &str,
    pr: &str,
    cancel_ci: bool,
) -> Result<(), i32> {
    let bad = |msg: &str| {
        sh.err(&format!("claude-acct: {verb}: {msg}"));
        Err(2)
    };
    if cancel_ci && (verb != "park" || why == "pr") {
        return bad(
            "--cancel-ci is for a park that is not a pr park (a pr park waits on its runs)",
        );
    }
    if why == "pr" && pr.is_empty() {
        return bad("--why pr needs --pr <owner>/<repo>#<N>");
    }
    if !pr.is_empty() && why != "pr" {
        return bad("--pr goes with --why pr");
    }
    if pr.is_empty() {
        return Ok(());
    }
    pr_open(sh, verb, pr).map_err(|_| 1)
}

/// Succeeds when the PR store (`schedules-sync prs`, the one reader of it) holds that PR open. Else
/// says why on stderr and fails: closed or merged, not in the store, or the store cannot answer
/// (stale). A repo the store lists under a Forgejo host is found through `prs all`.
fn pr_open(sh: &dyn Sh, verb: &str, pr: &str) -> Result<(), ()> {
    let (repo, n) = pr.rsplit_once('#').unwrap_or((pr, ""));
    let (mut rc, mut rows) = sh.prs(&[repo, "--state", "open"]);
    // prs all prints the rest when one repo is stale (exit 1), so its rows count whatever it exits with
    if rc == 3 {
        rows = sh.prs(&["all", "--state", "open"]).1;
        rc = 0;
    }
    if rc != 0 || rows.is_empty() {
        sh.err(&format!("claude-acct: {verb}: cannot tell whether {pr} is open: the PR store has no answer for {repo} (schedules-sync prs)"));
        return Err(());
    }
    let want = repo.to_ascii_lowercase();
    let want_n = n.parse::<f64>().ok();
    let open = json::parse(&rows).is_some_and(|v| {
        v.items().iter().any(|r| {
            let number = r.get("number").and_then(Value::as_f64) == want_n;
            let name = r
                .get("repo")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            number && (name == want || name.ends_with(&format!("/{want}")))
        })
    });
    if !open {
        sh.err(&format!("claude-acct: {verb}: {pr} is not open in the PR store (closed, merged, absent, or its repo stale): there is nothing to wait on"));
        return Err(());
    }
    Ok(())
}

/// `github.com[:/]<owner>/<repo>` at the end of a remote url, `.git` cut.
fn github_slug(url: &str) -> Option<String> {
    url.match_indices("github.com").find_map(|(i, _)| {
        let rest = url[i + "github.com".len()..].strip_prefix([':', '/'])?;
        let (owner, repo) = rest.split_once('/')?;
        let ok = !owner.is_empty() && !repo.is_empty() && !repo.contains('/');
        ok.then(|| format!("{owner}/{}", repo.strip_suffix(".git").unwrap_or(repo)))
    })
}

/// awk's reading of a field as a number: its leading numeric prefix, else 0.
fn awk_num(field: &str) -> f64 {
    let f = field.trim_start_matches(['+']);
    let mut end = 0;
    let mut dot = false;
    for (i, c) in f.char_indices() {
        match c {
            '0'..='9' => end = i + 1,
            '.' if !dot => dot = true,
            '-' if i == 0 => {}
            _ => break,
        }
    }
    f[..end].parse().unwrap_or(0.0)
}

/// Cancel the parked session's own CI runs that no job has started: the runs of its worktree
/// branch on GitHub (a worktree under `root`, so never a shared checkout's branch), never the
/// default branch, never a run with a started job, never a pr park's (it waits on those runs). Each
/// cancelled id goes on the ledger's `ci_cancelled` line and the audit log; a run it could not read
/// or cancel makes it fail, naming each. A stopped session's queued runs held the pool for work the
/// human halted, and the lander deny (gh-workflows, ci.md) left the stop with no way to clear them
/// (ar-6734). 0, or 1 when a run was left.
pub fn cancel_ci(sh: &dyn Sh, root: &str, file: &Path) -> i32 {
    let key = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let say = |m: &str| sh.out(&format!("claude-acct: cancel-ci {key}: {m}"));
    let fail = |m: &str| sh.err(&format!("claude-acct: cancel-ci {key}: {m}"));
    let (slug, branch) = match scope(
        sh,
        root,
        parked::get(&text, "cwd"),
        parked::get(&text, "why"),
    ) {
        Ok(t) => t,
        Err(Stop::Keep(m)) => {
            say(&m);
            return 0;
        }
        Err(Stop::Fail(m)) => {
            fail(&m);
            return 1;
        }
    };
    let ids = match queued_ids(sh, &slug, &branch) {
        Ok(ids) => ids,
        Err(m) => {
            fail(&m);
            return 1;
        }
    };
    let (done, failed) = sweep(sh, &slug, &ids, &say, &fail);
    if done.is_empty() {
        if failed == 0 {
            say(&format!("no unstarted run on {slug} {branch}"));
        }
    } else {
        record_cancelled(sh, file, &key, &format!("{slug} {branch}"), &done);
        say(&format!(
            "cancelled {} unstarted run(s) on {slug} {branch}: {}",
            done.len(),
            done.join(",")
        ));
    }
    if failed != 0 {
        fail(&format!(
            "{failed} run(s) not cancelled (above); claude-acct cancel-ci {key} retries"
        ));
        return 1;
    }
    0
}

/// Put the cancelled run ids on the ledger's `ci_cancelled` line and the audit log.
fn record_cancelled(sh: &dyn Sh, file: &Path, key: &str, on: &str, done: &[String]) {
    let list = done.join(",");
    // An unpark may have resumed it since (its ledger gone): the audit line keeps the record.
    if file.is_file() {
        let _ = parked::set_ci_cancelled(file, &list);
    }
    sh.audit(key, &format!("cancelled unstarted runs {list} on {on}"));
}

/// Cancel each unstarted run of `ids`, telling the kept and failed ones: the ids cancelled and
/// the count that could not be.
fn sweep(
    sh: &dyn Sh,
    slug: &str,
    ids: &str,
    say: &dyn Fn(&str),
    fail: &dyn Fn(&str),
) -> (Vec<String>, u32) {
    let (mut done, mut failed) = (Vec::new(), 0);
    for id in ids.split_whitespace() {
        match cancel_unstarted(sh, slug, id) {
            Ok(true) => done.push(id.to_string()),
            Ok(false) => say(&format!("run {id} has a started job; kept it")),
            Err(m) => {
                fail(&m);
                failed += 1;
            }
        }
    }
    (done, failed)
}

/// Why a cancel stops before it reads any run: `Keep` is a told, clean stop (exit 0), `Fail` an error.
enum Stop {
    Keep(String),
    Fail(String),
}

/// The GitHub slug and branch whose runs may be cancelled, or the reason none may.
fn scope(sh: &dyn Sh, root: &str, cwd: &str, why: &str) -> Result<(String, String), Stop> {
    if why == "pr" {
        return Err(Stop::Keep("a pr park waits on its runs; kept them".into()));
    }
    if !Path::new(cwd).is_dir() {
        return Err(Stop::Fail(format!(
            "its worktree {cwd} is gone; nothing to read"
        )));
    }
    if !cwd.starts_with(&format!("{root}/")) {
        return Err(Stop::Keep(format!("{cwd} is not a worktree under {root}, so its branch may be another session's; nothing cancelled")));
    }
    let Some(branch) = sh.git(cwd, &["symbolic-ref", "--short", "-q", "HEAD"]) else {
        return Err(Stop::Keep(format!(
            "{cwd} is on no branch; nothing cancelled"
        )));
    };
    let url = sh
        .git(cwd, &["remote", "get-url", "origin"])
        .unwrap_or_default();
    let Some(slug) = github_slug(&url) else {
        let shown = if url.is_empty() { "none" } else { &url };
        return Err(Stop::Keep(format!(
            "origin is not GitHub ({shown}); nothing cancelled"
        )));
    };
    let Some(def) = sh.default_branch(cwd) else {
        return Err(Stop::Keep(format!(
            "cannot tell {slug}'s default branch; nothing cancelled"
        )));
    };
    if branch == def || branch == "main" || branch == "master" {
        return Err(Stop::Keep(format!(
            "{branch} is the default branch; its runs are never cancelled"
        )));
    }
    Ok((slug, branch))
}

/// The ids of a branch's runs not yet started, one per line. Filtered by status on GitHub, so
/// completed runs never crowd a queued one out of the page.
fn queued_ids(sh: &dyn Sh, slug: &str, branch: &str) -> Result<String, String> {
    let mut ids = String::new();
    for st in ["queued", "waiting", "pending", "requested"] {
        let args = [
            "run",
            "list",
            "-R",
            slug,
            "--branch",
            branch,
            "--status",
            st,
            "--limit",
            "100",
            "--json",
            "databaseId",
            "-q",
            ".[].databaseId",
        ];
        let got = sh
            .gh(&args)
            .ok_or_else(|| format!("cannot list {slug} {st} runs on {branch}"))?;
        ids.push_str(&got);
        ids.push('\n');
    }
    Ok(ids)
}

/// Cancel one run when no job of it has started: Ok(true) cancelled, Ok(false) kept, Err the
/// reason it could not tell or cancel.
fn cancel_unstarted(sh: &dyn Sh, slug: &str, id: &str) -> Result<bool, String> {
    let jobs = format!("repos/{slug}/actions/runs/{id}/jobs");
    let q = r#"[.jobs[] | select(.status != "queued" and .status != "waiting" and .status != "pending")] | length"#;
    let busy = sh
        .gh(&["api", &jobs, "--paginate", "-q", q])
        .ok_or_else(|| format!("run {id}'s jobs are unreadable; kept it"))?;
    let started: f64 = busy
        .lines()
        .map(|l| awk_num(l.split_whitespace().next().unwrap_or("")))
        .sum();
    if started != 0.0 {
        return Ok(false);
    }
    sh.gh(&["run", "cancel", id, "-R", slug])
        .ok_or_else(|| format!("gh run cancel {id} -R {slug} failed; it is still queued"))?;
    Ok(true)
}

/// `cancel-ci <key>|--all`: cancel for one ledger, or for every human park (--all): a preempt,
/// budget or load park resumes onto its runs, and a pr park waits on them.
pub fn cmd_cancel_ci(sh: &dyn Sh, root: &str, parked_dir: &Path, args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        None | Some("") => {
            sh.err("claude-acct: cancel-ci: name a parked key, or --all");
            2
        }
        Some("--all") => {
            let mut rc = 0;
            for f in ledgers(parked_dir) {
                let name = f
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let why = parked::get(&std::fs::read_to_string(&f).unwrap_or_default(), "why")
                    .to_string();
                if why != "human" {
                    sh.out(&format!("claude-acct: cancel-ci {name}: why={why} resumes onto its runs; kept (name it to cancel)"));
                } else if cancel_ci(sh, root, &f) != 0 {
                    rc = 1;
                }
            }
            rc
        }
        Some(key) => {
            let f = parked_dir.join(key);
            if !f.is_file() {
                sh.err(&format!(
                    "claude-acct: cancel-ci: {key} is not parked (no {})",
                    f.display()
                ));
                return 1;
            }
            cancel_ci(sh, root, &f)
        }
    }
}

/// The ledger files of a parked dir, as `$PARKED/*` lists them: regular, not dot files, sorted.
pub fn ledgers(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| {
            p.is_file()
                && !p
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with('.'))
        })
        .collect();
    v.sort();
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};
    use std::cell::RefCell;
    use std::collections::HashMap;

    #[derive(Default)]
    struct Fake {
        git: HashMap<String, String>,
        gh: HashMap<String, String>,
        failing: Vec<String>,
        default: Option<String>,
        prs: RefCell<Vec<(i32, String)>>,
        said: RefCell<Vec<String>>,
        errs: RefCell<Vec<String>>,
        calls: RefCell<Vec<String>>,
        audits: RefCell<Vec<String>>,
    }

    impl Sh for Fake {
        fn out(&self, l: &str) {
            self.said.borrow_mut().push(l.into());
        }
        fn err(&self, l: &str) {
            self.errs.borrow_mut().push(l.into());
        }
        fn git(&self, _: &str, a: &[&str]) -> Option<String> {
            self.git.get(&a.join(" ")).cloned()
        }
        fn gh(&self, a: &[&str]) -> Option<String> {
            let k = a.join(" ");
            self.calls.borrow_mut().push(k.clone());
            if self.failing.iter().any(|f| k.contains(f)) {
                return None;
            }
            let hit = self.gh.iter().find(|(p, _)| k.contains(p.as_str()));
            hit.map(|(_, v)| v.clone()).or_else(|| {
                (k.starts_with("run cancel") || k.starts_with("run list")).then(String::new)
            })
        }
        fn default_branch(&self, _: &str) -> Option<String> {
            self.default.clone()
        }
        fn prs(&self, a: &[&str]) -> (i32, String) {
            self.calls.borrow_mut().push(format!("prs {}", a.join(" ")));
            self.prs.borrow_mut().remove(0)
        }
        fn audit(&self, key: &str, msg: &str) {
            self.audits.borrow_mut().push(format!("{key}: {msg}"));
        }
    }

    /// A human park of a worktree under `root` on `acme/w`, branch `feat`; run 7 has not started,
    /// run 8 has a started job.
    fn setup(tag: &str, why: &str) -> (Scratch, String, std::path::PathBuf, Fake) {
        let s = Scratch::new(tag);
        let root = s.0.join("wt").to_string_lossy().into_owned();
        let cwd = s.0.join("wt/w");
        std::fs::create_dir_all(&cwd).unwrap();
        let file = s.0.join("parked/s1");
        write(
            &file,
            &format!("session=s1\nserver=x\ncwd={}\nwhy={why}\n", cwd.display()),
        );
        let mut f = Fake {
            default: Some("main".into()),
            ..Fake::default()
        };
        f.git
            .insert("symbolic-ref --short -q HEAD".into(), "feat".into());
        f.git.insert(
            "remote get-url origin".into(),
            "git@github.com:acme/w.git".into(),
        );
        f.gh.insert("--status queued".into(), "7\n8".into());
        f.gh.insert("runs/7/jobs".into(), "0".into());
        f.gh.insert("runs/8/jobs".into(), "2".into());
        (s, root, file, f)
    }

    #[test]
    fn cancel_ci_cancels_only_the_run_no_job_has_started_and_writes_the_ledger_and_audit() {
        let (_s, root, file, f) = setup("cancel", "human");
        assert_eq!(cancel_ci(&f, &root, &file), 0);
        let calls = f.calls.borrow().join("\n");
        assert!(calls.contains("run cancel 7 -R acme/w"), "{calls}");
        assert!(!calls.contains("run cancel 8"), "{calls}");
        assert!(std::fs::read_to_string(&file)
            .unwrap()
            .contains("ci_cancelled=7\n"));
        assert_eq!(
            f.audits.borrow()[0],
            "s1: cancelled unstarted runs 7 on acme/w feat"
        );
        let said = f.said.borrow().join("\n");
        assert!(said.contains("run 8 has a started job; kept it"));
        assert!(said.contains("cancelled 1 unstarted run(s) on acme/w feat: 7"));
    }

    #[test]
    fn cancel_ci_keeps_a_pr_parks_runs_and_never_touches_the_default_branch() {
        let (_s, root, file, f) = setup("pr", "pr");
        assert_eq!(cancel_ci(&f, &root, &file), 0);
        assert!(f.calls.borrow().is_empty());
        assert!(f.said.borrow()[0].contains("a pr park waits on its runs; kept them"));
        let (_s, root, file, mut f) = setup("def", "human");
        f.git
            .insert("symbolic-ref --short -q HEAD".into(), "trunk".into());
        f.default = Some("trunk".into());
        assert_eq!(cancel_ci(&f, &root, &file), 0);
        assert!(f.said.borrow()[0]
            .contains("trunk is the default branch; its runs are never cancelled"));
        assert!(f.calls.borrow().is_empty());
    }

    #[test]
    fn cancel_ci_leaves_a_checkout_outside_the_worktree_root_and_reports_a_failed_cancel() {
        let (_s, _root, file, f) = setup("outside", "human");
        assert_eq!(cancel_ci(&f, "/elsewhere", &file), 0);
        assert!(f.said.borrow()[0].contains("is not a worktree under /elsewhere"));
        let (_s, root, file, mut f) = setup("fails", "human");
        f.failing.push("run cancel 7".into());
        assert_eq!(cancel_ci(&f, &root, &file), 1);
        let errs = f.errs.borrow().join("\n");
        assert!(
            errs.contains("gh run cancel 7 -R acme/w failed; it is still queued"),
            "{errs}"
        );
        assert!(errs.contains("1 run(s) not cancelled (above); claude-acct cancel-ci s1 retries"));
        assert!(f.audits.borrow().is_empty());
    }

    #[test]
    fn cancel_ci_names_what_it_cannot_read() {
        let (_s, root, file, mut f) = setup("gone", "human");
        std::fs::remove_dir_all(file.parent().unwrap().parent().unwrap().join("wt/w")).unwrap();
        assert_eq!(cancel_ci(&f, &root, &file), 1);
        assert!(
            f.errs.borrow()[0].contains("its worktree"),
            "{:?}",
            f.errs.borrow()
        );
        let (_s, root, file, _) = setup("list", "human");
        f.failing.push("--status waiting".into());
        f.git
            .insert("symbolic-ref --short -q HEAD".into(), "feat".into());
        f.git.insert(
            "remote get-url origin".into(),
            "https://github.com/acme/w".into(),
        );
        f.gh.insert("--status queued".into(), "7".into());
        assert_eq!(cancel_ci(&f, &root, &file), 1);
        assert!(f
            .errs
            .borrow()
            .iter()
            .any(|e| e.contains("cannot list acme/w waiting runs on feat")));
    }

    #[test]
    fn cancel_ci_all_takes_human_parks_only() {
        let (s, root, _file, f) = setup("all", "human");
        write(&s.0.join("parked/s2"), "server=x\nwhy=budget\ncwd=/x\n");
        write(&s.0.join("parked/.s3"), "why=human\n");
        let dir = s.0.join("parked");
        assert_eq!(cmd_cancel_ci(&f, &root, &dir, &["--all".into()]), 0);
        let said = f.said.borrow().join("\n");
        assert!(said.contains(
            "claude-acct: cancel-ci s2: why=budget resumes onto its runs; kept (name it to cancel)"
        ));
        assert!(said.contains("cancel-ci s1: cancelled 1 unstarted run(s)"));
        assert_eq!(cmd_cancel_ci(&f, &root, &dir, &[]), 2);
        assert_eq!(cmd_cancel_ci(&f, &root, &dir, &["nope".into()]), 1);
        assert!(f
            .errs
            .borrow()
            .iter()
            .any(|e| e.contains("cancel-ci: nope is not parked (no ")));
    }

    #[test]
    fn a_remote_url_is_a_github_slug_or_it_is_not() {
        assert_eq!(
            github_slug("git@github.com:acme/w.git").as_deref(),
            Some("acme/w")
        );
        assert_eq!(
            github_slug("https://github.com/acme/w").as_deref(),
            Some("acme/w")
        );
        assert_eq!(github_slug("https://github.com/acme/w/x"), None);
        assert_eq!(github_slug("git@forge:acme/w.git"), None);
        assert_eq!(github_slug(""), None);
    }

    #[test]
    fn awk_reads_the_leading_number_of_a_field() {
        assert_eq!(awk_num("3"), 3.0);
        assert_eq!(awk_num("2x"), 2.0);
        assert_eq!(awk_num("x"), 0.0);
        assert_eq!(awk_num(""), 0.0);
    }

    #[test]
    fn park_refuses_cancel_ci_on_a_pr_park_and_a_pr_flag_without_why_pr() {
        let f = Fake::default();
        assert_eq!(pr_park_ok(&f, "park", "pr", "a/b#1", true), Err(2));
        assert_eq!(pr_park_ok(&f, "move", "", "", true), Err(2));
        assert_eq!(pr_park_ok(&f, "park", "pr", "", false), Err(2));
        assert_eq!(pr_park_ok(&f, "park", "human", "a/b#1", false), Err(2));
        assert_eq!(pr_park_ok(&f, "park", "human", "", true), Ok(()));
        let errs = f.errs.borrow().join("\n");
        assert!(errs.contains("claude-acct: park: --cancel-ci is for a park that is not a pr park (a pr park waits on its runs)"));
        assert!(errs.contains("--why pr needs --pr <owner>/<repo>#<N>"));
        assert!(errs.contains("--pr goes with --why pr"));
    }

    #[test]
    fn a_pr_park_needs_the_pr_open_in_the_store() {
        let open = r#"[{"number":3,"repo":"Acme/W"},{"number":4,"repo":"acme/other"}]"#;
        let f = Fake::default();
        f.prs.borrow_mut().push((0, open.into()));
        assert_eq!(pr_park_ok(&f, "park", "pr", "acme/w#3", false), Ok(()));
        f.prs.borrow_mut().push((0, open.into()));
        assert_eq!(pr_park_ok(&f, "park", "pr", "acme/w#4", false), Err(1));
        assert!(f.errs.borrow()[0].contains("acme/w#4 is not open in the PR store"));
        f.prs.borrow_mut().push((1, String::new()));
        assert_eq!(pr_park_ok(&f, "park", "pr", "acme/w#3", false), Err(1));
        assert!(f.errs.borrow()[1].contains("cannot tell whether acme/w#3 is open: the PR store has no answer for acme/w (schedules-sync prs)"));
    }

    #[test]
    fn a_repo_the_store_lists_under_a_host_is_found_through_prs_all() {
        let f = Fake::default();
        f.prs.borrow_mut().push((3, String::new()));
        f.prs
            .borrow_mut()
            .push((1, r#"[{"number":9,"repo":"forge/acme/w"}]"#.into()));
        assert_eq!(pr_park_ok(&f, "park", "pr", "acme/w#9", false), Ok(()));
        assert_eq!(
            f.calls.borrow().as_slice(),
            ["prs acme/w --state open", "prs all --state open"]
        );
    }
}
