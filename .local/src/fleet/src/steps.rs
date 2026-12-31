//! `agentctl-steps [STEPS]`: run one runner's steps in order, each with its own outcome, then the runner's.
//!
//! A runner is one job class on one cadence, and each source or pass of that class is a step of it
//! (standards.md, the runner rule). The conf lists them as `STEPS='<step>=<command> [args]; ...'`; a
//! command is a PATH name plus plain words, no shell. Every step runs, in order, whatever the one before
//! it did: a later step may read what an earlier one wrote, and one failing source must not hide the
//! others. Under agentctl each step runs as `AGENTCTL_NAME=<step>`, so the outcome it declares lands in
//! its own state dir (`<state>/<step>/last-outcome` and `activity.log`). A step that declares none is
//! STALLED, BLOCKED on exit 75 or FAILED on another non-zero exit, and one that declares WORKED or NOOP
//! but exits non-zero is overruled the same way. The runner's word is the worst step's (FAILED, STALLED,
//! BLOCKED, WORKED, NOOP in that order), its words name each step, and its reason is the reasons of the
//! steps at that word, so a hold keeps the step's own reason (the budget gate's unhold, [`fleet_store::proof`],
//! matches it). A bad runner pass's bad_streak is its longest bad step's, not one more than its own last
//! count. Run by hand (no `AGENTCTL_NAME`), nothing is recorded and a step's word is its exit code.
//! Exit: 0 for WORKED or NOOP, 75 for BLOCKED (a held gate, not a failed unit), 1 otherwise, 2 for a bad
//! STEPS or STEP_TIMEOUT.

use agent_core::verdicts;
use fleet_base::text::cat;
use fleet_store::proof::{self, Env};
use std::fs;
use std::process::Command;

const TOOL: &str = "agentctl-steps";
/// A hung step must not hold up the ones after it: each runs under timeout(1) for STEP_TIMEOUT seconds
/// (the conf may set it), and one that runs past it is FAILED, saying so.
const STEP_TIMEOUT: &str = "3600"; // measured: 6x the longest step on 2026-11-19, token-usage at 587 s
/// Seconds timeout(1) gives a step that ignored its TERM before KILL.
const KILL_AFTER: &str = "60"; // mechanism: the grace a step's own cleanup gets
/// timeout(1)'s exit for a command that ran past its limit.
const TIMED_OUT: i32 = 124; // mechanism: coreutils timeout(1), EXIT STATUS

/// One step: its name and its command words.
#[derive(Debug, PartialEq)]
pub struct Step {
    pub name: String,
    pub argv: Vec<String>,
}

/// The STEPS list as steps, or why it does not read. `runner` is the runner's own name, which no step
/// may share: they would share one state dir.
pub fn parse(steps: &str, runner: &str) -> Result<Vec<Step>, String> {
    if steps.chars().all(|c| c.is_whitespace() || c == ';') {
        return Err("no STEPS: the conf lists them as STEPS='<step>=<command> [args]; ...'".into());
    }
    let mut out: Vec<Step> = Vec::new();
    for part in steps.split(';').map(str::trim).filter(|p| !p.is_empty()) {
        let (name, cmd) = part.split_once('=').unwrap_or((part, ""));
        if !(name_ok(name) && !cmd.is_empty()) {
            return Err(format!(
                "bad step '{part}': each is <step>=<command> [args], the step a lowercase name"
            ));
        }
        if name == runner {
            return Err(format!(
                "step '{name}' has the runner's name: they would share one state dir"
            ));
        }
        if out.iter().any(|s| s.name == name) {
            return Err(format!("step '{name}' is listed twice"));
        }
        out.push(Step {
            name: name.into(),
            argv: cmd.split_whitespace().map(String::from).collect(),
        });
    }
    Ok(out)
}

/// `^[a-z0-9][a-z0-9-]*$`.
fn name_ok(n: &str) -> bool {
    let ok = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    n.bytes().next().is_some_and(ok) && n.bytes().all(|c| ok(c) || c == b'-')
}

/// How bad a step's word is; the runner takes the highest. The classes are agent-proof.sh's (fleet-states
/// `agent-verdicts`); within one, FAILED is worse than STALLED and WORKED than NOOP. A word that is no verdict
/// ranks as FAILED.
pub fn rank(word: &str) -> u8 {
    if verdicts::is_wait(word) {
        2
    } else if !verdicts::is_verdict(word) || word == "FAILED" {
        4
    } else if verdicts::is_bad(word) {
        3
    } else {
        u8::from(word == "WORKED")
    }
}

/// A verdict that says the pass did its work: neither bad nor waiting.
fn good(word: &str) -> bool {
    verdicts::is_verdict(word) && !verdicts::is_bad(word) && !verdicts::is_wait(word)
}

