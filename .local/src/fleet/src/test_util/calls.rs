//! Scripted program calls, the Rust twin of the bats stubs on PATH. While a test holds a [`Script`], every gh call
//! (`land::pr::gh`), every fleet tool verb (`kept::Call`, e.g. an `agent-land-store` op or `agent-queue show`) and every
//! other program run through `crate::output` or `land::gate::ctx::piped` (git, notes, forge-pr, comms-lint, by the
//! program's file name) made on its thread answers from the script in place of running, and agent-land's waits (`land::pr::pause`) return at once. Each call and each
//! wait is logged in order, as `<program> <args>` and `sleep <secs>`. A variable the script sets ([`Script::env`]) is
//! what `crate::var` reads on that thread, as a bats `VAR=x run` set it for one run; agent-land's handoffs store sits
//! under the script's `AGENT_STORE_DIR`. A thread with no script runs everything for real, so tests on other threads
//! are untouched.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};

/// One scripted answer: the exit, stdout and stderr.
#[derive(Clone)]
pub(crate) struct Reply {
    pub rc: i32,
    pub out: String,
    pub err: String,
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
        let reply = Reply {
            rc,
            out: out.into(),
            err: err.into(),
        };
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
    HELD.with(|h| {
        let mut h = h.borrow_mut();
        let st = h.as_mut()?;
        let line = std::iter::once(program)
            .chain(args.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" ");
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

/// The scripted answer to CMD as `crate::output` returns one, named by its program's file name; None when this thread
/// holds no script.
pub(crate) fn output(cmd: &std::process::Command) -> Option<std::process::Output> {
    use std::os::unix::process::ExitStatusExt;
    let path = std::path::Path::new(cmd.get_program());
    let program = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy();
    let args: Vec<String> = cmd
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let r = answer(&program, &args)?;
    Some(std::process::Output {
        status: std::process::ExitStatus::from_raw((r.rc & 0xff) << 8),
        stdout: r.out.into_bytes(),
        stderr: r.err.into_bytes(),
    })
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
        assert!(napped(60));
        s.env("AGENT_QUEUE_ITEM", "ship");
        assert_eq!(var("AGENT_QUEUE_ITEM").as_deref(), Some("ship"));
        assert_eq!(var("NOT_SCRIPTED"), None);
        assert_eq!(s.count("gh pr view 42"), 3);
        assert_eq!(s.sleeps(), ["sleep 60"]);
        drop(s);
        // NEGATIVE CONTROL: with no script held, nothing is answered and no wait is taken.
        assert!(answer("gh", &[]).is_none() && !napped(1) && var("AGENT_QUEUE_ITEM").is_none());
        assert!(output(&std::process::Command::new("true")).is_none());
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
    #[should_panic(expected = "an unscripted call: gh pr merge 42")]
    fn a_call_no_rule_answers_panics_naming_it() {
        let s = Script::new();
        s.ok("pr view", "OPEN");
        answer("gh", &crate::call::strs(&["pr", "merge", "42"]));
    }
}
