//! Did the headless agent actually do anything: the one verdict and outcome writer every runner
//! shares. A headless `claude --print` exits 0 whether it did the job or wrote a plan nobody was
//! there to approve, so `Result=success` is not evidence of work (dream ran 150 no-op sweeps,
//! 2026-07-09..07-25, and nightly-sync six nights, from exactly that). Bash runners call it through
//! agent-proof.sh, whose functions are thin wrappers over `agent-core proof` (fleet's `core_cli`);
//! fleet-shepherd calls it in process.
//!
//! The verdict vocabulary and its classes stay as lines in agent-proof.sh, read here through
//! [`agent_core::verdicts`].

use agent_core::files::report_write;
use agent_core::verdicts::{is_bad as bad, is_verdict};
use fleet_base::ere::Ere;
use fleet_base::text::cat;
use std::fs;
use std::path::{Path, PathBuf};

/// Phrases that mean the model produced a plan instead of the work: definitive in a headless run,
/// which has nobody to approve anything.
pub const STALL_RE: &str =
    "ExitPlanMode|ready for your approval|the plan above|awaiting your approval|would you like me to proceed";

/// Phrases a runner's prompt tells the agent to say when there was nothing to do. Without one, a run
/// that changed nothing is STALLED, never NOOP: silence must not read as healthy.
pub const NOOP_RE: &str =
    "no new facts|nothing to capture|nothing met the bar|no new material|nothing to promote";

/// How many distinct reasons one outcome line carries; the rest are counted.
const WHY_MAX: usize = 3; // limit(size): the reasons on one outcome line; no work waits on it

/// What a report reads from the runner's environment, each empty value read as unset.
#[derive(Default, Clone)]
pub struct Env {
    /// `AGENTCTL_STATE_DIR`, else `~/.local/state/agentctl`.
    pub state_dir: PathBuf,
    /// `AGENTCTL_NAME`: whose asks make a run BLOCKED.
    pub name: String,
    /// `PROOF_BAD_STREAK`: a bad report's streak given whole (agentctl-steps, its longest bad step's).
    pub bad_streak: String,
    /// `PROOF_HELD_KEEP=1`: a NOOP that never read the gates leaves a standing hold.
    pub held_keep: bool,
    /// The ask store, `AGENT_ASK_ROOT` or `~/.agent/asks`.
    pub ask_root: PathBuf,
}

impl Env {
    pub fn from_env() -> Env {
        Env::read(|k| std::env::var(k).unwrap_or_default())
    }

    /// From an environment `var` reads: a call's own, or this process's ([`Env::from_env`]).
    pub fn read(var: impl Fn(&str) -> String) -> Env {
        let state = Some(var("AGENTCTL_STATE_DIR"))
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| agent_core::session::home().join(".local/state/agentctl"));
        Env {
            state_dir: state,
            name: var("AGENTCTL_NAME"),
            bad_streak: var("PROOF_BAD_STREAK"),
            held_keep: var("PROOF_HELD_KEEP") == "1",
            ask_root: agent_core::asks::root(),
        }
    }

    pub fn dir(&self, name: &str) -> PathBuf {
        self.state_dir.join(name)
    }
}

/// A file's `mtime:size` as `stat -c '%Y:%s'` prints it (the link itself, not its target), `0:0`
/// when it is missing. Size beside mtime: two writes in one second are common for small files.
fn stamp(f: &Path) -> String {
    fs::symlink_metadata(f)
        .map(|m| {
            use std::os::unix::fs::MetadataExt;
            format!("{}:{}", m.mtime(), m.size())
        })
        .unwrap_or_else(|_| "0:0".into())
}

fn mtime(f: &Path) -> Option<i64> {
    use std::os::unix::fs::MetadataExt;
    fs::symlink_metadata(f).ok().map(|m| m.mtime())
}

/// What a run is checked against: when it started and each watched file's stamp before it.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Watch {
    /// Epoch seconds at the watch, as text: a mark written by hand or by an older build is read as it is.
    pub t0: String,
    /// One `FILE=mtime:size` line per watched file.
    pub pre: String,
}