/// The words of the step's newest outcome line, without its stamp and word.
fn step_words(env: &Env, step: &str) -> String {
    let log = cat(env.dir(step).join("activity.log")).unwrap_or_default();
    let Some(line) = log.lines().rev().find(|l| l.contains(" outcome=")) else {
        return String::new();
    };
    let rest = line.split_once(" outcome=").map_or("", |(_, r)| r);
    rest.split_once(' ').map_or("", |(_, w)| w).to_string()
}

/// A step's words as the runner's reason: what follows its `why: `, else all of them.
pub fn why_of(words: &str) -> &str {
    words.split_once("why: ").map_or(words, |(_, w)| w)
}

struct Run<'a> {
    env: Env,
    runner: &'a str,
    limit: String,
}

impl Run<'_> {
    fn exit_words(&self, rc: i32) -> String {
        if rc == TIMED_OUT {
            format!("ran past STEP_TIMEOUT={}s", self.limit)
        } else {
            format!("exit {rc}")
        }
    }

    /// The step's command under timeout(1), as `name` when a runner records it; its exit as bash reads it.
    fn spawn(&self, step: &Step, as_name: Option<&str>) -> i32 {
        let mut c = Command::new("timeout");
        c.args(["-k", KILL_AFTER, &self.limit])
            .args(&step.argv)
            .env("STEP_TIMEOUT", &self.limit);
        if let Some(n) = as_name {
            c.env("AGENTCTL_NAME", n);
        }
        match fleet_base::status(&mut c) {
            Ok(s) => fleet_base::rc_of(s),
            Err(e) => {
                eprintln!("{TOOL}: timeout: {e}");
                127
            }
        }
    }

    /// The step's verdict and words, its outcome recorded in its own state dir.
    fn recorded(&self, step: &Step) -> (String, String) {
        let name = step.name.as_str();
        let dir = self.env.dir(name);
        let _ = fs::create_dir_all(&dir);
        proof::streak_carry(&self.env, name);
        let prev = cat(dir.join("bad_streak"));
        let seed = dir.join("last-outcome");
        agent_core::files::report_write(&seed, fs::write(&seed, "PENDING"));
        let rc = self.spawn(step, Some(name));
        let by_rc = match rc {
            0 => None,
            75 => Some("BLOCKED"),
            _ => Some("FAILED"),
        };
        let declared = cat(dir.join("last-outcome")).unwrap_or_default();
        let word = match declared.as_str() {
            "PENDING" => {
                let w = by_rc.unwrap_or("STALLED");
                let why = format!("declared no outcome ({})", self.exit_words(rc));
                proof::outcome(&self.env, name, w, &why, &[]);
                w.to_string()
            }
            // The declared word ended the step's count; the overrule says the pass was not good, so the
            // count it ended goes back first, and FAILED adds to it as for any bad pass.
            w if good(w) => match by_rc {
                None => declared.clone(),
                Some(w) => {
                    if let Some(p) = prev.filter(|p| !p.is_empty()) {
                        let streak = dir.join("bad_streak");
                        agent_core::files::report_write(&streak, fs::write(&streak, p));
                    }
                    let why = format!("declared {declared}, then exited {rc}");
                    proof::outcome(&self.env, name, w, &why, &[]);
                    w.to_string()
                }
            },
            w if verdicts::is_verdict(w) => declared.clone(),
            _ => {
                let why = format!("left '{declared}' as its outcome, not a verdict (exit {rc})");
                proof::outcome(&self.env, name, "FAILED", &why, &[]);
                "FAILED".into()
            }
        };
        println!("{TOOL}: {name}: exit {rc}, {word}");
        (word, step_words(&self.env, name))
    }

    /// A step run by hand: its word is its exit code.
    fn by_hand(&self, step: &Step) -> (String, String) {
        let rc = self.spawn(step, None);
        let word = match rc {
            0 => "WORKED",
            75 => "BLOCKED",
            _ => "FAILED",
        };
        println!("{TOOL}: {}: exit {rc}, {word}", step.name);
        (word.into(), self.exit_words(rc))
    }

    /// A bad runner pass's streak is its longest bad step's, not one more than the runner's last: each
    /// step counts its own, and two steps failing once on two nights are no fault held for two passes
    /// (nightly-measure paged on exactly that, 2026-12-13, ar-2940). A step with no count reads as one.
    /// The runner's one outcome over every step: the worst word, each step's words, and the reasons that set it.
    fn report(&self, done: &[(&Step, String, String)], worst: &str) {
        let joined = done
            .iter()
            .map(|(s, w, ws)| match ws.is_empty() {
                true => format!("{} {w}", s.name),
                false => format!("{} {w}: {ws}", s.name),
            })
            .collect::<Vec<_>>()
            .join("; ");
        // A bad runner word carries the reasons of the steps that set it, word for word, so a hold's
        // held_why is the step's own reason.
        let whys: Vec<String> = match worst {
            w if good(w) => vec![],
            _ => done
                .iter()
                .filter(|(_, w, _)| w == worst)
                .map(|(_, _, ws)| why_of(ws).to_string())
                .filter(|w| !w.is_empty())
                .collect(),
        };
        let mut env = self.env.clone();
        env.bad_streak = self.streak(done).to_string();
        proof::report(&env, self.runner, worst, &joined, &whys);
    }

    fn streak(&self, done: &[(&Step, String, String)]) -> u64 {
        done.iter()
            .filter(|(_, w, _)| w == "FAILED" || w == "STALLED")
            .map(|(s, _, _)| {
                cat(self.env.dir(&s.name).join("bad_streak"))
                    .filter(|v| !v.starts_with('0') && fleet_base::ere::digits(v))
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(1)
            })
            .max()
            .unwrap_or(0)
    }
}

