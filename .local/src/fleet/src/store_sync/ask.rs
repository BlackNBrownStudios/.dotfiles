//! The `ask` merge driver (`asks/*/*.md merge=ask`, agent.attributes): an ask's `key: value` lines, no `---`, the
//! result left in <ours>. A clean text merge stands. Otherwise a side that settled the ask (`status:` answered or
//! cancelled, agent-ask's lifecycle) wins whole over a side still pending: what the pending side wrote, a judge
//! pass or a delivery try, was about a question already answered or cancelled. Two sides in one status (two judge
//! passes, on two hosts, of one ask) merge key by key: a key only one side changed takes its value, and one set two
//! ways takes the side with the later `judged_at:`, the pass whose answer went out (its delivery: keys are on that
//! side), and sync.log names it. A key only the earlier pass changed (its resume:, reopen:) is a write the later
//! pass never saw, so it stays. The two stamps compare only when both end in one offset (`Z` or `[+-]HHMM`) and
//! have one length. Why: 0wfaIb and OKgGJu were answered twice 72 to 84 s apart and QgIRvv judged twice while
//! pending, each a lost copy (2026-12-09 to 12-12, ar-9190). A two-way `answer:` or `answered_by:` is a real
//! disagreement and still goes to lost/.
//!
//! An ask answered on one host and cancelled on the other, from a base that was neither, keeps the answered side
//! whole: the answer is a decision that goes on to the session, and the cancel closed a copy that had not seen it.
//! Why: JQ4maq (12-12) and WMLyhe (12-10) were judged and delivered on one host while a sweep or the asking session
//! closed them on the other, each a lost copy (ar-3439).
//!
//! Any other clash (two settles, a cancel of an ask already answered, two pending edits, a status it does not
//! know, a line that is not `key: value`) keeps this side and the other as a lost file ([`super::keep_ours`]),
//! which store-sync-age reads as red, so the store goes on syncing.

use std::collections::HashMap;
use std::path::Path;

use super::{field, keep_ours, lines_of, merge_file, read, Ctx};
use crate::plans::records;

/// The driver: 0 with the merge in `ours`, 1 a conflict.
pub fn merge(ctx: &Ctx, base: &Path, ours: &Path, theirs: &Path, path: &str) -> i32 {
    if let Some(m) = merge_file(base, ours, theirs) {
        return i32::from(std::fs::write(ours, m).is_err());
    }
    let (bt, ot, tt) = (read(base), read(ours), read(theirs));
    let (b, o, t) = (
        field(&bt, "status"),
        field(&ot, "status"),
        field(&tt, "status"),
    );
    let take_theirs = || {
        i32::from(
            std::fs::read(theirs)
                .and_then(|t| std::fs::write(ours, t))
                .is_err(),
        )
    };
    match (o.as_str(), t.as_str()) {
        ("answered" | "cancelled", "pending") => return 0,
        ("pending", "answered" | "cancelled") => return take_theirs(),
        ("answered", "cancelled") | ("cancelled", "answered")
            if b != "answered" && b != "cancelled" =>
        {
            let rc = if o == "answered" { 0 } else { take_theirs() };
            ctx.log(false, &format!("merge-ask: {path} answered on one host and cancelled on the other; kept the answer whole"));
            return rc;
        }
        _ => {}
    }
    if !o.is_empty() && o == t {
        if let Some((merged, won)) = by_key(&bt, &ot, &tt) {
            if let Some(w) = won {
                ctx.log(
                    false,
                    &format!("merge-ask: {path} judged twice in one status; kept the later judged_at: pass's keys, the one {w}"),
                );
            }
            return i32::from(std::fs::write(ours, merged).is_err());
        }
    }
    keep_ours(ctx, theirs, path, "")
}

