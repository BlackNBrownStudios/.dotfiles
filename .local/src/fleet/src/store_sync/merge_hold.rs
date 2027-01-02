//! The `hold` merge driver (`holds/* merge=hold`, agent.attributes): agent-hold's `key: value` lines, the result
//! left in <ours>. Why: the workstation and razer-laptop both set holds/promote at 14:12 on 2026-12-06, each with
//! its own since and by, the text merge stopped the lease holder's sync, and dispatch refused every worker for 20
//! minutes (ar-7832).
//!
//! A clean text merge stands. Otherwise both sides wrote one hold, often each from nothing (an add/add, which git
//! merges against an empty base). It is one hold, in force either way, and the merge is the same file from either
//! side:
//! - the winner: a side by the human over one that is not (agent-hold refuses an agent's re-set of the human's
//!   hold), else the earlier since, else the lower by, else the lower blob; its other keys stand whole.
//! - the lists (granted, granted_ask, roster, scope, lowered) are both sides' entries, so no grant is lost and the
//!   release still restores every unit either side lowered.
//! - until: none when either side has none, else the later one, so the hold ends only when both would have.
//! - a human's hold over an agent's keeps its own until, grants, roster and scope (agent-hold grants on one only on
//!   the human's answered ask, and a human's hold says when it ends); only lowered takes both sides' units.
//! - reason: the winner's, plus the other side's with its by and since when the winner's does not hold it; a claim
//!   keeps the winner's alone, as it names one holder, and sync.log names the claim that lost.
//!
//! An edit against a delete (a release on one side) still conflicts: git calls no driver for it. Two kinds (a
//! claim and a hold), two resources, or a side that is not a hold (no resource:, or a since no date reads) still
//! conflict (exit 1).

use std::path::Path;

use super::{hash_file, lines_of, merge_file, read, Ctx};
use crate::text::records;
use agent_core::line_value;

/// The lists, merged as both sides' entries.
const LISTS: [&str; 5] = ["granted", "granted_ask", "roster", "scope", "lowered"]; // mechanism: agent-hold's list keys, its file format

/// The driver: 0 with the merge in `ours`, 1 a conflict.
pub fn merge(ctx: &Ctx, base: &Path, ours: &Path, theirs: &Path, path: &str) -> i32 {
    if let Some(m) = merge_file(base, ours, theirs) {
        return i32::from(std::fs::write(ours, m).is_err());
    }
    let (ot, tt) = (read(ours), read(theirs));
    if !mergeable(&ot, &tt) {
        return 1;
    }
    let (w, l) = if wins(&tt, &ot, theirs, ours) {
        (&tt, &ot)
    } else {
        (&ot, &tt)
    };
    let f = |t: &str, k: &str| line_value(t, k).to_string();
    let human = f(w, "by") == "human" && f(l, "by") != "human";
    let mut val: Vec<(&str, String)> = LISTS
        .iter()
        .map(|&k| {
            (
                k,
                if human && k != "lowered" {
                    f(w, k)
                } else {
                    union(&f(w, k), &f(l, k))
                },
            )
        })
        .collect();
    val.push(("until", until(w, l, human)));
    val.push(("reason", reason(ctx, w, l, path)));
    i32::from(std::fs::write(ours, render(w, &val)).is_err())
}

/// The merged until: the human's own, else the later of two, else none (one side holds with no end).
fn until(w: &str, l: &str, human: bool) -> String {
    let (wu, lu) = (
        line_value(w, "until").to_string(),
        line_value(l, "until").to_string(),
    );
    if human {
        wu
    } else if !wu.is_empty() && !lu.is_empty() {
        match (
            fleet_base::clock::epoch_of(&lu),
            fleet_base::clock::epoch_of(&wu),
        ) {
            (Some(a), Some(b)) if a <= b => wu,
            _ => lu,
        }
    } else {
        String::new()
    }
}

