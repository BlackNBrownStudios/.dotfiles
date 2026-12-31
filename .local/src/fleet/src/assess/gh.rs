//! The GitHub REST budget line, and who spent the user token (the gh-calls log gh-wrap writes).

use super::run_out;
use fleet_base::clock::{local_clock, local_day, now_f64};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The LOW tail names the user-token callers of the last this many seconds.
const CALLERS_WINDOW_S: i64 = 600; // mechanism: ten minutes, what one burst of polling spends
/// LOW only while the reset is further off than this (s): a bucket about to refill is no alarm.
const LOW_RESET_S: i64 = 1200; // mechanism: twenty minutes, longer than a session waits on its own
/// Lines of today's log the callers tail reads: the window's calls, never the whole day.
const TAIL_LINES: usize = 20000; // mechanism: past ten minutes of calls on the busiest day seen
/// The workflow probe's repo, when FLEET_GH_PROBE_REPO is unset.
const PROBE_REPO: &str = "BlackNBrownStudios/.dotfiles";
/// Seconds a workflow bucket read is reused, when FLEET_GH_PROBE_TTL_S is unset.
const PROBE_TTL_S: &str = "300"; // mechanism: the bucket resets hourly; five minutes keeps the probe off the budget

/// GH_CALLS_DIR, else the state home's gh-calls.
pub(crate) fn calls_dir() -> PathBuf {
    let state = crate::var_or(
        "XDG_STATE_HOME",
        &format!("{}/.local/state", fleet_base::var("HOME")),
    );
    crate::var_or("GH_CALLS_DIR", &format!("{state}/gh-calls")).into()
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

/// `(remaining, reset)` of the actions/workflows bucket, which can run dry before core does. A read is
/// cached in the calls dir for FLEET_GH_PROBE_TTL_S, so a probe every minute is not a call every minute.
pub(crate) fn wf_bucket(dir: &Path) -> Option<(i64, i64)> {
    let repo = crate::var_or("FLEET_GH_PROBE_REPO", PROBE_REPO);
    let ttl = crate::var_or("FLEET_GH_PROBE_TTL_S", PROBE_TTL_S);
    let f = dir.join("actions-budget");
    let now = now_f64() as i64;
    let cached = crate::read_text(&f).unwrap_or_default();
    let w: Vec<&str> = cached
        .lines()
        .next()
        .unwrap_or("")
        .split_whitespace()
        .collect();
    if let [r, at, rem, t] = w[..] {
        if let (true, Some(at), Some(rem), Some(t), Some(ttl)) = (
            r == repo,
            crate::count(at),
            crate::count(rem),
            crate::count(t),
            crate::count(&ttl),
        ) {
            if now - at >= 0 && now - at < ttl && t > now {
                return Some((rem, t));
            }
        }
    }
    // gh exits non-zero on the 403 or 429 an empty bucket answers, and its headers are the reading.
    let mut c = Command::new("timeout");
    c.args([
        "5",
        "gh",
        "api",
        "-i",
        &format!("repos/{repo}/actions/workflows?per_page=1"),
    ])
    .stdin(Stdio::null())
    .stderr(Stdio::null());
    let head = fleet_base::output(&mut c)
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let header = |k: &str| {
        head.lines().rev().find_map(|l| {
            l.trim_end_matches('\r')
                .split_once(": ")
                .filter(|(n, _)| n.eq_ignore_ascii_case(k))
                .map(|p| p.1.to_string())
        })
    };
    let (rem, t) = (
        header("x-ratelimit-remaining")?,
        header("x-ratelimit-reset").unwrap_or_default(),
    );
    let (rem, t) = (crate::count(&rem)?, crate::count(&t)?);
    let tmp = dir.join(format!("actions-budget.{}", std::process::id()));
    let _ = std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(&tmp, format!("{repo} {now} {rem} {t}\n")))
        .and_then(|()| std::fs::rename(&tmp, &f));
    Some((rem, t))
}

/// One line: the REST calls left of the scarcer of core and actions/workflows, and when it resets,
/// LOW under GH_BUDGET_RESERVE with the reset still far off, naming who spent it.
pub(crate) fn budget() -> String {
    let jq = r#".resources.core | "\(.remaining) \(.limit) \(.reset)""#;
    let Some(rl) = run_out("timeout", &["5", "gh", "api", "rate_limit", "--jq", jq]) else {
        return "github: rate limit unreadable".into();
    };
    let w: Vec<i64> = rl
        .split_whitespace()
        .map(|s| s.parse().unwrap_or(0))
        .collect();
    let (mut rem, limit, mut reset) = (
        w.first().copied().unwrap_or(0),
        w.get(1).copied().unwrap_or(0),
        w.get(2).copied().unwrap_or(0),
    );
    let dir = calls_dir();
    let mut bucket = "";
    if let Some((wf, wr)) = wf_bucket(&dir).filter(|b| b.0 < rem) {
        (rem, reset, bucket) = (wf, wr, " (actions/workflows)");
    }
    let mut line = format!(
        "github: {rem}/{limit} REST calls left{bucket}, resets {}",
        local_clock(reset)
    );
    match crate::count(&crate::var_or(
        "GH_BUDGET_RESERVE",
        &agent_core::shlib::gh_budget_reserve(),
    )) {
        None => line += ", GH_BUDGET_RESERVE not a number so never LOW",
        Some(low) if rem < low && reset - now_f64() as i64 > LOW_RESET_S => {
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
