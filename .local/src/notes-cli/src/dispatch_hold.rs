//! The rows dispatch parked by rule: the agent rows whose latest verdict in fleet-dispatch's
//! `verdicts.jsonl` carries `exit: "hold"` (a skip by rule no person is needed for, that a text edit
//! or a new policy judges afresh; `fleet-dispatch/lib/verdicts.sh` `skip_exits`). The board feed
//! sets each such row's `parked` with the human's own per-row hold (`#hold/row-<id>`), so every
//! surface counts parked rows out of one field and none reads the log itself.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::OnceLock;

/// `fleet-dispatch`'s dir (its `FLEET_DISPATCH_DIR`), where `verdicts.jsonl` lives.
fn dir() -> PathBuf {
    match std::env::var_os("FLEET_DISPATCH_DIR").filter(|v| !v.is_empty()) {
        Some(d) => PathBuf::from(d),
        None => PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".agent/dispatch"),
    }
}

/// The human's hold on one row (`agent-hold`'s `row-<id>`, which `agent-hold release` lifts): an
/// open row (`state`) is parked while a tag of `tags` says so.
pub(crate) fn parks(state: &str, tags: &[String]) -> bool {
    state == "open" && tags.iter().any(|t| t.starts_with("hold/row-"))
}

/// Park an open agent row of `project` whose id is in `held`: the verdict half of `parked`.
pub(crate) fn park_row(
    parked: &mut bool,
    (project, id, open): (&str, Option<&str>, bool),
    held: &HashSet<(String, String)>,
) {
    *parked |= open && id.is_some_and(|i| held.contains(&(project.to_string(), i.to_string())));
}

/// Every (project, row id) whose latest verdict is a held exit, read once per process. An
/// unreadable log parks nothing: the count then reads high, never low.
pub(crate) fn held() -> &'static HashSet<(String, String)> {
    static HELD: OnceLock<HashSet<(String, String)>> = OnceLock::new();
    HELD.get_or_init(|| {
        std::fs::read_to_string(dir().join("verdicts.jsonl"))
            .map_or_else(|_| HashSet::new(), |t| parse(&t))
    })
}

/// The held rows of a `verdicts.jsonl` body: a later verdict for a row, with no exit, un-parks it.
/// A `failed` or `cleared` line is bookkeeping and never decides, as in fleet-dispatch's
/// `exits_size_state`. A row stays parked until dispatch writes its next verdict, which a text edit
/// or a new policy brings on the next pass, the same lag dispatch itself has.
fn parse(log: &str) -> HashSet<(String, String)> {
    let mut latest: HashMap<(String, String), bool> = HashMap::new();
    for l in log.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(l) else {
            continue;
        };
        if v["lane"] != "agent" || matches!(v["verdict"].as_str(), Some("failed" | "cleared")) {
            continue;
        }
        let (Some(p), Some(k)) = (v["project"].as_str(), v["key"].as_str()) else {
            continue;
        };
        latest.insert(
            (p.to_string(), k.to_string()),
            v["exit"].as_str() == Some("hold"),
        );
    }
    latest
        .into_iter()
        .filter_map(|(k, held)| held.then_some(k))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{park_row, parse};

    #[test]
    fn a_later_verdict_without_the_exit_unparks_the_row() {
        let log = [
            r#"{"project":"p","lane":"agent","key":"p-1","verdict":"skip"}"#,
            r#"{"project":"p","lane":"agent","key":"p-1","verdict":"skip","exit":"hold"}"#,
            r#"{"project":"p","lane":"agent","key":"p-2","verdict":"skip","exit":"hold"}"#,
            r#"{"project":"p","lane":"agent","key":"p-2","verdict":"dispatch"}"#,
            r#"{"project":"p","lane":"agent","key":"p-3","verdict":"skip","exit":"plan"}"#,
            r#"{"project":"p","lane":"human","key":"p-4","exit":"hold"}"#,
            r#"{"project":"p","lane":"agent","key":"p-1","verdict":"failed"}"#,
            r#"{"project":"p","lane":"agent","key":"p-5","verdict":"skip","exit":"hold"}"#,
            r#"{"project":"p", "lane": "agent", "key":"p-5","verdict":"cleared"}"#,
            "not json",
        ]
        .join("\n");
        let held = parse(&log);
        assert_eq!(held.len(), 2, "{held:?}");
        assert!(
            held.contains(&("p".to_string(), "p-1".to_string())),
            "a failed line is skipped"
        );
        assert!(
            held.contains(&("p".to_string(), "p-5".to_string())),
            "so is a cleared one"
        );
    }

    #[test]
    fn park_row_joins_project_and_id_on_an_open_row_only() {
        let held = parse(r#"{"project":"p","lane":"agent","key":"p-1","exit":"hold"}"#);
        let run = |project, id, open| {
            let mut parked = false;
            park_row(&mut parked, (project, id, open), &held);
            parked
        };
        assert!(run("p", Some("p-1"), true));
        assert!(
            !run("p", Some("p-1"), false),
            "a started row is never parked"
        );
        assert!(!run("q", Some("p-1"), true), "another project's row");
        assert!(!run("p", Some("p-2"), true));
        assert!(!run("p", None, true), "a row with no id");
    }
}
