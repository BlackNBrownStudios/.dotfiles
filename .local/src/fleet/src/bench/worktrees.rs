//! fleet-bench's worktrees_held (lib/ledger.sh ledger_local, kpi.sh worktrees_unreadable): the
//! worktrees each fleet roster host holds, from the newest fresh row it wrote to the synced
//! worktree-gc.jsonl. A roster host with no row newer than the stale window is dark, so the counts
//! read `?` and the check names it; a host whose gc stopped writing is never read as holding none
//! (ar-10555). A row with no host, or a host off the roster, counts for none: the fleet is the
//! roster. No roster at all reads `?` too.

use fleet_base::json::{self, Value};
use std::path::Path;

/// The log's rows that parse as objects, one a line (jq's `try fromjson catch null | objects`);
/// none when it cannot be read.
pub fn rows(log: &Path) -> Vec<Value> {
    let text = std::fs::read(log).unwrap_or_default();
    String::from_utf8_lossy(&text)
        .lines()
        .filter_map(json::parse)
        .filter(|v| matches!(v, Value::Obj(_)))
        .collect()
}

/// Each roster host with its newest row in (t - stale_h, t + 1h], `None` for a dark host.
fn newest<'a>(
    rows: &'a [Value],
    hosts: &'a [String],
    t: i64,
    stale_h: i64,
) -> Vec<(&'a str, Option<&'a Value>)> {
    let fresh = |r: &&Value| {
        r.at("epoch")
            .as_f64()
            .is_some_and(|e| e > (t - stale_h * 3600) as f64 && e <= (t + 3600) as f64)
    };
    let epoch = |r: &Value| r.at("epoch").as_f64().unwrap_or(f64::MIN);
    hosts
        .iter()
        .map(|h| {
            let mine = rows
                .iter()
                .filter(fresh)
                .filter(|r| r.at("host").as_str() == Some(h));
            let top = mine.fold(None::<&Value>, |best, r| match best {
                Some(b) if epoch(b) > epoch(r) => Some(b),
                _ => Some(r),
            });
            (h.as_str(), top)
        })
        .collect()
}

/// The ledger's lines: each count's max over the roster (`?` when a host is dark or its row has no
/// number for it, or there is no roster), then `worktrees_gc_dark=` naming the dark hosts (`?` with
/// no roster, no line when none is dark).
pub fn ledger(rows: &[Value], hosts: &[String], t: i64, stale_h: i64) -> String {
    let per = newest(rows, hosts, t, stale_h);
    let mut out = String::new();
    for k in ["held", "held_over_7d"] {
        let n: Option<Vec<f64>> = per
            .iter()
            .map(|(_, r)| r.and_then(|r| r.at(k).as_f64()))
            .collect();
        let v = match n.filter(|n| !n.is_empty()) {
            Some(n) => json::num(n.into_iter().fold(f64::MIN, f64::max)),
            None => "?".into(),
        };
        out += &format!("worktrees_{k}={v}\n");
    }
    let dark = dark(&per);
    if hosts.is_empty() {
        out += "worktrees_gc_dark=?\n";
    } else if !dark.is_empty() {
        out += &format!("worktrees_gc_dark={}\n", dark.join(","));
    }
    out
}

fn dark<'a>(per: &[(&'a str, Option<&Value>)]) -> Vec<&'a str> {
    per.iter()
        .filter(|(_, r)| r.is_none())
        .map(|(h, _)| *h)
        .collect()
}

/// kpi --check's `unreadable:` line for worktrees_held, none when every roster host wrote a fresh
/// row.
pub fn unreadable(rows: &[Value], hosts: &[String], t: i64, stale_h: i64) -> Option<String> {
    if hosts.is_empty() {
        return Some("unreadable: worktrees_held reads each fleet roster host's worktree-gc row, and fleet_hosts read no roster here\n".into());
    }
    let dark = dark(&newest(rows, hosts, t, stale_h));
    (!dark.is_empty()).then(|| {
        format!(
            "unreadable: worktrees_held: no worktree-gc row in {stale_h}h from {}; its gc stopped writing (agentctl status gc there)\n",
            dark.join(", ")
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: i64 = 1_800_000_000;

    fn row(host: Option<&str>, ago: i64, held: &str) -> Value {
        let h = host.map_or(String::new(), |h| format!(r#""host":"{h}","#));
        json::parse(&format!(
            r#"{{{h}"epoch":{},"held":{held},"held_over_7d":1}}"#,
            T - ago
        ))
        .unwrap()
    }

    fn roster(h: &[&str]) -> Vec<String> {
        h.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn takes_each_hosts_newest_fresh_row_and_the_worst_host() {
        let r = vec![
            row(Some("a"), 7200, "9"),
            row(Some("a"), 60, "3"),
            row(Some("b"), 600, "5"),
        ];
        let out = ledger(&r, &roster(&["a", "b"]), T, 48);
        assert_eq!(out, "worktrees_held=5\nworktrees_held_over_7d=1\n");
        assert_eq!(unreadable(&r, &roster(&["a", "b"]), T, 48), None);
    }

    #[test]
    fn a_host_that_stopped_writing_reads_unknown_and_is_named() {
        let r = vec![
            row(Some("a"), 60, "3"),
            row(Some("b"), 3 * 86400, "5"),
            row(None, 60, "1"),
            row(Some("gone"), 60, "70"),
        ];
        let hosts = roster(&["a", "b"]);
        let out = ledger(&r, &hosts, T, 48);
        assert_eq!(
            out,
            "worktrees_held=?\nworktrees_held_over_7d=?\nworktrees_gc_dark=b\n"
        );
        let line = unreadable(&r, &hosts, T, 48).unwrap();
        assert!(
            line.starts_with("unreadable: worktrees_held: no worktree-gc row in 48h from b;"),
            "{line}"
        );
    }

    #[test]
    fn a_row_from_the_future_or_with_no_count_does_not_pass() {
        let r = vec![row(Some("a"), -7200, "3")];
        assert!(ledger(&r, &roster(&["a"]), T, 48).ends_with("worktrees_gc_dark=a\n"));
        let r = vec![row(Some("a"), 60, "null")];
        assert!(ledger(&r, &roster(&["a"]), T, 48)
            .starts_with("worktrees_held=?\nworktrees_held_over_7d=1\n"));
    }

    #[test]
    fn no_roster_is_unknown() {
        let r = vec![row(Some("a"), 60, "3")];
        assert_eq!(
            ledger(&r, &[], T, 48),
            "worktrees_held=?\nworktrees_held_over_7d=?\nworktrees_gc_dark=?\n"
        );
        assert!(unreadable(&r, &[], T, 48)
            .unwrap()
            .contains("fleet_hosts read no roster"));
    }
}
