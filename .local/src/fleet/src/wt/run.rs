//! What one `wt` run carries from verb to verb: built once where the run starts ([`Run::wt`],
//! [`Run::verb`]) and passed down, so no step leaves a value in the process's environment for a later
//! one to find.

use super::merged::Scan;
use std::collections::HashMap;
use std::process::Command;

#[derive(Clone, Default)]
pub struct Run {
    /// The tmux server wt's own calls go to: `--server`, else `WT_SERVER`, else the agent world once
    /// [`Run::use_world`] picked it. None is whichever server `$TMUX` points at.
    pub server: Option<String>,
    /// Inside a tmux client. `--server` makes it false: that session is not the caller's.
    pub in_tmux: bool,
    /// The command `wt new` opens a session for: `--claude`, else `WT_NEW_CMD`; empty is a plain shell.
    pub new_cmd: String,
    /// The pid this run holds its locks and slot claims as.
    pub pid: String,
    /// This run's one read of the PR store, for a scan over many trees ([`Scan::read`]). Not read: each
    /// tree reads the store for itself.
    pub scan: Scan,
    /// Each main checkout fetched this run, and whether its `fetch --prune` worked.
    pub fetched: HashMap<String, bool>,
}

impl Run {
    /// A run of the `wt` binary: its locks are its own.
    pub fn wt() -> Run {
        Run::of(std::process::id())
    }

    /// An `agent-core wt <verb>` call: its locks are its caller's, since the verb exits at once.
    pub fn verb() -> Run {
        Run::of(std::os::unix::process::parent_id())
    }

    fn of(pid: u32) -> Run {
        Run {
            server: fleet_base::env_set("WT_SERVER"),
            in_tmux: fleet_base::env_set("TMUX").is_some(),
            new_cmd: fleet_base::var("WT_NEW_CMD"),
            pid: pid.to_string(),
            ..Run::default()
        }
    }

    /// Put this run's calls on the server `session` belongs on ([`super::pane::agent_world`]).
    pub fn use_world(&mut self, session: &str) {
        if let Some(world) = super::pane::agent_world(self, session) {
            self.server = Some(world);
        }
    }

    /// `main` was fetched with --prune this run, so a branch it still shows on a remote is there.
    pub fn pruned(&self, main: &str) -> bool {
        self.fetched.get(main) == Some(&true)
    }

    /// Take `$TMUX` from `c` when this run is in no client: it names the caller's server, not the run's.
    pub fn leave_client(&self, c: &mut Command) {
        if !self.in_tmux {
            c.env_remove("TMUX");
        }
    }

    /// Hand `c`, a `wt` this run starts or a git whose hooks may start one, the server its calls go to,
    /// as [`Run::of`] reads it.
    pub fn hand_to<'c>(&self, c: &'c mut Command) -> &'c mut Command {
        if let Some(s) = &self.server {
            c.env("WT_SERVER", s);
        }
        self.leave_client(c);
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::calls::Script;

    /// The value `c` sets for `k`, `Some(None)` when it removes it.
    fn env_of(c: &Command, k: &str) -> Option<Option<String>> {
        c.get_envs()
            .find(|(name, _)| *name == k)
            .map(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
    }

    #[test]
    fn a_run_reads_what_its_caller_set_once() {
        let s = Script::new();
        s.env("WT_SERVER", "lab")
            .env("TMUX", "/tmp/hub,1,2")
            .env("WT_NEW_CMD", "true");
        let run = Run::wt();
        assert_eq!(run.server.as_deref(), Some("lab"));
        assert!(run.in_tmux);
        assert_eq!(run.new_cmd, "true");
        assert_eq!(run.pid, std::process::id().to_string());
        assert_ne!(Run::verb().pid, run.pid, "a verb's locks are its caller's");
        s.env("WT_SERVER", "").env("TMUX", "");
        let run = Run::wt();
        assert_eq!(run.server, None);
        assert!(!run.in_tmux);
    }

    #[test]
    fn a_named_server_is_kept_over_the_agent_world() {
        let mut run = Run {
            server: Some("named".into()),
            ..Run::default()
        };
        run.use_world("");
        assert_eq!(run.server.as_deref(), Some("named"));
    }

    #[test]
    fn a_child_wt_gets_the_runs_server_and_no_client_it_is_not_in() {
        let mut run = Run {
            server: Some("lab".into()),
            ..Run::default()
        };
        let mut c = Command::new("wt");
        run.hand_to(&mut c);
        assert_eq!(env_of(&c, "WT_SERVER"), Some(Some("lab".into())));
        assert_eq!(env_of(&c, "TMUX"), Some(None));
        (run.server, run.in_tmux) = (None, true);
        let mut c = Command::new("wt");
        run.hand_to(&mut c);
        assert_eq!(c.get_envs().count(), 0);
    }

    #[test]
    fn only_a_fetch_that_worked_counts_as_pruned() {
        let run = Run {
            fetched: HashMap::from([("/r/a".into(), true), ("/r/b".into(), false)]),
            ..Run::default()
        };
        assert!(run.pruned("/r/a"));
        assert!(!run.pruned("/r/b"));
        assert!(!run.pruned("/r/c"));
    }
}
