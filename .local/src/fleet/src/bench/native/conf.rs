//! The settings the native verbs read, as the bash entry's `: "${KEY:=default}"` lines set them: the
//! environment's value when it is set and not empty, else the default here. The defaults are the entry's
//! own text; `the_defaults_are_the_bash_entrys` pins each, so a changed default fails in one place.
//! A default that is one bare name of bench/own_reads.rs is a read made in this process, no program.

use std::path::PathBuf;

/// `KEY`, its default as the entry writes it (`$HOME`, `$PUB` and `$BOARD_SHIP_DAYS` expand in [`get`]).
pub const DEFAULTS: &[(&str, &str)] = &[
    ("BENCH_WINDOW_H", "24"),
    ("BENCH_QUEUE_STATS_CMD", "queue_stats"),
    ("BENCH_QUEUE_DAYS", "7"),
    ("BENCH_POINTS_STEP_MIN", "15"),
    ("BENCH_SIZES_DAYS", "28"),
    ("BENCH_SIZES_MIN", "10"),
    ("BENCH_BANDS_DAYS", "7"),
    ("KPI_THRESHOLDS", "$HOME/.config/agentctl/kpi-thresholds"),
    (
        "BENCH_HARNESSES",
        "$HOME/.config/agentctl/harnesses.json",
    ),
    ("BENCH_SOURCES_CMD", "acct_status"),
    ("BENCH_HOLDS_CMD", "dispatch_holds"),
    ("BENCH_ITEMS_CMD", "queue_view --state active"),
    (
        "BENCH_DONE_ITEMS_CMD",
        "queue_view --state done --brief",
    ),
    ("INFLOW_DAYS", "14"),
    (
        "BENCH_CHURN_MERGES_CMD",
        "git -C $PUB log origin/main --first-parent --since=60.days.ago --format=%cd --date=format-local:%Y-%m-%d",
    ),
    ("CHURN_RUN_DAYS", "3"),
    ("BENCH_INGEST", "$HOME/.local/state/notes/ingest.jsonl"),
    (
        "BENCH_BOARD_CMD",
        "notes board --json --done-days $BOARD_SHIP_DAYS",
    ),
    ("BENCH_ROADMAP_CMD", "notes projects --roadmap"),
    ("BENCH_REVIEW_MAX_DAYS", "7"),
    ("BENCH_CI_MATCH_CMD", "hub ci --pool-match"),
    (
        "BENCH_RUNS_TSV",
        "${XDG_STATE_HOME:-$HOME/.local/state}/unity-test-runs/runs.tsv",
    ),
    ("BENCH_SECTIONS_DAYS", "7"),
    ("BENCH_SECTIONS_TOP", "15"),
    ("BENCH_PRS_QUERY", "is:pr is:open author:@me archived:false"),
    ("BENCH_MERGEABLE_BUDGET_S", "30"),
    ("LEDGER_CONF_DIR", "$HOME/.config/agentctl/agents"),
    ("TRIAGE_SYSTEMCTL", "systemctl"),
    ("TRIAGE_LOG_HOURS", "24"),
    (
        "TRIAGE_ERR_RE",
        "error|fatal|traceback|failed|argument list too long|command not found|no such file|: line [0-9]+: ",
    ),
    (
        "TRIAGE_INFO_RE",
        "^([^ :]+: (kick: )?started [0-9]+ queue item|inbox-triage: [^:]+: left in [^:]+: .*#from/fleet-bench |HEAD is now at |[^ :]+: line [0-9]+: warning: )",
    ),
    ("TRIAGE_CAUSE_BACKS", "2"),
    ("REDS_DAYS", "7"),
    ("HOLD_HOURS", "24"),
    ("REDS_ETA_SAMPLES", "5"),
    ("TRIAGE_ITEMS_CMD", "queue_view --state all"),
    ("TRIAGE_RED_CMD", "bench_red_items"),
    (
        "TRIAGE_RED_SINCE_FILE",
        "${XDG_STATE_HOME:-$HOME/.local/state}/agentctl/triage-red-since",
    ),
    ("TRIAGE_RED_GAP", "21600"),
    ("TRIAGE_WATCH_AFTER", "1800"),
    ("TRIAGE_WATCH_HIGH_AFTER", "900"),
    ("BENCH_GUARD_RECUR", "2"),
    ("LANDED_DAYS", "14"),
    ("BENCH_DEFAULT_PHASE_MIN", "60"),
    ("BENCH_CAL_MIN_N", "5"),
    ("BENCH_BASIS_MIN_N", "3"),
    ("BENCH_CAL_MIN", "0.25"),
    ("BENCH_CAL_MAX", "4"),
    ("BENCH_ASKS_ALL_CMD", "ask_list"),
    ("BENCH_QUEUE_CMD", "dispatch_fill"),
    ("BENCH_PROJECTS_CMD", "notes projects --stats --json"),
    ("BENCH_DISPATCH_STATS_CMD", "dispatch_room"),
    ("BENCH_ALL_ITEMS_CMD", "queue_view --state all"),
    ("CHAIN_DAYS", "7"),
    ("BENCH_LEAD_DAYS", "28"),
    ("BENCH_RELEASES_CMD", "hub releases --json"),
    ("BENCH_RELEASED_CMD", "release-state released"),
    ("BENCH_VERDICTS_CMD", "dispatch_verdicts"),
    ("BENCH_BOARD_IDS_CMD", "notes board --json"),
    ("BENCH_SYNC_CMD", "timeout 30 store-sync-age --peers --notes"),
    ("BENCH_DUPS_CMD", "timeout 60 skill-drift --dups --json"),
    ("BENCH_STEPS_CMD", "notes log --steps --json"),
    ("BENCH_STOPPED_CMD", "dispatch_stopped"),
    ("BENCH_INTAKE_TAIL", "1000"),
    ("PRIO_SAMPLE", "3"),
];

