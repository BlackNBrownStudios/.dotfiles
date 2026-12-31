//! The copy stock of each repo in copy-stock-repos (`<name> <url>` lines) against
//! copy-stock-baseline: `over` lines are the copy_stock_over KPI and `<repo>_fn_over_cap` lines the
//! fn_over_cap one, not drift a pass fixes. Beside it, each mirror's docs over a cap are listed in
//! DOCS_OVER: that list is drift, the over-cap area's (ar-12481 P9).
//!
//! It reads the tip of each remote's default branch, fetched into a shallow bare mirror per repo,
//! never a workstation checkout: those sat hundreds of commits behind (unity-core 374,
//! asset-library 232), and one that was deleted (ebay-lister) failed every night's scan (ar-7544). A
//! scan that cannot run (a failed fetch, an empty list, exit 2 such as a baseline not deployed yet,
//! 124 the timeout) is no reason to skip the pass: it leaves no stock.txt, and the error stays in
//! stock.err. (dup_pairs is counted live, not from dups.json.)
//!
//! A fleet worker's global helper (`store`) has no entry for Forgejo; home-config sets the one that
//! answers with its bot token only in the clones it makes, never in these mirrors (ar-10226:
//! ctl-hel1 "could not read Username"). So the scan asks the configured helpers once per Forgejo host
//! (the hosts `fleet-forge hosts` names): where they answer (the workstation's `store`) a fetch runs
//! as configured; where they do not, a fetch from that host resets them and answers from
//! forgejo-token alone (git-credential-forgejo), so `store` never saves a copy of the token in
//! ~/.git-credentials. A host that list does not name never gets the token.

use super::{bench, Night, TOOL};
use agent_core::forge::remote::Hosts;
use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Tonight's docs over a cap in every mirror, `<repo> <words> <words past the paragraph cap> <path>`,
/// longest first: the over-cap area's count and the doc its pass takes. Missing when no scan ran.
pub(super) const DOCS_OVER: &str = "docs-over.txt";
/// The ref each mirror holds its remote's tip under.
const STOCK_REF: &str = "refs/stock/tip";
/// mechanism: a hang guard on a helper that waits on an unlock; a stored answer takes under 1 s.
const FILL_HANG_S: &str = "60";
/// mechanism: a hang guard on one fetch (each takes 1-40 s, 2026-12-07), so the worst case is 180 s
/// a repo, 13 repos 39 min; no operator choice.
const FETCH_HANG_S: &str = "180";
/// mechanism: a hang guard on the whole shape-grow scan of the fetched mirrors; no operator choice.
const SCAN_HANG_S: &str = "900";

/// Scan the stock into `stock.txt`, every line of the scan in `stock.err`, and publish it to the
/// bench store unless this is a dry run.
pub(super) fn scan_and_publish(n: &Night) {
    let rc = match File::create(n.at("stock.err")) {
        Ok(err) => scan(n, &err),
        Err(_) => 2,
    };
    if rc > 1 {
        let _ = std::fs::remove_file(n.at("stock.txt"));
        let _ = std::fs::remove_file(n.at(DOCS_OVER));
    }
    if !n.dry && bench::publish_stock(n).is_err() {
        eprintln!("{TOOL}: could not publish the copy stock to the bench store");
    }
}

/// One repo list's scan: shape-grow's exit, or 2 when the scan could not run.
fn scan(n: &Night, err: &File) -> i32 {
    let home = PathBuf::from(fleet_base::var("HOME"));
    let repos = crate::env_set("COPY_STOCK_REPOS")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config/agentctl/copy-stock-repos"));
    let root = crate::env_set("COPY_STOCK_MIRRORS")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".cache/agentctl/copy-stock"));
    let Ok(text) = std::fs::read_to_string(&repos) else {
        return say(err, &format!("no {}", repos.display()));
    };
    let mut fetch = Fetch {
        n,
        err,
        hosts: None,
        asked: HashMap::new(),
    };
    let mut mirrors = Vec::new();
    for line in text.lines() {
        let mut words = line.split('#').next().unwrap_or("").split_whitespace();
        let Some(name) = words.next() else { continue };
        let Some(url) = words.next() else {
            return say(err, &format!("copy-stock-repos: {name} has no url"));
        };
        // The mirror's dir name is the repo's key prefix in the baseline (shape-grow repo_name: `-`
        // reads `_`).
        let m = root.join(format!("{name}.git"));
        if let Err(rc) = fetch.one(name, url, &m) {
            return rc;
        }
        mirrors.push((name.to_string(), m));
    }
    if mirrors.is_empty() {
        return say(err, &format!("{} names no repo", repos.display()));
    }
    let mut sg = Command::new("timeout");
    sg.arg(SCAN_HANG_S)
        .arg(n.here.join("shape-grow"))
        .args(["--stock", "--check", "--ref", STOCK_REF])
        .args(mirrors.iter().map(|(_, m)| m));
    let Ok(out) = File::create(n.at("stock.txt")) else {
        return 2;
    };
    let rc = run_into(&mut sg, err, Some(out));
    // A docs list that cannot be taken leaves no DOCS_OVER, so the night reads its count as unknown,
    // never 0; the copy stock it rode beside still stands.
    if rc <= 1 && over_docs(n, err, &mirrors).is_err() {
        let _ = std::fs::remove_file(n.at(DOCS_OVER));
    }
    rc
}

