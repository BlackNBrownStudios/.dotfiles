//! Scripted program calls, the Rust twin of the bats stubs on PATH. While a test holds a [`Script`], every gh call
//! (`land::pr::gh`, its stdin logged after `<<< `), every fleet tool verb (`kept::Call`, e.g. an `agent-land-store` op),
//! every program run through `crate::output` or `land::gate::ctx::piped` (git, agent-core forge, comms-lint, agent-land's
//! `notes` board reads and closes, the caller read `agent-panel caller --json`, each logged by its file name) and unjam's y/N
//! (`tty <question>`) made on its thread answers from the script in place of running, and agent-land's waits
//! (`land::pr::pause`) return at once. Each call
//! and each wait is logged in order, as `<program> <args>` and `sleep <secs>`, and each line unjam prints as `> <line>`.
//! A variable the script sets ([`Script::env`]) is what `crate::var` reads on that thread, as a bats `VAR=x run` set it
//! for one run; a clock it sets ([`Script::clock`]) is what `crate::clock::now_f64` reads there, a
//! second on at each read; agent-land's handoffs store sits under the script's `AGENT_STORE_DIR`. A reply may also run a side
//! effect, as a stub that writes a file does (`gh run download`). A thread with no script runs everything for real, so
//! tests on other threads are untouched. A call a [`Script::real`] needle takes runs for real in its place.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

/// What a reply does before it answers, given the call's args.
type Effect = Rc<dyn Fn(&[String])>;

/// One scripted answer: the exit, stdout and stderr.
#[derive(Clone)]
pub(crate) struct Reply {
    pub rc: i32,
    pub out: String,
    pub err: String,
    effect: Option<Effect>,
}

/// The answers to calls whose line holds NEEDLE, in order; the last one repeats.
struct Rule {
    needle: String,
    replies: VecDeque<Reply>,
}

#[derive(Default)]
struct State {
    rules: Vec<Rule>,
    log: Vec<String>,
    env: HashMap<String, String>,
    real: Vec<String>,
    dir: Option<std::path::PathBuf>,
    clock: Option<i64>,
}

