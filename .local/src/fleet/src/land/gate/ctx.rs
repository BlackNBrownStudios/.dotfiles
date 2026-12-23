//! The landing a gate runs for, as the bash entry's globals: `gate_op` (agent-land) exports each one
//! a gate reads as `LAND_CTX_<name>`, and passes the three that can pass one argument's limit on
//! stdin, each ended by a NUL: the held Forgejo token, the queue item's record and the PR body.

use std::io::Write;
use std::process::{Command, Stdio};

use super::Stop;
use crate::dispatch::adopt::row_key;
pub(crate) use crate::dispatch::key_text as text;
use crate::json::{self, Value};
use crate::kept::{Call, Ran, Tool};
use crate::land::plumb::lastline;
use crate::land::pr::Pr;
pub(crate) use crate::queue::hold::has_word;
use crate::queue::itemevent::chain_event;
use crate::rc_of;

/// This crate's own `agent-land store` ops, run in this process: a gate reads the PR through the op
/// the bash steps call, with its token, its retries and its words.
const STORE: Tool = Tool::new("agent-land-store", crate::land::cli::run);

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
    /// One tier-3 item in this many waits on a fresh review; `review` reads the number.
    pub review_share: String,
    /// How often agent-queue is tried while its lock is busy: once when the entry names no count.
    pub tries: u32,
    /// Seconds between two reads of a red base.
    pub poll: String,
    /// The run's scratch directory, removed when the landing ends.
    pub scratch: String,
    pub token: String,
    pub it: Value,
    pub body: String,
}

/// STDIN's three NUL-ended fields: the held token, the item's record (null when none) and the PR body.
fn handed(stdin: &str) -> Result<(String, Value, String), String> {
    let mut fields = stdin.split('\0').map(str::to_string);
    let mut field = |what: &str| {
        fields
            .next()
            .ok_or_else(|| format!("stdin has no {what} field"))
    };
    let (token, it, body) = (field("token")?, field("item")?, field("body")?);
    let it = match it.trim() {
        "" => Value::Null,
        t => json::parse(t).ok_or("the item's record is not JSON")?,
    };
    Ok((token, it, body))
}

impl Ctx {
    /// The landing `gate_op` handed over: its environment, and STDIN's NUL-ended fields.
    pub fn new(get: impl Fn(&str) -> String, stdin: &str) -> Result<Ctx, String> {
        let get = |k: &str| get(&format!("LAND_CTX_{k}"));
        let on = |k: &str| !matches!(get(k).as_str(), "" | "0" | "false");
        let (token, it, body) = handed(stdin)?;
        Ok(Ctx {
            pr: get("pr"),
            pr_ref: get("pr_ref"),
            repo: get("repo"),
            fj: get("fj"),
            item: get("item"),
            project: get("project"),
            base: get("base"),
            remote: get("remote"),
            head: get("head"),
            head_ref: get("head_ref"),
            verdict: get("verdict"),
            vnote: get("vnote"),
            body_only: on("bodyonly"),
            plan: get("plan"),
            phase: get("phase"),
            stub: get("stub"),
            done_as: get("done_as"),
            method: get("method"),
            tier: get("tier"),
            cross: on("cross"),
            partial: on("partial"),
            dry: on("dry"),
            outage: on("outage"),
            clone: on("clone_dir") | on("cut_from"), // `|`: every name is read, as the drift test counts them
            implied: on("implied"),
            landed: on("pr_landed"),
            merged: on("merged"),
            land_bin: get("LAND_BIN"),
            hold_bin: get("HOLD_BIN"),
            plan_store: get("PLAN_STORE"),
            pub_dir: get("PUB"),
            priv_dir: get("OVERLAY_PRIVATE"),
            stowed: [get("PUB_STOWED"), get("PRIV_STOWED")],
            review: get("REVIEW_CONTEXT"),
            review_share: get("REVIEW_SHARE"),
            tries: get("QUEUE_TRIES").parse().unwrap_or(1),
            poll: get("QUEUE_POLL"),
            scratch: get("SCRATCH"),
            token,
            it,
            body,
        })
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

    /// `agent-queue <args>`, again while the queue's lock is busy. AQ_PR_PROVEN: the entry's own_item proved the PR is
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
            crate::signals::stop_if_caught();
            if r.rc != crate::EX_TEMPFAIL || n >= self.tries {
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
            3 => Some(crate::field(r.out.trim_end(), 1).to_string()),
            _ => None,
        }
    }

