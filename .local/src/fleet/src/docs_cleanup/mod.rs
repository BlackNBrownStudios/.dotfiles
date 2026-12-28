//! agentctl-docs-cleanup: the nightly docs cleanup pass. It counts the drift, then files one pass
//! per drifted area to fix it. There is no bash tool behind it, so `--version` says `bash none`.
//!
//! - `agentctl-docs-cleanup [--dry-run]`: agentctl's docs-cleanup.conf; `--dry-run` counts and
//!   prints the tasks, queues nothing and publishes no outcome.
//! - `agentctl-docs-cleanup --history [N]`: each of the last N nights' counts (default 7), whichever
//!   machine ran: night, host, knowledge lint, the summary.
//!
//! Deterministic: no model runs here. It writes tonight's baseline to the inbox ([`counts`]: skill
//! drift over the skills and the global docs, restated instructions, the size of every lessons
//! file and its open correction chains, the knowledge lint; [`stock`] scans the repos' copy stock),
//! and for each area with drift and no pass already open it files one pass that runs the
//! docs-cleanup skill on that area of the baseline, under the slug `docs-cleanup-pass-<area>`
//! ([`areas`]). Only the board fills the queue (QUEUE.md "Admission"), so each pass is a board row
//! (agent-queue exit 5; a runner's row waits in the outbox until inbox-triage files it) that
//! fleet-dispatch promotes and starts, so an unattended pass starts only on an account under its
//! weekly pace. The session lands its area's fixes by PR.
//!
//! It replaced the weekly propose-only skill-refine runner: six reports (2026-09-28 to 11-02) while
//! skill DEADPATH rose from 25 to 31 showed that a report nobody applies fixes nothing.
//!
//! Verdict: WORKED when it filed a pass. NOOP when there was no drift, every drifted area's pass is
//! still open, or the board's intake gate refused the pass (the human's policy, no fault). FAILED
//! when a count could not be taken, an add failed, or an area's open pass has sat unstarted (on the
//! board, or queued) past DOCS_CLEANUP_STARVED_DAYS; the other areas are filed first.

mod areas;
mod bench;
mod counts;
mod stock;

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const TOOL: &str = "agentctl-docs-cleanup";
/// Each area's pass is queued under `<PASS_SLUG>-<area>`; a bare PASS_SLUG is the whole pass an old
/// row line names.
const PASS_SLUG: &str = "docs-cleanup-pass";
/// Provisional, confidence medium: 2 nights unstarted is a starved pass, not a busy queue. The pass
/// queued 2026-11-06 at low sat 5 nights behind 678 high and urgent items, each night a quiet NOOP.
/// Revisit when a pass at high still waits more than one night. DOCS_CLEANUP_STARVED_DAYS sets it.
// mechanism: the age at which an unstarted pass reads FAILED, a verdict, not a wait on work
const STARVED_NIGHTS: i64 = 2;

/// One night's run: what every step reads.
pub(crate) struct Night {
    dry: bool,
    /// `AGENTCTL_NAME`, the runner whose outcome this is.
    name: String,
    /// `AGENTCTL_INBOX`: this host's own baseline folders and the row and held files.
    inbox: PathBuf,
    /// Tonight's baseline, `<inbox>/<YYYYMMDD>`.
    dir: PathBuf,
    /// Tonight as `YYYYMMDD`.
    stamp: String,
    /// The tools beside this one, so a worktree run counts with the worktree's copy.
    here: PathBuf,
    starved_s: i64,
    now: i64,
}

pub fn run(args: &[String]) -> i32 {
    let first = args.first().map_or("", String::as_str);
    match first {
        "--history" => return bench::history(args.get(1).map_or("7", String::as_str)),
        "" | "--dry-run" => {}
        _ => {
            eprintln!("usage: {TOOL} [--dry-run | --history [N]]");
            return 2;
        }
    }
    let night = match Night::new(first == "--dry-run") {
        Ok(n) => n,
        Err(e) => {
            eprintln!("{TOOL}: {e}");
            return 1;
        }
    };
    match night.pass() {
        Ok(rc) => rc,
        Err(msg) => night.fail(&msg),
    }
}

