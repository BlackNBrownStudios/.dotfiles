//! An automated call's budget: its day and hour caps over the call ledger (calls.rs), the stop
//! that reports BLOCKED (exit 75) and pages the raise once a day, the raise in the name's state
//! dir (`agentctl budget <name> raise <usd>`, lifted at midnight), and the batch size a runner fits
//! to BUDGET_CALL_USD. Only a named call (--agent, or AGENTCTL_NAME from the unit) is budgeted; a
//! hand run is not an automated lane. A cap is a checkpoint, not a wall: development comes first.
//! The caps a call runs on come from its environment ([`Caps::read`]: BUDGET_CALL_USD,
//! BUDGET_DAY_USD, MAX_CALLS_HOUR), an empty one read as unset, else the DEFAULT_* below.

use crate::proof::{self, Env};
use fleet_base::clock::today;
use fleet_base::json;
use std::path::PathBuf;

/// The most one print call may spend: claude's --max-budget-usd.
const DEFAULT_CALL_USD: &str = "2"; // tuning: a conf sets its own per-call cap
/// The day and hour caps every lane runs on, the human's call (ar-4732, 2026-11-23): caps a lane
/// is unlikely to hit, while each conf's BUDGET_CALL_USD still bounds a runaway call.
const DEFAULT_DAY_USD: &str = "1000"; // tuning: ar-4732
const DEFAULT_CALLS_HOUR: &str = "120"; // tuning: ar-4732
/// The reason a budget stop holds its name with (agent-proof's held_why); a call let through ends it.
const HELD_WHY: &str = "at its budget cap";

/// Whom a call is budgeted under ([`crate::calls::name`], empty for a hand run) and the caps its
/// environment sets, each empty for the default.
#[derive(Default)]
pub struct Caps {
    pub name: String,
    pub call: String,
    pub day: String,
    pub hour: String,
}

impl Caps {
    /// From the call's environment, which `var` reads.
    pub fn read(var: impl Fn(&str) -> String) -> Caps {
        let [call, day, hour] = KEYS.map(&var);
        Caps {
            name: crate::calls::name(var),
            call,
            day,
            hour,
        }
    }

    /// Runner `name`'s, from its conf's lines ([`conf`]).
    pub fn of_conf(name: &str) -> Caps {
        let [call, day, hour] = conf(name);
        Caps {
            name: name.into(),
            call,
            day,
            hour,
        }
    }
}

fn state(env: &Env, name: &str) -> PathBuf {
    env.state_dir.join(name)
}

/// A whole number of 1 or more read from a file's text, as `[[ $n =~ ^[0-9]+$ ]]` takes it.
fn count(text: &str) -> Option<i64> {
    let t = text.trim_end_matches('\n');
    (!t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()))
        .then(|| t.parse().ok())
        .flatten()
}

/// How many items the next call carries, 1 to `max`: the name's `batch` file, else `max`.
pub fn batch(env: &Env, name: &str, max: i64) -> i64 {
    let f = state(env, name).join("batch");
    let n = std::fs::read_to_string(f)
        .ok()
        .and_then(|t| count(&t))
        .filter(|n| *n >= 1)
        .unwrap_or(max);
    n.min(max)
}

/// A call of `n` items stopped at the cap (halve it), or finished (grow a quarter, only when a
/// batch file is there and the call was full).
pub fn batch_note(env: &Env, name: &str, capped: bool, n: i64) {
    let f = state(env, name).join("batch");
    // lossy: an unread batch size only starts the learned size again.
    let cur = std::fs::read_to_string(&f).ok().and_then(|t| count(&t));
    let next = if capped {
        Some(if n > 1 { n / 2 } else { 1 })
    } else {
        cur.filter(|c| n >= *c).map(|c| c + (c + 3) / 4)
    };
    if let Some(v) = next {
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        agent_core::files::report_write(&f, std::fs::write(&f, format!("{v}\n")));
    }
}

