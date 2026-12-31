//! The writes of one pass: the tag fetch, a roll, a tag's note and a backfill, each logged, paged
//! and counted on its [`Pass`].

use super::{lines, Pass};
use crate::release_state::{facts::quiet, scope, tags};
use agent_core::forge::remote::{self, Hosts};
use fleet_base::ere::Ere;
use fleet_base::json::Value;
use std::path::Path;
use std::process::{Command, Stdio};

/// How long one tag fetch may take.
const FETCH_TIMEOUT: &str = "60"; // mechanism: one hung remote must not hold the pass

impl Pass {
    /// A tag reaches this clone only by fetch, so one pushed from CI or another machine stays
    /// invisible to `git tag` until someone fetches here, and the pass would never roll for it.
    /// Tags only (no branches, no working tree), once per repo per pass. A failed fetch still
    /// compares against the local tags: that answer is stale, never wrong about what it has seen.
    /// From the remote the repo lands on (forge_remote, else origin) with the worker's Forgejo bot
    /// token when it holds one: on razer-laptop, the lease holder, home-config has no origin and
    /// tilecast asked for a username, 2 of 7 fetches failed every pass (ar-7456, 2026-12-03).
    pub(super) fn fetch_tags(&mut self, name: &str) {
        let repo = scope::repo_path(&self.reg, name);
        if !tags::has_git(&repo) || !self.fetched_repos.insert(repo.clone()) {
            return;
        }
        self.fetched += 1;
        let hosts = Hosts::from_env();
        let remote = match remote::forge_remote(&repo, &hosts, &remote::state_dir()) {
            Ok((r, _)) => r,
            Err(_) => "origin".to_string(),
        };
        let mut c = Command::new("timeout");
        c.args([
            FETCH_TIMEOUT,
            "git",
            "-C",
            &repo,
            "fetch",
            "-q",
            "--no-write-fetch-head",
        ])
        .args([remote.as_str(), "refs/tags/*:refs/tags/*"])
        .env("GIT_TERMINAL_PROMPT", "0")
        .envs(crate::git_creds::forgejo_env(
            &hosts.0.split_whitespace().collect::<Vec<_>>(),
        ));
        let (rc, out) = joined(&mut c);
        if rc == 0 {
            return;
        }
        // git's own first line is the cause; dropping it left 2026-11-19's all-9 failure unexplained (ar-3609).
        let err = match rc {
            124 => "timed out after 60s".to_string(),
            _ => out.split('\n').next().unwrap_or_default().to_string(),
        };
        let err = if err.is_empty() {
            format!("git exit {rc}")
        } else {
            err
        };
        self.fetch_failed += 1;
        self.log(&format!(
            "fetch failed for {repo} from {remote} ({err}): comparing against local tags"
        ));
    }

