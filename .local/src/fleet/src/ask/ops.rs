//! The `store` ops for the judge, the due pass, the park verbs and the answer verbs (`judge`, `due`,
//! `route`, `learn`, `answer`, `relay`, `settle`): the verbs the bash entry hands over whole, and the
//! steps `post.sh` and `deliver.sh` still call. Each op loads the entry's settings once (`Env::load`), then runs the ported step.
//! A yes-or-no op answers in its exit (0 yes, 1 no); only a bad call is an `Err`.

use super::due::{self, Out};
use super::sys::{Env, CONF};
use super::{answer, delay, judge, learn, relay, route, settle};
use std::path::Path;

fn env() -> Result<Env, String> {
    Env::load(CONF)
}

fn yes(b: bool) -> Result<Out, String> {
    Ok((String::new(), i32::from(!b)))
}

fn lines(v: Vec<String>) -> String {
    v.iter().map(|l| format!("{l}\n")).collect()
}

fn rest(c: &crate::call::Call) -> Vec<String> {
    c.words.clone()
}

/// The verbs the entry hands over whole, then the steps (`steps`); the last table owns the error.
pub fn table(c: &crate::call::Call) -> Result<Out, String> {
    match c.op.as_str() {
        "judge" => {
            let id = c.word(0, "an id")?;
            let said = std::env::var("AGENT_ASK_SAID")
                .ok()
                .filter(|s| !s.is_empty());
            Ok((String::new(), judge::judge(&env()?, id, said)))
        }
        "precedents" => {
            let before = c.word(0, "a time")?;
            let env = env()?;
            let cap = super::sys::ok("settings_require runner.ask-judge.PRECEDENTS", &[])
                .and_then(|v| v.trim().parse::<usize>().ok());
            let Some(cap) = cap else {
                eprintln!(
                    "agent-ask: the precedents could not be read (runner.ask-judge.PRECEDENTS)"
                );
                return Ok((String::new(), 1));
            };
            Ok((lines(learn::precedents(&env, before, cap)), 0))
        }
        "standing" => Ok(learn::standing(&env()?, &rest(c))),
        "batch" => Ok(due::batch(&env()?, &rest(c))),
        "sweep" => {
            let scope = c.words.first().map_or("--all", String::as_str);
            Ok(due::sweep(&env()?, scope))
        }
        "assume-due" => Ok(due::assume_due(&env()?)),
        "expire" => match c.words.first().map(String::as_str) {
            None => Ok(due::expire(&env()?, false)),
            Some("--dry-run") => Ok(due::expire(&env()?, true)),
            Some(a) => {
                eprintln!("usage: agent-ask expire [--dry-run] (not '{a}')");
                Ok((String::new(), 2))
            }
        },
        "park" => Ok(due::park(&env()?, &rest(c))),
        "unpark" => Ok(due::unpark(&env()?, &rest(c))),
        "recommend" => Ok(due::recommend(&env()?, &rest(c))),
        "line" => Ok(due::line(&env()?, &rest(c))),
        _ => answers(c),
    }
}

/// A verb that says its outcome on stderr: its exit.
fn told(r: super::state::Said) -> Out {
    let (code, msg) = r.map_or_else(|e| e, |m| (0, m));
    if !msg.is_empty() {
        eprintln!("{msg}");
    }
    (String::new(), code)
}

/// The answer verbs the entry hands over whole (answer.rs, relay.rs, settle.rs), and the ask's
/// sessions.
fn answers(c: &crate::call::Call) -> Result<Out, String> {
    let w = |i: usize| c.words.get(i).map_or("", String::as_str);
    match c.op.as_str() {
        "answer" => Ok((String::new(), relay::cli(&env()?, &rest(c)))),
        // `answer-by BY ID ANSWER...`: the answer with no caller guard, for the judge's own settle.
        "answer-by" => {
            let words = c.words.get(2..).unwrap_or_default();
            Ok((
                String::new(),
                answer::answer(&env()?, w(0), w(1), words, false),
            ))
        }
        "said" => Ok((String::new(), relay::said(&rest(c)))),
        "return" => Ok(settle::give_back(&env()?, &rest(c))),
        "cancel" => Ok(told(settle::cancel(&env()?, &rest(c)))),
        "released" => Ok(told(answer::released(&env()?, w(0), w(1)))),
        "settle-session" => Ok(settle::settle_session(&env()?, &rest(c))),
        "sessions" => {
            let env = env()?;
            Ok(settle::sessions(&env, Path::new(c.word(0, "a file")?)))
        }
        "detach" => {
            let (file, sid) = (Path::new(c.word(0, "a file")?), c.word(1, "a session")?);
            Ok(match settle::detach(&env()?, file, sid) {
                Ok(()) => (String::new(), 0),
                Err(e) => {
                    eprintln!("agent-ask: detach: {e}");
                    (String::new(), 1)
                }
            })
        }
        _ => steps(c),
    }
}

