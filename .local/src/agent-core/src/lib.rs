//! The agent session layer: every fact about a live agent session, read once and defined once,
//! with no UI. The agent panel (the Prefix+g chooser), hub-core (and through it the hub TUI) and
//! agent-web all read sessions through this crate, so no view re-implements session discovery,
//! transcript rules or the `list --json` contract and drifts.
//! It also holds [`fmt`], how a number reads on any of those surfaces, [`forge`], the one
//! Forgejo client (the fleet crate's `fleet-forge` is its CLI), [`merge_proof`], a repo's default
//! branch read offline, [`heap`], the malloc arena cap
//! the long-running views set before their first thread, and (feature `cli`) [`cli`], the
//! logger and SIGPIPE reset the one-shot CLIs share, and (feature `md`) [`md`], the board row and
//! task-line grammar notes-cli writes and fleet reads, and (feature `day`) [`day`], what a calendar
//! day is, its text form and its arithmetic. Its verbs a bash tool calls (the live
//! sessions, a transcript, the state document's freshness) are the fleet crate's `agent-core` bin.
// The dead-code gate rustc can run: tests/rust.sh's clippy -D warnings fails on a dependency this crate never uses.
#![warn(unused_crate_dependencies)]
#![cfg_attr(
    test,
    allow(
        dead_code_pub_in_binary,
        reason = "a library's test build is an executable, where a pub item no test calls would be reported"
    )
)]

pub mod account;
pub mod admission;
pub mod agent;
pub mod asks;
#[cfg(feature = "md")]
pub mod at_gate;
pub mod audit;
pub mod board_count;
pub mod board_feed;
pub mod caller;
pub mod capabilities;
pub mod ci;
#[cfg(feature = "cli")]
pub mod cli;
pub mod cmd;
pub mod conf;
#[cfg(feature = "day")]
pub mod day;
pub mod dialog;
#[cfg(any(test, feature = "exec_stub"))]
pub mod exec_stub;
pub mod factory;
pub mod files;
pub mod fleet_state;
pub mod fmt;
pub mod forge;
#[cfg(any(test, feature = "git_fixture"))]
pub mod git_fixture;
pub mod heap;
pub mod host;
pub mod human_wait;
pub mod launch_ready;
pub mod lines;
pub mod live;
pub mod machine_mode;
#[cfg(feature = "md")]
pub mod md;
pub mod merge_proof;
pub mod names;
pub mod parked;
pub mod paths;
pub mod prefixes;
pub mod priority;
pub mod procmap;
pub mod prom;
pub mod rows;
pub mod scratch;
pub mod seglog;
pub mod send;
pub mod session;
pub mod settings;
pub mod sha256;
pub mod sheet_rows;
pub mod shlib;
pub mod stages;
pub mod store;
pub mod tmux;
pub mod transcript;
pub mod verdicts;
pub mod vocab;
pub mod wake;

/// Whether `s` is a non-empty run of ASCII digits, as a bash `[[ $s =~ ^[0-9]+$ ]]` reads it.
pub fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// The value of the first `<key>: ` line of `text`, "" when it has none: a marker or an ask file's
/// header, `agent-ask show`'s output.
pub fn line_value<'a>(text: &'a str, key: &str) -> &'a str {
    let pre = format!("{key}: ");
    text.lines()
        .find_map(|l| l.strip_prefix(&pre))
        .unwrap_or("")
}

/// A whole number written as digits alone, as `^[0-9]+$` reads one.
pub fn whole(s: &str) -> Option<u64> {
    digits(s).then(|| s.parse().ok()).flatten()
}

/// `b` without its trailing newlines, as a shell `$(...)` drops them.
pub fn trim_newlines(b: &[u8]) -> &[u8] {
    let end = b.iter().rposition(|&c| c != b'\n').map_or(0, |i| i + 1);
    &b[..end]
}

/// jq's truthiness: anything but null, false or missing.
pub(crate) fn truthy(v: Option<&serde_json::Value>) -> bool {
    !matches!(
        v,
        None | Some(serde_json::Value::Null) | Some(serde_json::Value::Bool(false))
    )
}

/// Epoch seconds now, 0 on a clock before 1970: the one clock read of the crate.
pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Epoch seconds now as the signed count (`now_secs` is the raw read, this its signed view) the fleet and hub code carry, 0 before 1970: the one
/// clock `fleet_base::clock::now` and `hub_core::jobs::now` re-export.
pub fn now() -> i64 {
    now_secs() as i64
}

/// Days from 1970-01-01 to the civil date (Howard Hinnant's days_from_civil); a day past its month's
/// end carries into the next, as timegm does.
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// jq's `median` over numbers: the middle one, or the mean of the middle two; none of none.
pub fn median(v: &[f64]) -> Option<f64> {
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    let n = s.len();
    match n {
        0 => None,
        _ if n % 2 == 1 => Some(s[n / 2]),
        _ => Some((s[n / 2 - 1] + s[n / 2]) / 2.0),
    }
}

/// The nearest-rank `pct`th percentile of `sorted`: its item at rank ceil(n * pct / 100); none of none.
pub fn percentile<T>(sorted: &[T], pct: usize) -> Option<&T> {
    let rank = (sorted.len() * pct).div_ceil(100);
    sorted.get(rank.saturating_sub(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_value_is_its_first_line_and_empty_when_missing() {
        let t = "since: 2026-12-30T09:00:00-08:00\nreason: kernel upgrade\nset: \n";
        assert_eq!(line_value(t, "reason"), "kernel upgrade");
        assert_eq!(line_value(t, "set"), "");
        assert_eq!(line_value(t, "gone"), "");
    }

    #[test]
    fn median_follows_jq() {
        assert_eq!(median(&[3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(&[4.0, 1.0]), Some(2.5));
        assert_eq!(median(&[]), None);
    }

    #[test]
    fn percentile_is_the_nearest_rank() {
        let ten: Vec<i64> = (1..=10).collect();
        assert_eq!(percentile(&ten, 50), Some(&5));
        assert_eq!(percentile(&ten, 90), Some(&9));
        assert_eq!(percentile(&ten, 95), Some(&10));
        assert_eq!(percentile(&[10, 15], 90), Some(&15));
        assert_eq!(percentile(&[7], 90), Some(&7));
        assert_eq!(percentile::<i64>(&[], 90), None);
    }

    #[test]
    fn days_from_civil_counts_leap_days_and_carries_past_month_end() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        assert_eq!(days_from_civil(2026, 2, 29), days_from_civil(2026, 3, 1));
    }
}
