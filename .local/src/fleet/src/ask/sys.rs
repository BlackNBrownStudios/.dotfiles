//! What the verbs reach outside the ask files: a child process, a shared bash lib as a library (the
//! functions that stay bash in `.local/lib`), and agent-ask's settings: each default's one home is
//! `Ctx::defaults` here, and a lib's own values are read from that lib.

use super::{drop, set, state};
use crate::clock;
use agent_core::asks::{find, Ask};
use std::cell::OnceCell;
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The exit a child that could not start gives, as a shell does.
pub const EX_NO_RUN: i32 = 127; // mechanism: sh's command-not-found exit
/// The lowest exit that says the bridge failed, not that a bridged function answered no.
const EX_BRIDGE: i32 = 126; // mechanism: sh's found-but-not-executable exit

/// What a child printed on stdout, and how it ended.
pub struct Ran {
    pub code: i32,
    pub out: String,
    /// The child's stderr, kept only when `Opt::capture_err` asked for it.
    pub err: String,
}

impl Ran {
    pub fn ok(&self) -> bool {
        self.code == 0
    }

    /// The bridge itself failed, not the function it called: the shell could not start (127), the
    /// lib would not load so the function was not found (127), the script was not runnable
    /// (126), or a signal ended it (128 and up). A bridged function answers 0 or 1.
    pub fn failed(&self) -> bool {
        self.code >= EX_BRIDGE
    }

    /// The stdout as lines, none empty.
    pub fn lines(&self) -> Vec<&str> {
        self.out.lines().filter(|l| !l.is_empty()).collect()
    }
}

/// How a child runs: its stdin (none: /dev/null), whether its stderr is dropped or kept, the
/// directory it runs in and the variables it gets beside this process's.
#[derive(Default)]
pub struct Opt<'a> {
    pub stdin: Option<&'a str>,
    pub quiet: bool,
    /// Stdout dropped: a child that detaches work keeps a pipe open, and a read would wait on it.
    pub mute: bool,
    /// Stdout sent to this process's stderr (`cmd >&2`): what the child says is shown, never read.
    pub err_out: bool,
    pub capture_err: bool,
    pub cwd: Option<&'a Path>,
    pub env: &'a [(&'a str, &'a str)],
}

impl<'a> Opt<'a> {
    pub fn quiet() -> Opt<'a> {
        Opt {
            quiet: true,
            ..Opt::default()
        }
    }

    /// Stderr and stdout both dropped: a child read only by its exit.
    pub fn silent() -> Opt<'a> {
        Opt {
            quiet: true,
            mute: true,
            ..Opt::default()
        }
    }
}

impl Ran {
    pub fn none(code: i32) -> Ran {
        Ran {
            code,
            out: String::new(),
            err: String::new(),
        }
    }
}

