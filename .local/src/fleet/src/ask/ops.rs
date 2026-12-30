//! The `store` ops for the judge, the due pass, the unpark verb, the answer verbs and the delivery
//! verbs (`judge`, `due`, `route`, `learn`, `answer`, `relay`, `settle`, `deliver`, `reopen`), with
//! `post`, `check`, `card` and `trace`, and the one step judge-eval calls (`live-rules`). Each op
//! loads agent-ask's settings once (`Env::load`), then runs its step.

use super::due::{self, Out};
use super::sys::{Env, CONF};
use super::{
    answer, check, delay, deliver, judge, learn, pause, post, relay, reopen, settle, state, trace,
    view, EX_BAD_CALL,
};

fn env() -> Result<Env, String> {
    Env::load(CONF)
}

fn lines(v: Vec<String>) -> String {
    v.iter().map(|l| format!("{l}\n")).collect()
}

fn rest(c: &fleet_base::call::Call) -> Vec<String> {
    c.words.clone()
}

/// The verbs, then the steps (`steps`); the last table owns the error.
pub fn table(c: &fleet_base::call::Call) -> Result<Out, String> {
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
            let Some(cap) = judge::precedents_cap() else {
                eprintln!(
                    "agent-ask: the precedents could not be read (PRECEDENTS in ask-judge.conf)"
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
        // The shell reads `$1` alone: any other argument runs a live pass.
        "expire" => Ok(due::expire(
            &env()?,
            c.words.first().map(String::as_str) == Some("--dry-run"),
        )),
        "unpark" => Ok(due::unpark(&env()?, &rest(c))),
        "recommend" => Ok(due::recommend(&env()?, &rest(c))),
        "line" => Ok(due::line(&env()?, &rest(c))),
        "check" => Ok(check::check(&env()?, &rest(c))),
        "card" => Ok(view::card(&env()?, &rest(c))),
        "trace" => Ok(trace::trace(&env()?, &rest(c))),
        "post" => Ok(post::post(&env()?, &rest(c))),
        _ => answers(c),
    }
}

/// A verb that says its outcome on stderr: its exit.
fn told(r: super::state::Said) -> Out {
    (String::new(), super::cli::said(r))
}

/// The answer and delivery verbs (answer.rs, relay.rs, settle.rs,
/// deliver.rs, reopen.rs).
fn answers(c: &fleet_base::call::Call) -> Result<Out, String> {
    let w = |i: usize| c.words.get(i).map_or("", String::as_str);
    match c.op.as_str() {
        "answer" => Ok((String::new(), relay::cli(&env()?, &rest(c)))),
        "said" => Ok((String::new(), relay::said(&rest(c)))),
        "paused" => Ok(told(pause::paused(&env()?.root, &rest(c)))),
        "return" => Ok(settle::give_back(&env()?, &rest(c))),
        "drop" => Ok(told(settle::drop(&env()?, &rest(c)))),
        "restore" => Ok(told(state::restore_ask(&env()?.root, w(0)))),
        "edit" => Ok(told(state::edit_ask(
            &env()?.root,
            w(0),
            c.words.get(1..).unwrap_or_default(),
        ))),
        "released" if !w(1).is_empty() => Ok(told(Err((
            EX_BAD_CALL,
            "usage: agent-ask released <id>".into(),
        )))),
        "released" => Ok(told(answer::released(&env()?, w(0)))),
        "settle-session" => Ok(settle::settle_session(&env()?, &rest(c))),
        "deliver" => Ok((String::new(), deliver::deliver(&env()?, &rest(c)))),
        "wait-delivered" => Ok(deliver::wait_delivered(&env()?, &rest(c))),
        "target" => Ok(reopen::target(&env()?, &rest(c))),
        "reopen" => Ok(reopen::reopen(&env()?, &rest(c))),
        "reopen-on-answer" => Ok((String::new(), reopen::reopen_on_answer(&env()?, &rest(c)))),
        _ => steps(c),
    }
}

/// The step judge-eval calls: the live rules.
fn steps(c: &fleet_base::call::Call) -> Result<Out, String> {
    match c.op.as_str() {
        "live-rules" => {
            let env = env()?;
            // judge-eval scores the delay cells: a grace answer is a deferral, never a live verdict.
            let out: Vec<String> = delay::live(&env)
                .delay
                .iter()
                .map(|cell| format!("{}@{}", cell.rule, cell.level))
                .collect();
            Ok((lines(out), 0))
        }
        op => Err(format!("no op {op}")),
    }
}
