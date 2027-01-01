//! `agent-ask check <id> '<command>'` and the settle the due pass runs on each ask with a check: an
//! ask whose check passes on its host is answered as the judge (rule `check`), so the proof a step
//! is done stands in for the human's word. Left to the human: an approval, an audit, an ask the
//! judge marked human-only, one whose answer could take the human's work off the queue
//! (`human_floor`), and one whose answer would not release every queue item held on it. The last two
//! are written on the ask (`check_left:`), so no reader takes it for a machine's wait.

use super::answer;
use super::due::Out;
use super::floor;
use super::judge;
use super::sys::{fm_drop, fm_set, Env};
use super::{EX_BAD_CALL, EX_MISSING};
use crate::child::{self, Opt};
use agent_core::asks::Ask;
use fleet_base::clock;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const USAGE: &str = "usage: agent-ask check <id> '<command>' (one quoted line, run with bash -c)";

thread_local! {
    /// One run of each `(host, command)` per process: a due pass over many asks with one check
    /// runs it once.
    static RAN: RefCell<HashMap<(String, String), bool>> = RefCell::new(HashMap::new());
}

/// Whether `cmd` exits 0 on `host` (`fleet-host-run` runs it here when it names this machine),
/// cut at AGENT_ASK_CHECK_TIMEOUT seconds, its output dropped.
pub(super) fn passes(env: &Env, host: &str, cmd: &str) -> bool {
    let key = (host.to_string(), cmd.to_string());
    if let Some(ok) = RAN.with(|r| r.borrow().get(&key).copied()) {
        return ok;
    }
    let secs = env.ctx.n("AGENT_ASK_CHECK_TIMEOUT", 10).to_string();
    let bin = crate::hosts::host_run();
    let ok = child::run(
        &[&bin, host, "timeout", &secs, "bash", "-c", cmd],
        &Opt::silent(),
    )
    .ok();
    RAN.with(|r| r.borrow_mut().insert(key, ok));
    ok
}

/// What a passing check answers: the recommendation of an ask with options, else a line saying it
/// is done (the gh check has always answered so). None when the answer would not release every
/// queue item held on the ask (its `ask:<id>=<options>` tag names others).
fn answer_of(env: &Env, a: &Ask) -> Option<String> {
    let rec = a.get("recommend");
    let ans = if !a.get("options").is_empty() && !rec.is_empty() {
        rec.to_string()
    } else {
        format!(
            "done: its check passed on {} at {} ({}). Rerun the step that needed it.",
            a.get("host"),
            clock::local_clock(env.now()),
            a.get("check")
        )
    };
    let id = a.get("id");
    let lc = format!("+{}+", ans.to_lowercase());
    let releases = env
        .queue()
        .holds
        .iter()
        .filter(|(_, ask, want)| ask == id && !want.is_empty())
        .all(|(_, _, want)| format!("+{}+", want.to_lowercase()).contains(&lc));
    releases.then_some(ans)
}

/// The floor the ask's words name, and with an answer the floor that answer meets
/// (floor.rs `human_floor`).
fn floor(env: &Env, a: &Ask, file: &Path, ans: Option<&str>) -> Option<String> {
    let text = format!("{} {}", a.get("question"), a.get("options"));
    floor::human_floor(env, &text, ans.map(|_| file), ans)
}

/// Write `key: value` on the ask, or drop the line for an empty value, only when that changes it.
fn note(env: &Env, file: &Path, a: &Ask, key: &str, value: &str) {
    let value = value.replace('\n', " ");
    if a.get(key) == value {
        return;
    }
    if value.is_empty() {
        fm_drop(file, &[key]);
    } else {
        fm_set(file, &[(key, &value)]);
    }
    env.changed();
}

/// Whether `a`, pending at `now`, has waited longer than `limit` seconds.
fn is_late(a: &Ask, now: i64, limit: Option<i64>) -> bool {
    clock::iso_epoch(a.get("created"))
        .zip(limit)
        .is_some_and(|(start, limit)| now - start > limit)
}

/// The p99 of the seconds that asks settled by their check waited; None with no such history, so
/// no limit is guessed.
fn late_after<'a>(asks: impl Iterator<Item = &'a Ask>) -> Option<i64> {
    let mut waited: Vec<i64> = asks
        .filter(|a| {
            a.get("status") == "answered" && a.get("judge_rule") == "check" && a.machine_wait()
        })
        .filter_map(|a| {
            let start = clock::iso_epoch(a.get("created"))?;
            let end = clock::iso_epoch(a.get("answered_at"))?;
            (end >= start).then_some(end - start)
        })
        .collect();
    waited.sort_unstable();
    agent_core::percentile(&waited, 99).copied()
}

/// Mark each pending machine wait past the limit late (`check_late:`), over every ask in the store.
pub(super) fn mark_late(env: &Env, asks: &[(PathBuf, Ask)]) {
    let waits = |a: &Ask| a.get("status") == "pending" && a.machine_wait();
    if !asks.iter().any(|(_, a)| waits(a)) {
        return;
    }
    let limit = late_after(asks.iter().map(|(_, a)| a));
    for (f, a) in asks.iter().filter(|(_, a)| waits(a)) {
        let late = if is_late(a, env.now(), limit) {
            "true"
        } else {
            ""
        };
        note(env, f, a, "check_late", late);
    }
}

