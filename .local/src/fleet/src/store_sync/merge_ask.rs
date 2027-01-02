//! The `ask` merge driver (`asks/*/*.md merge=ask`, agent.attributes): an ask's `key: value` lines, no `---`, the
//! result left in <ours>. A clean text merge stands. Otherwise a side that settled the ask (`status:` answered or
//! cancelled, agent-ask's lifecycle) wins whole over a side still pending: what the pending side wrote, a judge
//! pass or a delivery try, was about a question already answered or cancelled.
//!
//! Two sides in one status (a judge pass, a close or a delivery run on two hosts against one copy) merge key by
//! key: a key only one side changed takes its value, and one set two ways takes the side the first of these stamps
//! that differs picks, each a step agent-ask runs once, and sync.log names it:
//! 1. `judged_at:` the later: the pass whose answer went out (its delivery: keys are on that side; 0wfaIb, OKgGJu
//!    and QgIRvv, 2026-12-09 to 12-12, ar-9190).
//! 2. `closed_at:` the earlier: the close that ended it; the other closed a copy that had not seen it (EedeH2, the
//!    human and agent-ask 8 s apart, 2026-12-30, ar-10911). The queue keeps its earlier close the same way.
//! 3. `delivery_at:` the earlier: the delivery that happened (Jlj8QB, resumed on razer-laptop while the fleet home
//!    was still delivering it, 2026-12-30, ar-10911).
//!
//! A key only the other pass changed (its resume:, reopen:) is a write this pass never saw, so it stays. Two stamps
//! compare only when both end in one offset (`Z` or `[+-]HHMM`) and have one length, so their strings sort by time.
//! A two-way `answer:` or `answered_by:` is a real disagreement whatever the stamps say and still goes to lost/.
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

use super::{keep_ours, lines_of, merge_file, read, Ctx};
use crate::text::records;
use agent_core::line_value;

/// The driver: 0 with the merge in `ours`, 1 a conflict.
pub fn merge(ctx: &Ctx, base: &Path, ours: &Path, theirs: &Path, path: &str) -> i32 {
    if let Some(m) = merge_file(base, ours, theirs) {
        return i32::from(std::fs::write(ours, m).is_err());
    }
    let (bt, ot, tt) = (read(base), read(ours), read(theirs));
    let status = |t: &str| line_value(t, "status").to_string();
    let (b, o, t) = (status(&bt), status(&ot), status(&tt));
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
                    &format!("merge-ask: {path} written twice in one status; kept the keys of {w}"),
                );
            }
            return i32::from(std::fs::write(ours, merged).is_err());
        }
    }
    keep_ours(ctx, theirs, path, "")
}

/// The stamps that settle a key set two ways, in order, each with whether the later one wins.
const STAMPS: [(&str, bool); 3] = [
    ("judged_at", true),
    ("closed_at", false),
    ("delivery_at", false),
];

/// The key-by-key merge of three asks in one status: the merged lines and, when a stamp settled a key, which stamp
/// and side that was (`the later judged_at:, the one here`); `None` when a file is not `key: value` lines or a key
/// is set two ways that no stamp settles.
fn by_key(base: &str, ours: &str, theirs: &str) -> Option<(Vec<u8>, Option<String>)> {
    let mut v: [HashMap<&str, &str>; 3] = Default::default();
    let mut order: Vec<&str> = Vec::new();
    for (s, text) in [base, ours, theirs].into_iter().enumerate() {
        for line in records(text) {
            let k = line.split_once(':').map(|(k, _)| k)?;
            if k.is_empty() || k.bytes().any(fleet_base::clock::c_space) || v[s].contains_key(k) {
                return None;
            }
            v[s].insert(k, line);
            if s > 0 && !order.contains(&k) {
                order.push(k);
            }
        }
    }
    let stamp = |s: usize, k: &str| {
        v[s].get(k)
            .map_or("", |l| l.get(k.len() + 2..).unwrap_or(""))
    };
    let (mut won, mut why) = (None, None);
    for (k, later) in STAMPS {
        let (jo, jt) = (stamp(1, k), stamp(2, k));
        if matches!((zone(jo), zone(jt)), (Some(zo), Some(zt)) if zo == zt)
            && jo != jt
            && jo.len() == jt.len()
        {
            let e = if (jo > jt) == later { 1 } else { 2 };
            let (age, side) = (
                if later { "later" } else { "earlier" },
                if e == 1 { "here" } else { "there" },
            );
            why = Some(format!("the {age} {k}:, the one {side}"));
            won = Some(e);
            break;
        }
    }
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
    Some((lines_of(&out), why))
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

    fn merged(b: &str, o: &str, t: &str) -> Option<(String, Option<String>)> {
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
                Some("the later judged_at:, the one there".into())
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
    fn with_one_judged_at_the_earlier_close_then_the_earlier_delivery_wins() {
        let b = "status: answered\njudged_at: 2026-12-30T08:00:00Z\n";
        let o = "status: cancelled\njudged_at: 2026-12-30T08:00:00Z\nclosed_at: 2026-12-30T08:00:10Z\nclose_why: moot\n";
        let t = "status: cancelled\njudged_at: 2026-12-30T08:00:00Z\nclosed_at: 2026-12-30T08:00:02Z\nclose_why: human\n";
        let (m, w) = merged(b, o, t).unwrap();
        assert_eq!(m, t);
        assert_eq!(w.as_deref(), Some("the earlier closed_at:, the one there"));
        let o = "status: answered\ndelivery_at: 2026-12-30T08:38:38Z\ndelivery: done\n";
        let t = "status: answered\ndelivery_at: 2026-12-30T08:39:28Z\ndelivery: no session\n";
        let (m, w) = merged("status: answered\n", o, t).unwrap();
        assert_eq!(m, o);
        assert_eq!(w.as_deref(), Some("the earlier delivery_at:, the one here"));
    }

    #[test]
    fn a_zone_is_z_or_a_four_digit_offset() {
        assert_eq!(zone("x-0800"), Some("-0800"));
        assert_eq!(zone("xZ"), Some("Z"));
        assert_eq!(zone("x-08:00"), None);
        assert_eq!(zone(""), None);
    }
}