impl Watch {
    /// The fingerprint of `files` now, before the run.
    pub fn new<P: AsRef<Path>>(files: &[P]) -> Watch {
        let pre = files
            .iter()
            .map(|f| format!("{}={}\n", f.as_ref().display(), stamp(f.as_ref())))
            .collect();
        Watch {
            t0: fleet_base::clock::now().to_string(),
            pre,
        }
    }

    /// `T0`, a newline, then the fingerprint: what a mark file holds and `watch` prints.
    pub fn text(&self) -> String {
        format!("{}\n{}", self.t0, self.pre)
    }

    /// Parsed from [`Watch::text`]: the first line is T0, the rest the fingerprint.
    pub fn parse(text: &str) -> Watch {
        let (t0, pre) = text.split_once('\n').unwrap_or((text, ""));
        Watch {
            t0: t0.to_string(),
            pre: pre.trim_end_matches('\n').to_string(),
        }
    }

    /// Keep the fingerprint for a later process: a runner that starts the agent in one run and
    /// scores it in another (fleet-shepherd's tmux pass).
    pub fn mark(&self, file: &Path) -> std::io::Result<()> {
        fs::write(file, self.text())
    }

    /// The fingerprint a [`Watch::mark`] kept, None when the file will not read.
    pub fn restore(file: &Path) -> Option<Watch> {
        fs::read(file)
            .ok()
            .map(|b| Watch::parse(&String::from_utf8_lossy(&b)))
    }

    /// Whether any watched file changed since the watch.
    pub fn changed(&self) -> bool {
        self.pre.split('\n').filter(|l| !l.is_empty()).any(|l| {
            let (f, pre) = l.split_once('=').unwrap_or((l, l));
            stamp(Path::new(f)) != pre
        })
    }

    /// Whether runner `name` posted an ask since the watch that is still pending. Matched on the
    /// ask's `agent:` line, which agent-ask fills from AGENTCTL_NAME, so a concurrent session's ask
    /// in the same window cannot make this runner read BLOCKED.
    pub fn blocked(&self, name: &str, root: &Path) -> bool {
        let Ok(t0) = self.t0.parse::<i64>() else {
            return false;
        };
        if name.is_empty() {
            return false;
        }
        use agent_core::asks::{self, Ask, Scope};
        asks::files(root, Scope::All)
            .into_iter()
            .filter(|p| mtime(p).unwrap_or(0) >= t0)
            .filter_map(|p| Ask::read(&p))
            .any(|a| a.all("agent").contains(&name) && a.all("status").contains(&"pending"))
    }

    /// The run's verdict and whether it is good (exit 0). First match wins:
    /// 1. a non-zero `rc` is FAILED before anything looks at the run (a run that died on max turns
    ///    after touching a watched file once scored WORKED, 2026-09-06);
    /// 2. the plan-mode phrases (`stall_re`) beat a changed file, since a plan-mode run writes one
    ///    (the plan): that is how the dream outage stayed invisible;
    /// 3. BLOCKED beats WORKED: a run that did half its job and then asked waits on a human;
    /// 4. a changed file is WORKED, a NOOP phrase NOOP, and anything else STALLED.
    pub fn verdict(
        &self,
        log: Option<&Path>,
        rc: &str,
        stall_re: &str,
        env: &Env,
    ) -> (&'static str, bool) {
        if rc != "0" {
            return ("FAILED", false);
        }
        let lines = log.and_then(|l| fs::read(l).ok()).map(|b| {
            String::from_utf8_lossy(&b)
                .split(['\n', '\0'])
                .map(str::to_string)
                .collect::<Vec<_>>()
        });
        let says = |re: &str| {
            let re = Ere::icase(re);
            lines
                .as_ref()
                .is_some_and(|ls| ls.iter().any(|l| re.is_match(l)))
        };
        if says(stall_re) {
            ("STALLED", false)
        } else if self.blocked(&env.name, &env.ask_root) {
            ("BLOCKED", true)
        } else if self.changed() {
            ("WORKED", true)
        } else if says(NOOP_RE) {
            ("NOOP", true)
        } else {
            ("STALLED", false)
        }
    }
}

/// `whys` with repeats dropped, first seen first: a runner's reasons as it gave them.
fn distinct(whys: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in whys {
        if !w.is_empty() && !out.contains(w) {
            out.push(w.clone());
        }
    }
    out
}

