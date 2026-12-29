//! fleet-sessions' reads of who carries a session's own queue items: the live items filed from
//! them (`carried_by`) and the landers among them (`item_landers`). Both read the pass's queue
//! lines (q_row), one JSON object each.

use fleet_base::ere;
use fleet_base::json::{self, Value};
use std::cmp::Ordering;

/// Whether comma list `own` (wrapped in commas) names `slug`.
fn names(own: &str, slug: &str) -> bool {
    own.contains(&format!(",{slug},"))
}

/// Whether queue item `v` is a running item filed from one of `own`'s items (`from: item:<slug>`)
/// in another session: not tmux session `me`, not session id `sid`.
fn filed_from(v: &Value, own: &str, sid: &str, me: &str) -> bool {
    let session_is_me = match v.at("session") {
        Value::Null | Value::Bool(false) => me.is_empty(),
        s => s.as_str() == Some(me),
    };
    let from = v.at("from").as_str().unwrap_or("");
    let in_sid = v
        .at("sessions")
        .as_str()
        .is_some_and(|s| s.split(' ').any(|x| x == sid));
    v.at("state").as_str() == Some("running")
        && !session_is_me
        && from.strip_prefix("item:").is_some_and(|f| names(own, f))
        && !in_sid
}

/// Whether queue item `v` is a `<slug>-close` item for one of `own`'s items still held by its at:
/// tag (`ready` after `now`).
fn held_close(v: &Value, own: &str, now: i64) -> bool {
    let slug = v.at("slug").as_str().unwrap_or("");
    let ready = v
        .at("ready")
        .as_str()
        .map_or(0, |r| fleet_base::clock::from_utc_iso(r).unwrap_or(0));
    v.at("state").as_str() == Some("queued")
        && slug.strip_suffix("-close").is_some_and(|s| names(own, s))
        && ready > now
}

/// For item_of's answer `answer` of the form own:<slugs>, the comma list of running items (or a
/// held `-close` item) in another session filed from one of those slugs, else -. A review
/// item, or a queued one held on an ask, is blocked on someone, not working, so it carries nothing. A coordinator's own item
/// is open while the fix items it filed do the work, so its idle pane is not a stall (ar-4015:
/// nightly-green-ucp-2823 on hub/unity-core-playground:2, 2026-11-20). A queued `<slug>-close`
/// item still held by its at: tag carries the item too: the session kept it open on purpose and the
/// close item ends it, so it is not STALLED. Once `ready` passes with the item still queued it is
/// starved, and the row reads STALLED again (ar-4582: agent-21 kept ar-4554 open after agent-land
/// refused at watch_gate, 2026-11-22). Only a running item closes the row's item through
/// close_items_sample: a carried row is WORKING, so its close verdict is keep and close.items
/// empty. Queue lines `q` that do not all parse carry nothing.
pub fn carried_by(q: &str, sid: &str, answer: &str, me: &str, now: i64) -> String {
    let Some(own) = answer.strip_prefix("own:").map(|o| format!(",{o},")) else {
        return "-".into();
    };
    let Ok(vals) = json::stream(q)
        .map(|r| r.map(|(v, _)| v))
        .collect::<Result<Vec<_>, _>>()
    else {
        return "-".into();
    };
    let mut slugs: Vec<&str> = vals
        .iter()
        .filter(|v| filed_from(v, &own, sid, me) || held_close(v, &own, now))
        .filter_map(|v| v.at("slug").as_str())
        .collect();
    slugs.sort_unstable();
    slugs.dedup();
    if slugs.is_empty() {
        "-".into()
    } else {
        slugs.join(",")
    }
}

