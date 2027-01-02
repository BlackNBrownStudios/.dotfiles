//! What the verbs reach outside the ask files: a child process, a shared bash file run as a program
//! (what stays bash in `.local/lib` and `.local/bin`), and agent-ask's settings: each default's one home is
//! `Ctx::defaults` here, and a lib's own values are read from that lib.

use super::state;
use crate::store::{drop, set};
use agent_core::asks::{find, Ask};
use fleet_base::clock;
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The exit a child that could not start gives, as a shell does.
pub const EX_NO_RUN: i32 = 127; // mechanism: sh's command-not-found exit
/// The lowest exit that says the program did not run, not that it answered no.
const EX_UNRUN: i32 = 126; // mechanism: sh's found-but-not-executable exit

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

    /// The program did not run, so it answered nothing: no shell or no such file (127), a lib it
    /// sources would not load (127), not runnable (126), or a signal ended it (128 and up). One that
    /// ran answers below that.
    pub fn failed(&self) -> bool {
        self.code >= EX_UNRUN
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

/// Run `words` (a program and its arguments); stdout captured, stderr passed through unless quiet. A test's held
/// script answers it as it answers `fleet_base::output` (test_util::calls).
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
    #[cfg(test)]
    if let Some(o) = fleet_base::test_util::calls::ran(&mut cmd) {
        return ran_of(o);
    }
    let Ok(mut child) = fleet_base::spawn(&mut cmd) else {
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
    done.map_or(Ran::none(EX_NO_RUN), ran_of)
}

/// A finished child's exit (128 plus the signal that killed it), stdout and stderr.
pub(crate) fn ran_of(o: std::process::Output) -> Ran {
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

/// Run the shared bash file `rel` (`lib/mem0.sh`, under this checkout's `.local`) as a program, so what stays bash keeps one home.
pub fn shared(rel: &str, args: &[&str], o: &Opt) -> Ran {
    let file = match fleet_base::checkout::local() {
        Ok(l) => l.join(rel).to_string_lossy().into_owned(),
        Err(e) => {
            eprintln!("agent-ask: {e}");
            return Ran::none(EX_NO_RUN);
        }
    };
    let mut words = vec!["bash", file.as_str()];
    words.extend_from_slice(args);
    run(&words, o)
}

/// mem0's one caller in the crate: `lib/mem0.sh` run as a program (it reads MEM0_BASE_URL and the key
/// from the private overlay, so the URL never enters this repo), or `lib`, a copy a test names.
pub fn mem0(lib: Option<&str>, args: &[&str], o: &Opt) -> Ran {
    match lib {
        Some(f) => {
            let mut words = vec!["bash", f];
            words.extend_from_slice(args);
            run(&words, o)
        }
        None => shared("lib/mem0.sh", args, o),
    }
}

/// A lifted hold starts back what it held: the wake, and a touch of fleet-dispatch's promote wake
/// (DISPATCH_PROMOTE_WAKE, else the notes state's board.changed), which fleet-promote.path watches, so the board
/// rows it readies are promoted now. Best effort, as the wake is.
pub fn dispatch_release_wake(why: &str) {
    crate::wake_signal::wake(why);
    let f = agent_core::paths::state_dir("DISPATCH_PROMOTE_WAKE", "notes/board.changed");
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::File::options()
        .create(true)
        .append(true)
        .open(&f)
        .and_then(|w| w.set_modified(std::time::SystemTime::now()));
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

/// A time as the UTC stamp an ask keeps; None when the clock cannot read it.
pub fn utc_of(spec: &str) -> Option<String> {
    clock::epoch_of(spec).map(clock::utc_z)
}

/// The conf keys the verbs read: ask-judge.conf's ([`crate::judge::conf`]).
pub const CONF: &[&str] = &[
    "DELAY_RULES",
    "GRACE_RULES",
    "PROMPT",
    "STANDING_BAR",
    "STANDING_DAYS",
];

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

/// agent-ask's settings: each `AGENT_ASK_*` from the environment when set and not empty, else its
/// default in `defaults.conf`, the constants the verbs share, and what the shared libs own (the
/// judge's levels and hard stops, the call ledger, this host, the panel palette, ask-judge.conf's
/// keys), each read where it lives.
pub struct Ctx {
    vars: HashMap<String, String>,
}

impl Ctx {
    /// Each setting's default, from `defaults.conf` with its `{name}` paths filled in. `bin` is
    /// `.local/bin`.
    fn defaults(bin: &Path) -> Vec<(String, String)> {
        let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let home = env("HOME").unwrap_or_default();
        let local = bin.parent().unwrap_or(bin).to_string_lossy().into_owned();
        let paths = vec![
            (
                "state".to_string(),
                format!("{home}/.local/state/agent-ask"),
            ),
            ("local".to_string(), local),
            ("bin".to_string(), bin.to_string_lossy().into_owned()),
            (
                "agents".to_string(),
                env("AGENTCTL_CONF_DIR")
                    .unwrap_or_else(|| format!("{home}/.config/agentctl/agents")),
            ),
            (
                "dispatch".to_string(),
                env("FLEET_DISPATCH_STATE")
                    .unwrap_or_else(|| format!("{home}/.local/state/agentctl/dispatch")),
            ),
            (
                "home_config".to_string(),
                env("HOME_CONFIG").unwrap_or_else(|| format!("{home}/dev/home/home-config")),
            ),
            (
                "lessons".to_string(),
                agent_core::store::path("lessons")
                    .to_string_lossy()
                    .into_owned(),
            ),
            ("home".to_string(), home),
        ];
        parse_defaults(DEFAULTS, paths)
    }

    /// The settings, and ask-judge.conf's `conf` keys.
    pub fn load(conf: &[&str]) -> Result<Ctx, String> {
        let bin = fleet_base::checkout::local()?.join("bin");
        let mut vars: HashMap<String, String> = Self::defaults(&bin).into_iter().collect();
        for (k, v) in std::env::vars() {
            if k.starts_with("AGENT_ASK_") && (!v.is_empty() || !vars.contains_key(&k)) {
                vars.insert(k, v);
            }
        }
        use agent_core::shlib::{colour, judge_words};
        let shared = [
            ("EX_BUDGET", fleet_base::EX_TEMPFAIL.to_string()),
            ("JUDGE_HARD_STOPS", judge_words("HARD_STOPS")),
            ("JUDGE_HUMAN_CRITERIA", judge_words("HUMAN_CRITERIA")),
            ("JUDGE_LEVELS", judge_words("LEVELS")),
            ("FLEET_HOST", crate::hosts::this_host()),
            (
                "AGENTCTL_CALLS",
                crate::calls::path().to_string_lossy().into_owned(),
            ),
        ];
        let palette =
            ["C_BOLD", "C_DIM", "C_INP", "C_SEL", "C_ERR", "C_OFF"].map(|c| (c, colour(c)));
        for (k, v) in shared.into_iter().chain(palette) {
            vars.insert(k.to_string(), v);
        }
        for k in conf {
            vars.insert(format!("conf:{k}"), crate::judge::conf(k, ""));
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

/// Every setting's default, the content of agent-ask's tuning: data, not code.
const DEFAULTS: &str = include_str!("defaults.conf");

/// `KEY=value` lines (`#` comments and blank lines skipped; a value in double quotes keeps its
/// edge spaces), each `{name}` filled from `known`, which starts as the paths and gains each key
/// as it is read. An unknown `{name}` stays as written.
fn parse_defaults(text: &str, mut known: Vec<(String, String)>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in text
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let v = v
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .unwrap_or(v);
        let v = known
            .iter()
            .fold(v.to_string(), |v, (n, x)| v.replace(&format!("{{{n}}}"), x));
        known.push((k.to_string(), v.clone()));
        out.push((k.to_string(), v));
    }
    out
}

/// The `agent-queue ask-holds` read: the items held behind an ask, the items carrying one as their merge
/// ask, and whether the read worked.
/// An empty read must not show every queue-held ask as free, so a closer with no human acts only
/// when `read` is true.
pub struct Queue {
    pub read: bool,
    /// `(slug, ask id, releasing options)` each.
    pub holds: Vec<(String, String, String)>,
    /// `(slug, ask id)` each: an item that records the ask as its `merge_ask`, so it carries the answer
    /// (dispatch reads the approve from the ask) without being held on it.
    pub carries: Vec<(String, String)>,
}

impl Queue {
    fn load(queue_cmd: &str) -> Queue {
        let r = run(&with(queue_cmd, &["ask-holds"]), &Opt::quiet());
        let (mut holds, mut carries) = (Vec::new(), Vec::new());
        for l in r.out.lines().filter(|l| !l.is_empty()) {
            let mut c = l.splitn(4, '\t');
            let mut next = || c.next().unwrap_or("").to_string();
            let (slug, ask, opts, kind) = (next(), next(), next(), next());
            if kind == "merge_ask" {
                carries.push((slug, ask));
            } else {
                holds.push((slug, ask, opts));
            }
        }
        Queue {
            read: r.ok(),
            holds,
            carries,
        }
    }

    /// The item that carries ask `id`'s answer as its merge ask, if one does.
    pub fn carrier(&self, id: &str) -> Option<&str> {
        self.carries
            .iter()
            .find(|(_, a)| a == id)
            .map(|(slug, _)| slug.as_str())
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
    /// The asks an open board row is gated on; None inside when the board could not be read.
    gates: OnceCell<Option<HashSet<String>>>,
}

impl Env {
    pub fn load(conf: &[&str]) -> Result<Env, String> {
        Ok(Env {
            ctx: Ctx::load(conf)?,
            root: agent_core::asks::root(),
            queue: OnceCell::new(),
            gates: OnceCell::new(),
        })
    }

    /// An env over `root` with exactly `vars` set, for a unit test.
    #[cfg(test)]
    pub fn for_test(root: PathBuf, vars: &[(&str, &str)]) -> Env {
        Env {
            ctx: Ctx {
                vars: vars
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
            },
            root,
            queue: OnceCell::new(),
            gates: OnceCell::new(),
        }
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

    /// Close ask `id` as `status` with a reason, stamped as agent-ask's own close; whether it
    /// closed.
    pub fn closed(&self, status: &str, id: &str, reason: &str) -> bool {
        let reason = [reason.to_string()];
        state::close_ask(&self.root, status, (id, "agent-ask"), &reason, self.now()).is_ok()
    }

    /// The queue read, once per run.
    pub fn queue(&self) -> &Queue {
        self.queue
            .get_or_init(|| Queue::load(self.ctx.s("AGENT_ASK_QUEUE_CMD")))
    }

    /// Whether an open board row is gated `#ask/<id>` on ask `id`; None when the board could not be
    /// read. The board is read once per run, and only when some ask needs it.
    pub fn gated(&self, id: &str) -> Option<bool> {
        let gates = self
            .gates
            .get_or_init(|| super::board::open_gates(self.ctx.s("AGENT_ASK_NOTES_CMD")))
            .as_ref()?;
        Some(gates.contains(&id.to_lowercase()))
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
    /// A malformed override row counts as off, as agentctl-run refuses the call on one; with no
    /// readable registry the conf's ENABLED line decides, as `agent-core settings runner-enabled` does.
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
        let conf = std::path::Path::new(&conf);
        let on = match fleet_base::checkout::settings() {
            Ok(s) => s.runner_enabled(id, conf),
            Err(e) => {
                eprintln!(
                    "agent-ask: the settings registry is unreadable ({e}), so {}'s ENABLED line decides runner.{id}.ENABLED",
                    conf.display()
                );
                Some(agent_core::settings::conf_enabled(conf))
                    .filter(|v| !v.is_empty())
                    .unwrap_or_else(|| "yes".into())
            }
        };
        on != "yes"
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
    fn a_finished_child_reads_its_exit_or_128_plus_its_signal() {
        use std::os::unix::process::ExitStatusExt;
        let out = |raw| std::process::Output {
            status: std::process::ExitStatus::from_raw(raw),
            stdout: b"o".to_vec(),
            stderr: b"e".to_vec(),
        };
        let r = ran_of(out(3 << 8));
        assert_eq!((r.code, r.out.as_str(), r.err.as_str()), (3, "o", "e"));
        assert_eq!(ran_of(out(9)).code, 137, "killed by signal 9");
    }

    #[test]
    fn defaults_fill_paths_and_earlier_keys_and_keep_quoted_edge_spaces() {
        let paths = vec![("home".to_string(), "/h".to_string())];
        let got = parse_defaults(
            "# a comment\n\nA=x y\nB={A} z\nC={home}/c\nD=\" t \"\nE={nope}\nno equals\n",
            paths,
        );
        let want = [
            ("A", "x y"),
            ("B", "x y z"),
            ("C", "/h/c"),
            ("D", " t "),
            ("E", "{nope}"),
        ];
        assert_eq!(got, want.map(|(k, v)| (k.to_string(), v.to_string())));
        // The shipped file: every key once, each `{name}` filled.
        let real = Ctx::defaults(Path::new("/l/bin"));
        let mut keys: Vec<&str> = real.iter().map(|(k, _)| k.as_str()).collect();
        let n = keys.len();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), n, "a key twice in defaults.conf");
        for (k, v) in &real {
            assert!(!v.contains('{'), "{k} keeps an unfilled name: {v}");
        }
        let get = |k: &str| real.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("TIMED_OUT"), Some("the judge call timed out after "));
        assert_eq!(
            get("AGENT_ASK_CAPABILITIES_DOC"),
            Some("/l/src/docs/capabilities.md")
        );
        assert!(
            get("VERDICT_KEYS").unwrap().starts_with("judge_rule ")
                && get("VERDICT_KEYS").unwrap().ends_with(" judge_human_said")
        );
    }

    #[test]
    fn the_queue_holds_by_whole_id_from_one_read_and_an_unread_queue_holds_nothing() {
        use fleet_base::test_util::{logging_stub, Scratch};
        let s = Scratch::new("holds");
        let q = Queue::load(&logging_stub(
            &s.0,
            0,
            "fix-menu\tK1\tyes|go\nship\tK1\t\nother\tK12\tok\nreview\tM1\t\tmerge_ask\n",
        ));
        assert!(q.read);
        // A merge ask's item carries it and is not held on it.
        assert_eq!(q.carrier("M1"), Some("review"));
        assert!(!q.waits("M1") && q.carrier("K1").is_none());
        assert_eq!(q.holds.len(), 3);
        assert!(q.waits("K1") && q.waits("K12"));
        assert!(!q.waits("K") && !q.waits("fix-menu"));
        assert_eq!(q.holds[1], ("ship".into(), "K1".into(), String::new()));
        let log = std::fs::read_to_string(s.0.join("stub.log")).unwrap();
        assert_eq!(log, "ask-holds\n");
        let dead = Queue::load(&logging_stub(&s.0, 1, ""));
        assert!(!dead.read && !dead.waits("K1"));
    }

    #[test]
    fn a_program_that_could_not_run_is_not_a_no() {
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
        assert_eq!(
            run(&["no-such-program-here"], &Opt::default()).code,
            EX_NO_RUN
        );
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
