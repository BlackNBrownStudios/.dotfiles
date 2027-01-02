//! What one file costs the agent store's history: every commit that changes a file stores it whole again, so a log
//! that is one growing file and not segments of `seglog.cap_bytes` ([`agent_core::seglog`]) costs its size times its
//! commits. `store-sync-age --peers` reads it. On 2026-12-31 `sessions/dotfiles/sessions.jsonl` alone stored 34 GiB in
//! a day, and the forge's nightly gc was the first thing to show it (ar-12696).

use crate::sessions::gitfacts::git_stdin;
use agent_core::forge::remote::git_cmd;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Stdio;

/// mechanism: a unit.
const MIB: u64 = 1 << 20;

/// What one file's versions may add to the store in a day, uncompressed: 2.3 to 34 GiB was each log moved to segments
/// (2026-12-31), 1.0 GiB the largest file left whole, the `prs/` rows of this repo (2027-01-01).
/// mechanism: a fault line, not an operator choice; measured: between those two.
const DAY_BYTES: u64 = 2048 * MIB;

/// One file's versions over the cap.
#[derive(Default, Clone, Copy, PartialEq, Debug)]
struct Cost {
    versions: u64,
    bytes: u64,
}

/// `(blob, path)` for each version a `git log --raw --no-abbrev` lists, a delete left out.
fn versions(raw: &str) -> BTreeSet<(&str, &str)> {
    raw.lines()
        .filter_map(|l| {
            let (meta, path) = l.strip_prefix(':')?.split_once('\t')?;
            let blob = meta.split(' ').nth(3)?;
            blob.bytes().any(|b| b != b'0').then_some((blob, path))
        })
        .collect()
}

/// Each path's cost, from `cat-file`'s `<blob> <size>` lines; a version of `cap` bytes or less costs nothing.
fn costs(versions: &BTreeSet<(&str, &str)>, sizes: &str, cap: u64) -> BTreeMap<String, Cost> {
    let sizes: BTreeMap<&str, u64> = sizes
        .lines()
        .filter_map(|l| l.split_once(' '))
        .filter_map(|(blob, n)| Some((blob, n.parse().ok()?)))
        .collect();
    let mut by: BTreeMap<String, Cost> = BTreeMap::new();
    for (blob, path) in versions {
        if let Some(size) = sizes.get(blob).filter(|n| **n > cap) {
            let c = by.entry(path.to_string()).or_default();
            c.versions += 1;
            c.bytes += size;
        }
    }
    by
}

/// The costs of the commits `store` took since `after`, merges aside; None when git could not say.
fn since(store: &Path, after: i64, cap: u64) -> Option<BTreeMap<String, Cost>> {
    let after = format!("--since=@{after}");
    let mut log = git_cmd(
        store,
        &[
            "-c",
            "core.quotePath=false",
            "log",
            "--no-merges",
            "--no-renames",
            "--raw",
            "--no-abbrev",
            "--format=",
            &after,
            "HEAD",
        ],
    );
    log.stdin(Stdio::null()).stderr(Stdio::null());
    let (code, raw) = fleet_base::code_and_out(&mut log);
    if code != 0 {
        return None;
    }
    let found = versions(&raw);
    let blobs: String = found.iter().map(|(b, _)| format!("{b}\n")).collect();
    let args = ["cat-file", "--batch-check=%(objectname) %(objectsize)"];
    let sizes = git_stdin(&store.to_string_lossy(), &args, blobs)?;
    Some(costs(&found, &sizes, cap))
}

/// The files over `limit` bytes in the day and still at that rate in the last hour, costliest first: one already
/// fixed clears within the hour.
fn heavy(
    day: &BTreeMap<String, Cost>,
    hour: &BTreeMap<String, Cost>,
    limit: u64,
) -> Vec<(String, Cost)> {
    let mut out: Vec<(String, Cost)> = day
        .iter()
        .filter(|(p, c)| c.bytes > limit && hour.get(*p).is_some_and(|h| h.bytes > limit / 24))
        .map(|(p, c)| (p.clone(), *c))
        .collect();
    out.sort_by_key(|(_, c)| std::cmp::Reverse(c.bytes));
    out
}

/// The red line on the files `store` keeps whole and commits again and again, none when there is no such file; Err is
/// the line for a git that could not say.
pub(super) fn red_line(store: &Path, now: i64) -> Result<Option<String>, String> {
    let cap = agent_core::seglog::cap_bytes();
    let read = |secs: i64| {
        since(store, now - secs, cap)
            .ok_or_else(|| "store sync file sizes: git could not read them".to_string())
    };
    let hour = read(3_600)?;
    // The day is read only when the hour asks for it.
    if hour.values().all(|c| c.bytes <= DAY_BYTES / 24) {
        return Ok(None);
    }
    let heavy = heavy(&read(86_400)?, &hour, DAY_BYTES);
    if heavy.is_empty() {
        return Ok(None);
    }
    let each: Vec<String> = heavy
        .iter()
        .map(|(p, c)| format!("{p} {} MiB in {} commits", c.bytes / MIB, c.versions))
        .collect();
    Ok(Some(format!(
        "store sync big files: {} in 24 h (limit {} MiB a file); keep each as segments: agent-queue docs/troubleshooting.md",
        each.join(", "),
        DAY_BYTES / MIB
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ZERO: &str = "0000000000000000000000000000000000000000";

    #[test]
    fn a_file_costs_each_version_over_the_cap_and_a_delete_costs_nothing() {
        let raw = format!(
            ":100644 100644 a1 b1 M\tlog.jsonl\n:100644 100644 b1 b2 M\tlog.jsonl\n\n:000000 100644 {ZERO} c1 A\ta b.d/live-h.jsonl\n:100644 000000 b2 {ZERO} D\tlog.jsonl\n"
        );
        let found = versions(&raw);
        assert_eq!(found.len(), 3, "{found:?}");
        let by = costs(&found, "b1 300\nb2 301\nc1 256\nb9 missing\n", 256);
        let want = Cost {
            versions: 2,
            bytes: 601,
        };
        assert_eq!(by, BTreeMap::from([("log.jsonl".to_string(), want)]));
    }

    #[test]
    fn a_file_is_heavy_over_the_days_limit_and_while_it_still_grows() {
        let of = |rows: &[(&str, u64)]| -> BTreeMap<String, Cost> {
            rows.iter()
                .map(|(p, bytes)| {
                    (
                        p.to_string(),
                        Cost {
                            versions: 9,
                            bytes: *bytes,
                        },
                    )
                })
                .collect()
        };
        let day = of(&[
            ("big", 2401),
            ("bigger", 9000),
            ("fixed", 9000),
            ("small", 2400),
        ]);
        let hour = of(&[
            ("big", 101),
            ("bigger", 101),
            ("fixed", 100),
            ("small", 900),
        ]);
        let names: Vec<String> = heavy(&day, &hour, 2400)
            .into_iter()
            .map(|(p, _)| p)
            .collect();
        assert_eq!(names, ["bigger", "big"]);
    }
}
