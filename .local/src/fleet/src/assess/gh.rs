//! The GitHub REST budget line, and who spent the user token (the gh-calls log gh-wrap writes).

use crate::gh_budget::Left;
use fleet_base::clock::{local_clock, local_day, now_f64};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The LOW tail names the user-token callers of the last this many seconds.
const CALLERS_WINDOW_S: i64 = 600; // mechanism: ten minutes, what one burst of polling spends
/// LOW only while the reset is further off than this (s): a bucket about to refill is no alarm.
const LOW_RESET_S: i64 = 1200; // mechanism: twenty minutes, longer than a session waits on its own
/// Lines of today's log the callers tail reads: the window's calls, never the whole day.
const TAIL_LINES: usize = 20000; // mechanism: past ten minutes of calls on the busiest day seen

/// GH_CALLS_DIR, else the state home's gh-calls.
pub(crate) fn calls_dir() -> PathBuf {
    let state = fleet_base::var_or(
        "XDG_STATE_HOME",
        &format!("{}/.local/state", fleet_base::var("HOME")),
    );
    fleet_base::var_or("GH_CALLS_DIR", &format!("{state}/gh-calls")).into()
}

/// The top three user-token callers of the last CALLERS_WINDOW_S in today's log, "c xN" each.
pub(crate) fn callers(dir: &Path) -> String {
    let now = now_f64() as i64;
    let Some(text) = crate::read_text(dir.join(format!("{}.tsv", local_day(now)))) else {
        return String::new();
    };
    let lines: Vec<&str> = text.lines().collect();
    let mut n: BTreeMap<&str, usize> = BTreeMap::new();
    for l in &lines[lines.len().saturating_sub(TAIL_LINES)..] {
        let f: Vec<&str> = l.split('\t').collect();
        let user = f.get(1).is_some_and(|s| s.starts_with("user"));
        if user && super::num(f[0]) >= (now - CALLERS_WINDOW_S) as f64 {
            *n.entry(f.get(3).copied().unwrap_or("")).or_default() += 1;
        }
    }
    let mut top: Vec<(usize, &str)> = n.into_iter().map(|(who, c)| (c, who)).collect();
    top.sort_by(|a, b| b.cmp(a));
    top.iter()
        .take(3)
        .map(|(c, who)| format!("{who} x{c}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `  n\tc` per key, most first.
fn counted(m: BTreeMap<String, usize>) -> String {
    let mut v: Vec<(usize, String)> = m.into_iter().map(|(k, c)| (c, k)).collect();
    v.sort_by(|a, b| b.cmp(a));
    v.iter().map(|(c, k)| format!("  {c}\t{k}\n")).collect()
}

/// `--gh-callers`: who spent the user token since `since`, over every day's log: the waits on the
/// reset, and the reads the REST reserve granted, by granting ancestor (ar-3009).
pub(crate) fn callers_report(dir: &Path, since: i64) -> String {
    let mut logs: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    logs.retain(|p| p.extension().is_some_and(|e| e == "tsv"));
    if logs.is_empty() {
        return format!("no gh call log in {}\n", dir.display());
    }
    logs.sort();
    let (mut d, mut g, mut old) = (BTreeMap::new(), BTreeMap::new(), 0);
    let text: String = logs.iter().filter_map(crate::read_text).collect();
    for l in text.lines() {
        let f: Vec<&str> = l.split('\t').collect();
        let at = |i: usize| f.get(i).copied().unwrap_or("");
        if super::num(at(0)) < since as f64 || !at(1).starts_with("user") {
            continue;
        }
        if at(1) == "user:deferred" {
            *d.entry(at(3).to_string()).or_default() += 1;
        }
        if f.len() < 7 {
            old += 1;
        } else if at(6) != "-" {
            *g.entry(format!("{} via {}", at(6), at(3))).or_default() += 1;
        }
    }
    let (nd, ng): (usize, usize) = (d.values().sum(), g.values().sum());
    let mut out = format!("user:deferred (waited for the reset): {nd}\n{}", counted(d));
    out += &format!(
        "reserve-granted reads: {ng} (granting ancestor via parent)\n{}",
        counted(g)
    );
    if old > 0 {
        out += &format!(
            "user rows without the granting column (logged before the column, ar-3009): {old}\n"
        );
    }
    out
}

/// One line: the user's REST calls left and when they reset, by the gh wrapper's own reading, LOW under
/// GH_BUDGET_RESERVE with the reset still far off, naming who spent it.
pub(crate) fn budget() -> String {
    let dir = calls_dir();
    let Some(Left { left, limit, reset }) = crate::gh_wrap::user_left(&dir) else {
        return "github: rate limit unreadable".into();
    };
    let mut line = format!(
        "github: {left}/{limit} REST calls left, resets {}",
        local_clock(reset)
    );
    match crate::count(&fleet_base::var_or(
        "GH_BUDGET_RESERVE",
        &agent_core::shlib::gh_budget_reserve(),
    )) {
        None => line += ", GH_BUDGET_RESERVE not a number so never LOW",
        Some(low) if left < low && reset - now_f64() as i64 > LOW_RESET_S => {
            line += ", LOW";
            let c = callers(&dir);
            if !c.is_empty() {
                line += &format!(
                    "; last {} min on the user token: {c}",
                    CALLERS_WINDOW_S / 60
                );
            }
        }
        _ => {}
    }
    line
}