/// The comma list of the running items among comma list `own` that own_parked_pr (fleet-dispatch
/// adopt.sh) stamped `pr_owner: land`, else -, from queue lines `q` up to the first that does not
/// parse. A lander's session is its item's one landing attempt: once its turn ended with a clean
/// tree and nothing on its branch, nothing here is left to lose, and fleet-dispatch reap moves the
/// running item of a closed session to review, where own_parked_pr starts the next try
/// (lander_rest). 2026-12-12..14 landers that agent-land refused on hold forgejo sat idle for
/// days, each read carried by its own PR and held a dispatch slot (ar-9777).
pub fn item_landers(q: &str, own: &str) -> String {
    let own = format!(",{own},");
    let mut slugs: Vec<&str> = Vec::new();
    let vals = super::facts::values(q);
    for v in &vals {
        let slug = v.at("slug").as_str().unwrap_or("");
        if v.at("state").as_str() == Some("running")
            && v.at("pr_owner").as_str() == Some("land")
            && !slug.is_empty()
            && names(&own, slug)
        {
            slugs.push(slug);
        }
    }
    slugs.sort_by(|a, b| ere::collate(a, b));
    slugs.dedup_by(|a, b| ere::collate(a, b) == Ordering::Equal);
    if slugs.is_empty() {
        "-".into()
    } else {
        slugs.join(",")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_765_000_000;

    #[test]
    fn carried_by_reads_items_filed_from_own_in_another_session() {
        let q = r#"{"slug":"fix-a","state":"running","from":"item:ar-1","session":"hub:2","sessions":"s9"}
{"slug":"fix-b","state":"running","from":"item:ar-1","session":"hub:1"}
{"slug":"fix-c","state":"running","from":"item:ar-1","session":"hub:3","sessions":"s1 s2"}
{"slug":"fix-d","state":"queued","tags":"ask:A1","from":"item:ar-1","session":"hub:3"}
{"slug":"fix-e","state":"running","from":"item:ar-11","session":"hub:3"}
"#;
        assert_eq!(carried_by(q, "s1", "own:ar-1", "hub:1", NOW), "fix-a");
        assert_eq!(carried_by("{bad", "s1", "own:ar-1", "hub:1", NOW), "-");
    }

    #[test]
    fn carried_by_counts_a_close_item_only_while_held() {
        let q = r#"{"slug":"ar-1-close","state":"queued","ready":"2099-01-01T00:00:00Z"}
{"slug":"ar-2-close","state":"queued","ready":"2020-01-01T00:00:00Z"}
"#;
        assert_eq!(
            carried_by(q, "s1", "own:ar-1,ar-2", "hub:1", NOW),
            "ar-1-close"
        );
    }

    /// ar-4015: only running items filed from own in another session, by its sessions: or its session:.
    #[test]
    fn carried_by_names_the_live_items_filed_from_a_running_item_only_running_ones_in_other_sessions(
    ) {
        let q = r#"{"slug":"coord","state":"running","sessions":"sidA"}
{"slug":"fix-1","state":"running","from":"item:coord","sessions":"sidB"}
{"slug":"fix-2","state":"review","from":"item:coord","sessions":"sidC"}
{"slug":"fix-8","state":"running","from":"item:coord","session":"lab:other"}
{"slug":"fix-9","state":"running","from":"item:coord","session":"lab:me"}
{"slug":"fix-3","state":"done","from":"item:coord","sessions":"sidD"}
{"slug":"fix-4","state":"queued","from":"item:coord"}
{"slug":"fix-5","state":"running","from":"item:coord-other","sessions":"sidE"}
{"slug":"fix-6","state":"running","from":"item:coord","sessions":"sidA"}
{"slug":"fix-7","state":"running","from":"board:p:x","sessions":"sidF"}"#;
        assert_eq!(
            carried_by(q, "sidA", "own:coord", "lab:me", NOW),
            "fix-1,fix-8"
        );
        assert_eq!(carried_by(q, "sidA", "own:other", "lab:me", NOW), "-");
        assert_eq!(
            carried_by(q, "sidA", "moved:coord moved on (done)", "lab:me", NOW),
            "-"
        );
    }

    /// ar-4582: a queued <slug>-close item held by its at: time carries the open item.
    #[test]
    fn a_queued_slug_close_item_held_by_its_at_time_carries_the_open_item_so_the_session_is_not_stalled(
    ) {
        let q = r#"{"slug":"ar-4554","state":"running","sessions":"sidA"}
{"slug":"ar-4554-close","state":"queued","ready":"2099-01-01T00:00:00Z"}
{"slug":"ar-4555-close","state":"queued","ready":"2099-01-01T00:00:00Z"}
{"slug":"ar-4556-close","state":"done","ready":"2099-01-01T00:00:00Z"}
{"state":"queued"}"#;
        assert_eq!(
            carried_by(q, "sidA", "own:ar-4554", "lab:me", NOW),
            "ar-4554-close"
        );
        assert_eq!(carried_by(q, "sidA", "own:ar-4556", "lab:me", NOW), "-");
        // a slugless queued row does not drop a running carrier
        let more = format!(
            "{q}\n{}",
            r#"{"slug":"fix-1","state":"running","from":"item:ar-4554","sessions":"sidB"}"#
        );
        assert_eq!(
            carried_by(&more, "sidA", "own:ar-4554", "lab:me", NOW),
            "ar-4554-close,fix-1"
        );
        // its at: time passed and it is still queued (starved), or it has no ready time: not carried
        let starved = r#"{"slug":"ar-4554-close","state":"queued","ready":"2020-01-01T00:00:00Z"}
{"slug":"ar-4554-close","state":"queued"}"#;
        assert_eq!(
            carried_by(starved, "sidA", "own:ar-4554", "lab:me", NOW),
            "-"
        );
    }

    #[test]
    fn item_landers_reads_own_running_land_items() {
        let q = r#"{"slug":"b","state":"running","pr_owner":"land"}
{"slug":"a","state":"running","pr_owner":"land"}
{"slug":"c","state":"review","pr_owner":"land"}
{"slug":"d","state":"running"}
"#;
        assert_eq!(item_landers(q, "a,b,c,d"), "a,b");
        assert_eq!(item_landers(q, "x"), "-");
    }
}