/// List each mirror's docs over a cap (`shape-grow --docs`; a repo with no doc caps lists none) into
/// DOCS_OVER, longest first across the repos: Err, with the reason in the scan's error file, when
/// any repo's list cannot be taken, so no count is read from half a list.
fn over_docs(n: &Night, err: &File, mirrors: &[(String, PathBuf)]) -> Result<(), i32> {
    let mut docs: Vec<(u64, String)> = Vec::new();
    for (name, m) in mirrors {
        let mut sg = Command::new("timeout");
        sg.arg(SCAN_HANG_S)
            .arg(n.here.join("shape-grow"))
            .args(["--docs", "--ref", STOCK_REF])
            .arg(m)
            .stdin(Stdio::null());
        if let Ok(e) = err.try_clone() {
            sg.stderr(e);
        }
        let (rc, out) = fleet_base::code_and_out(&mut sg);
        if rc != 0 {
            return Err(say(
                err,
                &format!("shape-grow --docs of {name} exited {rc}"),
            ));
        }
        for line in out.lines().filter(|l| !l.trim().is_empty()) {
            let words = line.split(' ').next().and_then(|w| w.parse().ok());
            let Some(words) = words else {
                return Err(say(
                    err,
                    &format!("shape-grow --docs of {name}: not a doc line: {line}"),
                ));
            };
            docs.push((words, format!("{name} {line}\n")));
        }
    }
    docs.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let text: String = docs.into_iter().map(|(_, l)| l).collect();
    std::fs::write(n.at(DOCS_OVER), text)
        .map_err(|e| say(err, &format!("cannot write {DOCS_OVER}: {e}")))
}

/// The fetches of one scan, which ask each Forgejo host's helpers once.
struct Fetch<'a> {
    n: &'a Night,
    err: &'a File,
    hosts: Option<Hosts>,
    /// host -> whether the configured helpers answer for it.
    asked: HashMap<String, bool>,
}

impl Fetch<'_> {
    /// Make the mirror `m` if it is missing, then fetch `url`'s tip into it.
    fn one(&mut self, name: &str, url: &str, m: &Path) -> Result<(), i32> {
        if !m.is_dir() {
            let mut init = agent_core::forge::remote::git_cmd("", &["init", "-q", "--bare"]);
            init.arg(m);
            if run_into(&mut init, self.err, None) != 0 {
                return Err(2);
            }
        }
        let auth = self.auth(url);
        let mut git = Command::new("timeout");
        git.arg(FETCH_HANG_S).arg("git").args(&auth);
        if let (false, Some(hosts)) = (auth.is_empty(), &self.hosts) {
            // The helper reads the list this scan resolved, the conf's included, so it needs no fleet-forge.
            git.env("SO_FORGEJO_HOSTS", &hosts.0);
        }
        git.arg("-C")
            .arg(m)
            .args(["fetch", "-q", "--depth", "1", "--no-tags"]);
        git.arg(url).arg(format!("+HEAD:{STOCK_REF}"));
        git.env("GIT_TERMINAL_PROMPT", "0");
        if run_into(&mut git, self.err, None) != 0 {
            return Err(say(
                self.err,
                &format!("copy-stock: fetch of {name} ({url}) failed"),
            ));
        }
        Ok(())
    }

    /// The `-c` options a fetch of `url` takes: none, unless it is from a listed Forgejo host whose
    /// configured helpers do not answer.
    fn auth(&mut self, url: &str) -> Vec<String> {
        let rest = url.strip_prefix("https://").unwrap_or(url);
        let host = rest.split('/').next().unwrap_or("");
        if format!("https://{host}") == url {
            return Vec::new();
        }
        if !self.hosts.get_or_insert_with(Hosts::from_env).listed(host) {
            return Vec::new();
        }
        let answers = *self
            .asked
            .entry(host.to_string())
            .or_insert_with(|| fills(host));
        if answers {
            return Vec::new();
        }
        let key = format!("credential.https://{host}.helper");
        let helper = self.n.here.join("git-credential-forgejo");
        vec![
            "-c".into(),
            format!("{key}="),
            "-c".into(),
            format!("{key}={}", helper.display()),
        ]
    }
}

/// Whether the configured credential helpers answer for `host`.
fn fills(host: &str) -> bool {
    let mut c = Command::new("timeout");
    c.args([FILL_HANG_S, "git", "credential", "fill"])
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let Ok(mut child) = fleet_base::spawn(&mut c) else {
        return false;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = write!(stdin, "url=https://{host}\n\n");
    }
    child.wait().is_ok_and(|s| s.success())
}

/// Run `cmd` with its stderr, and its stdout unless `out` is given, into the scan's error file.
fn run_into(cmd: &mut Command, err: &File, out: Option<File>) -> i32 {
    let (Ok(e), Ok(o)) = (err.try_clone(), err.try_clone()) else {
        return 2;
    };
    let o: Stdio = out.map_or_else(|| o.into(), Into::into);
    cmd.stdin(Stdio::null()).stdout(o).stderr(e);
    fleet_base::status(cmd).map_or(127, crate::rc_of)
}

/// A line in the scan's error file; 2, the exit of a scan that could not run.
fn say(mut err: &File, line: &str) -> i32 {
    let _ = writeln!(err, "{line}");
    2
}
