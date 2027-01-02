//! What reap reads before it settles an item whose session is gone: whether the item's own worker
//! holds a newer state of it, whether it was started again, and whether the items it waited on closed.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! peer-ahead --host H --state S --secs N SLUG   why SLUG, S here, waits for worker H's store; nothing when it may be settled (hosts.sh peer_ahead)
//! item-restarted --session V:S --started T < item   exit 0 when the item now names another start (settle.sh)
//! after-cleared --since T < item         the item's `after:` item that closed last, when all closed ok and that one after T; else exit 1 (settle.sh)

use super::op::{item, item_is, line, verdict, Ops};
use super::sys::show;
use crate::ask::sys::{run, Opt};
use crate::dispatch::key_text;
use fleet_base::call::{need, Call};
use fleet_base::json::{self, Value};
use fleet_store::hosts;

pub(crate) const OPS: &Ops = &[
    (
        "peer-ahead",
        &["--host", "--state", "--secs"],
        1,
        peer_ahead_op,
    ),
    ("item-restarted", &["--session", "--started"], 0, |c| {
        let (session, started) = (need(c, "--session")?, need(c, "--started")?);
        Ok(verdict(item_is(c, |it| restarted(it, session, started))?))
    }),
    ("after-cleared", &["--since"], 0, |c| {
        let since = need(c, "--since")?;
        let last = after_cleared(&key_text(&item(c)?, "after"), since, show);
        let rc = verdict(last.is_some());
        line(last);
        Ok(rc)
    }),
];

/// What the worker runs: its store's sync first, one line, empty when origin is reached, then its
/// own copy of the item.
const ASK: &str = r#"sync=$(store-sync-age --if-peer --origin 2>&1) && sync=
printf '%s\n' "$sync" | tail -n 1
agent-queue show "$1" --json 2>/dev/null"#;

fn peer_ahead_op(c: &Call) -> Result<i32, String> {
    let (host, state) = (need(c, "--host")?, need(c, "--state")?);
    let (secs, slug) = (need(c, "--secs")?, c.word(0, "a slug")?);
    Ok(line(ask_peer(host, state, secs, slug)))
}

/// What the worker's own store holds of the item, asked over ssh for `secs`: why the item is left for a
/// later pass, None when the worker is not ahead.
pub(super) fn ask_peer(host: &str, state: &str, secs: &str, slug: &str) -> Option<String> {
    let host_run = hosts::host_run();
    let argv = [
        &host_run, host, "timeout", secs, "bash", "-c", ASK, "_", slug,
    ];
    ahead(host, state, &run(&argv, &Opt::quiet()).out)
}

/// Why an item that reads `here` in this store is left for a later pass, from what its worker
/// answered (ASK); None when the worker's store holds nothing newer. A fresh store here proves only
/// that it holds origin: a close the worker could not push is in neither. hp-victus's store sat in a
/// merge conflict from 14:00 to 17:37 on 2026-12-21, and the item its session closed ok at 14:09 was
/// failed by razer-laptop's reap at 14:17 (ar-11170). An answer that names no state is cannot-tell.
fn ahead(host: &str, here: &str, answer: &str) -> Option<String> {
    let (sync, copy) = answer.split_once('\n').unwrap_or((answer, ""));
    let copy = json::parse(copy.trim()).unwrap_or(Value::Null);
    let there = key_text(&copy, "state");
    if there.is_empty() {
        return Some(format!("{host} did not say what its store holds"));
    }
    // A worker that still reads a review item running is behind this store, not ahead of it.
    if there != here && (here, there.as_str()) != ("review", "running") {
        let pr = match key_text(&copy, "pr") {
            pr if pr.is_empty() => pr,
            pr => format!(" with PR {pr}"),
        };
        return Some(format!(
            "{host}'s store reads it {there}{pr}, which has not reached this one"
        ));
    }
    (!sync.is_empty()).then(|| {
        format!(
            "{host}'s store has not reached origin, so a close there would not show here ({sync})"
        )
    })
}

