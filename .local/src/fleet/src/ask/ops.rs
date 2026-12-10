//! The `store` ops for the judge, the due pass, the park verbs, the answer verbs and the delivery
//! verbs (`judge`, `due`, `route`, `learn`, `answer`, `relay`, `settle`, `deliver`, `reopen`): the
//! verbs the bash entry hands over whole (with `post`, `check`, `card` and `trace`), and the steps
//! the bash libs still call. Each op loads the entry's settings once (`Env::load`), then runs the
//! ported step.
//! A yes-or-no op answers in its exit (0 yes, 1 no); only a bad call is an `Err`.

use super::due::{self, Out};
use super::sys::{Env, CONF};
use super::{
    answer, check, delay, deliver, judge, learn, post, relay, reopen, route, settle, trace, view,
};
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
        // The shell reads `$1` alone: any other argument runs a live pass.
        "expire" => Ok(due::expire(
            &env()?,
            c.words.first().map(String::as_str) == Some("--dry-run"),
        )),
        "park" => Ok(due::park(&env()?, &rest(c))),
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

/// The answer and delivery verbs the entry hands over whole (answer.rs, relay.rs, settle.rs,
/// deliver.rs, reopen.rs).
fn answers(c: &crate::call::Call) -> Result<Out, String> {
    let w = |i: usize| c.words.get(i).map_or("", String::as_str);
    match c.op.as_str() {
        "answer" => Ok((String::new(), relay::cli(&env()?, &rest(c)))),
        "said" => Ok((String::new(), relay::said(&rest(c)))),
        "return" => Ok(settle::give_back(&env()?, &rest(c))),
        "cancel" => Ok(told(settle::cancel(&env()?, &rest(c)))),
        "released" => Ok(told(answer::released(&env()?, w(0), w(1)))),
        "settle-session" => Ok(settle::settle_session(&env()?, &rest(c))),
        "deliver" => Ok((String::new(), deliver::deliver(&env()?, &rest(c)))),
        "wait-delivered" => Ok(deliver::wait_delivered(&env()?, &rest(c))),
        "target" => Ok(reopen::target(&env()?, &rest(c))),
        "reopen" => Ok(reopen::reopen(&env()?, &rest(c))),
        "reopen-on-answer" => Ok((String::new(), reopen::reopen_on_answer(&env()?, &rest(c)))),
        _ => steps(c),
    }
}

/// The steps the bash libs still call: a hold's state, the demote check, the live rules.
fn steps(c: &crate::call::Call) -> Result<Out, String> {
    let file = || c.word(0, "a file").map(Path::new);
    match c.op.as_str() {
        "hold-free" => yes(route::hold_free(&env()?, c.word(0, "a hold")?)),
        "judge-demote-check" => {
            due::demote_check(&env()?, file()?);
            Ok((String::new(), 0))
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