/// The key-by-key merge of three asks in one status: the merged lines and, when the later `judged_at:` settled a
/// key, which side that was (`here` or `there`); `None` when a file is not `key: value` lines or a key is set two
/// ways with no later pass to take it from.
fn by_key(base: &str, ours: &str, theirs: &str) -> Option<(Vec<u8>, Option<&'static str>)> {
    let mut v: [HashMap<&str, &str>; 3] = Default::default();
    let mut order: Vec<&str> = Vec::new();
    for (s, text) in [base, ours, theirs].into_iter().enumerate() {
        for line in records(text) {
            let k = line.split_once(':').map(|(k, _)| k)?;
            if k.is_empty() || k.bytes().any(crate::clock::c_space) || v[s].contains_key(k) {
                return None;
            }
            v[s].insert(k, line);
            if s > 0 && !order.contains(&k) {
                order.push(k);
            }
        }
    }
    let stamp = |s: usize| {
        v[s].get("judged_at")
            .map_or("", |l| l.get(10..).unwrap_or(""))
    };
    let (jo, jt) = (stamp(1), stamp(2));
    let won = match (zone(jo), zone(jt)) {
        (Some(zo), Some(zt)) if zo == zt && jo != jt && jo.len() == jt.len() => {
            Some(if jo > jt { 1 } else { 2 })
        }
        _ => None,
    };
    let mut out = Vec::new();
    for k in order {
        let (b, o, t) = (v[0].get(k), v[1].get(k), v[2].get(k));
        let r = if o == t || t == b {
            o
        } else if o == b {
            t
        } else if let (Some(e), false) = (won, k == "answer" || k == "answered_by") {
            if e == 1 {
                o
            } else {
                t
            }
        } else {
            return None;
        };
        if let Some(r) = r {
            out.push(*r);
        }
    }
    Some((
        lines_of(&out),
        won.map(|e| if e == 1 { "here" } else { "there" }),
    ))
}

/// A stamp's offset: `Z` or a trailing `[+-]HHMM`.
fn zone(s: &str) -> Option<&str> {
    if s.ends_with('Z') {
        return Some("Z");
    }
    let tail = s.get(s.len().checked_sub(5)?..)?;
    let b = tail.as_bytes();
    (matches!(b[0], b'+' | b'-') && b[1..].iter().all(u8::is_ascii_digit)).then_some(tail)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn merged(b: &str, o: &str, t: &str) -> Option<(String, Option<&'static str>)> {
        by_key(b, o, t).map(|(m, w)| (String::from_utf8(m).unwrap(), w))
    }

    #[test]
    fn a_key_one_side_changed_takes_that_side() {
        let b = "id: x\nstatus: pending\n";
        let o = "id: x\nstatus: pending\nresume: 1\n";
        let t = "id: x\nstatus: pending\njudge: y\n";
        assert_eq!(
            merged(b, o, t),
            Some(("id: x\nstatus: pending\nresume: 1\njudge: y\n".into(), None))
        );
    }

    #[test]
    fn a_key_set_two_ways_takes_the_later_judged_at() {
        let b = "status: answered\n";
        let o = "status: answered\njudged_at: 2026-12-09T10:00:00Z\nverdict: a\n";
        let t = "status: answered\njudged_at: 2026-12-09T10:01:00Z\nverdict: b\n";
        assert_eq!(
            merged(b, o, t),
            Some((
                "status: answered\njudged_at: 2026-12-09T10:01:00Z\nverdict: b\n".into(),
                Some("there")
            ))
        );
    }

    #[test]
    fn a_two_way_answer_or_a_bad_line_or_offsets_that_differ_merge_nothing() {
        let b = "status: answered\n";
        let o = "status: answered\njudged_at: 2026-12-09T10:00:00Z\nanswer: a\n";
        let t = "status: answered\njudged_at: 2026-12-09T10:01:00Z\nanswer: b\n";
        assert_eq!(merged(b, o, t), None);
        assert_eq!(merged(b, "status: answered\nno colon\n", b), None);
        assert_eq!(merged(b, "status: answered\nstatus: x\n", b), None);
        let o = "status: answered\njudged_at: 2026-12-09T10:00:00-0800\nv: a\n";
        let t = "status: answered\njudged_at: 2026-12-09T10:01:00Z\nv: b\n";
        assert_eq!(merged(b, o, t), None);
    }

    #[test]
    fn a_zone_is_z_or_a_four_digit_offset() {
        assert_eq!(zone("x-0800"), Some("-0800"));
        assert_eq!(zone("xZ"), Some("Z"));
        assert_eq!(zone("x-08:00"), None);
        assert_eq!(zone(""), None);
    }
}