    /// The store op OP with the landing's PR: `$(pr_op OP WORDS 2>&1)`.
    pub fn op(&self, op: &str, flags: &[&str], words: &[&str]) -> Result<String, String> {
        let r = self.op_ran(op, flags, words);
        if r.rc == 0 {
            Ok(r.out.trim_end_matches('\n').to_string())
        } else {
            Err(last(&r))
        }
    }

    /// [`Ctx::op`] with its exit, for an op whose exits differ.
    pub fn op_ran(&self, op: &str, flags: &[&str], words: &[&str]) -> Ran {
        let r = self.op_call(op, flags, words).run();
        crate::signals::stop_if_caught();
        r
    }

    /// [`Ctx::op_ran`] with the op's stderr shown as it goes.
    pub fn op_shown(&self, op: &str, flags: &[&str], words: &[&str]) -> Ran {
        let r = self.op_call(op, flags, words).run_shown();
        crate::signals::stop_if_caught();
        r
    }

    /// [`Ctx::op_ran`] of an op that reads TEXT after the token's line.
    pub fn op_fed(&self, op: &str, text: &str) -> Ran {
        let r = self.op_call(op, &[], &[]).stdin(&format!("{}\n{text}", self.token)).run();
        crate::signals::stop_if_caught();
        r
    }

    fn op_call(&self, op: &str, flags: &[&str], words: &[&str]) -> Call {
        let mut args = vec![op, "--pr", &self.pr, "--repo", &self.repo, "--fj", &self.fj];
        args.extend(["--pr-ref", &self.pr_ref]);
        args.extend(flags);
        args.push("--");
        args.extend(words);
        STORE.call(&args).stdin(&format!("{}\n", self.token))
    }

    /// The PR's changed paths, one a line, a rename's old path too; Err says why they cannot be read.
    /// GitHub's reads a diff too big for GitHub from this checkout (forge-pr gh-files).
    pub fn files(&self) -> Result<String, String> {
        if !self.fj.is_empty() {
            return self.op("pr-files", &[], &[]);
        }
        let repo = self.nwo().unwrap_or(&self.pr_ref);
        self.forge_pr(&["gh-files", repo, &self.pr, ".", &self.remote])
    }

