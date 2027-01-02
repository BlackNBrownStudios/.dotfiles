//! Every `DAYLOG_*` setting and its default, and the clock they are read by. A setting that is unset
//! or empty reads its default.

use std::path::PathBuf;

/// The setting `var`; empty for a name with no default.
pub(super) fn get(var: &str) -> String {
    let set = fleet_base::var(var);
    if !set.is_empty() {
        return set;
    }
    let home = || agent_core::session::home().display().to_string();
    let state = || match fleet_base::var("XDG_STATE_HOME") {
        s if s.is_empty() => format!("{}/.local/state", home()),
        s => s,
    };
    let word = match var {
        "SCHEDULES_SYNC" => "schedules-sync",
        "DAYLOG_STATE" => return format!("{}/fleet/state.json", state()),
        "DAYLOG_GROUPS" => return format!("{}/.config/areas/groups", home()),
        // Logins besides the gh one whose merged PRs count (fleet-worker).
        "DAYLOG_AUTHORS" => return format!("{}/.config/day-log/authors", home()),
        "DAYLOG_WATCH_LOG" => {
            return format!(
                "{}/watch.log",
                agent_core::store::path("shepherd").display()
            )
        }
        "DAYLOG_BENCH_CMD" => "fleet-bench",
        // Seconds the Sunday gate-changes report may run: it reads every repo's week over the network
        // (ar-6838), and an unbounded read held the nightly past 590 s.
        "DAYLOG_GATES_TIMEOUT" => "300", // mechanism: a guard on a hung read, not a policy
        "DAYLOG_USAGE_CMD" => "agent-usage",
        "DAYLOG_HOLD_CMD" => "agent-hold",
        "DAYLOG_UNITY_CMD" => "pgrep -cx Unity",
        // hub-core card figures: Needs you, Sessions and Done today.
        "DAYLOG_NEEDS_CMD" => "hub-figure",
        "DAYLOG_OUTCOMES_DIR" => return agent_core::store::path("outcomes").display().to_string(),
        "DAYLOG_REFS_DIR" => return format!("{}/.notes/journal/refs", home()),
        // A synced copy of today older than this says so.
        "DAYLOG_STALE_S" => "900", // mechanism: three of the holder's 5-minute day-log.timer passes
        // A record of today gathered within this is read, never gathered again.
        "DAYLOG_FRESH_S" => "600", // mechanism: two timer passes, 5 minutes apart with a gather of about a minute (2026-12-16, ar-10066)
        "DAYLOG_QUEUE_CMD" => "agent-queue",
        "DAYLOG_FLEET_CMD" => "fleet-sessions",
        "DAYLOG_NOTES_DIR" => return format!("{}/.notes", home()),
        "DAYLOG_NOTES_CMD" => "notes",
        "DAYLOG_RUNS" => {
            let dir = fleet_store::proof::Env::from_env().state_dir;
            return dir.join("runs.jsonl").display().to_string();
        }
        "DAYLOG_CALLS" => return crate::calls::path().display().to_string(),
        "DAYLOG_AGENTS_DIR" => return format!("{}/.config/agentctl/agents", home()),
        "DAYLOG_JUDGE_CMD" => "judge-eval",
        "DAYLOG_CI_FAILURES_CMD" => {
            let script = ".claude/skills/ci-cleanup/ci-failures.py";
            return format!("python3 {}/{script}", home());
        }
        "DAYLOG_CI_CACHE" => return format!("{}/.cache/day-log/ci-cost", home()),
        // `hub ci pass`: the one CI pass rate (hub_core::builds::verdict).
        "DAYLOG_HUB_CMD" => "hub",
        _ => "",
    };
    word.into()
}

/// The records' directory: `$DAYLOG_DIR`, else the `daylog` store.
pub(super) fn dir() -> Result<PathBuf, String> {
    match fleet_base::var("DAYLOG_DIR") {
        s if s.is_empty() => agent_core::store_write_dir!("daylog").map_err(|e| format!("{e:#}")),
        s => Ok(s.into()),
    }
}

/// Now, in epoch seconds: `$DAYLOG_NOW` for a test, else the clock.
pub(super) fn now() -> i64 {
    fleet_base::var("DAYLOG_NOW")
        .parse()
        .unwrap_or_else(|_| fleet_base::clock::now())
}

/// Today's local date.
pub(super) fn today() -> String {
    fleet_base::clock::local_day(now())
}

/// The date of day number `n`.
pub(super) fn day_of(n: i64) -> String {
    fleet_base::clock::utc_z(n * 86_400)[..10].to_string()
}

/// The day before `today`.
pub(super) fn yesterday() -> String {
    day_of(fleet_base::clock::day_num(&today()).unwrap_or(0) - 1)
}