impl Night {
    fn new(dry: bool) -> Result<Night, String> {
        let home = crate::var("HOME");
        let inbox = crate::env_set("AGENTCTL_INBOX")
            .map(PathBuf::from)
            .unwrap_or_else(|| Path::new(&home).join(".local/state/agentctl/docs-cleanup"));
        let now = agent_core::now();
        let stamp = crate::clock::local_day(now).replace('-', "");
        let dir = inbox.join(&stamp);
        std::fs::create_dir_all(&dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
        let days = crate::env_set("DOCS_CLEANUP_STARVED_DAYS")
            .and_then(|d| d.trim().parse::<i64>().ok())
            .unwrap_or(STARVED_NIGHTS);
        Ok(Night {
            dry,
            name: crate::var_or("AGENTCTL_NAME", "docs-cleanup"),
            inbox,
            dir,
            stamp,
            here: crate::front::local()?.join("bin"),
            starved_s: days * 86_400,
            now,
        })
    }

    /// Count tonight's drift, then file each drifted area's pass: the exit code, or Err for a
    /// FAILED night with its words.
    fn pass(&self) -> Result<i32, String> {
        let c = counts::take(self)?;
        let mut summary = c.summary();
        std::fs::write(self.dir.join("summary.txt"), format!("{summary}\n"))
            .map_err(|e| format!("cannot write the summary in {}: {e}", self.dir.display()))?;
        // A count that cannot be published must not stop the pass it records: the summary says
        // so, so the outcome carries it.
        if !self.dry && bench::record(self, &c.knowledge, &summary).is_err() {
            summary.push_str(" [tonight's counts were not recorded in the bench store]");
            eprintln!("{TOOL}: could not record tonight's counts in the bench store");
        }
        let said = c.said();
        if said.is_empty() {
            self.report("NOOP", &format!("no drift ({summary})"));
            println!("docs-cleanup: no drift ({summary})");
            return Ok(0);
        }
        areas::file(self, &said, &summary)
    }

    /// A dry run publishes no outcome: it is a look, not a run.
    fn report(&self, verdict: &str, words: &str) {
        if !self.dry {
            crate::proof::outcome(
                &crate::proof::Env::from_env(),
                &self.name,
                verdict,
                words,
                &[],
            );
        }
    }

    fn fail(&self, msg: &str) -> i32 {
        self.report("FAILED", msg);
        eprintln!("{msg}");
        1
    }

    /// `<dir>/<name>`.
    fn at(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    /// A tool beside this one.
    fn tool(&self, name: &str) -> Command {
        Command::new(self.here.join(name))
    }

    /// Whether a pass waiting since `since` has waited past the starved age.
    fn starved(&self, since: i64) -> bool {
        self.now - since >= self.starved_s
    }
}

/// Run `cmd` with stdout to `out` and stderr to `err` (the same file when they are equal, as
/// `> f 2>&1`): its exit code, 127 when a file could not be opened or it could not start.
fn to_files(cmd: &mut Command, out: &Path, err: Option<&Path>) -> i32 {
    let Ok(o) = File::create(out) else {
        return 127;
    };
    let e = match err {
        None => Stdio::inherit(),
        Some(p) if p == out => match o.try_clone() {
            Ok(f) => f.into(),
            Err(_) => return 127,
        },
        Some(p) => match File::create(p) {
            Ok(f) => f.into(),
            Err(_) => return 127,
        },
    };
    cmd.stdin(Stdio::null()).stdout(o).stderr(e);
    crate::status(cmd).map_or(127, crate::rc_of)
}

/// A command's stdout as `$(cmd 2>/dev/null)` reads it: trailing newlines dropped, and None when it
/// exits non-zero or cannot start.
fn stdout_of(cmd: &mut Command) -> Option<String> {
    cmd.stdin(Stdio::null()).stderr(Stdio::null());
    let (rc, out) = crate::code_and_out(cmd);
    (rc == 0).then(|| out.trim_end_matches('\n').to_string())
}

/// `jq -e .` on a file: it holds JSON whose value is not null or false.
fn json_file(p: &Path) -> Option<crate::json::Value> {
    use crate::json::Value;
    match crate::json::parse(&std::fs::read_to_string(p).ok()?)? {
        Value::Null | Value::Bool(false) => None,
        v => Some(v),
    }
}

/// `jq -r '.k // empty'` on a JSON text: the value as text, empty when it is missing, null or
/// false, or the text is not JSON.
fn json_field(text: &str, k: &str) -> String {
    use crate::json::Value;
    match crate::json::parse(text).as_ref().and_then(|v| v.get(k)) {
        None | Some(Value::Null) | Some(Value::Bool(false)) => String::new(),
        Some(v) => v.text(),
    }
}