/// The merged reason: the winner's, with the loser's appended unless it is a claim or already said; a claim
/// held on two machines is logged.
fn reason(ctx: &Ctx, w: &str, l: &str, path: &str) -> String {
    let f = |t: &str, k: &str| line_value(t, k).to_string();
    let (wr, lr, kind) = (f(w, "reason"), f(l, "reason"), f(w, "kind"));
    if kind == "claim" && f(w, "by") != f(l, "by") {
        ctx.log(
            false,
            &format!(
                "merge-hold: {path} claimed on two machines; kept {}'s, {}'s claim lost",
                f(w, "by"),
                f(l, "by")
            ),
        );
    }
    if lr.is_empty() || wr.contains(lr.as_str()) || kind == "claim" {
        return wr;
    }
    let lead = if wr.is_empty() {
        String::new()
    } else {
        format!("{wr}; ")
    };
    format!(
        "{lead}also set by {} since {}: {lr}",
        f(l, "by"),
        f(l, "since")
    )
}

/// The winner's lines with each merged value: a key's first line takes its value (an empty until goes), a later
/// line of it goes, and a key it has no line for is added after them when its value is not empty.
fn render(w: &str, val: &[(&str, String)]) -> Vec<u8> {
    let mut seen = vec![false; val.len()];
    let mut out: Vec<String> = Vec::new();
    for line in records(w) {
        let k = line.split_once(": ").map_or(line, |(k, _)| k);
        let k = k.strip_suffix(':').unwrap_or(k);
        match val.iter().position(|(vk, _)| *vk == k) {
            Some(i) => {
                if !seen[i] && (!val[i].1.is_empty() || k != "until") {
                    out.push(format!("{k}: {}", val[i].1));
                }
                seen[i] = true;
            }
            None => out.push(line.to_string()),
        }
    }
    for (i, (k, v)) in val.iter().enumerate() {
        if !seen[i] && !v.is_empty() {
            out.push(format!("{k}: {v}"));
        }
    }
    lines_of(&out.iter().map(String::as_str).collect::<Vec<_>>())
}

/// Both are holds of one resource and one kind, each with a since a date reads.
fn mergeable(a: &str, b: &str) -> bool {
    let hold = |t: &str| {
        !line_value(t, "resource").is_empty()
            && fleet_base::clock::epoch_of(line_value(t, "since")).is_some()
    };
    hold(a)
        && hold(b)
        && line_value(a, "resource") == line_value(b, "resource")
        && line_value(a, "kind") == line_value(b, "kind")
}

/// `a` wins over `b`: the human's, else the earlier since, else the lower by, else the lower blob. Byte order, so
/// every machine picks the same side.
fn wins(a: &str, b: &str, af: &Path, bf: &Path) -> bool {
    let (ah, bh) = (line_value(a, "by"), line_value(b, "by"));
    if (ah == "human") != (bh == "human") {
        return ah == "human";
    }
    let (asn, bsn) = (
        fleet_base::clock::epoch_of(line_value(a, "since")),
        fleet_base::clock::epoch_of(line_value(b, "since")),
    );
    if asn != bsn {
        return asn < bsn;
    }
    if ah != bh {
        return ah < bh;
    }
    hash_file(af).unwrap_or_default() < hash_file(bf).unwrap_or_default()
}

/// Both comma lists, each entry once, trimmed of spaces, in first-seen order.
fn union(a: &str, b: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for e in a
        .split(',')
        .chain(b.split(','))
        .map(|e| e.trim_matches(' '))
    {
        if !e.is_empty() && !out.contains(&e) {
            out.push(e);
        }
    }
    out.join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_union_keeps_each_entry_once_in_first_seen_order() {
        assert_eq!(union("a, b", "c,a,"), "a,b,c");
        assert_eq!(union("", ""), "");
    }

    #[test]
    fn render_sets_each_value_once_drops_an_empty_until_and_adds_what_is_missing() {
        let w = "resource: promote\nroster: \nuntil: x\ngranted: s1\ngranted: s9\nby: a\n";
        let val = [
            ("granted", "s1,s2".to_string()),
            ("roster", String::new()),
            ("until", String::new()),
            ("scope", "k".into()),
        ];
        assert_eq!(
            String::from_utf8(render(w, &val)).unwrap(),
            "resource: promote\nroster: \ngranted: s1,s2\nby: a\nscope: k\n"
        );
    }

    #[test]
    fn a_hold_no_date_reads_or_of_another_resource_does_not_merge() {
        let a = "resource: promote\nsince: 2026-12-06T14:12:11-0800\n";
        assert!(mergeable(a, a));
        assert!(!mergeable(a, "resource: promote\nsince: not a time\n"));
        assert!(!mergeable(
            a,
            "resource: other\nsince: 2026-12-06T14:12:11-0800\n"
        ));
    }
}
