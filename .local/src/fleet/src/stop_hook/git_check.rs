//! The git check: a branch with commits not on its remote fails the Stop, unless the session runs a
//! queue item, which pushes them for it (and records the branch on the item), or a background run of
//! the session is still going, which only warns: the next Stop checks again.
//!
//! A session whose item was given up for lost (re-queued after no answer, a reboot or an OOM kill)
//! fails before it pushes: a second run owns the item now.

use super::Stop;
use agent_core::forge::remote::git_via;
use fleet_base::json;
use std::process::{Command, Stdio};

/// How long a push may run before the Stop gives up on it.
const PUSH_SECS: &str = "900"; // measured: p99 698s over 1431 Stop check runs, 2026-12-08..22 (ar-11360)
/// How long the store pull before the lost check may take.
const SYNC_SECS: &str = "30"; // limit(fact): the bash check's budget, unmeasured; a pull of a few small files

/// What the check found.
struct Check<'a> {
    stop: &'a mut Stop,
    lines: Vec<String>,
    failed: bool,
}

/// Run the check; false when it failed. Its lines go to the log, and on a failure to stderr too.
pub(super) fn run(stop: &mut Stop) -> bool {
    let mut c = Check {
        stop,
        lines: Vec::new(),
        failed: false,
    };
    c.check();
    let failed = c.failed;
    let lines = std::mem::take(&mut c.lines);
    // gate: hook-stop-git-workflow
    if failed {
        c.stop.emit("[FAIL] git-workflow (exit 2)");
    }
    for l in lines {
        match failed {
            true => c.stop.emit(&l),
            false => c.stop.note(&l),
        }
    }
    !failed
}

fn git(args: &[&str]) -> Option<String> {
    git_via(fleet_base::output, "", args).ok()
}

