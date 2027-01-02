//! A back: a started item going back, to the queue (a requeue) or to its row (a return), each recorded on the
//! item in `backs:` with its class from lib/end-reasons.conf, which fleet-bench counts as repeat starts by
//! class (bench native/repeats.rs, ar-12393).

use super::moveverbs::{Ends, Move};
use super::store;
use crate::store::set::{pair, Pair};
use std::path::Path;

/// `backs:` with this back on it: the item's own list of `<kind>/<class>@<UTC Z>`, one per time it went back
/// after a start (kind `requeue` with its requeue_cause:, `return` with its return_class:). None for an item
/// not started now: it ran nothing to repeat.
pub(super) fn backs_with(f: &Path, kind: &str, class: &str, now: &str) -> Option<String> {
    if store::field(f, "started").is_empty() {
        return None;
    }
    let mut v = store::field(f, "backs");
    if !v.is_empty() {
        v.push(' ');
    }
    v.push_str(&format!("{kind}/{class}@{now}"));
    Some(v)
}

/// A requeue's header writes for its back: `requeue_cause:` and `backs:`, none for an item never started.
/// `human` is asked only for a started item: it spawns the caller lookup. `after_open` is asked only of a
/// non-empty `after:` when no --cause or at: hold classes the requeue: it reads the queue and the board.
pub(super) fn requeue_pairs(
    m: &Move,
    f: &Path,
    now: &str,
    after_open: impl FnOnce(&str) -> bool,
    human: impl FnOnce() -> bool,
) -> Vec<Pair> {
    if store::field(f, "started").is_empty() {
        return Vec::new();
    }
    let class = requeue_class(m, f, now, after_open, human());
    match backs_with(f, "requeue", &class, now) {
        Some(backs) => vec![pair("requeue_cause", &class), pair("backs", &backs)],
        None => Vec::new(),
    }
}

/// The class a requeue records (`requeue_cause:`): its --cause, else `deferred` behind an at: hold still ahead
/// or an after: prerequisite still open (deferred_cause, the one test the lane outcome reads too), else its
/// --end, else `hand` for the human's own, else `unclassed`: no class, the counted defect (fleet-bench
/// repeat_starts_unclassed).
fn requeue_class(
    m: &Move,
    f: &Path,
    now: &str,
    after_open: impl FnOnce(&str) -> bool,
    human: bool,
) -> String {
    // The move stamps queued: now, so an at: hold reads from now, as the lane outcome after the move reads it.
    let (tags, after) = (store::field(f, "tags"), store::field(f, "after"));
    let cause = deferred_cause(&m.to, &m.cause, &tags, now, now, &after, after_open);
    let class = if !cause.is_empty() {
        cause
    } else if !m.end.is_empty() {
        m.end.as_str()
    } else if human {
        "hand"
    } else {
        "unclassed"
    };
    class.to_string()
}

/// The cause a move files: the one its mover passed, else `deferred` for an item put back in the queue behind an
/// `at:` hold still ahead of `now` (UTC `Z` stamp), or behind an `after:` prerequisite still open (`after_open`,
/// asked only of a non-empty one with no hold ahead: hold.rs first_open; ucp-5031 behind ucp-5030, ar-12957): a
/// wait the run chose, e.g. a proof chain (UNRATED_CAUSES), so no redo counts against the pair. A stale or
/// unreadable `at:` tag holds nothing, so a run that died on an item whose time has passed is still a redo.
pub(super) fn deferred_cause<'a>(
    to: &str,
    cause: &'a str,
    tags: &str,
    queued: &str,
    now: &str,
    after: &str,
    after_open: impl FnOnce(&str) -> bool,
) -> &'a str {
    let ahead = to == "queued"
        && cause.is_empty()
        && (super::items::at_ready(tags, Some(queued))
            .iter()
            .any(|t| t.as_str() > now)
            || (!after.is_empty() && after_open(after)));
    if ahead {
        "deferred"
    } else {
        cause
    }
}

/// The back classes lib/end-reasons.conf lists, and their refusals.
impl Ends {
    /// field_refusal: a set of a header field a conf list bounds, end_reason (end_refusal) or land_stop
    /// (stop_refusal), to a value not on it; clearing one is never refused.
    pub(super) fn field_refusal(&self, k: &str, v: &str) -> Option<String> {
        match k {
            _ if v.is_empty() => None,
            "end_reason" => self.end_refusal(v),
            "land_stop" => self.stop_refusal(v),
            _ => None,
        }
    }

    /// RETURN_CLASSES: the classes a return records (return_class:).
    pub(crate) fn returns(&self) -> &[String] {
        &self.returns
    }

    /// class_refusal: a return class not in RETURN_CLASSES, refused with the list (return --class).
    pub(super) fn class_refusal(&self, class: &str) -> Option<String> {
        (!self.returns.iter().any(|r| r == class)).then(|| {
            format!(
                "--class is one of {} (lib/end-reasons.conf), not {class}",
                self.returns.join(" ")
            )
        })
    }

