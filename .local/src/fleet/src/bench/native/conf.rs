//! The settings the native verbs read, as the bash entry's `: "${KEY:=default}"` lines set them: the
//! environment's value when it is set and not empty, else the default here. The defaults are the entry's
//! own text; `the_defaults_are_the_bash_entrys` pins each, so a changed default fails in one place.

use std::path::PathBuf;

/// `KEY`, its default as the entry writes it (`$HOME`, `$PUB` and `$BOARD_SHIP_DAYS` expand in [`get`]).
pub const DEFAULTS: &[(&str, &str)] = &[
    ("BENCH_WINDOW_H", "24"),
    ("BENCH_QUEUE_STATS_CMD", "agent-queue stats --json"),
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
    ("BENCH_SOURCES_CMD", "claude-acct status --json"),
    (
        "BENCH_HOLDS_CMD",
        "timeout 30 fleet-dispatch provider-holds",
    ),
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
    ("BENCH_SECTIONS_DAYS", "7"),
    ("BENCH_SECTIONS_TOP", "15"),
    ("BENCH_PRS_QUERY", "is:pr is:open author:@me archived:false"),
    ("BENCH_MERGEABLE_BUDGET_S", "30"),
];

/// The entry's `BOARD_SHIP_DAYS=7` (a plain assignment, so no env override).
pub const BOARD_SHIP_DAYS: &str = "7";

/// The entry's `DONE_KEYS_SIZES=...`: the fields the sizes read of the done items keeps.
pub const DONE_KEYS_SIZES: &str =
    "finished,queued,row,size,started,status,type,work_min,outcome,from,merged,project";

fn home() -> String {
    agent_core::session::home().display().to_string()
}

/// `$PUB` of dotfiles-repos.sh: `$DOTFILES`, else the stowed public checkout.
fn pub_repo() -> String {
    std::env::var("DOTFILES")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| format!("{}/.dotfiles", home()))
}

/// The environment's `key` when it is set and not empty, else its default; "" for a key with none.
pub fn get(key: &str) -> String {
    if let Some(v) = std::env::var(key).ok().filter(|v| !v.is_empty()) {
        return v;
    }
    DEFAULTS
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, d)| {
            d.replace("$HOME", &home())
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

/// `CLAUDE_STARTUP_LOG`: one row a SessionStart.
pub fn startup_log() -> Result<PathBuf, String> {
    match std::env::var_os("CLAUDE_STARTUP_LOG").filter(|v| !v.is_empty()) {
        Some(f) => Ok(PathBuf::from(f)),
        None => Ok(agent_core::store::dir("telemetry")
            .map_err(|e| e.to_string())?
            .join("claude-startup.jsonl")),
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

    #[test]
    fn the_defaults_are_the_bash_entrys() {
        let text = entry();
        for (key, default) in DEFAULTS {
            assert_eq!(
                entry_default(&text, key).as_deref(),
                Some(*default),
                "{key} differs from the bash entry's line"
            );
        }
        assert!(text.contains(&format!("\nBOARD_SHIP_DAYS={BOARD_SHIP_DAYS} ")));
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