impl Check<'_> {
    fn check(&mut self) {
        let Some(branch) = git(&["branch", "--show-current"]).filter(|b| !b.is_empty()) else {
            return;
        };
        use agent_core::merge_proof::{env_branch, env_remote, merge_proof_branch};
        let main =
            merge_proof_branch(".", &env_remote(), &env_branch()).unwrap_or_else(|| "main".into());
        if ["main", "master", main.as_str()].contains(&branch.as_str()) || self.lost(false) {
            return;
        }
        let upstream = git(&["rev-parse", "--abbrev-ref", "@{upstream}"]).unwrap_or_default();
        let (base, tail) = match upstream.is_empty() {
            true => (main.as_str(), " with no remote tracking branch"),
            false => (upstream.as_str(), ""),
        };
        let ahead: u64 = git(&["rev-list", &format!("{base}..HEAD"), "--count"])
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
        if ahead == 0 {
            return;
        }
        let what = format!("Branch '{branch}' has {ahead} unpushed commit(s){tail}");
        if self.stop.item.is_empty() || self.stop.inflight() {
            return self.unpushed(&what);
        }
        match upstream.split_once('/') {
            Some((remote, b)) if b == branch => self.push(remote, &branch, &what, false),
            _ if git(&["remote", "get-url", "origin"]).is_some() => {
                self.push("origin", &branch, &what, true)
            }
            _ => self.unpushed(&what),
        }
    }

    /// Commits that stay unpushed: a failure, or a warning while a background run goes on.
    fn unpushed(&mut self, what: &str) {
        match self.stop.inflight() {
            true => self.lines.push(format!(
                "{what}; a background run of this session is still going, so the next Stop checks again"
            )),
            false => self.fail(format!("FAILED: {what}")),
        }
    }

    // gate: hook-stop-git-workflow
    fn fail(&mut self, line: String) {
        self.lines.push(line);
        self.failed = true;
    }

    /// The item as the queue reads it, Null when it cannot.
    fn item(&self) -> json::Value {
        let mut c = Command::new("agent-queue");
        c.args(["show", &self.stop.item, "--json"]);
        fleet_base::output(c.stdin(Stdio::null()))
            .ok()
            .and_then(|o| json::parse(&String::from_utf8_lossy(&o.stdout)))
            .unwrap_or(json::Value::Null)
    }

    /// Whether the item was given up for lost under this session (a failure); `sync` pulls the
    /// stores first, as a push is about to publish.
    fn lost(&mut self, sync: bool) -> bool {
        if self.stop.item.is_empty() || self.stop.sid.is_empty() {
            return false;
        }
        if sync {
            let mut c = Command::new("timeout");
            c.args([SYNC_SECS, "store-sync", "--now"]);
            let _ = fleet_base::output(c.stdin(Stdio::null()));
        }
        let lost = self.item().str_at("lost").to_string();
        if !lost.split_whitespace().any(|w| w == self.stop.sid) {
            return false;
        }
        let host = lost.split(' ').next().unwrap_or_default();
        self.fail(format!(
            "FAILED: queue item {} was re-queued: this session's run on {host} was given up for lost (no answer, a reboot or an OOM kill): do not push, open a PR or land; wind down without auto",
            self.stop.item
        ));
        true
    }

    /// Push HEAD to `remote/branch` with no prompt and no hang, then record it on the item.
    fn push(&mut self, remote: &str, branch: &str, what: &str, track: bool) {
        if self.lost(true) {
            return;
        }
        let rc = fleet_base::output(&mut self.push_cmd(remote, branch, track))
            .map_or(127, |o| fleet_base::rc_of(o.status));
        if rc != 0 {
            let cut = match rc {
                124 => format!(
                    ", cut by the Stop check time limit after {PUSH_SECS}s: push it by hand"
                ),
                _ => String::new(),
            };
            return self.unpushed(&format!(
                "{what}, and pushing it to {remote}/{branch} failed (git push exit {rc}{cut})"
            ));
        }
        let item = self.stop.item.clone();
        self.lines.push(format!(
            "Pushed {what} to {remote}/{branch} for queue item {item}"
        ));
        if remote == "origin" && !self.lost(false) {
            self.record(branch);
        }
    }

    /// The push: no prompt, no hang, its output to the log file.
    fn push_cmd(&self, remote: &str, branch: &str, track: bool) -> Command {
        let ssh = fleet_base::env_set("GIT_SSH_COMMAND")
            .or_else(|| git(&["config", "core.sshCommand"]))
            .unwrap_or_else(|| fleet_base::quoted(&fleet_base::var_or("GIT_SSH", "ssh")));
        let mut c = Command::new("timeout");
        c.args([
            PUSH_SECS,
            "git",
            "-c",
            "http.lowSpeedLimit=1",
            "-c",
            "http.lowSpeedTime=60",
            "push",
            "-q",
        ]);
        if track {
            c.arg("-u");
        }
        c.args([remote, &format!("HEAD:refs/heads/{branch}")])
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ASKPASS", "false")
            .env(
                "GIT_SSH_COMMAND",
                format!("{ssh} -o BatchMode=yes -o ConnectTimeout=60 -o ServerAliveInterval=20 -o ServerAliveCountMax=3"),
            )
            .stdin(Stdio::null());
        // Its output goes to the log file, never a pipe: a pre-push hook's daemon would hold a pipe open.
        if let Some(f) = self.stop.log.as_ref().and_then(|f| f.try_clone().ok()) {
            let err = f.try_clone().ok();
            c.stdout(f);
            if let Some(e) = err {
                c.stderr(e);
            }
        }
        c
    }

    /// Record the pushed head on the item as its branch (and salvage, when it has one).
    fn record(&mut self, branch: &str) {
        let item = self.stop.item.clone();
        let at = format!(
            "{branch}@{}",
            git(&["rev-parse", "HEAD"]).unwrap_or_default()
        );
        let shown = self.item();
        if shown.str_at("branch") == at {
            return;
        }
        let mut c = Command::new("agent-queue");
        c.args(["set", &item, &format!("branch={at}")]);
        if !shown.str_at("salvage").is_empty() {
            c.arg(format!("salvage={at}"));
        }
        if !fleet_base::output(c.stdin(Stdio::null())).is_ok_and(|o| o.status.success()) {
            self.lines
                .push(format!("Could not record branch {at} on queue item {item}"));
        }
    }
}

#[cfg(test)]
#[path = "git_check_tests.rs"]
mod tests;