    /// stop_refusal: a land_stop whose first word is not in LAND_STOPS (set land_stop=).
    pub(super) fn stop_refusal(&self, stop: &str) -> Option<String> {
        let word = stop.split_whitespace().next().unwrap_or_default();
        (!self.land_stops.iter().any(|r| r == word)).then(|| {
            format!(
                "land_stop is `<stop> <head>`, the stop one of {} (lib/end-reasons.conf), not {stop}",
                self.land_stops.join(" ")
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_back_lists_read_and_refuse_what_they_do_not_list() {
        let e = Ends::parse(include_str!("../../../../lib/end-reasons.conf"));
        let all =
            |v: &[String]| !v.is_empty() && v.iter().all(|w| !w.is_empty() && !w.contains('"'));
        assert!(all(&e.returns) && all(&e.land_stops));
        assert!(e.class_refusal("shaped").is_none() && e.class_refusal("whim").is_some());
        assert!(e.stop_refusal("ended abc123").is_none() && e.stop_refusal("whim abc").is_some());
        assert!(e.stop_refusal("").is_some() && e.field_refusal("land_stop", "").is_none());
        assert!(e.field_refusal("end_reason", "whim").is_some());
        assert!(e.field_refusal("end_reason", "limit").is_none());
    }

    #[test]
    fn a_requeue_of_a_started_item_is_a_classed_back() {
        let f = std::env::temp_dir().join(format!("queue-backs-{}.q", std::process::id()));
        let at = |head: &str| {
            crate::queue::fixture::item_file(&f, "s", head, "x\n");
        };
        let m = |cause: &str, end: &str| Move {
            to: "queued".into(),
            cause: cause.into(),
            end: end.into(),
            ..Move::default()
        };
        at("started: then\n");
        let no = |_: &str| false;
        assert_eq!(
            backs_with(&f, "requeue", "fix-ci", "t1").as_deref(),
            Some("requeue/fix-ci@t1")
        );
        assert_eq!(
            requeue_class(&m("conflict", "cut"), &f, "t1", no, false),
            "conflict"
        );
        assert_eq!(requeue_class(&m("", "cut"), &f, "t1", no, false), "cut");
        assert_eq!(requeue_class(&m("", ""), &f, "t1", no, true), "hand");
        assert_eq!(requeue_class(&m("", ""), &f, "t1", no, false), "unclassed");
        assert_eq!(requeue_pairs(&m("", ""), &f, "t1", no, || false).len(), 2);
        at("started: then\nbacks: requeue/land@t0\n");
        assert_eq!(
            backs_with(&f, "return", "hand", "t1").as_deref(),
            Some("requeue/land@t0 return/hand@t1")
        );
        at("first_started: then\n");
        assert_eq!(backs_with(&f, "requeue", "hand", "t1"), None);
        assert!(requeue_pairs(&m("", ""), &f, "t1", no, || panic!("asked")).is_empty());
        std::fs::remove_file(&f).unwrap();
    }

    // ar-12957: a started item put back behind an open after: waits on it, a deferral the lane outcome reads too.
    #[test]
    fn a_requeue_behind_an_open_after_is_deferred() {
        let f = std::env::temp_dir().join(format!("queue-backs-after-{}.q", std::process::id()));
        crate::queue::fixture::item_file(&f, "s", "started: then\nafter: ucp-5030\n", "x\n");
        let m = |cause: &str, end: &str| Move {
            to: "queued".into(),
            cause: cause.into(),
            end: end.into(),
            ..Move::default()
        };
        let open = |a: &str| a == "ucp-5030";
        let shut = |_: &str| false;
        let ask = |_: &str| -> bool { panic!("asked") };
        assert_eq!(requeue_class(&m("", ""), &f, "t1", open, false), "deferred");
        assert_eq!(
            requeue_pairs(&m("", ""), &f, "t1", open, || false),
            vec![
                pair("requeue_cause", "deferred"),
                pair("backs", "requeue/deferred@t1")
            ]
        );
        assert_eq!(
            requeue_class(&m("conflict", ""), &f, "t1", ask, false),
            "conflict"
        );
        assert_eq!(requeue_class(&m("", "cut"), &f, "t1", shut, false), "cut");
        assert_eq!(
            requeue_class(&m("", ""), &f, "t1", shut, false),
            "unclassed"
        );
        // an at: hold ahead defers without asking; another destination or no after: never asks
        let (now, q) = ("2026-12-30T08:00:00Z", "2026-12-30T07:59:00Z");
        let dc =
            |to: &str, tags: &str, after: &str| deferred_cause(to, "", tags, q, now, after, ask);
        assert_eq!(dc("queued", "at:2099-12-31T09:00", "ucp-5030"), "deferred");
        assert_eq!(dc("review", "", "ucp-5030"), "");
        assert_eq!(dc("queued", "", ""), "");
        std::fs::remove_file(&f).unwrap();
    }
}