/// `(<dollars>, <calls>)` raised for today, `("0", "0")` when none: the `budget-raise` file's
/// `<date> <usd> <calls>` line, for today only.
pub fn raise(env: &Env, name: &str) -> (String, String) {
    let text = std::fs::read_to_string(state(env, name).join("budget-raise")).unwrap_or_default();
    let mut w = text.lines().next().unwrap_or("").split_whitespace();
    if w.next() != Some(today().as_str()) {
        return ("0".into(), "0".into());
    }
    let usd = w.next().unwrap_or("0").to_string();
    let calls = w.collect::<Vec<_>>().join(" ");
    let calls = if calls.is_empty() { "0".into() } else { calls };
    (usd, calls)
}

/// awk's number of a string: its leading decimal, 0 for none.
pub(crate) fn awk_num(s: &str) -> f64 {
    let s = s.trim_start();
    let end = s
        .char_indices()
        .take_while(|(i, c)| {
            c.is_ascii_digit() || *c == '.' || (*i == 0 && (*c == '-' || *c == '+'))
        })
        .last()
        .map_or(0, |(i, c)| i + c.len_utf8());
    (1..=end)
        .rev()
        .find_map(|e| s[..e].parse::<f64>().ok())
        .unwrap_or(0.0)
}

/// awk's `print` of a number: whole as an integer, else `%.6g` (six significant digits, exponent
/// form below 1e-4 or from 1e6, trailing zeros dropped).
pub(crate) fn awk_print(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e16 {
        return format!("{}", n as i64);
    }
    let sci = format!("{n:.5e}");
    let (mant, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let trim = |s: &str| {
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            s.to_string()
        }
    };
    if !(-4..6).contains(&exp) {
        let sign = if exp < 0 { '-' } else { '+' };
        return format!("{}e{sign}{:02}", trim(mant), exp.abs());
    }
    let places = (5 - exp).max(0) as usize;
    trim(&format!("{n:.places$}"))
}

/// `(<day cap>, <hour cap>)`: the day and hour cap of `caps` (or the defaults) plus today's raise.
pub fn caps_of(env: &Env, caps: &Caps) -> (String, String) {
    let or = |v: &str, d: &str| {
        if v.is_empty() {
            d.to_string()
        } else {
            v.to_string()
        }
    };
    let (usd, calls) = raise(env, &caps.name);
    let day = awk_num(&or(&caps.day, DEFAULT_DAY_USD)) + awk_num(&usd);
    let hour = awk_num(&or(&caps.hour, DEFAULT_CALLS_HOUR)) + awk_num(&calls);
    (awk_print(day), awk_print(hour))
}

/// A named call's per-call cap from its conf's BUDGET_CALL_USD line, the default when it sets none.
pub fn call_cap(conf: &str) -> String {
    if conf.is_empty() {
        DEFAULT_CALL_USD.into()
    } else {
        conf.into()
    }
}

/// `(<dollars today>, <calls in the last hour>)` for `name` from the ledger. `at` is local ISO
/// time, so a string compare against a local cutoff orders it. A line that is not JSON is
/// skipped.
pub fn spent(name: &str) -> (String, i64) {
    let now = fleet_base::clock::now();
    let day = fleet_base::clock::local_day(now);
    let since = fleet_base::clock::local_is(now - 3600);
    let from = day.as_str().min(since.as_str());
    let (text, why) = crate::rotated::back_to(&crate::calls::path(), |c| {
        c.at("at").as_str().is_some_and(|at| at < from)
    });
    if let Some(why) = why {
        eprintln!("calls: the call log does not read whole, so {name}'s spend may be short: {why}");
    }
    let (mut usd, mut calls) = (0.0, 0);
    for c in text.lines().filter_map(json::parse) {
        if c.at("agent").as_str() != Some(name) {
            continue;
        }
        let at = c.at("at").as_str().unwrap_or("");
        if at.chars().take(10).collect::<String>() == day {
            usd += c.at("cost_usd").as_f64().unwrap_or(0.0);
        }
        if at >= since.as_str() {
            calls += 1;
        }
    }
    (json::num((usd * 100.0).round() / 100.0), calls)
}