    /// One roll of the open version VER through notes-roll at LEVEL (`auto` lets notes derive it),
    /// expected to open NEXT; logged, paged and counted. A dry run only says what it would do.
    /// False when the roll failed.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn roll(
        &mut self,
        profile: &str,
        name: &str,
        level: &str,
        next: &str,
        why: &str,
        tag: &str,
        ver: &str,
    ) -> bool {
        let open = lines(&quiet("notes", &["--profile", profile, "ptask", name, "list"]).1)
            .iter()
            .filter(|l| !l.is_empty())
            .count();
        if self.dry {
            println!("would roll {profile}/{name}: {ver} -> {next} ({why}, carry {open})");
            return true;
        }
        let mut c = Command::new(&self.roll_bin);
        if !tag.is_empty() {
            c.args(["--tag", tag]);
        }
        let (rc, out) = joined(c.args([profile, name, level, "carry"]));
        if rc != 0 {
            self.failed += 1;
            self.log(&format!(
                "FAILED {name} {ver} -> {next}: {}",
                tail_line(&out)
            ));
            notify(&[
                "-p",
                "high",
                "-t",
                &format!("release failed: {name}"),
                &tail(&out, 5),
            ]);
            return false;
        }
        self.rolled(name, ver, next, why, open, &out);
        true
    }

    /// Logs and pages a roll that worked, with the numbers notes-roll printed.
    fn rolled(&mut self, name: &str, ver: &str, next: &str, why: &str, open: usize, out: &str) {
        self.rolled += 1;
        // The number notes cut and the one it opened: a cadence cut renumbers a version a feature
        // closed in as the minor above the last frozen one, and opens its patch.
        let re = Ere::new(r"^released [^:]*: (v[0-9.]*) -> (v[0-9.]*)");
        let hit = out.split('\n').find(|l| re.is_match(l)).unwrap_or_default();
        let (cut_as, opened) = (re.group(hit, 1), re.group(hit, 2));
        let cut = if cut_as.is_empty() { ver } else { &cut_as };
        let next = if opened.is_empty() { next } else { &opened };
        // The cut's score and the next window's commit, as `notes projects --release` printed them;
        // a project with no snapshot prints none.
        let win_re = Ere::new(r"^window v[0-9.]+: ");
        let win: Vec<&str> = out
            .split('\n')
            .filter(|l| win_re.is_match(l))
            .map(|l| &l[7..])
            .collect();
        let win = win.join("; ");
        let (log_win, page_win) = match win.as_str() {
            "" => (String::new(), String::new()),
            w => (format!("; window {w}"), format!(" Window {w}.")),
        };
        self.log(&format!(
            "rolled {name} {cut} -> {next} ({why}, carried {open}{log_win})"
        ));
        let stale_re = Ere::new(r"stale \(carried [0-9]*x\): .*");
        let stale: Vec<String> = out
            .split('\n')
            .filter_map(|l| {
                stale_re
                    .captures(l)?
                    .first()
                    .copied()
                    .flatten()
                    .map(|(a, b)| l[a..b].to_string())
            })
            .collect();
        let stale = match stale.join("\n") {
            s if s.is_empty() => s,
            s => format!(" Stale: {s}"),
        };
        let body = format!("{name} {cut} closed by {why}; {next} is current, {open} task(s) carried.{page_win}{stale}");
        notify(&["-t", &format!("version released: {name}"), &body]);
    }

    /// The note of a tag below the open version VER, with no planned rows. False when it failed.
    pub(super) fn record(&mut self, profile: &str, name: &str, tag: &str, ver: &str) -> bool {
        if self.dry {
            println!("would record {profile}/{name}: {tag}, no planned rows (sheet open at {ver})");
            return true;
        }
        let (rc, out) = joined(Command::new(&self.roll_bin).args(["--tag", tag, profile, name]));
        if rc == 0 {
            self.recorded += 1;
            self.log(&format!(
                "recorded {name} {tag}: no planned rows (sheet open at {ver})"
            ));
            return true;
        }
        self.failed += 1;
        self.log(&format!(
            "FAILED to record {name} {tag}: {}",
            tail_line(&out)
        ));
        notify(&[
            "-p",
            "high",
            "-t",
            &format!("release note failed: {name} {tag}"),
            &tail(&out, 5),
        ]);
        false
    }

    /// A sheet project whose open version holds more than one window of work gets one version per
    /// ISO week before this one. Its own repo seeds the baseline's commits; a repo it is only
    /// tracked in (marketing in dotfiles) is not its history. A backfill with nothing before this
    /// week writes nothing and logs nothing: those rows wait a week. A refusal (the sheet ahead, a
    /// target note already there) holds until a hand fixes it, so it is logged and failed every
    /// pass but paged once per error text, kept in INBOX/backfill-failed.<profile>.<name>.
    pub(super) fn backfill(&mut self, profile: &str, name: &str, rel: &Value, ver: &str) {
        let why = match rel.at("last_cut") {
            Value::Null => "never cut".to_string(),
            _ => format!(
                "due since {}",
                fleet_base::json::or_alt(rel.at("due_on"), "-")
            ),
        };
        let mut repo = scope::repo_path(&self.reg, name);
        if self.reg.repo_name(name) != name
            || repo.is_empty()
            || !std::path::Path::new(&repo).join(".git").exists()
        {
            repo.clear();
        }
        if self.dry {
            let at = if repo.is_empty() {
                String::new()
            } else {
                format!(" (--repo {repo})")
            };
            println!("backlog {profile}/{name}: {ver} {why} with closed rows: would backfill it by week{at}");
            return;
        }
        let mut c = Command::new("notes");
        c.args([
            "--profile",
            profile,
            "projects",
            "--backfill",
            name,
            "--weekly",
        ]);
        if !repo.is_empty() {
            c.args(["--repo", &repo]);
        }
        let (rc, out) = joined(&mut c);
        let seen = self.inbox.join(format!("backfill-failed.{profile}.{name}"));
        if rc == 0 {
            let _ = std::fs::remove_file(&seen);
            let head = format!("{name} backfilled ");
            let mut done = out.split('\n').filter(|l| {
                l.strip_prefix(&head)
                    .and_then(|r| r.split_once(" versions"))
                    .is_some_and(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            });
            if let Some(line) = done.next_back() {
                self.backfilled += 1;
                self.log(&format!("{line} ({why})"));
            }
            return;
        }
        self.backfill_failed(name, ver, &why, &out, &seen);
    }

    /// A refused backfill: logged and failed every pass, paged once per error text kept in SEEN.
    fn backfill_failed(&mut self, name: &str, ver: &str, why: &str, out: &str, seen: &Path) {
        self.failed += 1;
        self.log(&format!(
            "FAILED to backfill {name} {ver} ({why}): {}",
            tail_line(out)
        ));
        let last = tail(out, 5);
        let had = std::fs::read_to_string(seen).unwrap_or_default();
        if had.trim_end_matches('\n') != last {
            notify(&[
                "-p",
                "high",
                "-t",
                &format!("backfill failed: {name}"),
                &last,
            ]);
        }
        // lossy: a lost stamp only sends this backfill notice once more.
        let _ = std::fs::write(seen, format!("{last}\n"));
    }
}