/// The reasons as one line: the distinct ones up to [`WHY_MAX`], joined by "; ", the rest counted.
pub fn reasons(whys: &[String]) -> String {
    let whys = distinct(whys);
    let mut s = whys
        .iter()
        .take(WHY_MAX)
        .cloned()
        .collect::<Vec<_>>()
        .join("; ");
    if whys.len() > WHY_MAX {
        s.push_str(&format!(" (+{} more)", whys.len() - WHY_MAX));
    }
    s
}

/// Publish VERDICT for runner `name` where readers look: last-outcome (fleet-view, the liveness and
/// drift watches), bad_streak, the standing hold, and a line in activity.log (`agentctl status`).
/// A FAILED, STALLED or BLOCKED line ends `why: <reasons>`, or `why: unrecorded` when the runner
/// gave none: a missing reason is a counted defect (fleet-bench failed_unexplained), never silence.
/// A word outside the vocabulary is a caller bug, recorded as FAILED rather than stored where no
/// reader's trip list knows it.
pub fn report(env: &Env, name: &str, verdict: &str, detail: &str, whys: &[String]) {
    let mut whys = distinct(whys);
    let verdict = if is_verdict(verdict) {
        verdict
    } else {
        let w = format!("invalid verdict '{verdict}'");
        if !whys.contains(&w) {
            whys.push(w);
        }
        "FAILED"
    };
    let mut detail = detail.to_string();
    let mut why = String::new();
    if bad(verdict) || verdict == "BLOCKED" {
        why = reasons(&whys);
        if !detail.is_empty() {
            detail.push(' ');
        }
        detail.push_str("why: ");
        detail.push_str(if why.is_empty() { "unrecorded" } else { &why });
    }
    let dir = env.dir(name);
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    streak_write(env, name, &dir, verdict);
    let last = dir.join("last-outcome");
    report_write(&last, fs::write(&last, verdict));
    hold_write(env, name, &dir, verdict, &why);
    let line = format!(
        "[{}] outcome={verdict} {detail}\n",
        fleet_base::clock::local_is(fleet_base::clock::now())
    );
    let log = dir.join("activity.log");
    report_write(&log, agent_core::files::append(&log, line.as_bytes()));
}

/// The bad streak: FAILED and STALLED reports in a row; a WORKED or NOOP ends it. fleet-liveness
/// pages on a streak, not one pass, because last-outcome changes only on the runner's next pass
/// (a daily runner whose fix merged stayed red 12h, #3686, ar-7123). A BLOCKED pass did no work, so
/// it leaves the count. Written before last-outcome, so a reader never sees a new bad verdict
/// without its count.
fn streak_write(env: &Env, name: &str, dir: &Path, verdict: &str) {
    if bad(verdict) {
        let given = &env.bad_streak;
        let streak =
            if !given.starts_with('0') && !given.is_empty() && fleet_base::ere::digits(given) {
                given.clone()
            } else {
                streak_carry(env, name);
                let old = cat(dir.join("bad_streak"))
                    .filter(|s| fleet_base::ere::digits(s))
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0);
                (old + 1).to_string()
            };
        let f = dir.join("bad_streak");
        report_write(&f, fs::write(&f, streak));
    } else if verdict != "BLOCKED" {
        let _ = fs::remove_file(dir.join("bad_streak"));
    }
}

/// The standing hold: held_since is the first BLOCKED pass of an unbroken run, held_why the
/// latest one's reason. A WORKED pass ends it whatever gate it went past (ar-4387), a NOOP unless
/// it never read the gates (PROOF_HELD_KEEP=1); FAILED and STALLED say nothing about the gate.
fn hold_write(env: &Env, name: &str, dir: &Path, verdict: &str, why: &str) {
    match verdict {
        "BLOCKED" => {
            let since = dir.join("held_since");
            if fs::metadata(&since).map(|m| m.len()).unwrap_or(0) == 0 {
                report_write(
                    &since,
                    fs::write(&since, format!("{}\n", fleet_base::clock::now())),
                );
            }
            let held = if why.is_empty() { "unrecorded" } else { why };
            let f = dir.join("held_why");
            report_write(&f, fs::write(&f, held));
        }
        "WORKED" => hold_end(env, name),
        "NOOP" if !env.held_keep => hold_end(env, name),
        _ => {}
    }
}