const KEYS: [&str; 3] = ["BUDGET_CALL_USD", "BUDGET_DAY_USD", "MAX_CALLS_HOUR"];

/// The name's BUDGET_CALL_USD, BUDGET_DAY_USD and MAX_CALLS_HOUR, empty for a key it leaves out:
/// its conf's line (`<runner_dir>/<name>.conf`), the budget's one home, changed by a PR.
pub fn conf(name: &str) -> [String; 3] {
    let home = agent_core::session::home();
    let path = agent_core::conf::runner_dir().join(format!("{name}.conf"));
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let mut kv = agent_core::conf::kv(&text, &KEYS, &home.to_string_lossy());
    KEYS.map(|k| kv.remove(k).unwrap_or_default())
}

/// Why `caps.name` is over its day or hour cap ([`caps_of`]), None when it may call.
pub fn over(env: &Env, caps: &Caps) -> Option<String> {
    let (day, cap) = caps_of(env, caps);
    let (usd, hour) = spent(&caps.name);
    if awk_num(&usd) >= awk_num(&day) {
        Some(format!(
            "over its daily budget: ${usd} of ${day} (BUDGET_DAY_USD)"
        ))
    } else if cap.parse::<i64>().is_ok_and(|c| hour >= c) {
        Some(format!(
            "rate: {hour} calls in the last hour, cap {cap} (MAX_CALLS_HOUR)"
        ))
    } else {
        None
    }
}

/// The first stop of the day pages once, naming the raise, at high priority as a decision (only
/// the human raises a cap). No agent-notify on PATH pages nothing and marks nothing.
pub fn page(env: &Env, name: &str, why: &str) {
    let seen = state(env, name).join("budget-paged");
    let day = today();
    let had = std::fs::read_to_string(&seen).unwrap_or_default();
    if had.trim_end_matches('\n') == day {
        return;
    }
    let title = format!("{name} stopped at its budget");
    let body = format!("{name} {why}. To go on today: agentctl budget {name} raise <usd>");
    let mut cmd = std::process::Command::new("agent-notify");
    // The page's caller stamp reads it, and a run keeps it out of the process environment.
    if !env.name.is_empty() {
        cmd.env("AGENTCTL_NAME", &env.name);
    }
    cmd.args(["-p", "high", "-k", "decision", "-t", &title, &body])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let Ok(mut child) = fleet_base::spawn(&mut cmd) else {
        return;
    };
    if let Some(d) = seen.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    // lossy: a lost stamp only sends today's notice once more.
    let _ = std::fs::write(&seen, format!("{day}\n"));
    let _ = child.wait();
}

/// `whys` and HELD_WHY, each once: the reasons a budget stop reports.
fn held(whys: &[String]) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for w in whys.iter().cloned().chain([HELD_WHY.to_string()]) {
        if !w.is_empty() && !all.contains(&w) {
            all.push(w);
        }
    }
    all
}

/// A caller that would start `name`'s unit at its budget starts none. The stop is recorded as
/// [`stop`] records it, once: a later skip for the same cap finds it already the newest outcome
/// line (the hub's budget signal and the hold read that line). It pages too.
pub fn skip(env: &Env, name: &str, why: &str, whys: &[String]) {
    let log = std::fs::read_to_string(state(env, name).join("activity.log")).unwrap_or_default();
    let kind = why.split(':').next().unwrap_or("");
    let mark = format!("outcome=BLOCKED budget: {kind}:");
    if !log.lines().last().unwrap_or("").contains(&mark) {
        proof::report(env, name, "BLOCKED", &format!("budget: {why}"), &held(whys));
    }
    page(env, name, why);
}

/// The call is not made: the runner's state says so and it pages. The line a caller says, after
/// its own `agentctl-run: `, is returned. The detail starts "budget:", which the briefing reads.
pub fn stop(env: &Env, name: &str, why: &str, whys: &[String]) -> String {
    proof::report(env, name, "BLOCKED", &format!("budget: {why}"), &held(whys));
    page(env, name, why);
    format!("{name} {why}; not calling. To go on today: agentctl budget {name} raise <usd>")
}