/// `$(cmd 2>&1 </dev/null)`: the exit (bash's, 127 for one that would not start) and both streams
/// in the order written, the trailing newlines cut.
pub(super) fn joined(c: &mut Command) -> (i32, String) {
    let Ok((mut r, w)) = std::io::pipe() else {
        return (126, String::new());
    };
    let Ok(w2) = w.try_clone() else {
        return (126, String::new());
    };
    c.stdin(Stdio::null()).stdout(w).stderr(w2);
    let child = fleet_base::spawn(c);
    // The parent's copies of the write end go, or the read never ends.
    c.stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = match child {
        Ok(ch) => ch,
        Err(e) => {
            return (
                fleet_base::exec_rc(&e),
                format!("{}: {e}", c.get_program().to_string_lossy()),
            )
        }
    };
    let mut b = Vec::new();
    let _ = std::io::Read::read_to_end(&mut r, &mut b);
    let rc = child.wait().map(fleet_base::rc_of).unwrap_or(1);
    (
        rc,
        String::from_utf8_lossy(&b)
            .trim_end_matches('\n')
            .to_string(),
    )
}

/// `$(tail -N <<<"$out")`: OUT's last N lines.
fn tail(out: &str, n: usize) -> String {
    let all: Vec<&str> = out.split('\n').collect();
    all[all.len().saturating_sub(n)..].join("\n")
}

/// `$(tail -3 <<<"$out" | tr '\n' ' ')`: OUT's last three lines, each ended by a space.
pub(super) fn tail_line(out: &str) -> String {
    tail(out, 3).split('\n').map(|l| format!("{l} ")).collect()
}

/// `agent-notify ARGS`, its output this pass's own; a missing agent-notify pages nothing.
fn notify(args: &[&str]) {
    let _ = fleet_base::status(Command::new("agent-notify").args(args));
}