/// Run `words` (a program and its arguments); stdout captured, stderr passed through unless quiet.
pub fn run(words: &[&str], o: &Opt) -> Ran {
    let Some((prog, args)) = words.split_first() else {
        return Ran::none(EX_NO_RUN);
    };
    let mut cmd = Command::new(prog);
    if let Some(d) = o.cwd {
        cmd.current_dir(d);
    }
    cmd.args(args)
        .envs(o.env.iter().copied())
        .stdin(if o.stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(if o.mute {
            Stdio::null()
        } else if o.err_out {
            err_pipe()
        } else {
            Stdio::piped()
        })
        .stderr(if o.capture_err {
            Stdio::piped()
        } else if o.quiet {
            Stdio::null()
        } else {
            Stdio::inherit()
        });
    let Ok(mut child) = cmd.spawn() else {
        return Ran::none(EX_NO_RUN);
    };
    // A thread feeds stdin, so a child that answers before it has read all of it cannot stall.
    let feeder = o.stdin.and_then(|s| {
        let (mut w, s) = (child.stdin.take()?, s.to_string());
        Some(std::thread::spawn(move || {
            let _ = w.write_all(s.as_bytes());
        }))
    });
    let done = child.wait_with_output();
    if let Some(t) = feeder {
        let _ = t.join();
    }
    match done {
        Ok(o) => {
            use std::os::unix::process::ExitStatusExt;
            Ran {
                code: o
                    .status
                    .code()
                    .or_else(|| o.status.signal().map(|s| 128 + s))
                    .unwrap_or(1),
                out: String::from_utf8_lossy(&o.stdout).into_owned(),
                err: String::from_utf8_lossy(&o.stderr).into_owned(),
            }
        }
        Err(_) => Ran::none(EX_NO_RUN),
    }
}

/// This process's stderr as a child's stdout; dropped when it cannot be shared.
fn err_pipe() -> Stdio {
    use std::os::fd::AsFd;
    std::io::stderr()
        .as_fd()
        .try_clone_to_owned()
        .map_or_else(|_| Stdio::null(), Stdio::from)
}

/// `run` with nothing else set.
pub fn plain(words: &[&str]) -> Ran {
    run(words, &Opt::default())
}

/// `<checkout>/.local`, from this binary at `<checkout>/.local/src/fleet/target/release/<bin>`:
/// the shared bash libs sit in its `lib/`. Resolved from the binary, as the front resolves a tool.
pub fn local() -> Result<PathBuf, String> {
    let exe = crate::front::own_exe().map_err(|e| format!("cannot resolve its own path: {e}"))?;
    match exe.ancestors().nth(5) {
        Some(l) if l.join("lib").is_dir() => Ok(l.to_path_buf()),
        _ => Err(format!(
            "{} is not under <checkout>/.local/src/fleet/target/release, so no shared lib can be found",
            exe.display()
        )),
    }
}

/// The shared bash lib `name`: `.local/lib/<name>`, the two that live elsewhere by their own
/// paths, and the override a test gives fleet-hosts.sh and project-name.sh.
fn lib_path(name: &str) -> Result<PathBuf, String> {
    let over = match name {
        "fleet-hosts.sh" => "FLEET_HOSTS_LIB",
        "project-name.sh" => "PROJECT_NAME_LIB",
        _ => "",
    };
    if let Some(p) = std::env::var_os(over).filter(|p| !over.is_empty() && !p.is_empty()) {
        return Ok(PathBuf::from(p));
    }
    let l = local()?;
    Ok(match name {
        "project-name.sh" => l.join("../.config/shared-hooks/project-name.sh"),
        "panel-palette.sh" => l.join("src/tmux/panel-palette.sh"),
        _ => l.join("lib").join(name),
    })
}

/// Run `script` in a bash that has sourced the shared libs `libs` (`.local/lib` names) and nothing
/// else, under the `set -uo pipefail` the libs were written for. `args` are `$1`... of the script.
/// A function that stays bash in a shared lib (the judge's policy reads, settings, the hosts,
/// project names) is called this way, so it keeps one home.
pub fn bash(libs: &[&str], script: &str, args: &[&str], o: &Opt) -> Ran {
    let mut paths = Vec::with_capacity(libs.len());
    for l in libs {
        match lib_path(l) {
            Ok(p) => paths.push(p.to_string_lossy().into_owned()),
            Err(e) => {
                eprintln!("agent-ask: {e}");
                return Ran::none(EX_NO_RUN);
            }
        }
    }
    let body = format!(
        "set -uo pipefail; {}{script}",
        ". \"$1\"; shift; ".repeat(paths.len())
    );
    let mut words = vec!["bash", "-c", body.as_str(), "bash"];
    words.extend(paths.iter().map(String::as_str));
    words.extend_from_slice(args);
    run(&words, o)
}

/// What a bridged function printed, trimmed of its trailing newline, when it succeeded.
pub fn ok(libs: &[&str], script: &str, args: &[&str]) -> Option<String> {
    let r = bash(libs, script, args, &Opt::default());
    r.ok().then(|| r.out.trim_end_matches('\n').to_string())
}

/// What a bridged check said: it printed (`Yes`), it answered no (`No`), or the bridge failed
/// (`Failed`), which says nothing about the check. A caller that guards the human's work holds on
/// `Failed`, so a dead bridge never reads as "no floor" or "no live session".
pub enum Probe {
    Yes(String),
    No,
    Failed,
}

/// `ok`, with the three outcomes kept apart.
pub fn probe(libs: &[&str], script: &str, args: &[&str]) -> Probe {
    let r = bash(libs, script, args, &Opt::default());
    if r.ok() {
        Probe::Yes(r.out.trim_end_matches('\n').to_string())
    } else if r.failed() {
        Probe::Failed
    } else {
        Probe::No
    }
}

/// The sessions waiting on `ask`, the asker first.
pub fn sessions(ask: &Ask) -> Vec<String> {
    ask.all("claude_session")
        .into_iter()
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// `t` as the UTC stamp an ask keeps for a date to come (`now_utc`): `2026-12-07T21:00:05Z`.
pub fn utc_z(t: i64) -> String {
    clock::utc_iso(t).replace("+00:00", "Z")
}

/// Write `kv` into `file` in one locked rewrite; whether it was written.
pub fn fm_set(file: &Path, kv: &[(&str, &str)]) -> bool {
    let pairs: Vec<set::Pair> = kv
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    set::set_fields(file, &pairs, false).is_ok()
}

/// Remove `keys`' lines from `file` in one locked rewrite; whether it was done.
pub fn fm_drop(file: &Path, keys: &[&str]) -> bool {
    let keys: Vec<String> = keys.iter().map(|k| k.to_string()).collect();
    drop::drop_keys(file, &keys, false).is_ok()
}

/// A date spec as the UTC stamp an ask keeps, `date -u -d SPEC +%Y-%m-%dT%H:%M:%SZ`; None when
/// `date` cannot read it.
pub fn utc_of(spec: &str) -> Option<String> {
    let r = run(
        &["date", "-u", "-d", spec, "+%Y-%m-%dT%H:%M:%SZ"],
        &Opt::quiet(),
    );
    r.ok().then(|| r.out.trim().to_string())
}

/// The conf keys the verbs read: ask-judge.conf's, by `judge_conf`.
pub const CONF: &[&str] = &["DELAY_RULES", "PROMPT", "STANDING_BAR", "STANDING_DAYS"];

/// A command line a conf holds (`AGENT_ASK_QUEUE_CMD=agent-queue`, a word list) as its words.
pub fn words(line: &str) -> Vec<&str> {
    line.split_whitespace().collect()
}

/// A command line's words followed by `more`.
pub fn with<'a>(line: &'a str, more: &[&'a str]) -> Vec<&'a str> {
    let mut w = words(line);
    w.extend_from_slice(more);
    w
}

/// Seconds since the epoch of a stamp an ask holds: an ISO one as the clock reads it, else what
/// `date -d` makes of it (a hand-written one); None when neither can.
pub fn epoch_of(s: &str) -> Option<i64> {
    if let Some(t) = clock::stamp_epoch(s) {
        return Some(t);
    }
    let r = run(&["date", "-d", s, "+%s"], &Opt::quiet());
    r.ok().then(|| r.out.trim().parse().ok()).flatten()
}

/// The judge's verdict fields one verdict writes beside `judge`, dropped before the next verdict
/// (judge.rs judge, check_settle) so none outlives the verdict that wrote it.
const VERDICT_FIELDS: &str = "judge_rule judge_type judge_met judge_evidence judge_call judge_level judge_level_evidence judge_level_raised judge_human_only judge_human_only_evidence judge_settled_by judge_settled_answer judge_held_answer";

/// agent-ask's settings: each `AGENT_ASK_*` from the environment when set and not empty, else its
/// default here (`defaults`), the constants the verbs share, and what the shared libs own (the
/// judge's levels and hard stops, the call ledger, this host, the panel palette, ask-judge.conf's
/// keys), read from those libs in one bash.
pub struct Ctx {
    vars: HashMap<String, String>,
}

impl Ctx {
    /// The shared libs' values, and the conf keys asked for (`judge_conf`, which reads
    /// AGENT_ASK_<key> in the environment first).
    const DUMP: &'static str = r#"
for v in EX_BUDGET JUDGE_HARD_STOPS JUDGE_LEVELS FLEET_HOST AGENTCTL_CALLS C_BOLD C_DIM C_INP C_SEL C_ERR C_OFF; do
  printf '%s\0%s\0' "$v" "${!v-}"
done
for k in "$@"; do printf '%s\0%s\0' "conf:$k" "$(judge_conf "$k" "")"; done"#;

    /// Each setting's default (the bash entry's, before the port). `bin` is `.local/bin`.
    fn defaults(bin: &Path) -> Vec<(&'static str, String)> {
        let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let home = env("HOME").unwrap_or_default();
        let state = format!("{home}/.local/state/agent-ask");
        let local = bin.parent().unwrap_or(bin).to_string_lossy().into_owned();
        let agents =
            env("AGENTCTL_CONF_DIR").unwrap_or_else(|| format!("{home}/.config/agentctl/agents"));
        let dispatch = env("FLEET_DISPATCH_STATE")
            .unwrap_or_else(|| format!("{home}/.local/state/agentctl/dispatch"));
        let home_config =
            env("HOME_CONFIG").unwrap_or_else(|| format!("{home}/dev/home/home-config"));
        let lessons = agent_core::store::path("lessons");
        vec![
            ("ASK_BIN", bin.to_string_lossy().into_owned()),
            // The guard's kill wait past the judge timeout (judge_guarded), which rejudge_missed
            // also waits out.
            ("JUDGE_KILL_WAIT", "5".into()),
            ("VERDICT_FIELDS", VERDICT_FIELDS.into()),
            // The keys verdict_save and verdict_restore carry to and from `<file>.first`.
            (
                "VERDICT_KEYS",
                format!("{VERDICT_FIELDS} judge judge_reason judged_at judge_human_said"),
            ),
            // The judge_reason of a call the guard ended, at post or (AGAIN) on the pass that
            // judged it once more, matched up to the guard's seconds.
            ("TIMED_OUT", "the judge call timed out after ".into()),
            ("AGAIN", ", at post and again on the next pass".into()),
            // The `resume` reopen-on-answer sets; ask-resume runs it as `agent-ask reopen <id>`.
            ("REOPEN_RESUME", "run: agent-ask reopen".into()),
            // A question saying gh is signed out gets this check with no flag (check.rs).
            (
                "GH_CHECK",
                "gh auth status --hostname github.com --active".into(),
            ),
            ("AGENT_ASK_QUEUE_CMD", "agent-queue".into()),
            // The dispatch hosts snapshot: a worker with ghwf in its kit takes a gh workflow-scope
            // ask's item (scope.rs).
            ("AGENT_ASK_HOSTS_SNAP", format!("{dispatch}/hosts.json")),
            // The board expire reads for a dropped task row and the rows gated on an ask (due.rs).
            ("AGENT_ASK_NOTES_CMD", "notes".into()),
            // What applies an ask's `set:` on the human's answer (answer.rs setting).
            (
                "AGENT_ASK_SETTINGS_CMD",
                format!("{}/settings", bin.display()),
            ),
            ("AGENT_ASK_QUESTION_MAX", "150".into()),
            // The words that make an approval a question about a duplicate or already-done item
            // (post.rs drop_evidence_refusal).
            (
                "AGENT_ASK_DROP_EVIDENCE_WORDS",
                "duplicate|dup of|already (done|landed|merged|shipped|built)|done by|landed by"
                    .into(),
            ),
            (
                "AGENT_ASK_JUDGE_CMD",
                "agentctl-run --agent ask-judge".into(),
            ),
            // The guard on post's foreground judge call (seconds); past it the ask stays with the
            // human.
            ("AGENT_ASK_JUDGE_TIMEOUT", "30".into()),
            // The scored rows a judge lane's 7-day score and runner KPI need before they show a
            // percent (judge-eval), and the window of live answers a demote counts.
            ("AGENT_ASK_LIVE_BAR", "30".into()),
            // A live type goes back to shadow when precision over its last LIVE_BAR live answers
            // falls under DEMOTE_PRECISION percent, counted once it has DEMOTE_MIN.
            ("AGENT_ASK_DEMOTE_PRECISION", "85".into()),
            ("AGENT_ASK_DEMOTE_MIN", "10".into()),
            ("AGENT_ASK_DEMOTED", format!("{state}/demoted")),
            ("AGENT_ASK_JUDGE_BOARD", "agent-runtime".into()),
            // mechanism: wait-delivered's guard (seconds), so a delivery that never runs ends the
            // wait in the state it is in.
            ("AGENT_ASK_WAIT_TIMEOUT", "120".into()),
            // How long `park` with no --until keeps an ask off the boards, by the item's priority.
            (
                "AGENT_ASK_PARK_CONF",
                format!("{home}/.config/agent-ask/park.conf"),
            ),
            // The human-only actions whose posts share one ask (post, "One ask per blocker").
            (
                "AGENT_ASK_ACTIONS_CONF",
                format!("{home}/.config/agent-ask/human-actions.conf"),
            ),
            // A credential for a service we run is minted through this table, so an ask for one
            // is refused (route.rs).
            (
                "AGENT_ASK_CREDENTIALS_DOC",
                format!("{home_config}/docs/credentials.md"),
            ),
            // The human-only table an action ask names its `capability:` key from (route.rs).
            (
                "AGENT_ASK_CAPABILITIES_DOC",
                format!("{local}/src/docs/capabilities.md"),
            ),
            ("AGENT_ASK_RBW_CMD", "rbw".into()),
            ("AGENT_ASK_LESSONS_CMD", "lessons".into()),
            (
                "AGENT_ASK_LESSONS_DIR",
                lessons.to_string_lossy().into_owned(),
            ),
            // The standing orders that settle later asks of a shape (learn.rs).
            (
                "AGENT_ASK_STANDING_FILE",
                format!("{agents}/standing-orders.conf"),
            ),
            ("AGENT_ASK_PROPOSE_CMD", "agent-propose".into()),
            ("AGENT_ASK_STANDING_STAMP", format!("{state}/standing-pass")),
            // The asks the last daily batch listed (due.rs batch).
            ("AGENT_ASK_BATCH", format!("{state}/batch")),
            // mechanism: a guard on each check that reaches a host (seconds), no operator choice.
            ("AGENT_ASK_CHECK_TIMEOUT", "10".into()),
        ]
    }

    /// The settings, and ask-judge.conf's `conf` keys.
    pub fn load(conf: &[&str]) -> Result<Ctx, String> {
        let bin = local()?.join("bin");
        let r = bash(
            &["judge.sh", "panel-palette.sh", "fleet-hosts.sh"],
            Self::DUMP,
            conf,
            &Opt::quiet(),
        );
        if !r.ok() {
            return Err(format!(
                "could not read the shared libs' settings (exit {})",
                r.code
            ));
        }
        let mut vars: HashMap<String, String> = Self::defaults(&bin)
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
        for (k, v) in std::env::vars() {
            if k.starts_with("AGENT_ASK_") && (!v.is_empty() || !vars.contains_key(&k)) {
                vars.insert(k, v);
            }
        }
        let mut it = r.out.split('\0');
        while let (Some(k), Some(v)) = (it.next(), it.next()) {
            vars.insert(k.to_string(), v.to_string());
        }
        Ok(Ctx { vars })
    }

    /// A variable, empty when none is set.
    pub fn s(&self, k: &str) -> &str {
        self.vars.get(k).map_or("", String::as_str)
    }

    /// A whole number variable, `default` when it is empty or not one.
    pub fn n(&self, k: &str, default: i64) -> i64 {
        self.s(k).trim().parse().unwrap_or(default)
    }

    /// A conf key loaded by `load`, `default` when it is empty.
    pub fn conf(&self, k: &str, default: &str) -> String {
        let v = self.s(&format!("conf:{k}"));
        if v.is_empty() { default } else { v }.to_string()
    }
}

/// The `agent-queue ask-holds` read: the items held behind an ask, and whether the read worked.
/// An empty read must not show every queue-held ask as free, so a closer with no human acts only
/// when `read` is true.
pub struct Queue {
    pub read: bool,
    /// `(slug, ask id, releasing options)` each.
    pub holds: Vec<(String, String, String)>,
}

impl Queue {
    fn load(queue_cmd: &str) -> Queue {
        let r = run(&with(queue_cmd, &["ask-holds"]), &Opt::quiet());
        let holds = r
            .out
            .lines()
            .filter(|l| !l.is_empty())
            .map(|l| {
                let mut c = l.splitn(3, '\t');
                let mut next = || c.next().unwrap_or("").to_string();
                (next(), next(), next())
            })
            .collect();
        Queue {
            read: r.ok(),
            holds,
        }
    }

    /// Whether an active queue item is held behind ask `id`.
    pub fn waits(&self, id: &str) -> bool {
        self.holds.iter().any(|(_, a, _)| a == id)
    }
}

/// A run's settings, its clock and its queue read, shared by every step of one verb.
pub struct Env {
    pub ctx: Ctx,
    pub root: PathBuf,
    queue: OnceCell<Queue>,
}

impl Env {
    pub fn load(conf: &[&str]) -> Result<Env, String> {
        Ok(Env {
            ctx: Ctx::load(conf)?,
            root: agent_core::asks::root(),
            queue: OnceCell::new(),
        })
    }

    /// The clock, read each time: a judge call between two reads takes minutes.
    pub fn now(&self) -> i64 {
        clock::now()
    }

    /// The stamp an ask holds for now, `fmt.sh` `now_iso`.
    pub fn now_iso(&self) -> String {
        clock::local_iso(self.now())
    }

    /// Tell the boards the queue changed.
    pub fn changed(&self) {
        state::queue_changed(&self.root);
    }

    /// Close ask `id` as `status` with a reason; whether it closed.
    pub fn closed(&self, status: &str, id: &str, reason: &str) -> bool {
        state::close_ask(&self.root, status, id, &[reason.to_string()], self.now()).is_ok()
    }

    /// The queue read, once per run.
    pub fn queue(&self) -> &Queue {
        self.queue
            .get_or_init(|| Queue::load(self.ctx.s("AGENT_ASK_QUEUE_CMD")))
    }

    /// The ask in `file`; an empty one when it cannot be read.
    pub fn ask(&self, file: &Path) -> Ask {
        Ask::read(file).unwrap_or_default()
    }

    /// The file of ask `id`.
    pub fn find(&self, id: &str) -> Option<PathBuf> {
        find(&self.root, id)
    }

    /// Whether the runner switch `runner.<id>.ENABLED` is no (agentctl disable <id>).
    /// A malformed override row counts as off, as agentctl-run refuses the call on one.
    pub fn runner_off(&self, id: &str) -> bool {
        let agents = std::env::var("AGENTCTL_CONF_DIR")
            .ok()
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| {
                format!(
                    "{}/.config/agentctl/agents",
                    agent_core::session::home().display()
                )
            });
        let conf = format!("{agents}/{id}.conf");
        ok(
            &["settings.sh"],
            "settings_runner_enabled \"$1\" \"$2\"",
            &[id, &conf],
        )
        .as_deref()
            != Some("yes")
    }

    /// The sessions waiting on the ask, the asker first.
    pub fn sessions(&self, ask: &Ask) -> Vec<String> {
        sessions(ask)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_queue_holds_by_whole_id_from_one_read_and_an_unread_queue_holds_nothing() {
        use crate::test_util::{logging_stub, Scratch};
        let s = Scratch::new("holds");
        let q = Queue::load(&logging_stub(
            &s.0,
            0,
            "fix-menu\tK1\tyes|go\nship\tK1\t\nother\tK12\tok\n",
        ));
        assert!(q.read);
        assert!(q.waits("K1") && q.waits("K12"));
        assert!(!q.waits("K") && !q.waits("fix-menu"));
        assert_eq!(q.holds[1], ("ship".into(), "K1".into(), String::new()));
        let log = std::fs::read_to_string(s.0.join("stub.log")).unwrap();
        assert_eq!(log, "ask-holds\n");
        let dead = Queue::load(&logging_stub(&s.0, 1, ""));
        assert!(!dead.read && !dead.waits("K1"));
    }

    #[test]
    fn a_bridge_that_could_not_run_is_not_a_no() {
        assert!(Ran::none(EX_NO_RUN).failed());
        assert!(Ran::none(128 + 9).failed());
        assert!(!Ran::none(1).failed());
        assert!(!Ran::none(0).failed());
    }

    #[test]
    fn a_child_answers_on_stdout_and_reports_its_exit() {
        let r = run(
            &["sh", "-c", "cat; exit 3"],
            &Opt {
                stdin: Some("hello\n"),
                ..Opt::default()
            },
        );
        assert_eq!((r.code, r.out.as_str()), (3, "hello\n"));
        assert_eq!(plain(&["no-such-program-here"]).code, EX_NO_RUN);
    }

    #[test]
    fn a_command_line_splits_on_blanks_and_takes_more_words() {
        assert_eq!(
            with("agent-queue  --x", &["show"]),
            ["agent-queue", "--x", "show"]
        );
    }

    #[test]
    fn a_big_stdin_does_not_stall_a_child_that_answers_at_once() {
        let big = "x\n".repeat(400_000);
        let r = run(
            &["sh", "-c", "echo done"],
            &Opt {
                stdin: Some(&big),
                ..Opt::default()
            },
        );
        assert_eq!(r.out, "done\n");
    }
}