/// Whether the item names a different start than the one listed: its `session:` (`<server>:<name>`,
/// `:` for one with none) or its `started:`. A move to queued/ drops `started:` and one to running
/// sets it again, so a new start never matches the old one. An item that could not be read is no
/// restart (item_is), and settle_item handles it.
pub(super) fn restarted(it: &Value, session: &str, started: &str) -> bool {
    let now = key_text(it, "session");
    let now = if now.contains(':') { now.as_str() } else { ":" };
    now != session || key_text(it, "started") != started
}

/// The item of `after` that finished last, when every one is done ok and that one finished later than
/// `since` (UTC ISO stamps compare as text). None for a word that is no item, a board row's id too:
/// a row's close carries a date and no time to compare.
pub(super) fn after_cleared(
    after: &str,
    since: &str,
    show: impl Fn(&str) -> Option<Value>,
) -> Option<String> {
    let mut last = (String::new(), String::new());
    for slug in after.split_whitespace() {
        let it = show(slug)?;
        if key_text(&it, "state") != "done" || key_text(&it, "status") != "ok" {
            return None;
        }
        let finished = key_text(&it, "finished");
        if finished > last.0 {
            last = (finished, slug.to_string());
        }
    }
    (!since.is_empty() && last.0.as_str() > since).then_some(last.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json::parse;

    #[test]
    fn a_worker_ahead_of_this_store_or_unable_to_push_holds_the_item() {
        let done =
            "stuck: a merge conflict\n{\"state\":\"done\",\"status\":\"ok\",\"pr\":\"o/g#12\"}";
        assert_eq!(
            ahead("hp", "running", done).as_deref(),
            Some("hp's store reads it done with PR o/g#12, which has not reached this one")
        );
        let held = |here, answer| ahead("hp", here, answer).is_some();
        // A push that failed minutes ago still reads current, so the state alone holds it.
        assert!(held("running", "\n{\"state\":\"queued\"}"));
        assert!(held(
            "running",
            "\n{\"state\":\"review\",\"pr\":\"o/g#12\"}"
        ));
        assert!(held("review", "\n{\"state\":\"done\"}"));
        assert!(held("running", "stale: 40 min\n{\"state\":\"running\"}"));
        assert!(held("review", "stale: 40 min\n{\"state\":\"running\"}"));
        for silent in ["", "\n", "\n{\"state\":", "stale: 40 min\n"] {
            assert!(held("running", silent), "{silent:?} read as an answer");
        }
        // NEGATIVE CONTROL: a current store that reads the same, or lags this one, holds nothing.
        assert!(!held("running", "\n{\"state\":\"running\"}"));
        assert!(!held("review", "\n{\"state\":\"review\"}"));
        assert!(!held("review", "\n{\"state\":\"running\"}"));
    }

    #[test]
    fn an_item_with_another_session_or_start_was_restarted() {
        let it = parse(r#"{"session":"lab:a-1","started":"T1"}"#).unwrap();
        assert!(!restarted(&it, "lab:a-1", "T1"));
        assert!(restarted(&it, "lab:a-2", "T1"));
        assert!(restarted(&it, "lab:a-1", "T2"));
        // A hub-window item records no session, which item_sessions lists as an empty server and name.
        let bare = parse(r#"{"started":"T1"}"#).unwrap();
        assert!(!restarted(&bare, ":", "T1"));
        assert!(restarted(&bare, ":", ""));
    }

    #[test]
    fn after_items_clear_when_all_closed_ok_and_the_last_after_since() {
        let show = |slug: &str| {
            parse(match slug {
                "a" => r#"{"state":"done","status":"ok","finished":"2026-11-22T09:12:00Z"}"#,
                "b" => r#"{"state":"done","status":"ok","finished":"2026-11-21T09:12:00Z"}"#,
                "c" => r#"{"state":"done","status":"cancelled","finished":"2026-11-23T09:12:00Z"}"#,
                "r" => r#"{"state":"running"}"#,
                _ => return None,
            })
        };
        let since = "2026-11-22T01:26:00Z";
        assert_eq!(after_cleared("b a", since, show).as_deref(), Some("a"));
        for held in ["", "b", "a c", "a r", "a ar-1"] {
            assert_eq!(after_cleared(held, since, show), None, "{held:?} cleared");
        }
        assert_eq!(after_cleared("a", "", show), None);
    }
}