/// A step that names what it settled on stdout, or exits 1 when it settled nothing.
fn said(r: Option<String>) -> Out {
    match r {
        Some(s) => (format!("{s}\n"), 0),
        None => (String::new(), 1),
    }
}

/// `judge-record FILE JUDGE RULE REASON CALL [KEY VALUE...]`.
fn judge_record(c: &crate::call::Call) -> Result<Out, String> {
    let file = Path::new(c.word(0, "a file")?);
    let (rule, reason) = (c.word(2, "a rule")?, c.word(3, "a reason")?);
    let (judge_v, call) = (c.word(1, "a judge")?, c.word(4, "a call")?);
    let pairs = &c.words[5.min(c.words.len())..];
    if pairs.len() % 2 == 1 {
        return Err("judge-record: a key without a value".into());
    }
    let more: Vec<(&str, &str)> = pairs
        .chunks(2)
        .map(|p| (p[0].as_str(), p[1].as_str()))
        .collect();
    judge::record(&env()?, file, judge_v, rule, reason, call, &more);
    Ok((String::new(), 0))
}

/// The steps the bash `post.sh` and `deliver.sh` call.
fn steps(c: &crate::call::Call) -> Result<Out, String> {
    let file = || c.word(0, "a file").map(Path::new);
    match c.op.as_str() {
        "answer-live" => yes(delay::answer_live(&env()?, file()?)),
        "judge-guarded" => {
            let reason = c.word(1, "a reason")?;
            Ok((String::new(), judge::guarded(&env()?, file()?, reason)))
        }
        "timed-out-reason" => {
            let again = c.words.first().is_some_and(|w| w == "again");
            Ok((judge::timed_out_reason(&env()?, again), 0))
        }
        "settle-by-verdict" => Ok(said(route::settle_by_verdict(&env()?, file()?))),
        "route-knowledge" => {
            let (kind, extra) = (
                c.word(1, "a kind")?,
                c.words.get(2).map_or("", String::as_str),
            );
            Ok((
                String::new(),
                route::route_knowledge(&env()?, file()?, kind, extra),
            ))
        }
        "standing-settle" => {
            let extra = c.words.get(1).map_or("", String::as_str);
            let wait = c.words.get(2).is_some_and(|w| w == "1");
            Ok(said(route::standing_settle(&env()?, file()?, extra, wait)))
        }
        op => steps_state(c, op),
    }
}

/// The steps that read or move an ask's state: routed, holds, reopen, the judge record.
fn steps_state(c: &crate::call::Call, op: &str) -> Result<Out, String> {
    let file = || c.word(0, "a file").map(Path::new);
    match op {
        "is-routed" => yes(env()?.ask(file()?).routed()),
        "routed-hold-stands" => {
            let env = env()?;
            yes(route::routed_hold_stands(&env, &env.ask(file()?)))
        }
        "hold-free" => yes(route::hold_free(&env()?, c.word(0, "a hold")?)),
        "judge-record" => judge_record(c),
        "judge-demote-check" => {
            due::demote_check(&env()?, file()?);
            Ok((String::new(), 0))
        }
        "add-reopen" => {
            let sids: Vec<&str> = c.words[1.min(c.words.len())..]
                .iter()
                .map(String::as_str)
                .collect();
            let rc = match route::add_reopen(&env()?, file()?, &sids) {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("agent-ask: add-reopen: {e}");
                    1
                }
            };
            Ok((String::new(), rc))
        }
        "live-rules" => {
            let env = env()?;
            let out: Vec<String> = delay::live(&env)
                .iter()
                .map(|cell| format!("{}@{}", cell.rule, cell.level))
                .collect();
            Ok((lines(out), 0))
        }
        op => Err(format!("no op {op}")),
    }
}