/// The settings the reds read whose `: "${KEY:=default}"` line is a shared lib's under `.local/lib`
/// (board-keys, triage-routes, main-state, plan-phases): `KEY` and its default as written there.
pub const LIB_DEFAULTS: &[(&str, &str)] = &[
    ("KPI_BOARD", "agent-runtime"),
    (
        "TRIAGE_SPENT_FILE",
        "${XDG_STATE_HOME:-$HOME/.local/state}/agentctl/triage-spent",
    ),
    ("TRIAGE_SPENT_STALE_MIN", "60"),
    ("MAIN_STALE_HOURS", "72"),
    ("MAIN_CACHE", "${XDG_CACHE_HOME:-$HOME/.cache}/fleet"),
    (
        "PLAN_DIRS",
        "$HOME/.claude/plans:$HOME/.claude-personal/plans${PLAN_STORE:+:$PLAN_STORE}",
    ),
    ("PLAN_CUTOVER_EPOCH", "1796781600"),
];

/// The entry's `BOARD_SHIP_DAYS=7` (a plain assignment, so no env override).
pub const BOARD_SHIP_DAYS: &str = "7";

/// plan-phases.sh's `PLAN_LEDGER_DAYS` and `PLAN_QUIET_MIN` (plain assignments, so no env override).
pub const PLAN_LEDGER_DAYS: i64 = 30; // mechanism: the bash lib's number, pinned by the tests below
pub const PLAN_QUIET_MIN: i64 = 60; // mechanism: the bash lib's number, pinned by the tests below

/// The entry's `DONE_KEYS_SIZES=...`: the fields the sizes read of the done items keeps.
pub const DONE_KEYS_SIZES: &str =
    "finished,queued,row,size,started,status,type,work_min,outcome,from,merged,project";

pub(super) fn home() -> String {
    agent_core::session::home().display().to_string()
}

/// `$PUB` of dotfiles-repos.sh: `$DOTFILES`, else the stowed public checkout.
fn pub_repo() -> String {
    std::env::var("DOTFILES")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| format!("{}/.dotfiles", home()))
}

/// `$NAME` when set and not empty, else `fallback` under `$HOME` (`${NAME:-$HOME/fallback}`).
fn xdg(name: &str, fallback: &str) -> String {
    std::env::var(name)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| format!("{}/{fallback}", home()))
}

/// `$PLAN_STORE`, which plan-phases.sh resolves at load: else the registry's `plans` store.
pub(super) fn plan_store() -> String {
    std::env::var("PLAN_STORE")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| agent_core::store::path("plans").display().to_string())
}

/// The environment's `key` when it is set and not empty, else its default; "" for a key with none.
pub fn get(key: &str) -> String {
    if let Some(v) = std::env::var(key).ok().filter(|v| !v.is_empty()) {
        return v;
    }
    DEFAULTS
        .iter()
        .chain(LIB_DEFAULTS)
        .find(|(k, _)| *k == key)
        .map(|(_, d)| *d)
        .map(|d| {
            d.replace(
                "${XDG_STATE_HOME:-$HOME/.local/state}",
                &xdg("XDG_STATE_HOME", ".local/state"),
            )
            .replace(
                "${XDG_CACHE_HOME:-$HOME/.cache}",
                &xdg("XDG_CACHE_HOME", ".cache"),
            )
            .replace("${PLAN_STORE:+:$PLAN_STORE}", &format!(":{}", plan_store()))
            .replace("$HOME", &home())
            .replace("$PUB", &pub_repo())
            .replace("$BOARD_SHIP_DAYS", BOARD_SHIP_DAYS)
        })
        .unwrap_or_default()
}

/// A whole number setting; a value that is not one is the refusal the bash arithmetic gave.
pub fn whole(key: &str) -> Result<i64, String> {
    let v = get(key);
    v.trim()
        .parse()
        .map_err(|_| format!("{key} is {v:?}, not a whole number"))
}

/// The entry's FIX_SINCE: Sentinel's fix watermark (`SENTINEL_SINCE`) when it is an epoch, else 0.
pub fn fix_since() -> i64 {
    std::env::var("SENTINEL_SINCE")
        .ok()
        .filter(|v| agent_core::digits(v))
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
}