/// STEP_TIMEOUT from the environment, else the runner's conf line, else the default.
fn step_timeout(runner: &str) -> String {
    // A hand run has no unit environment, so it reads the runner's conf line, as the timer run's
    // EnvironmentFile does.
    let mut limit = fleet_base::var("STEP_TIMEOUT");
    if limit.is_empty() && !runner.is_empty() {
        limit = agent_core::conf::runner_value(runner, "STEP_TIMEOUT").unwrap_or_default();
    }
    if limit.is_empty() {
        limit = STEP_TIMEOUT.into();
    }
    limit
}

pub fn main(args: &[String]) -> i32 {
    let mut env = Env::from_env();
    env.bad_streak.clear();
    let runner = env.name.clone();
    let die = |env: &Env, msg: &str| -> i32 {
        eprintln!("{TOOL}: {msg}");
        if !runner.is_empty() {
            proof::outcome(env, &runner, "FAILED", msg, &[]);
        }
        2
    };
    let limit = step_timeout(&runner);
    if limit.starts_with('0') || !fleet_base::ere::digits(&limit) {
        return die(
            &env,
            &format!("STEP_TIMEOUT='{limit}' is not a whole number of seconds"),
        );
    }
    let list = args
        .first()
        .cloned()
        .unwrap_or_else(|| fleet_base::var("STEPS"));
    let steps = match parse(&list, &runner) {
        Ok(s) => s,
        Err(e) => return die(&env, &e),
    };
    let run = Run {
        env,
        runner: &runner,
        limit,
    };
    let mut done = Vec::new();
    for step in &steps {
        println!("{TOOL}: {}: {}", step.name, step.argv.join(" "));
        let (word, words) = if run.runner.is_empty() {
            run.by_hand(step)
        } else {
            run.recorded(step)
        };
        done.push((step, word, words));
    }
    let worst = done
        .iter()
        .map(|(_, w, _)| w.as_str())
        .max_by_key(|w| rank(w))
        .unwrap_or("NOOP")
        .to_string();
    if !run.runner.is_empty() {
        run.report(&done, &worst);
    }
    match worst.as_str() {
        w if good(w) => 0,
        w if verdicts::is_wait(w) => fleet_base::EX_TEMPFAIL,
        _ => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_split_on_semicolons_with_their_words() {
        let s = parse(" a=say WORKED x ; b=run ;", "r").unwrap();
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].name, "a");
        assert_eq!(s[0].argv, ["say", "WORKED", "x"]);
        assert_eq!(s[1].argv, ["run"]);
    }

    #[test]
    fn a_bad_list_says_why() {
        assert!(parse(" ; ", "r").unwrap_err().starts_with("no STEPS"));
        assert!(parse("Bad Name=say", "r")
            .unwrap_err()
            .contains("bad step 'Bad Name=say'"));
        assert!(parse("a=", "r").unwrap_err().contains("bad step"));
        assert!(parse("r=say", "r").unwrap_err().contains("runner's name"));
        assert!(parse("a=x; a=y", "r").unwrap_err().contains("listed twice"));
    }

    #[test]
    fn the_worst_word_ranks_highest_and_an_unknown_one_is_failed() {
        assert!(rank("FAILED") > rank("STALLED"));
        assert!(rank("STALLED") > rank("BLOCKED"));
        assert!(rank("BLOCKED") > rank("WORKED"));
        assert!(rank("WORKED") > rank("NOOP"));
        assert_eq!(rank("GREEN"), rank("FAILED"));
    }

    #[test]
    fn a_reason_is_what_follows_why() {
        assert_eq!(why_of("why: day-cap"), "day-cap");
        assert_eq!(why_of("8-apps"), "8-apps");
    }
}
