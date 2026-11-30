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
fn parse(log: &str) -> HashSet<(String, String)> {
    let mut latest: HashMap<(String, String), bool> = HashMap::new();
    for l in log.lines().filter(|l| l.contains("\"lane\":\"agent\"")) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(l) else {
            continue;
        };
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
    use super::parse;

    #[test]
    fn a_later_verdict_without_the_exit_unparks_the_row() {
        let log = [
            r#"{"project":"p","lane":"agent","key":"p-1","verdict":"skip"}"#,
            r#"{"project":"p","lane":"agent","key":"p-1","verdict":"skip","exit":"hold"}"#,
            r#"{"project":"p","lane":"agent","key":"p-2","verdict":"skip","exit":"hold"}"#,
            r#"{"project":"p","lane":"agent","key":"p-2","verdict":"dispatch"}"#,
            r#"{"project":"p","lane":"agent","key":"p-3","verdict":"skip","exit":"plan"}"#,
            r#"{"project":"p","lane":"human","key":"p-4","exit":"hold"}"#,
            "not json",
        ]
        .join("\n");
        let held = parse(&log);
        assert_eq!(held.len(), 1, "{held:?}");
        assert!(held.contains(&("p".to_string(), "p-1".to_string())));
    }
}