/// main-state.sh's SCHEDULES_SYNC: the run ledger's client, `<checkout>/.local/bin/schedules-sync`.
pub fn schedules_sync() -> String {
    std::env::var("SCHEDULES_SYNC")
        .ok()
        .filter(|v| !v.is_empty())
        .or_else(|| {
            crate::front::local()
                .ok()
                .map(|l| l.join("bin/schedules-sync").display().to_string())
        })
        .unwrap_or_else(|| "schedules-sync".into())
}

/// The bench store (`FLEET_BENCH_DIR`, else `<store>/bench`): the progress samples and the estimates.
pub fn bench_dir() -> Result<PathBuf, String> {
    match std::env::var_os("FLEET_BENCH_DIR").filter(|v| !v.is_empty()) {
        Some(d) => Ok(PathBuf::from(d)),
        None => agent_core::store::dir("bench").map_err(|e| e.to_string()),
    }
}

/// The shepherd store (`FLEET_SHEPHERD_DIR`, else `<store>/shepherd`).
pub fn shepherd_dir() -> Result<PathBuf, String> {
    match std::env::var_os("FLEET_SHEPHERD_DIR").filter(|v| !v.is_empty()) {
        Some(d) => Ok(PathBuf::from(d)),
        None => agent_core::store::dir("shepherd").map_err(|e| e.to_string()),
    }
}

/// `BENCH_OUTCOMES_DIR`: the session-outcomes store.
pub fn outcomes_dir() -> Result<PathBuf, String> {
    match std::env::var_os("BENCH_OUTCOMES_DIR").filter(|v| !v.is_empty()) {
        Some(d) => Ok(PathBuf::from(d)),
        None => agent_core::store::dir("outcomes").map_err(|e| e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::own_reads;

    fn entry() -> String {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../fleet-bench/fleet-bench");
        std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
    }

    /// The text between `: "${KEY:=` and the `}"` that closes it, on the entry's line for KEY.
    fn entry_default(text: &str, key: &str) -> Option<String> {
        let head = format!(": \"${{{key}:=");
        let line = text.lines().find(|l| l.starts_with(&head))?;
        let rest = &line[head.len()..];
        Some(rest[..rest.find("}\"")?].to_string())
    }

    /// The settings made in this process that bash still reads too, each with the command it runs:
    /// the same read as the name in DEFAULTS. A setting not here has no line in the entry.
    const BASH_READS: &[(&str, &str)] = &[
        ("BENCH_QUEUE_STATS_CMD", "agent-queue stats --json"),
        (
            "BENCH_HOLDS_CMD",
            "timeout 30 fleet-dispatch provider-holds",
        ),
        ("BENCH_ASKS_ALL_CMD", "agent-ask list --all"),
    ];

    #[test]
    fn the_defaults_are_the_bash_entrys() {
        let text = entry();
        for (key, default) in DEFAULTS {
            if own_reads::known(default) {
                let line = entry_default(&text, key);
                let own = BASH_READS.iter().find(|(k, _)| k == key);
                assert_eq!(
                    line.as_deref(),
                    own.map(|(_, l)| *l),
                    "{key}: bash's own read of it"
                );
                continue;
            }
            assert_eq!(
                entry_default(&text, key).as_deref(),
                Some(*default),
                "{key} differs from the bash entry's line"
            );
        }
        assert!(text.contains(&format!("\nBOARD_SHIP_DAYS={BOARD_SHIP_DAYS} ")));
        let crate_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let libs: Vec<String> = [
            "../../lib/board-keys.sh",
            "../../lib/triage-routes.sh",
            "../../lib/main-state.sh",
            "../../lib/plan-phases.sh",
        ]
        .iter()
        .map(|f| std::fs::read_to_string(crate_dir.join(f)).unwrap())
        .collect();
        for (key, default) in LIB_DEFAULTS {
            let found: Vec<_> = libs.iter().filter_map(|t| entry_default(t, key)).collect();
            assert_eq!(
                found,
                [default.to_string()],
                "{key}: one lib line, with this default"
            );
        }
        let plans = &libs[3];
        assert!(plans.contains(&format!("\nPLAN_LEDGER_DAYS={PLAN_LEDGER_DAYS}\n")));
        assert!(plans.contains(&format!("\nPLAN_QUIET_MIN={PLAN_QUIET_MIN} ")));
        assert!(text.contains(&format!("\nDONE_KEYS_SIZES={DONE_KEYS_SIZES}\n")));
    }

    #[test]
    fn an_empty_value_reads_as_unset_and_a_default_expands() {
        std::env::set_var("BENCH_UNIT_TEST_QUEUE_DAYS", "");
        assert_eq!(get("BENCH_UNIT_TEST_QUEUE_DAYS"), "");
        assert_eq!(get("BENCH_QUEUE_DAYS"), "7");
        assert!(get("KPI_THRESHOLDS").ends_with("/.config/agentctl/kpi-thresholds"));
        assert!(get("BENCH_BOARD_CMD").ends_with("--done-days 7"));
        assert!(get("BENCH_CHURN_MERGES_CMD").starts_with("git -C /"));
        assert_eq!(whole("BENCH_SIZES_MIN"), Ok(10));
    }
}