/// NAME's standing hold as `hold_write` keeps it: `<held_since> <held_why>`, None while none stands,
/// which a held_since that is not all digits also reads as (stats' held_s).
pub fn held(env: &Env, name: &str) -> Option<String> {
    let dir = env.dir(name);
    let since = cat(dir.join("held_since"))?;
    if since.is_empty() || !since.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let why = cat(dir.join("held_why")).unwrap_or_default();
    Some(format!("{since} {why}"))
}

/// For a runner whose one line of words is its reason when the pass failed, stalled or was
/// blocked, and its summary otherwise.
pub fn outcome(env: &Env, name: &str, verdict: &str, words: &str, whys: &[String]) {
    if bad(verdict) || verdict == "BLOCKED" {
        let mut whys = whys.to_vec();
        whys.push(words.to_string());
        report(env, name, verdict, "", &whys);
    } else {
        report(env, name, verdict, words, whys);
    }
}

/// The runner whose pass this process is: $AGENTCTL_NAME, None outside agentctl. A session a runner
/// started inherits the name, and a command it runs by hand is not that runner's pass: a triage the
/// shepherd's session ran filed the shepherd as FAILED (ar-12480).
pub fn runner_name() -> Option<String> {
    runner_of(fleet_base::env_set("AGENTCTL_NAME"), || {
        agent_core::caller::current().claude
    })
}

fn runner_of(name: Option<String>, in_session: impl FnOnce() -> bool) -> Option<String> {
    name.filter(|_| !in_session())
}

/// [`outcome`] for the runner running this pass ([`runner_name`]), nothing outside one.
pub fn runner_outcome(verdict: &str, words: &str) {
    if let Some(name) = runner_name() {
        outcome(&Env::from_env(), &name, verdict, words, &[]);
    }
}

/// A FAILED or STALLED last-outcome with no bad_streak beside it was written before the count
/// existed, or by another writer: it is at least one bad pass, so record 1. Callers: [`report`],
/// and every writer of a pass's PENDING seed (agentctl's start, agentctl-steps), the last point that
/// can read the old verdict.
pub fn streak_carry(env: &Env, name: &str) {
    let dir = env.dir(name);
    if dir.join("bad_streak").symlink_metadata().is_ok() {
        return;
    }
    if cat(dir.join("last-outcome")).is_some_and(|v| bad(&v)) {
        let f = dir.join("bad_streak");
        report_write(&f, fs::write(&f, "1"));
    }
}

/// NAME's standing hold is over, whatever its reason: NAME started work, under its own outcome or
/// another's (a fleet-dispatch kick).
pub fn hold_end(env: &Env, name: &str) {
    let dir = env.dir(name);
    let _ = fs::remove_file(dir.join("held_since"));
    let _ = fs::remove_file(dir.join("held_why"));
}

/// The gate that held NAME let a pass through, so a standing hold whose reasons include `why` is
/// over; a hold for another reason is left to its own gate. A called runner needs this: a call that
/// succeeds writes no outcome line, so no WORKED pass would end its budget hold.
pub fn unhold(env: &Env, name: &str, why: &str) {
    let Some(held) = cat(env.dir(name).join("held_why")) else {
        return;
    };
    let held = format!("; {held}; ");
    if held.contains(&format!("; {why}; ")) || held.contains(&format!("; {why} (+")) {
        hold_end(env, name);
    }
}