thread_local! {
    static HELD: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// The script this thread's calls answer from, until it drops.
pub(crate) struct Script(());

impl Script {
    pub(crate) fn new() -> Script {
        HELD.with(|h| *h.borrow_mut() = Some(State::default()));
        Script(())
    }

    /// A call whose line holds NEEDLE exits RC with OUT and ERR. A second answer for the same NEEDLE answers the call
    /// after; the last one repeats. The first rule added whose needle matches answers, so a narrower needle goes first.
    pub(crate) fn on(&self, needle: &str, rc: i32, out: &str, err: &str) -> &Script {
        self.add(
            needle,
            Reply {
                rc,
                out: out.into(),
                err: err.into(),
                effect: None,
            },
        )
    }

    /// A call whose line holds NEEDLE runs EFFECT with its args, then prints nothing and exits 0.
    pub(crate) fn effect(&self, needle: &str, effect: impl Fn(&[String]) + 'static) -> &Script {
        self.add(
            needle,
            Reply {
                rc: 0,
                out: String::new(),
                err: String::new(),
                effect: Some(Rc::new(effect)),
            },
        )
    }

    fn add(&self, needle: &str, reply: Reply) -> &Script {
        HELD.with(|h| {
            let mut h = h.borrow_mut();
            let st = h.as_mut().expect("a held script");
            match st.rules.iter_mut().find(|r| r.needle == needle) {
                Some(r) => r.replies.push_back(reply),
                None => st.rules.push(Rule {
                    needle: needle.into(),
                    replies: VecDeque::from([reply]),
                }),
            }
        });
        self
    }

    /// A call whose line holds NEEDLE prints OUT and exits 0.
    pub(crate) fn ok(&self, needle: &str, out: &str) -> &Script {
        self.on(needle, 0, out, "")
    }

    /// `crate::var(K)` reads V on this thread, "" being set and empty, until the script drops.
    pub(crate) fn env(&self, k: &str, v: &str) -> &Script {
        HELD.with(|h| {
            let mut h = h.borrow_mut();
            let st = h.as_mut().expect("a held script");
            st.env.insert(k.into(), v.into());
        });
        self
    }

    /// A call through `crate::output` whose line holds NEEDLE, and that no rule answers, runs for real (unlogged), in
    /// the script's dir ([`Script::dir`]) with its variables, so a test reads a scratch checkout with real git.
    pub(crate) fn real(&self, needle: &str) -> &Script {
        HELD.with(|h| {
            h.borrow_mut()
                .as_mut()
                .expect("a held script")
                .real
                .push(needle.into())
        });
        self
    }

    /// The calls [`Script::real`] runs start in DIR, as a bats `cd DIR` before `run` had it.
    pub(crate) fn dir(&self, dir: &std::path::Path) -> &Script {
        HELD.with(|h| h.borrow_mut().as_mut().expect("a held script").dir = Some(dir.into()));
        self
    }

    /// `crate::clock::now_f64` reads SECS on this thread, then a second more at each read after, until the script drops.
    pub(crate) fn clock(&self, secs: i64) -> &Script {
        HELD.with(|h| h.borrow_mut().as_mut().expect("a held script").clock = Some(secs));
        self
    }

    /// Every call and wait so far, in order.
    pub(crate) fn log(&self) -> Vec<String> {
        HELD.with(|h| {
            h.borrow()
                .as_ref()
                .map(|s| s.log.clone())
                .unwrap_or_default()
        })
    }

    /// How many logged lines hold NEEDLE.
    pub(crate) fn count(&self, needle: &str) -> usize {
        self.log().iter().filter(|l| l.contains(needle)).count()
    }

    /// Where the first logged line holding NEEDLE is and the last, for an order a test asserts; panics on none.
    pub(crate) fn span(&self, needle: &str) -> (usize, usize) {
        let log = self.log();
        let mut hits = log.iter().enumerate().filter(|(_, l)| l.contains(needle));
        let first = hits.next().map(|(i, _)| i).expect(needle);
        (first, hits.next_back().map_or(first, |(i, _)| i))
    }

    /// The lines printed so far (`said`), in order.
    pub(crate) fn said(&self) -> Vec<String> {
        let log = self.log();
        log.iter()
            .filter_map(|l| l.strip_prefix("> "))
            .map(str::to_string)
            .collect()
    }

    /// The waits so far, as `sleep <secs>` lines.
    pub(crate) fn sleeps(&self) -> Vec<String> {
        let log = self.log();
        log.into_iter()
            .filter(|l| l.starts_with("sleep "))
            .collect()
    }
}

impl Drop for Script {
    fn drop(&mut self) {
        HELD.with(|h| *h.borrow_mut() = None);
    }
}

/// The scripted answer to PROGRAM ARGS, None when this thread holds no script. A call no rule answers panics with
/// its line, so a test sees every call it did not expect.
pub(crate) fn answer(program: &str, args: &[String]) -> Option<Reply> {
    answer_in(program, args, None)
}

/// [`answer`] for a call fed INPUT on its stdin, logged after `<<< ` so a rule can tell two writes apart.
pub(crate) fn answer_in(program: &str, args: &[String], input: Option<&[u8]>) -> Option<Reply> {
    let reply = pick(program, args, input)?;
    if let Some(effect) = &reply.effect {
        effect(args);
    }
    Some(reply)
}

/// The reply a held script gives PROGRAM ARGS fed INPUT, logged; the borrow ends before its effect runs.
fn pick(program: &str, args: &[String], input: Option<&[u8]>) -> Option<Reply> {
    HELD.with(|h| {
        let mut h = h.borrow_mut();
        let st = h.as_mut()?;
        let mut line = std::iter::once(program)
            .chain(args.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" ");
        if let Some(input) = input {
            line = format!("{line} <<< {}", String::from_utf8_lossy(input));
        }
        st.log.push(line.clone());
        let Some(rule) = st.rules.iter_mut().find(|r| line.contains(&r.needle)) else {
            drop(h);
            panic!("an unscripted call: {line}");
        };
        Some(if rule.replies.len() > 1 {
            rule.replies.pop_front()?
        } else {
            rule.replies.front()?.clone()
        })
    })
}

/// The scripted output of CMD, logged as `<file name> <args>`, None when this thread holds no script or when no rule
/// answers CMD and a [`Script::real`] needle takes it, which places CMD to run for real.
pub(crate) fn ran(cmd: &mut std::process::Command) -> Option<std::process::Output> {
    use std::os::unix::process::ExitStatusExt;
    let path = std::path::Path::new(cmd.get_program());
    let name = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned();
    let args: Vec<String> = cmd
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    if real(cmd, &name, &args) {
        return None;
    }
    let r = answer(&name, &args)?;
    Some(std::process::Output {
        status: std::process::ExitStatus::from_raw((r.rc & 0xff) << 8),
        stdout: r.out.into_bytes(),
        stderr: r.err.into_bytes(),
    })
}

/// Whether this thread's script takes LINE, a line the code under test prints, logged as `> <line>`.
pub(crate) fn said(line: &str) -> bool {
    HELD.with(|h| {
        h.borrow_mut()
            .as_mut()
            .map(|st| st.log.push(format!("> {line}")))
            .is_some()
    })
}

/// Whether this thread holds a script.
pub(crate) fn held() -> bool {
    HELD.with(|h| h.borrow().is_some())
}

/// What this thread's script set K to, None when it holds no script or the script left K alone.
pub(crate) fn var(k: &str) -> Option<String> {
    HELD.with(|h| h.borrow().as_ref().and_then(|st| st.env.get(k).cloned()))
}

/// Whether this thread's script takes a move into DIR, logged as `cd <dir>`, in place of the process's: a test thread
/// never moves the cwd every other test reads.
pub(crate) fn entered(dir: &str) -> bool {
    HELD.with(|h| {
        h.borrow_mut()
            .as_mut()
            .map(|st| st.log.push(format!("cd {dir}")))
            .is_some()
    })
}

/// This thread's scripted clock, moved a second on, None when it holds no script or the script set no clock.
pub(crate) fn tick() -> Option<i64> {
    HELD.with(|h| {
        let mut h = h.borrow_mut();
        let at = h.as_mut()?.clock.as_mut()?;
        *at += 1;
        Some(*at - 1)
    })
}

/// Whether CMD, as PROGRAM ARGS, runs for real: no rule answers it and a [`Script::real`] needle takes it. If so CMD is
/// placed in the script's dir with its variables.
fn real(cmd: &mut std::process::Command, program: &str, args: &[String]) -> bool {
    HELD.with(|h| {
        let h = h.borrow();
        let Some(st) = h.as_ref() else {
            return false;
        };
        let line = std::iter::once(program)
            .chain(args.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" ");
        let take = !st.rules.iter().any(|r| line.contains(&r.needle))
            && st.real.iter().any(|n| line.contains(n.as_str()));
        if take {
            cmd.envs(&st.env);
            if let Some(d) = &st.dir {
                cmd.current_dir(d);
            }
        }
        take
    })
}

/// Whether this thread's script takes a wait of SECS, logged as `sleep <secs>`, in place of sleeping.
pub(crate) fn napped(secs: u64) -> bool {
    HELD.with(|h| {
        h.borrow_mut()
            .as_mut()
            .map(|st| st.log.push(format!("sleep {secs}")))
            .is_some()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_script_answers_in_order_repeats_its_last_and_logs_each_call() {
        let s = Script::new();
        s.ok("pr view", "OPEN").ok("pr view", "MERGED");
        let call = |a: &[&str]| answer("gh", &crate::call::strs(a)).unwrap().out;
        assert_eq!(call(&["pr", "view", "42"]), "OPEN");
        assert_eq!(call(&["pr", "view", "42"]), "MERGED");
        assert_eq!(call(&["pr", "view", "42"]), "MERGED");
        assert!(napped(60) && held());
        s.env("AGENT_QUEUE_ITEM", "ship");
        assert_eq!(var("AGENT_QUEUE_ITEM").as_deref(), Some("ship"));
        assert_eq!(var("NOT_SCRIPTED"), None);
        assert_eq!(s.count("gh pr view 42"), 3);
        assert_eq!(s.sleeps(), ["sleep 60"]);
        assert_eq!(tick(), None);
        s.clock(100);
        assert_eq!(
            (crate::clock::now_f64(), crate::clock::now_f64()),
            (100.0, 101.0)
        );
        drop(s);
        // NEGATIVE CONTROL: with no script held, nothing is answered, no wait is taken and the clock is the wall's.
        assert!(
            answer("gh", &[]).is_none()
                && !napped(1)
                && !said("x")
                && !held()
                && var("AGENT_QUEUE_ITEM").is_none()
        );
        assert!(tick().is_none() && crate::clock::now_f64() > 1.7e9);
        assert!(ran(&mut std::process::Command::new("true")).is_none());
    }

    #[test]
    fn a_program_run_through_output_answers_by_its_file_name_with_its_exit() {
        let s = Script::new();
        s.on("notes ptask game done", 1, "", "board locked\n");
        let mut cmd = std::process::Command::new("/usr/local/bin/notes");
        cmd.args(["ptask", "game", "done", "x"]);
        let o = crate::output(&mut cmd).unwrap();
        assert_eq!(
            (o.status.code(), o.stderr),
            (Some(1), b"board locked\n".to_vec())
        );
        assert_eq!(s.log(), ["notes ptask game done x"]);
    }

    #[test]
    fn a_calls_input_is_logged_after_it_and_a_printed_line_is_said() {
        let s = Script::new();
        s.ok("<<< on", "1").ok("<<< off", "0");
        let put = |body: &str| {
            answer_in(
                "gh",
                &crate::call::strs(&["api", "-X", "PUT"]),
                Some(body.as_bytes()),
            )
            .unwrap()
            .out
        };
        assert_eq!((put("on"), put("off")), ("1".to_string(), "0".to_string()));
        assert!(said("bypass: off"));
        assert_eq!(s.said(), ["bypass: off"]);
        assert_eq!(s.log()[0], "gh api -X PUT <<< on");
    }

    #[test]
    fn an_effect_runs_with_the_calls_args_before_it_answers() {
        let s = Script::new();
        let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
        let into = Rc::clone(&seen);
        s.effect("run download", move |a| into.borrow_mut().push(a.join(" ")));
        let got = answer("gh", &crate::call::strs(&["run", "download", "11"])).unwrap();
        assert_eq!((got.rc, got.out.as_str()), (0, ""));
        assert_eq!(*seen.borrow(), ["run download 11"]);
    }

    #[test]
    #[should_panic(expected = "an unscripted call: gh pr merge 42")]
    fn a_call_no_rule_answers_panics_naming_it() {
        let s = Script::new();
        s.ok("pr view", "OPEN");
        answer("gh", &crate::call::strs(&["pr", "merge", "42"]));
    }
}