/// Answer the pending ask in `file` as the judge when its check passes on its host, a parked one
/// too, since what it waits on is done; whether it did. The answer delivers to every waiting
/// session and releases the queue items held on the ask. The verdict replaces the judge's whole
/// cell, so an override of this answer counts against no type. `keep_err`: what the answer says
/// is shown.
pub fn settle(env: &Env, file: &Path, keep_err: bool) -> bool {
    let a = env.ask(file);
    let (cmd, host) = (a.get("check"), a.get("host"));
    if a.get("status") != "pending" || cmd.is_empty() || host.is_empty() {
        return false;
    }
    if a.get("kind") == "approval"
        || !a.get("audit_of").is_empty()
        || a.get("judge_human_only") == "true"
    {
        return false;
    }
    // read before the check runs: an ask no pass can answer is the human's now, not once it passes
    let (ans, left): (String, String) = match answer_of(env, &a) {
        None => (
            String::new(),
            "its answer would not release every item held on it".into(),
        ),
        Some(ans) => {
            let left = floor(env, &a, file, Some(&ans)).unwrap_or_default();
            (ans, left)
        }
    };
    note(env, file, &a, "check_left", &left);
    if !left.is_empty() || !passes(env, host, cmd) {
        return false;
    }
    let fields = env.ctx.s("VERDICT_FIELDS");
    fm_drop(file, &fields.split_whitespace().collect::<Vec<_>>());
    let reason = format!(
        "its check passed on {host} at {}: {cmd}",
        clock::local_clock(env.now())
    );
    judge::record(
        env,
        file,
        &format!("answer:{ans}"),
        "check",
        &reason,
        "",
        &[],
    );
    answer::answer(env, "judge", a.get("id"), &[ans], !keep_err) == 0
}

/// `agent-ask check <id> '<command>'`: give a pending ask the command that proves what it asks for
/// is done, run on this machine, and settle it at once when it passes; assume-due runs it each pass
/// after. The asker that finds the act done gives the proof, not a claim (`recommend` records a
/// claim, which leaves an ask the judge sent to the human waiting on them).
pub fn check(env: &Env, words: &[String]) -> Out {
    let bad = |m: &str, rc: i32| {
        eprintln!("{m}");
        (String::new(), rc)
    };
    let [id, cmd] = words else {
        return bad(USAGE, EX_BAD_CALL);
    };
    if id.is_empty() || cmd.is_empty() || cmd.contains('\n') {
        return bad(USAGE, EX_BAD_CALL);
    }
    let Some(f) = env.find(id) else {
        return bad(&format!("agent-ask: no ask '{id}'"), EX_MISSING);
    };
    let a = env.ask(&f);
    let status = a.get("status");
    if status != "pending" {
        return bad(
            &format!("agent-ask check: {id} is {status}; only a pending ask takes a check"),
            EX_MISSING,
        );
    }
    if a.get("kind") == "approval" || !a.get("audit_of").is_empty() {
        return bad(
            &format!("agent-ask check: {id} is an approval or an audit, the human's own review; a check settles a question or gate"),
            EX_BAD_CALL,
        );
    }
    if let Some(floor) = floor(env, &a, &f, None) {
        return bad(
            &format!("agent-ask check: {id} {floor}, so only the human answers it"),
            EX_BAD_CALL,
        );
    }
    fm_set(&f, &[("check", cmd), ("host", env.ctx.s("FLEET_HOST"))]);
    env.changed();
    if settle(env, &f, true) {
        return (String::new(), 0);
    }
    if env.ask(&f).get("status") == "pending" {
        eprintln!("agent-ask check: {id} keeps its check ({cmd}); it does not settle it now, so assume-due runs it each pass and answers once it passes");
    }
    (String::new(), 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WAIT: &str = "kind: gate\ncheck: true\nhost: worker\ncreated: 2026-12-31T00:00:00-0800\n";

    #[test]
    fn a_wait_is_late_past_the_p99_of_settled_checks_and_never_with_no_history() {
        let ask = |more: &str| Ask::parse(&format!("{WAIT}{more}"));
        let start = clock::iso_epoch("2026-12-31T00:00:00-0800").unwrap();
        let build = ask("status: pending\n");
        assert_eq!(late_after([&build].into_iter()), None);
        assert!(!is_late(&build, start + 1_000_000, None));
        let past =
            ask("status: answered\njudge_rule: check\nanswered_at: 2026-12-31T00:01:00-0800\n");
        // the human's own answer is no check's wait
        let human =
            ask("status: answered\njudge_rule: knowledge\nanswered_at: 2026-12-31T23:00:00-0800\n");
        let limit = late_after([&build, &past, &human].into_iter());
        assert_eq!(limit, Some(60));
        assert!(!is_late(&build, start + 60, limit));
        assert!(is_late(&build, start + 61, limit));
    }
}
