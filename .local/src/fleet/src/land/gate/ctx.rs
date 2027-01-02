//! The landing a gate runs for, and what every step runs its programs with.

use std::io::Write;
use std::process::{Command, Stdio};

use super::Stop;
use crate::dispatch::adopt::row_key;
pub(crate) use crate::dispatch::key_text as text;
use crate::kept::Ran;
use crate::land::plumb::lastline;
use crate::land::pr::Pr;
pub(crate) use crate::queue::hold::has_word;
use crate::queue::itemevent::chain_event;
use crate::rc_of;
use fleet_base::json::{self, Value};

/// The land steps whose failure is no landing that stopped: a wrong checkout, an unfinished body and
/// a refused --outage gate never began one, nor did a protected file waiting on the human's yes.
const NOT_BEGUN: [&str; 6] = ["repo", "match", "head", "review", "outage", "protected"];

#[derive(Default)]
pub struct Ctx {
    pub pr: String,
    pub pr_ref: String,
    /// `--repo`, empty when the checkout names it.
    pub repo: String,
    /// The PR's Forgejo repo, `HOST/OWNER/REPO`, empty on GitHub.
    pub fj: String,
    pub item: String,
    pub project: String,
    pub base: String,
    pub remote: String,
    /// The head that would merge.
    pub head: String,
    pub head_ref: String,
    pub verdict: String,
    pub vnote: String,
    /// `--body-only`: the fail is on the PR body's text alone.
    pub body_only: bool,
    pub plan: String,
    pub phase: String,
    /// The pointer stub `--plan` named, when it named one.
    pub stub: String,
    pub done_as: String,
    pub method: String,
    pub tier: String,
    /// The PR comes from a fork.
    pub cross: bool,
    pub partial: bool,
    pub dry: bool,
    pub outage: bool,
    /// The run only waits for the PR's checks: no landing, so its stop is no failed one.
    pub checks_only: bool,
    /// The checkout is agent-land's own clone, or a worktree it cut.
    pub clone: bool,
    /// The item was not named by `--item`.
    pub implied: bool,
    /// The PR is merged; its merge commit is read.
    pub landed: bool,
    pub merged: bool,
    pub land_bin: String,
    pub hold_bin: String,
    pub plan_store: String,
    pub pub_dir: String,
    pub priv_dir: String,
    /// The two checkouts stowed into $HOME.
    pub stowed: [String; 2],
    /// The status a second agent's verdict is posted as.
    pub review: String,
    /// How often agent-queue is tried while its lock is busy: `Knobs::queue_tries`.
    pub tries: u32,
    /// The run's scratch directory, removed when the landing ends.
    pub scratch: String,
    pub token: String,
    pub it: Value,
    pub body: String,
}

impl Ctx {
    /// What agent-land knows before its first gate (`factory::GATE_FACTS`): the tier is unread until the first gate
    /// after the owning one. The second review adds the rest of the land rules' facts.
    pub fn gate_facts(&self) -> agent_core::factory::Facts {
        use agent_core::factory::{Facts, Forge};
        Facts {
            project: Some(self.project.clone()).filter(|p| !p.is_empty()),
            tier: self.tier.parse().ok(),
            forge: Some(if self.fj.is_empty() {
                Forge::Github
            } else {
                Forge::Forgejo
            }),
            unproven: Some(ran_unproven(&self.of("trainee"), &self.of("agent"))),
            ..Facts::default()
        }
    }

    /// `<remote>/<base>`, the base's tracking ref.
    pub fn onto(&self) -> String {
        format!("{}/{}", self.remote, self.base)
    }

    /// The PR's `OWNER/REPO`, None when pr_ref is a bare number.
    pub fn nwo(&self) -> Option<&str> {
        self.pr_ref
            .rsplit_once('#')
            .map(|(r, _)| r)
            .filter(|r| r.contains('/'))
            .map(|r| {
                r.split_once('/')
                    .filter(|(_, bare)| bare.contains('/'))
                    .map_or(r, |(_, bare)| bare)
            })
    }

