//! What the judge, due and park ports reach outside the ask files: a child process, the bash entry
//! as a library (the functions that stay bash until their own ports), and the entry's own
//! configuration, read once from it so no default has a second home here.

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
    /// entry would not load so the function was not found (127), the script was not runnable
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

/// The bash entry this binary sits beside (`<checkout>/.local/src/agent-ask/agent-ask`), resolved
/// from the binary itself as the front resolves it.
fn entry() -> Result<PathBuf, String> {
    let exe = crate::front::own_exe().map_err(|e| format!("cannot resolve its own path: {e}"))?;
    crate::front::bash_dir(&exe, "agent-ask").map(|d| d.join("agent-ask"))
}

/// Run `script` in a bash that has sourced the agent-ask entry, which defines every function it
/// has without running a verb. `args` are `$1`... of the script. A function that stays bash (the
/// answer, the session reads, the shared libs) is called this way, so it keeps one home.
pub fn bash(script: &str, args: &[&str], o: &Opt) -> Ran {
    let entry = match entry() {
        Ok(e) => e,
        Err(e) => {
            eprintln!("agent-ask: {e}");
            return Ran::none(EX_NO_RUN);
        }
    };
    let entry = entry.to_string_lossy().into_owned();
    let body = format!(". \"$1\"; shift; {script}");
    let mut words = vec!["bash", "-c", body.as_str(), "bash", entry.as_str()];
    words.extend_from_slice(args);
    run(&words, o)
}

/// `bash` with the stderr kept and nothing on stdin.
pub fn bash_fn(script: &str, args: &[&str]) -> Ran {
    bash(script, args, &Opt::default())
}

/// What a bridged function printed, trimmed of its trailing newline, when it succeeded.
pub fn ok(script: &str, args: &[&str]) -> Option<String> {
    let r = bash(script, args, &Opt::default());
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
pub fn probe(script: &str, args: &[&str]) -> Probe {
    let r = bash(script, args, &Opt::default());
    if r.ok() {
        Probe::Yes(r.out.trim_end_matches('\n').to_string())
    } else if r.failed() {
        Probe::Failed
    } else {
        Probe::No
    }
}

/// A bash yes-or-no reader (exit 0 with its words, 1 for no): Ok(Some(words)), Ok(None), or the
/// exit code when it could not answer, which a guard must read as a refusal, never as a no. Stricter
/// than `probe`, which reads any exit under the bridge's as a no: the human-floor guards need this one.
pub fn reads(script: &str, args: &[&str]) -> Result<Option<String>, i32> {
    let r = bash(script, args, &Opt::default());
    match r.code {
        0 => Ok(Some(r.out.trim_end_matches('\n').to_string())),
        1 => Ok(None),
        c => Err(c),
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

/// The conf keys the ports read from the entry: ask-judge.conf's, by `judge_conf`.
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

/// The entry's variables the ports read, and the conf keys asked for, taken in one bash. A default
/// lives in the entry (`: "${AGENT_ASK_X:=...}"`), never here.
pub struct Ctx {
    vars: HashMap<String, String>,
}

impl Ctx {
    const DUMP: &'static str = r#"
for v in ASKS_ROOT ASK_SELF ASK_BIN EX_BUDGET JUDGE_KILL_WAIT VERDICT_FIELDS VERDICT_KEYS TIMED_OUT AGAIN REOPEN_RESUME JUDGE_HARD_STOPS JUDGE_LEVELS FLEET_HOST GH_CHECK AGENTCTL_CALLS C_BOLD C_DIM C_INP C_SEL C_ERR C_OFF $(compgen -A variable -- AGENT_ASK_); do
  printf '%s\0%s\0' "$v" "${!v-}"
done
for k in "$@"; do printf '%s\0%s\0' "conf:$k" "$(judge_conf "$k" "")"; done"#;

    /// The entry's variables, and ask-judge.conf's `conf` keys (AGENT_ASK_<key> in the
    /// environment first, as `judge_conf` reads them).
    pub fn load(conf: &[&str]) -> Result<Ctx, String> {
        let r = bash(Self::DUMP, conf, &Opt::quiet());
        if !r.ok() {
            return Err(format!(
                "could not read the bash entry's settings (exit {})",
                r.code
            ));
        }
        let mut vars = HashMap::new();
        let mut it = r.out.split('\0');
        while let (Some(k), Some(v)) = (it.next(), it.next()) {
            vars.insert(k.to_string(), v.to_string());
        }
        Ok(Ctx { vars })
    }

    /// A variable, empty when the entry sets none.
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
    pub fn runner_off(&self, id: &str) -> bool {
        bash_fn("ask_runner_off \"$1\"", &[id]).ok()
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