/// The arguments the start of runner NAME carried (`agentctl start NAME -- args`), one a line, as
/// the file holds them; empty when it carried none.
pub fn start_args(env: &Env, name: &str) -> Vec<u8> {
    fs::read(env.dir(name).join("args")).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_never_reports_as_the_runner_that_started_it() {
        let shepherd = || Some("shepherd".to_string());
        assert_eq!(runner_of(shepherd(), || true), None);
        assert_eq!(runner_of(shepherd(), || false), shepherd());
        assert_eq!(runner_of(None, || false), None);
    }

    fn env(root: &Path) -> Env {
        Env {
            state_dir: root.join("state"),
            ask_root: root.join("asks"),
            ..Env::default()
        }
    }

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("proof-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn read(p: PathBuf) -> String {
        fs::read_to_string(p).unwrap_or_default()
    }

    fn log(d: &Path, text: &str) -> PathBuf {
        let l = d.join("log");
        fs::write(&l, text).unwrap();
        l
    }

    #[test]
    fn held_reads_a_digit_since_and_its_why() {
        let e = env(&tmp("held"));
        let dir = e.dir("fleet-dispatch");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("held_since"), "1766000000\n").unwrap();
        fs::write(dir.join("held_why"), "no account has room\n\n").unwrap();
        let held = |e: &Env| super::held(e, "fleet-dispatch");
        assert_eq!(held(&e).as_deref(), Some("1766000000 no account has room"));
        fs::remove_file(dir.join("held_why")).unwrap();
        assert_eq!(held(&e).as_deref(), Some("1766000000 "));
        // NEGATIVE CONTROL: a since that is not all digits, and none, is no hold
        fs::write(dir.join("held_since"), "17660 00000\n").unwrap();
        assert_eq!(held(&e), None);
        fs::remove_file(dir.join("held_since")).unwrap();
        assert_eq!(held(&e), None);
    }

    #[test]
    fn verdict_order() {
        let d = tmp("order");
        let e = env(&d);
        let art = d.join("artifact");
        let w = Watch::new(&[&art]);
        let quiet = log(&d, "done\n");
        assert_eq!(
            w.verdict(Some(&quiet), "1", STALL_RE, &e),
            ("FAILED", false)
        );
        assert_eq!(
            w.verdict(Some(&quiet), "0", STALL_RE, &e),
            ("STALLED", false)
        );
        let noop = log(&d, "There was Nothing To Capture today\n");
        assert_eq!(w.verdict(Some(&noop), "0", STALL_RE, &e), ("NOOP", true));
        fs::write(&art, "x").unwrap();
        assert_eq!(w.verdict(Some(&noop), "0", STALL_RE, &e), ("WORKED", true));
        // A plan beats a changed file: the plan-mode run writes one.
        let plan = log(&d, "a\nThe plan is ready for your approval.\n");
        assert_eq!(
            w.verdict(Some(&plan), "0", STALL_RE, &e),
            ("STALLED", false)
        );
        // A pattern is matched line by line, as grep does.
        let tool = log(&d, "tool:ExitPlanMode\n");
        assert_eq!(
            w.verdict(Some(&tool), "0", "^tool:ExitPlanMode$", &e),
            ("STALLED", false)
        );
        let mid = log(&d, "x tool:ExitPlanMode\n");
        assert_eq!(
            w.verdict(Some(&mid), "0", "^tool:ExitPlanMode$", &e),
            ("WORKED", true)
        );
        assert_eq!(w.verdict(None, "0", STALL_RE, &e), ("WORKED", true));
    }

    #[test]
    fn blocked_needs_own_pending_ask_since_watch() {
        let d = tmp("blocked");
        let mut e = env(&d);
        e.name = "nightly".into();
        let w = Watch::new::<&Path>(&[]);
        let quiet = log(&d, "nothing to capture\n");
        fs::create_dir_all(d.join("asks/p")).unwrap();
        fs::write(d.join("asks/p/a.md"), "agent: other\nstatus: pending\n").unwrap();
        assert_eq!(w.verdict(Some(&quiet), "0", STALL_RE, &e).0, "NOOP");
        fs::write(d.join("asks/p/b.md"), "agent: nightly\nstatus: answered\n").unwrap();
        assert_eq!(w.verdict(Some(&quiet), "0", STALL_RE, &e).0, "NOOP");
        fs::write(d.join("asks/p/c.md"), "agent: nightly\nstatus: pending\n").unwrap();
        assert_eq!(w.verdict(Some(&quiet), "0", STALL_RE, &e).0, "BLOCKED");
        let old = Watch {
            t0: (fleet_base::clock::now() + 60).to_string(),
            ..w.clone()
        };
        assert!(!old.blocked("nightly", &e.ask_root));
        assert!(!w.blocked("", &e.ask_root));
    }

    #[test]
    fn mark_and_restore_round_trip() {
        let d = tmp("mark");
        let art = d.join("a");
        fs::write(&art, "1").unwrap();
        let w = Watch::new(&[&art]);
        let m = d.join(".proof");
        w.mark(&m).unwrap();
        let r = Watch::restore(&m).unwrap();
        assert_eq!(r.t0, w.t0);
        assert!(!r.changed());
        fs::write(&art, "22").unwrap();
        assert!(r.changed());
        assert!(Watch::restore(&d.join("none")).is_none());
    }

    #[test]
    fn report_writes_outcome_streak_and_hold() {
        let d = tmp("report");
        let mut e = env(&d);
        let dir = e.state_dir.join("r");
        report(&e, "r", "FAILED", "", &[]);
        assert_eq!(read(dir.join("last-outcome")), "FAILED");
        assert_eq!(read(dir.join("bad_streak")), "1");
        assert!(read(dir.join("activity.log")).contains("outcome=FAILED why: unrecorded\n"));
        report(
            &e,
            "r",
            "STALLED",
            "d",
            &["a".into(), "a".into(), "b".into()],
        );
        assert_eq!(read(dir.join("bad_streak")), "2");
        assert!(read(dir.join("activity.log")).contains("outcome=STALLED d why: a; b\n"));
        report(&e, "r", "BLOCKED", "", &["gate".into()]);
        assert_eq!(read(dir.join("bad_streak")), "2");
        assert_eq!(read(dir.join("held_why")), "gate");
        let since = read(dir.join("held_since"));
        report(&e, "r", "BLOCKED", "", &["gate2".into()]);
        assert_eq!(read(dir.join("held_since")), since);
        assert_eq!(read(dir.join("held_why")), "gate2");
        e.held_keep = true;
        report(&e, "r", "NOOP", "", &[]);
        assert!(dir.join("held_since").exists());
        assert!(!dir.join("bad_streak").exists());
        e.held_keep = false;
        report(&e, "r", "NOOP", "", &[]);
        assert!(!dir.join("held_since").exists() && !dir.join("held_why").exists());
        e.bad_streak = "7".into();
        report(&e, "r", "STALLED", "", &[]);
        assert_eq!(read(dir.join("bad_streak")), "7");
        e.bad_streak = "07".into();
        report(&e, "r", "STALLED", "", &[]);
        assert_eq!(read(dir.join("bad_streak")), "8");
    }

    #[test]
    fn invalid_word_is_failed_with_why() {
        let d = tmp("invalid");
        let e = env(&d);
        report(&e, "r", "DONE", "x", &[]);
        let dir = e.state_dir.join("r");
        assert_eq!(read(dir.join("last-outcome")), "FAILED");
        assert!(read(dir.join("activity.log"))
            .contains("outcome=FAILED x why: invalid verdict 'DONE'\n"));
    }

    #[test]
    fn reasons_past_max_are_counted() {
        let w: Vec<String> = ["a", "b", "a", "c", "d", "e"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(reasons(&w), "a; b; c (+2 more)");
        assert_eq!(reasons(&[]), "");
    }

    #[test]
    fn outcome_words_are_why_or_detail() {
        let d = tmp("outcome");
        let e = env(&d);
        let dir = e.state_dir.join("r");
        outcome(&e, "r", "BLOCKED", "budget", &[]);
        assert!(read(dir.join("activity.log")).ends_with("outcome=BLOCKED why: budget\n"));
        outcome(&e, "r", "WORKED", "3 rows", &[]);
        assert!(read(dir.join("activity.log")).ends_with("outcome=WORKED 3 rows\n"));
    }

    #[test]
    fn carry_unhold_and_args() {
        let d = tmp("carry");
        let e = env(&d);
        let dir = e.state_dir.join("r");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("last-outcome"), "STALLED\n").unwrap();
        streak_carry(&e, "r");
        assert_eq!(read(dir.join("bad_streak")), "1");
        fs::write(dir.join("held_since"), "1\n").unwrap();
        fs::write(dir.join("held_why"), "budget; load (+2 more)").unwrap();
        unhold(&e, "r", "other");
        assert!(dir.join("held_why").exists());
        unhold(&e, "r", "load");
        assert!(!dir.join("held_why").exists() && !dir.join("held_since").exists());
        assert!(start_args(&e, "r").is_empty());
        fs::write(dir.join("args"), "a\nb\n").unwrap();
        assert_eq!(start_args(&e, "r"), b"a\nb\n");
    }
}