    /// `files`, kept in the run's scratch: the validate gate's, on the head that merges.
    pub fn files_read(&self) -> Result<String, String> {
        let paths = self.files()?;
        if !self.scratch.is_empty() {
            // A list that is not kept is read again (files_kept).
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

    /// `forge-pr <args>`, the forge libs as a program.
    pub fn forge_cmd(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(format!("{}/forge-pr", self.land_bin));
        crate::land::pr::reaped(&mut cmd, &self.as_pr());
        cmd.args(args).stdin(Stdio::null());
        cmd
    }

    /// [`Ctx::forge_cmd`]'s stdout, or why not, which those libs print there.
    pub fn forge_pr(&self, args: &[&str]) -> Result<String, String> {
        match run(&mut self.forge_cmd(args)) {
            (0, out, _) => Ok(out),
            (_, out, err) => Err(lastline(if out.is_empty() { &err } else { &out }).to_string()),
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
        let sid = crate::var("CLAUDE_CODE_SESSION_ID");
        if sid.is_empty() || self.implied || self.item == crate::var("AGENT_QUEUE_ITEM") {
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
        let tmux = crate::var("TMUX");
        if tmux.is_empty() {
            return false;
        }
        let args = ["display-message", "-p", "#{session_name}"];
        let (rc, name) = crate::code_and_out(Command::new("tmux").args(args).stderr(Stdio::null()));
        let name = name.trim_end_matches('\n');
        let sock = tmux.split(',').next().unwrap_or("");
        let server = sock.rsplit('/').next().unwrap_or("");
        rc == 0 && !name.is_empty() && session != format!("{server}:{name}")
    }

    /// The item's own session, and no dry run, so it may move the item.
    pub fn own_run(&self) -> bool {
        !self.item.is_empty() && !self.dry && crate::var("AGENT_QUEUE_ITEM") == self.item
    }

    /// The repo a re-run's checkout is of: `--repo`, else the Forgejo PR's `OWNER/REPO`.
    pub fn repo_named(&self) -> &str {
        let path = self.fj.split_once('/').map_or("", |(_, r)| r);
        [path, &self.repo][usize::from(!self.repo.is_empty())]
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

    /// The landing that stopped at STEP, on the record the pipeline line's done node reads.
    pub fn land_failed(&self, step: &str, cause: &str) {
        if self.dry || NOT_BEGUN.contains(&step) {
            return;
        }
        let number = format!("#{}", self.pr);
        let what = [&number, &self.pr_ref][usize::from(!self.pr_ref.is_empty())];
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

    /// Print STOP as the entry's fail and die print theirs, record a failed step, and give the exit.
    pub fn stopped(&self, stop: Stop) -> i32 {
        match stop {
            Stop::Exit(rc) => rc,
            Stop::Die(why) => {
                eprintln!("agent-land: {why}");
                2 // mechanism: the entry's usage and refusal exit
            }
            Stop::Fail(step, cause) => {
                let cause = format!("{cause}{}", self.next());
                eprintln!("agent-land: {step} failed: {cause}");
                self.land_failed(step, &cause);
                1 // mechanism: the entry's failed-step exit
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

/// ` (<why>)`, or nothing.
pub fn aside(why: &str) -> String {
    if why.is_empty() {
        String::new()
    } else {
        format!(" ({why})")
    }
}

/// The last line a call left, stdout then stderr: `lastline "$(cmd 2>&1)"`.
pub fn last(r: &Ran) -> String {
    lastline(format!("{}{}", r.out, r.err).trim_end_matches('\n')).to_string()
}

/// The first eight characters of a sha.
pub fn cut(sha: &str) -> &str {
    crate::json::head(sha, 8)
}

/// CMD's exit code (128 + the signal that killed it, which is no program's own "no", and 127 when it could not start), stdout and stderr, less the trailing newlines.
pub fn run(cmd: &mut Command) -> (i32, String, String) {
    let got = crate::output(cmd);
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
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let got = crate::spawn(cmd).and_then(|mut child| {
        if let Some(mut w) = child.stdin.take() {
            let _ = w.write_all(text.as_bytes());
        }
        child.wait_with_output()
    });
    answer(cmd, got)
}

/// CMD's stdout, or the last line of what it printed when it failed.
pub fn out_or_why(cmd: &mut Command) -> Result<String, String> {
    match run(cmd.stdin(Stdio::null())) {
        (0, out, _) => Ok(out),
        (_, out, err) => Err(lastline(if err.is_empty() { &out } else { &err }).to_string()),
    }
}

/// `git <args>`: its stdout, or the last line of its error.
pub fn git(args: &[&str]) -> Result<String, String> {
    out_or_why(Command::new("git").args(args))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_killed_program_answers_no_exit_of_its_own() {
        let rc = |s: &str| run(Command::new("sh").args(["-c", s])).0;
        assert_eq!(rc("exit 1"), 1);
        assert_eq!(rc("kill -9 $$"), 137);
        assert_eq!(run(&mut Command::new("/no/such/program")).0, 127);
    }

    fn new(vars: &[(&str, &str)], stdin: &str) -> Result<Ctx, String> {
        let get = |k: &str| {
            let k = k.strip_prefix("LAND_CTX_").unwrap();
            vars.iter()
                .find(|(n, _)| *n == k)
                .map_or(String::new(), |(_, v)| v.to_string())
        };
        Ctx::new(get, stdin)
    }

    /// The entry's GATE_CTX and the names read here are one list, and the shell assigns each: a rename on one side
    /// would otherwise read as an empty fact.
    #[test]
    fn the_entry_hands_over_every_name_read_here() {
        // Read as the test runs, never embedded: an embed keys every binary that builds this crate on the bash.
        let read = |f: &str| std::fs::read_to_string(f).unwrap();
        let entry = read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../agent-land/agent-land"
        ));
        let list = entry
            .lines()
            .find_map(|l| l.strip_prefix("GATE_CTX='")?.strip_suffix('\''))
            .unwrap();
        let mut sent: Vec<&str> = list.split_whitespace().collect();
        let asked = std::cell::RefCell::new(Vec::new());
        let get = |k: &str| {
            asked.borrow_mut().push(k["LAND_CTX_".len()..].to_string());
            "1".to_string()
        };
        Ctx::new(get, "\0\0\0").unwrap();
        let mut asked = asked.into_inner();
        asked.sort();
        sent.sort();
        assert_eq!(asked, sent);
        let libs = [
            concat!(env!("CARGO_MANIFEST_DIR"), "/../agent-land/lib/checks.sh"),
            concat!(env!("CARGO_MANIFEST_DIR"), "/../agent-land/lib/item.sh"),
            concat!(env!("CARGO_MANIFEST_DIR"), "/../agent-land/lib/overlay.sh"),
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../lib/dotfiles-repos.sh"),
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../lib/plan-phases.sh"),
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../lib/pr-ci.sh"),
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../lib/scratch.sh"),
        ];
        let shell = entry.clone() + &libs.map(read).concat();
        let word = |c: char| c.is_alphanumeric() || c == '_';
        for v in sent {
            let set = shell.lines().any(|l| {
                l.match_indices(v).any(|(i, _)| {
                    let after = &l[i + v.len()..];
                    let assigned = after.starts_with('=') || after.starts_with(":=");
                    let read = l.trim_start().starts_with("read -r ") && !after.starts_with(word);
                    !l[..i].ends_with(word) && (assigned || read)
                })
            });
            assert!(set, "agent-land never assigns {v}");
        }
    }

    #[test]
    fn the_landing_is_the_environment_and_three_fields_of_stdin() {
        let c = new(
            &[
                ("pr", "7"),
                ("dry", "0"),
                ("partial", "1"),
                ("cross", "false"),
                ("clone_dir", "/c"),
            ],
            "tok\0{\"slug\":\"i\"}\nItem: i\0",
        );
        assert!(c.is_err(), "a stdin short of a field is no landing");
        let c = new(
            &[
                ("pr", "7"),
                ("dry", "0"),
                ("partial", "1"),
                ("cross", "false"),
                ("clone_dir", "/c"),
            ],
            "tok\0{\"slug\":\"i\"}\0Item: i\n\0",
        )
        .unwrap();
        assert_eq!((c.pr.as_str(), c.token.as_str()), ("7", "tok"));
        assert_eq!((c.of("slug"), c.body.as_str()), ("i".into(), "Item: i\n"));
        assert!(c.partial && c.clone && !c.dry && !c.cross && !c.landed);
        let own = |k| new(&[(k, "/c")], "\0\0\0").unwrap().clone;
        assert!(own("cut_from") && own("clone_dir") && !own("pr"));
        assert!(new(&[], "\0not json\0\0").is_err());
        assert_eq!(c.tries, 1);
        assert_eq!(new(&[("QUEUE_TRIES", "3")], "\0\0\0").unwrap().tries, 3);
    }

    /// `fail` needs land_failed when the store itself cannot answer, so the entry keeps its own until P17 deletes it:
    /// both skip the same steps and word the cause alike.
    #[test]
    fn the_entrys_land_failed_skips_the_steps_this_one_does() {
        let entry = concat!(env!("CARGO_MANIFEST_DIR"), "/../agent-land/agent-land");
        let entry = std::fs::read_to_string(entry).unwrap();
        let body = entry.split("\nland_failed() {\n").nth(1).unwrap();
        let body = body.split("\n}\n").next().unwrap();
        assert!(body.contains(&format!(
            "case \"$1\" in {}) return 0 ;;",
            NOT_BEGUN.join(" | ")
        )));
        assert!(body.contains("--why \"${merged:+merged, but }$1: $2\""));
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