    /// `pr_ref` without the forge host an adopted Forgejo PR's ref carries (`<host>/<owner>/<repo>#<n>`, ar-12883):
    /// the `<owner>/<repo>#<n>` the open-PR search rows and their owner read.
    pub fn bare_ref(&self) -> String {
        match (self.nwo(), self.pr_ref.rsplit_once('#')) {
            (Some(r), Some((_, n))) => format!("{r}#{n}"),
            _ => self.pr_ref.clone(),
        }
    }

    /// A key of the item's record, "" when unset.
    pub fn of(&self, key: &str) -> String {
        text(&self.it, key)
    }

    pub fn as_pr(&self) -> Pr {
        Pr {
            n: self.pr.clone(),
            repo: self.repo.clone(),
            fj: self.fj.clone(),
            pr_ref: self.pr_ref.clone(),
        }
    }

    /// `agent-queue <args>`, again while the queue's lock is busy. AQ_PR_PROVEN: own_item proved the PR is
    /// the item's before any pr= this writes (agent-queue set's PR claim, src/queue/setlink.rs pr_claim).
    pub fn aq(&self, args: &[&str]) -> Ran {
        self.aq_with(args, &[])
    }

    pub fn aq_with(&self, args: &[&str], env: &[(&'static str, &str)]) -> Ran {
        let mut n = 1;
        loop {
            let call = env.iter().fold(
                crate::queue::TOOL.call(args).env("AQ_PR_PROVEN", "1"),
                |c, (k, v)| c.env(k, v),
            );
            let r = call.run();
            fleet_base::signals::stop_if_caught();
            if r.rc != fleet_base::EX_TEMPFAIL || n >= self.tries {
                return r;
            }
            n += 1;
        }
    }

    /// `agent-queue <args>` for its effect: Err with the line saying why not.
    pub fn aq_do(&self, args: &[&str]) -> Result<(), String> {
        let r = self.aq(args);
        if r.rc == 0 {
            Ok(())
        } else {
            Err(last(&r))
        }
    }

    /// SLUG's record, None when it cannot be read.
    pub fn show(&self, slug: &str) -> Option<Value> {
        let r = self.aq(&["show", slug, "--json"]);
        (r.rc == 0).then(|| json::parse(r.out.trim())).flatten()
    }

    /// Another open item that works or takes ROW: "" for none, None when the queue cannot be read.
    pub fn row_worker(&self, row: &str) -> Option<String> {
        let mut args = vec!["owner-check"];
        if !self.item.is_empty() {
            args.extend(["--self", &self.item]);
        }
        args.extend(["--row", row]);
        let r = self.aq(&args);
        match r.rc {
            0 => Some(String::new()),
            3 => Some(fleet_base::field(r.out.trim_end(), 1).to_string()),
            _ => None,
        }
    }

    /// The PR's changed paths, one a line, a rename's old path too; Err says why they cannot be read.
    /// GitHub's reads a diff too big for GitHub from this checkout (agent-core forge gh-files).
    pub fn files(&self) -> Result<String, String> {
        if !self.fj.is_empty() {
            return self.fj_files();
        }
        let repo = self.nwo().unwrap_or(&self.pr_ref);
        self.forge_pr(&["gh-files", repo, &self.pr, ".", &self.remote])
    }

    /// `files`, kept in the run's scratch: the validate gate's, on the head that merges.
    pub fn files_read(&self) -> Result<String, String> {
        let paths = self.files()?;
        if !self.scratch.is_empty() {
            // lossy: a list that is not kept is read again (files_kept).
            let _ = std::fs::write(self.kept(), &paths);
        }
        Ok(paths)
    }

    /// The list `files_read` kept, else a read: the steps after the merge ask the forge for nothing.
    pub fn files_kept(&self) -> Result<String, String> {
        match std::fs::read_to_string(self.kept()) {
            Ok(paths) if !self.scratch.is_empty() => Ok(paths),
            _ => self.files_read(),
        }
    }

    fn kept(&self) -> String {
        format!("{}/pr-files", self.scratch)
    }

    /// Where an `agent-core forge` call of this landing runs: over the project map, from `/` with the PR's repo in
    /// GH_REPO once the worktree is reaped (land::pr::reaped).
    pub fn forge_sys(&self) -> crate::forge_pr::Sys {
        let mut sys = crate::forge_pr::Sys::over(crate::map_path());
        crate::land::pr::reaped_sys(&mut sys, &self.as_pr());
        sys
    }

    /// `agent-core forge <args>`, in process, its stdout less the trailing newline as a program's read
    /// gave it: a `dir` answer is a path, and a view's sha or state is matched whole (a merge commit
    /// read with its newline was no sha, so every earlier PR of a --partial item refused).
    pub fn forge(&self, args: &[&str]) -> crate::ask::sys::Ran {
        let r = crate::forge_pr::call(args, &self.forge_sys());
        crate::ask::sys::Ran {
            out: r.out.trim_end_matches('\n').to_string(),
            ..r
        }
    }

    /// [`Ctx::forge`]'s stdout, or why not, which the verbs print on stdout or stderr.
    pub fn forge_pr(&self, args: &[&str]) -> Result<String, String> {
        match self.forge(args) {
            r if r.code == 0 => Ok(r.out),
            r => Err(lastline(if r.out.is_empty() { &r.err } else { &r.out }).to_string()),
        }
    }

    /// `git fetch <args>` in DIR, in its turn on the repo's fetch lock.
    pub fn fetch(&self, dir: &str, args: &[&str]) -> Result<(), String> {
        let mut all = vec!["fetch", dir, "0"];
        all.extend(args);
        self.forge_pr(&all).map(|_| ())
    }

    /// Whether another session owns the item: its `session:` names another tmux session, or it has none and
    /// `sessions:` lists only other Claude sessions, so a landing does not claim it and tie this session to it: a --partial one while
    /// the item still runs (ar-3368), a final one by a coordinator that is not its worker (ar-8585). `session:` is
    /// `<server>:<session>`; one this landing cannot name (no tmux) is not known to be another's.
    pub fn other_session(&self) -> bool {
        let sid = fleet_base::var("CLAUDE_CODE_SESSION_ID");
        if sid.is_empty() || self.implied || self.item == fleet_base::var("AGENT_QUEUE_ITEM") {
            return false;
        }
        let ids = self.of("sessions");
        if has_word(&ids, &sid) {
            return false;
        }
        let session = self.of("session");
        if session.is_empty() {
            return !ids.is_empty();
        }
        let tmux = fleet_base::var("TMUX");
        if tmux.is_empty() {
            return false;
        }
        let args = ["display-message", "-p", "#{session_name}"];
        let (rc, name) =
            fleet_base::code_and_out(Command::new("tmux").args(args).stderr(Stdio::null()));
        let name = name.trim_end_matches('\n');
        let sock = tmux.split(',').next().unwrap_or("");
        let server = sock.rsplit('/').next().unwrap_or("");
        rc == 0 && !name.is_empty() && session != format!("{server}:{name}")
    }

    /// The item's own session, and no dry run, so it may move the item.
    pub fn own_run(&self) -> bool {
        !self.item.is_empty() && !self.dry && fleet_base::var("AGENT_QUEUE_ITEM") == self.item
    }

    /// The repo a re-run's checkout is of: `--repo`, else the Forgejo PR's `OWNER/REPO`.
    pub fn repo_named(&self) -> &str {
        let path = self.fj.split_once('/').map_or("", |(_, r)| r);
        if self.repo.is_empty() {
            path
        } else {
            &self.repo
        }
    }

    /// What a refusal of a merged PR adds: only the record is left, and how to finish it. `--repo` only
    /// redirects gh, so a Forgejo PR is re-run from a checkout of its repo.
    fn next(&self) -> String {
        if !self.landed {
            return String::new();
        }
        let mut again = format!("re-run agent-land {}", self.pr);
        if self.fj.is_empty() {
            again += &opt(" --repo ", &self.repo);
        } else {
            again = format!("from a checkout of {}, {again}", self.repo_named());
        }
        again += &opt(" --item ", &self.item);
        format!(
            "; #{} is merged and only its record is left: {again} to finish it",
            self.pr
        )
    }

    /// Whether a stop at STEP goes on the record.
    fn recorded(&self, step: &str) -> bool {
        !self.dry && !self.checks_only && !NOT_BEGUN.contains(&step)
    }

    /// The landing that stopped at STEP, on the record the pipeline line's done node reads.
    pub fn land_failed(&self, step: &str, cause: &str) {
        if !self.recorded(step) {
            return;
        }
        let number = format!("#{}", self.pr);
        let what = if self.pr_ref.is_empty() {
            &number
        } else {
            &self.pr_ref
        };
        let why = format!(
            "{}{step}: {cause}",
            if self.merged { "merged, but " } else { "" }
        );
        let row = row_key(&self.it);
        let mut flags = vec![("--item", self.item.as_str())];
        if !row.is_empty() {
            flags.push(("--id", &row));
        }
        flags.extend([("--pr", self.pr_ref.as_str()), ("--why", &why)]);
        chain_event("land", "land-failed", &self.project, what, &flags);
    }

    /// Print STOP, record a failed step, and give the exit.
    pub fn stopped(&self, stop: Stop) -> i32 {
        match stop {
            Stop::Exit(rc) => rc,
            Stop::Die(why) => {
                eprintln!("agent-land: {why}");
                2 // mechanism: a landing's usage and refusal exit
            }
            Stop::Fail(step, cause) => {
                let cause = format!("{cause}{}", self.next());
                eprintln!("agent-land: {step} failed: {cause}");
                self.land_failed(step, &cause);
                1 // mechanism: a landing's failed-step exit
            }
        }
    }
}

/// `${value:+<lead><value>}`.
pub fn opt(lead: &str, value: &str) -> String {
    if value.is_empty() {
        String::new()
    } else {
        format!("{lead}{value}")
    }
}

/// A call's stdout without its trailing newlines, or the last line saying why not.
pub fn told(r: Ran) -> Result<String, String> {
    if r.rc == 0 {
        Ok(r.out.trim_end_matches('\n').to_string())
    } else {
        Err(last(&r))
    }
}

/// The last line a call left, stdout then stderr: `lastline "$(cmd 2>&1)"`.
pub fn last(r: &Ran) -> String {
    lastline(format!("{}{}", r.out, r.err).trim_end_matches('\n')).to_string()
}

/// The first eight characters of a sha.
pub fn cut(sha: &str) -> &str {
    fleet_base::json::head(sha, 8)
}

/// CMD's exit code (128 + the signal that killed it, which is no program's own "no", and 127 when it could not start), stdout and stderr, less the trailing newlines.
pub fn run(cmd: &mut Command) -> (i32, String, String) {
    let got = fleet_base::output(cmd);
    answer(cmd, got)
}

fn answer(cmd: &Command, got: std::io::Result<std::process::Output>) -> (i32, String, String) {
    let cut = |b: &[u8]| {
        String::from_utf8_lossy(b)
            .trim_end_matches('\n')
            .to_string()
    };
    match got {
        Ok(o) => (rc_of(o.status), cut(&o.stdout), cut(&o.stderr)),
        Err(e) => (
            127,
            String::new(),
            format!("{}: {e}", cmd.get_program().to_string_lossy()),
        ),
    }
}

/// CMD fed TEXT on stdin: as [`run`]. A program that answers before it reads all of TEXT closes the pipe, and its
/// exit is the answer.
pub fn piped(cmd: &mut Command, text: &str) -> (i32, String, String) {
    #[cfg(test)]
    if let Some(o) = fleet_base::test_util::calls::ran(cmd) {
        return answer(cmd, Ok(o));
    }
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let got = fleet_base::spawn(cmd).and_then(|mut child| {
        if let Some(mut w) = child.stdin.take() {
            let _ = w.write_all(text.as_bytes());
        }
        child.wait_with_output()
    });
    answer(cmd, got)
}

/// CMD's stdout, or why it failed (`exit_why`).
pub fn out_or_why(cmd: &mut Command) -> Result<String, String> {
    match run(cmd.stdin(Stdio::null())) {
        (0, out, _) => Ok(out),
        (rc, out, err) => Err(exit_why(rc, &out, &err)),
    }
}

/// Why a call that exited RC failed: the last line of its stderr, else of its stdout, else its exit, never empty.
/// `timeout` exits 124 and prints nothing, so a download it cut refused #7676 with no reason (ar-13171).
pub fn exit_why(rc: i32, out: &str, err: &str) -> String {
    let said = lastline(if err.is_empty() { out } else { err });
    match rc {
        _ if !said.trim().is_empty() => said.to_string(),
        124 => "it timed out (exit 124) and printed nothing".into(),
        _ => format!("it exited {rc} and printed nothing"),
    }
}

/// `git <args>`: its stdout, or the last line of its error.
pub fn git(args: &[&str]) -> Result<String, String> {
    agent_core::forge::remote::git_via(fleet_base::output, "", args)
        .map_err(|e| lastline(&e).to_string())
}

/// How many conflicting paths a record names before it counts the rest.
const SHOWN_PATHS: usize = 10; // mechanism: keeps a mass conflict's record one readable line

/// ` in a, b` naming the conflicting PATHS on a land-failed record, so conflicts can be counted by file (ar-12396);
/// past SHOWN_PATHS, ` and N more`. Empty when git named none.
pub fn paths_in(paths: &[String]) -> String {
    if paths.is_empty() {
        return String::new();
    }
    let shown = paths[..paths.len().min(SHOWN_PATHS)].join(", ");
    match paths.len().saturating_sub(SHOWN_PATHS) {
        0 => format!(" in {shown}"),
        more => format!(" in {shown} and {more} more"),
    }
}

/// The paths a `merge-tree --write-tree` answer lists as conflicted, each once: its first section after the tree id,
/// one `<mode> <oid> <stage>\t<path>` line per conflicting stage, ended by a blank line.
pub fn conflicted_paths(out: &str) -> Vec<String> {
    let mut paths: Vec<String> = Vec::new();
    for line in out.lines().skip(1).take_while(|l| !l.is_empty()) {
        if let Some((_, path)) = line.split_once('\t') {
            if !paths.iter().any(|p| p == path) {
                paths.push(path.to_string());
            }
        }
    }
    paths
}

/// `git merge-tree --write-tree HEAD ONTO` in DIR (HEAD the head given), as [`run`] answers it: 0 clean, 1 a conflict (or a ref git cannot read), else a failure.
/// Never `--quiet`: git 2.56.1 exits 0 with it on a real content conflict (ar-11547).
pub fn trial_merge(dir: &str, head: &str, onto: &str) -> (i32, String, String) {
    run(&mut agent_core::forge::remote::git_cmd(
        dir,
        &["merge-tree", "--write-tree", head, onto],
    ))
}

/// The Nth word of LINE, from 0, "" past its end.
pub fn word(line: &str, n: usize) -> &str {
    line.split_whitespace().nth(n).unwrap_or("")
}

/// `git <args>` for a gate that refuses when it fails, with the command it ran.
pub fn git_for(step: &'static str, args: &[&str]) -> super::Gate<String> {
    // gate: none
    git(args).or_else(|e| super::fail(step, format!("git {}: {e}", args.join(" "))))
}

/// `git <args>` read only by its exit.
pub fn git_ok(args: &[&str]) -> bool {
    git(args).is_ok()
}

/// Whether the item's own run is its trainee's: `trainee:` names the pair (`<harness>:<model>`) and the item is still on
/// that harness. A reject or a send-back puts it on claude and keeps `trainee:` (row_why reads it), so claude's redo is
/// no unproven run.
fn ran_unproven(trainee: &str, agent: &str) -> bool {
    trainee
        .split_once(':')
        .is_some_and(|(harness, _)| !agent.is_empty() && harness == agent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;

    #[test]
    fn a_trial_merge_is_1_on_a_content_conflict_and_0_when_clean() {
        let s = Scratch::new("land-trial-merge");
        let d = s.0.to_string_lossy().to_string();
        let g = |args: &[&str]| agent_core::git_fixture::git(&d, args);
        g(&["init", "-q", "-b", "main"]);
        let commit = |text: &str, file: &str| {
            std::fs::write(format!("{d}/{file}"), text).unwrap();
            g(&["add", file]);
            g(&["commit", "-q", "-m", text]);
        };
        commit("base\n", "f");
        g(&["checkout", "-q", "-b", "side"]);
        commit("side\n", "f");
        g(&["checkout", "-q", "main"]);
        commit("main\n", "f");
        let (rc, out, _) = trial_merge(&d, "side", "main");
        assert_eq!((rc, conflicted_paths(&out)), (1, vec!["f".to_string()]));
        g(&["checkout", "-q", "-b", "other", "main~1"]);
        commit("other\n", "g");
        assert_eq!(trial_merge(&d, "other", "main").0, 0);
    }

    #[test]
    fn a_record_names_up_to_ten_paths_and_counts_the_rest() {
        let paths = |n: usize| (1..=n).map(|i| format!("p{i}")).collect::<Vec<_>>();
        assert_eq!(paths_in(&[]), "");
        assert_eq!(paths_in(&paths(2)), " in p1, p2");
        assert_eq!(
            paths_in(&paths(10)),
            format!(" in {}", paths(10).join(", "))
        );
        assert_eq!(
            paths_in(&paths(12)),
            format!(" in {} and 2 more", paths(10).join(", "))
        );
    }

    #[test]
    fn only_the_trainees_own_run_is_unproven() {
        assert!(ran_unproven("opencode:go/glm", "opencode"));
        // NEGATIVE CONTROL: claude's redo after a reject, no trainee, an unread agent
        assert!(!ran_unproven("opencode:go/glm", "claude"));
        assert!(!ran_unproven("", "opencode"));
        assert!(!ran_unproven("opencode:go/glm", ""));
    }

    #[test]
    fn a_killed_program_answers_no_exit_of_its_own() {
        let rc = |s: &str| run(Command::new("sh").args(["-c", s])).0;
        assert_eq!(rc("exit 1"), 1);
        assert_eq!(rc("kill -9 $$"), 137);
        assert_eq!(run(&mut Command::new("/no/such/program")).0, 127);
    }

    #[test]
    fn a_failed_call_always_says_why() {
        let why = |s: &str| out_or_why(Command::new("sh").args(["-c", s]));
        let err = |s: &str| Err::<String, _>(s.to_string());
        assert_eq!(why("echo a; echo b >&2; echo c >&2; exit 1"), err("c"));
        assert_eq!(why("echo a; exit 1"), err("a"));
        // `timeout` cut it: no word on either stream
        assert_eq!(
            why("exit 124"),
            err("it timed out (exit 124) and printed nothing")
        );
        assert_eq!(why("exit 4"), err("it exited 4 and printed nothing"));
        // NEGATIVE CONTROL: a call that printed its own reason keeps it on 124, and one that passed silently is no failure
        assert_eq!(why("echo late >&2; exit 124"), err("late"));
        assert_eq!(why("exit 0"), Ok(String::new()));
    }

    #[test]
    fn a_dry_run_and_a_refusal_before_the_landing_began_are_not_recorded() {
        let mut c = Ctx::default();
        assert_eq!(
            ["repo", "match", "head", "review", "outage"].map(|s| c.recorded(s)),
            [false; 5]
        );
        assert!(c.recorded("merge") && c.recorded("checks"));
        c.dry = true;
        assert!(!c.recorded("merge"));
    }

    #[test]
    fn a_refusal_of_a_merged_pr_names_the_command_that_finishes_its_record() {
        let mut c = Ctx {
            pr: "7".into(),
            repo: "o/r".into(),
            item: "i".into(),
            ..Ctx::default()
        };
        assert_eq!(c.next(), "");
        c.landed = true;
        assert_eq!(c.next(), "; #7 is merged and only its record is left: re-run agent-land 7 --repo o/r --item i to finish it");
        (c.fj, c.repo) = ("h/o/p".into(), String::new());
        assert_eq!(c.next(), "; #7 is merged and only its record is left: from a checkout of o/p, re-run agent-land 7 --item i to finish it");
    }
}