/// A named call over its day or hour cap is stopped ([`stop`], Err with its line); one under them
/// ends a budget hold. A hand run is never checked.
pub fn check(env: &Env, caps: &Caps, whys: &[String]) -> Result<(), String> {
    if caps.name.is_empty() {
        return Ok(());
    }
    if let Some(why) = over(env, caps) {
        return Err(stop(env, &caps.name, &why, whys));
    }
    proof::unhold(env, &caps.name, HELD_WHY);
    Ok(())
}

/// The per-call cap of a named call, empty for a hand run.
pub fn call_usd(caps: &Caps) -> String {
    if caps.name.is_empty() {
        return String::new();
    }
    call_cap(&caps.call)
}

/// The one line agentctl-run's explain prints.
pub fn explain(env: &Env, caps: &Caps) -> String {
    let name = &caps.name;
    if name.is_empty() {
        return "budget:      none (a hand run)".into();
    }
    let (usd, hour) = spent(name);
    let (day, cap) = caps_of(env, caps);
    format!(
        "budget:      {name}: ${} a call, ${usd} of ${day} today, {hour} of {cap} calls this hour",
        call_usd(caps)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn awk_reads_and_prints_numbers_as_awk_does() {
        assert_eq!(awk_num("10"), 10.0);
        assert_eq!(awk_num("2.5usd"), 2.5);
        assert_eq!(awk_num("abc"), 0.0);
        assert_eq!(awk_num(""), 0.0);
        assert_eq!(awk_print(1005.0), "1005");
        assert_eq!(awk_print(12.5), "12.5");
        assert_eq!(awk_print(1.0 / 3.0), "0.333333");
        assert_eq!(awk_print(1234.5678), "1234.57");
        assert_eq!(awk_print(100000.5), "100000");
        assert_eq!(awk_print(2000000.5), "2e+06");
        assert_eq!(awk_print(999999.5), "1e+06");
        assert_eq!(awk_print(0.00001234), "1.234e-05");
    }

    #[test]
    fn a_batch_file_sizes_the_batch_and_notes_halve_or_grow_it() {
        let d = std::env::temp_dir().join(format!("budget-batch-{}", std::process::id()));
        let env = Env {
            state_dir: d.clone(),
            ..Env::default()
        };
        assert_eq!(batch(&env, "r", 8), 8);
        batch_note(&env, "r", false, 8);
        assert_eq!(batch(&env, "r", 8), 8, "no file: an ok call writes none");
        batch_note(&env, "r", true, 8);
        assert_eq!(batch(&env, "r", 8), 4);
        batch_note(&env, "r", false, 4);
        assert_eq!(batch(&env, "r", 8), 5);
        batch_note(&env, "r", false, 2);
        assert_eq!(batch(&env, "r", 8), 5, "a short call grows nothing");
        batch_note(&env, "r", true, 1);
        assert_eq!(batch(&env, "r", 8), 1);
        assert_eq!(batch(&env, "r", 0), 0);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_raise_counts_today_only() {
        let d = std::env::temp_dir().join(format!("budget-raise-{}", std::process::id()));
        let env = Env {
            state_dir: d.clone(),
            ..Env::default()
        };
        assert_eq!(raise(&env, "r"), ("0".into(), "0".into()));
        std::fs::create_dir_all(d.join("r")).unwrap();
        std::fs::write(d.join("r/budget-raise"), "2000-01-01 5 5\n").unwrap();
        assert_eq!(raise(&env, "r"), ("0".into(), "0".into()));
        std::fs::write(d.join("r/budget-raise"), format!("{} 5 7\n", today())).unwrap();
        assert_eq!(raise(&env, "r"), ("5".into(), "7".into()));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_held_reason_is_added_once() {
        let why = HELD_WHY.to_string();
        assert_eq!(held(&[]), vec![why.clone()]);
        assert_eq!(held(&["x".into(), why.clone()]), vec!["x".to_string(), why]);
    }
}
