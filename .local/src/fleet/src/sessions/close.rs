//! The close verdict: a row -> its `pct` (phases ticked, of the checklist) and `close`
//! {verdict, why, left?, items?}, the one chain of fleet-states.md's close table, whoever started
//! the session. A session stays open only for a fact that would lose work or a prompt in its pane;
//! everything else closes once quiet [`Cfg::idle_close`] minutes, or [`Cfg::chat_close_h`] hours
//! for a chat the human labelled. `after` names the one step before it may close; the asker says it
//! is the session asking about itself (close --self), which is not "working" and not waiting out
//! its own quiet. A NIGHTLY or CHECKOUT row is a repo and a SHARED row a test: `close` is null.
//!
//! `left` is set only by the work-left steps (unlanded work, a finished item still open, a failed
//! item or red nightly): the blocker that holds the session, which the shepherd nudges for on a
//! finished row. `items` is set only by the only-item step: the queue items that are all done but
//! the move, which the shepherd moves done. Quiet is the smaller of idle and age, plus the quiet a
//! session fleet-dispatch restore reopened had before its server died (`quiet_before_min`).
//!
//! Each branch carries a `// step:<id>` tag, which fleet_states_doc.bats holds to the table's rows
//! and order.

use super::tail::{ASKED, HELD, RUNS};
use crate::ere::Ere;
use crate::json::{self, Value};

/// The one bucket two steps single out. Not the finished set (the state document's `vocab.finished`,
/// which holds LANDED too): a LANDED row keeps its label and is not read as requeued.
const DONE: &str = "DONE";

/// What the verdict reads beside the row.
pub struct Cfg {
    /// FLEET_IDLE_CLOSE_MIN, minutes.
    pub idle_close: Value,
    /// FLEET_CHAT_CLOSE_H, hours.
    pub chat_close_h: Value,
    /// The session asking about itself (close --self), else empty.
    pub asker: String,
}

/// `row` with `pct` and `close` set, each in its place when the row already has it.
pub fn add(row: &mut Value, cfg: &Cfg) {
    let pct = pct(row);
    row.put("pct", pct);
    let close = match row.at("bucket").as_str() {
        Some("NIGHTLY" | "CHECKOUT" | "SHARED") => Value::Null,
        _ => verdict(row, cfg),
    };
    row.put("close", close);
}

fn pct(row: &Value) -> Value {
    let total = row.at("phases_total").f();
    if total > 0.0 {
        Value::Num((100.0 * row.at("phases_done").f() / total).floor())
    } else {
        Value::Null
    }
}

/// An open ask, by the blocker the pass writes for it.
fn is_ask(b: &str) -> bool {
    Ere::new("^(open ask |[0-9]+ open ask)").is_match(b)
}

/// `PR [<owner>/<repo>]#<n> open` at the start of the blocker or after a `: `.
fn open_pr(b: &str) -> bool {
    Ere::new("(^|: )PR ([^ /]+/[^ /]+)?#[0-9]+ open").is_match(b)
}

/// Work that is not on the default branch yet.
fn unlanded(b: &str) -> bool {
    b.contains("dirty file")
        || b.contains("not on the default branch")
        || b.contains("commits after merged PR")
        || open_pr(b)
}

/// A name with no space in it, as the item and watch names in a blocker are.
fn name(s: &str) -> bool {
    !s.is_empty() && !s.contains(' ')
}

/// Work left that is no diff: an item running here or failed, a red nightly after the merge. An item that
/// waits on the session's own ask is none (tail asks_text): reap holds it on the ask once the window closes.
fn held(b: &str) -> bool {
    b.ends_with(RUNS)
        || b.starts_with("nightly red after PR")
        || b.strip_prefix("its item ")
            .and_then(|r| r.split_once(' '))
            .is_some_and(|(s, tail)| !s.is_empty() && tail.starts_with("failed: "))
}

/// The slug of an own item that is still open with nothing left but the move.
pub(super) fn close_item(b: &str) -> Option<&str> {
    b.strip_prefix("its item ")?
        .strip_suffix(HELD)?
        .strip_suffix(' ')
        .filter(|s| name(s))
}

/// The slug and watch of an own item that waits only for its watch to read OK.
pub(super) fn probe_item(b: &str) -> Option<(&str, &str)> {
    b.strip_prefix("its item ")?
        .strip_suffix(" reads OK, every phase done or queued")?
        .split_once(" waits until watch ")
        .filter(|(s, w)| name(s) && name(w))
}

fn close(verdict: &str, why: String) -> Value {
    Value::obj(vec![
        ("verdict", Value::Str(verdict.into())),
        ("why", Value::Str(why)),
    ])
}

fn keep(why: impl Into<String>) -> Value {
    close("keep", why.into())
}

fn after(why: impl Into<String>) -> Value {
    close("after", why.into())
}

fn now(why: impl Into<String>) -> Value {
    close("now", why.into())
}

/// `v` with the blocker that holds the session.
fn left(mut v: Value, blocker: &str) -> Value {
    v.put("left", Value::Str(blocker.into()));
    v
}

/// The facts of a row that more than one step reads.
struct Facts<'a> {
    bucket: &'a str,
    /// The bucket is [`DONE`].
    done: bool,
    reason: &'a str,
    labels: Vec<&'a str>,
    me: bool,
    ask_open: bool,
    /// The blockers that are not open asks.
    other: Vec<&'a str>,
    /// Minutes quiet; a PARKED row's is its idle alone.
    quiet: Value,
    own_asks: f64,
    /// A stay or chat label still holds: quiet under [`Cfg::chat_close_h`], and not released by the
    /// switch being off once the work is done.
    hand_held: bool,
}

impl<'a> Facts<'a> {
    fn of(row: &'a Value, cfg: &Cfg) -> Facts<'a> {
        let bucket = row.at("bucket").as_str().unwrap_or("");
        let labels: Vec<&str> = row
            .at("labels")
            .items()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let blockers: Vec<&str> = row
            .at("blockers")
            .items()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let ask_open = blockers.iter().any(|b| is_ask(b));
        let zero = Value::Num(0.0);
        let idle = row.or("idle_min", &zero);
        let aged = Value::Num(row.at("age_min").f() + row.at("quiet_before_min").f());
        let quiet = if bucket != "PARKED" && aged.f() < idle.f() {
            aged
        } else {
            idle.clone()
        };
        let own_asks = row.at("own_asks").f();
        let done = bucket == DONE;
        // A stay or chat label is released once the row is DONE with no open ask, so the quiet
        // timer closes it; a `coordinator` row never is: its ledger outlives its own item
        // (2026-12-18, the human).
        let released = done && own_asks == 0.0 && !ask_open && !labels.contains(&"coordinator");
        let hand_held = !released && quiet.f() < cfg.chat_close_h.f() * 60.0;
        Facts {
            bucket,
            done,
            reason: row.at("reason").as_str().unwrap_or(""),
            labels,
            me: !cfg.asker.is_empty() && row.at("session_id").as_str() == Some(&cfg.asker),
            ask_open,
            hand_held,
            other: blockers.into_iter().filter(|b| !is_ask(b)).collect(),
            quiet,
            own_asks,
        }
    }
}

/// The slug and ask of an own item that waits on the session's own ask.
pub(super) fn ask_item(b: &str) -> Option<(&str, &str)> {
    b.strip_prefix("its item ")?
        .split_once(ASKED)
        .filter(|(s, a)| name(s) && name(a))
}

/// The only-item step: every blocker that is not an ask, nor an item that waits on one, is an own item with
/// nothing left but its move (`close`) or its watch (`probe`); the why, and the item slugs. An item beside one
/// that waits on an ask is moved first: closed over, reap would fail it.
fn only_item(other: &[&str]) -> Option<(String, Value)> {
    let other: Vec<&str> = other
        .iter()
        .copied()
        .filter(|b| ask_item(b).is_none())
        .collect();
    let closes: Vec<&str> = other.iter().filter_map(|b| close_item(b)).collect();
    let probes: Vec<(&str, &str)> = other.iter().filter_map(|b| probe_item(b)).collect();
    let n = closes.len() + probes.len();
    if n == 0 || n != other.len() {
        return None;
    }
    let mut parts = Vec::new();
    if !closes.is_empty() {
        parts.push(format!(
            "close its item {} (agent-land its last PR without --partial, or agent-queue move <slug> done --status ok --why <why no PR> when it opened none; the shepherd moves it done once quiet)",
            closes.join(", ")
        ));
    }
    parts.extend(probes.iter().map(|(s, w)| {
        format!("park its item {s} in review (agent-queue move {s} review; the shepherd parks it once quiet): its watch {w} still trips, so agent-land and move done refuse to close it ok, and reap closes it once the watch reads OK")
    }));
    let why = format!("{}: every phase is done or queued", parts.join("; "));
    let slugs = closes.iter().chain(probes.iter().map(|(s, _)| s));
    let items = Value::Arr(slugs.map(|s| Value::Str((*s).into())).collect());
    Some((why, items))
}

/// The first half of the chain: the steps that keep a session for its pane or the human, whatever
/// is left to land; None when none of them holds.
fn stays_open(row: &Value, cfg: &Cfg, f: &Facts) -> Option<Value> {
    let mins = f.quiet.to_json();
    let chat_h = cfg.chat_close_h.to_json();
    let working =
        f.bucket == "WORKING" || (f.bucket == "NEEDS" && f.reason.ends_with("carrying on"));

    // step:parked
    if f.bucket == "PARKED" && (f.ask_open || f.other.iter().any(|b| unlanded(b) || held(b))) {
        return Some(keep("parked: its claude is gone, work is left here"));
    }
    // step:headless
    if row.at("activity").as_str() == Some("done") {
        return Some(keep(
            "headless run: fleet-dispatch reap closes its replay once its item leaves review",
        ));
    }
    // step:manual
    if f.labels.contains(&"manual") || row.at("in_manual_mode").truthy() {
        return Some(keep("manual: the human keeps it"));
    }
    // step:stay
    if f.labels.contains(&"stay") && f.hand_held {
        return Some(keep(format!(
            "stay: kept open as the human asked, quiet {mins}m of {chat_h}h"
        )));
    }
    // step:chat
    if f.labels.contains(&"chat") && !f.me && f.hand_held {
        return Some(keep(format!("chat: quiet {mins}m of {chat_h}h")));
    }
    // step:plan-mode
    if row.at("in_plan_mode").truthy() {
        return Some(keep("plan mode: the human approves or ends it"));
    }
    // step:dialog
    if f.bucket == "NEEDS" && !f.reason.contains("pending ask") {
        return Some(keep("a dialog waits on the human"));
    }
    // step:working
    if working && !f.me {
        return Some(keep("working"));
    }
    None
}

/// The chain: the first step that holds of the row decides, [`stays_open`]'s before these.
fn verdict(row: &Value, cfg: &Cfg) -> Value {
    let f = Facts::of(row, cfg);
    if let Some(v) = stays_open(row, cfg, &f) {
        return v;
    }
    let unlanded = f.other.iter().copied().find(|b| unlanded(b));
    let held = f.other.iter().copied().find(|b| held(b));
    let (quiet, mins) = (f.quiet.f(), f.quiet.to_json());
    let item = row.at("item");

    // step:unlanded
    if let Some(b) = unlanded {
        return left(keep(format!("land it: {b}")), b);
    }
    // step:only-item
    if let Some((why, items)) = only_item(&f.other) {
        let b = f.other.iter().find(|b| ask_item(b).is_none());
        let mut v = left(after(why), b.unwrap_or(&f.other[0]));
        v.put("items", items);
        return v;
    }
    // step:held
    if let Some(b) = held {
        return left(keep(format!("work left here: {b}")), b);
    }
    // step:scheduled
    if row.at("wake").truthy() {
        return keep(format!(
            "it wakes itself: {} (CronDelete, TaskStop or ScheduleWakeup stop ends it once the work is done)",
            row.at("wake").text()
        ));
    }
    // step:requeued
    if f.done && item.at("is").as_str() == Some("moved") && item.at("at").as_str() == Some("queued")
    {
        return now(format!(
            "its item {} is back in the queue and fleet-dispatch holds it while this session lives",
            item.at("slug").text()
        ));
    }
    // step:quiet
    if !f.me && quiet < cfg.idle_close.f() {
        return after(format!("quiet {mins}m of {}m", cfg.idle_close.to_json()));
    }
    // step:now
    now(if f.own_asks > 0.0 {
        format!("quiet {mins}m, its ask reopens it on an answer")
    } else {
        format!("quiet {mins}m, nothing to land")
    })
}

/// Every JSON row of `rows` with its verdict, one compact object a line; text that stops being a
/// value is an error after the rows before it.
pub fn add_all(rows: &str, cfg: &Cfg) -> (Vec<String>, Option<String>) {
    let mut out = Vec::new();
    for v in json::stream(rows) {
        match v {
            Ok((mut row, _)) => {
                add(&mut row, cfg);
                out.push(row.to_json());
            }
            Err(at) => return (out, Some(format!("not JSON at byte {at}"))),
        }
    }
    (out, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> Cfg {
        Cfg {
            idle_close: Value::Num(60.0),
            chat_close_h: Value::Num(24.0),
            asker: String::new(),
        }
    }

    #[test]
    fn is_ask_reads_the_ask_blockers_only() {
        assert!(is_ask("open ask Ab12"));
        assert!(is_ask("2 open asks"));
        assert!(!is_ask(" open ask Ab12"));
        assert!(!is_ask("reopen ask Ab12"));
        assert!(!is_ask("12 files, 1 open ask"));
    }

    #[test]
    fn open_pr_is_anchored_and_takes_one_cross_repo_token() {
        for b in [
            "PR #9 open",
            "PR o/r#9 open, CI FAIL",
            "unlanded work in /w/repo2: PR #9 open",
            "PR o/r#x#9 open",
        ] {
            assert!(open_pr(b), "{b}");
        }
        for b in [
            "PR a/b/c#9 open",
            "PR o r#9 open",
            "PR /r#9 open",
            "PR o/#9 open",
            "PR # open",
            "PR #9 closed without merging",
            "its item s waits after PR owner/repo#9 open, CI FAIL",
        ] {
            assert!(!open_pr(b), "{b}");
        }
    }

    #[test]
    fn item_blockers_match_whole_names() {
        assert_eq!(
            close_item("its item a-1 is still open with every phase done or queued"),
            Some("a-1")
        );
        assert_eq!(
            close_item("its item a b is still open with every phase done or queued"),
            None
        );
        assert_eq!(
            probe_item("its item p waits until watch w reads OK, every phase done or queued"),
            Some(("p", "w"))
        );
        assert_eq!(
            probe_item("its item p waits until watch  reads OK, every phase done or queued"),
            None
        );
        assert!(held(
            "its item s failed: its PR o/r#5 closed without merging"
        ));
        assert!(!held("its item s has failed: x"));
    }

    /// 2026-12-23: 12 sessions stayed open up to 6 days, each kept for the item its own ask held.
    #[test]
    fn a_quiet_session_whose_item_waits_on_its_own_ask_closes() {
        let of = |blockers: &str, idle: u32| {
            let mut row = json::parse(&format!(
                r#"{{"bucket":"NEEDS","reason":"1 pending ask(s)","own_asks":1,"idle_min":{idle},"age_min":7300,"blockers":["open ask A1",{blockers}]}}"#
            ))
            .unwrap();
            add(&mut row, &cfg());
            let c = row.at("close");
            (c.at("verdict").text(), c.at("why").text())
        };
        let asked = r#""no plan file and nothing merged","its item s waits on ask A1""#;
        let (v, why) = of(asked, 7241);
        assert_eq!(v, "now");
        assert_eq!(why, "quiet 7241m, its ask reopens it on an answer");
        assert_eq!(of(asked, 20).0, "after", "not quiet yet");
        // an item beside it with nothing left but its move is moved first, the asked one is not
        let two = r#""its item s waits on ask A1","its item t is still open with every phase done or queued""#;
        let (v, why) = of(two, 7241);
        assert_eq!(v, "after");
        assert!(why.starts_with("close its item t ("), "{why}");
        let probe = r#""its item s waits on ask A1","its item t waits until watch w reads OK, every phase done or queued""#;
        assert_eq!(of(probe, 7241).0, "after");
        // negative controls: an item no ask of its own holds, a second one beside it, and unlanded work
        for (b, why) in [
            (r#""its item s is running here""#, "work left here: "),
            (
                r#""its item s waits on ask A1","its item t is running here""#,
                "work left here: its item t",
            ),
            (
                r#""1 dirty file(s): a, no PR","its item s waits on ask A1""#,
                "land it: ",
            ),
        ] {
            let got = of(b, 7241);
            assert_eq!(got.0, "keep", "{b}");
            assert!(got.1.starts_with(why), "{got:?}");
        }
    }

    /// The row's verdict as "<verdict>: <why>": a lab session, finished, quiet 90 minutes against the
    /// 60 minute timer, nothing open, with `over`'s keys (JSON values) put over it.
    fn verdict_of(over: &[(&str, &str)]) -> String {
        let mut row = json::parse(
            r#"{"bucket":"DONE","target":"lab/x-agent-1:1","idle_min":90,"age_min":300,"finished":true,"own_asks":0,"blockers":[],"labels":[],"dispatch":null,"item":null,"phases_done":null,"phases_total":null}"#,
        )
        .unwrap();
        for (k, v) in over {
            row.put(k, json::parse(v).unwrap());
        }
        add(&mut row, &cfg());
        let c = row.at("close");
        format!("{}: {}", c.at("verdict").text(), c.at("why").text())
    }

    /// 2026-12-18: the ar-8003 coordinator was closed mid-ledger. The 5dee01b6 row: DONE, its item
    /// done, no ask of its own, quiet 66m, labels stay and coordinator.
    #[test]
    fn close_verdict_a_coordinators_stay_holds_its_own_item_done() {
        let both = r#"["stay","coordinator"]"#;
        assert_eq!(
            verdict_of(&[("labels", both), ("idle_min", "66")]),
            "keep: stay: kept open as the human asked, quiet 66m of 24h"
        );
        // Past the 24h timer the coordinator closes like any session.
        assert_eq!(
            verdict_of(&[("labels", both), ("idle_min", "1500"), ("age_min", "1500")]),
            "now: quiet 1500m, nothing to land"
        );
        // Negative control: the same row with stay alone is released and closes on the idle timer.
        assert_eq!(
            verdict_of(&[("labels", r#"["stay"]"#), ("idle_min", "66")]),
            "now: quiet 66m, nothing to land"
        );
    }

    /// ar-10637, the dotfiles-agent-5 row (razer 2026-12-19): its validate failed and requeued p122,
    /// quiet 41m; dispatch held p122 while it lived.
    #[test]
    fn close_verdict_a_done_session_whose_item_is_back_in_the_queue_closes_now_not_after_the_quiet_timer(
    ) {
        let item = |at: &str| format!(r#"{{"slug":"p122","is":"moved","at":"{at}"}}"#);
        let quiet = [("idle_min", "41"), ("age_min", "41")];
        let of = |at: &str, extra: &[(&str, &str)]| {
            let it = item(at);
            let mut over = vec![("item", it.as_str())];
            over.extend_from_slice(extra);
            verdict_of(&over)
        };
        assert_eq!(
            of("queued", &quiet),
            "now: its item p122 is back in the queue and fleet-dispatch holds it while this session lives"
        );
        // Negative controls: an item done or running elsewhere holds nothing back, so the quiet
        // timer still decides.
        assert_eq!(of("done", &quiet), "after: quiet 41m of 60m");
        assert_eq!(of("running in hub:x", &quiet), "after: quiet 41m of 60m");
        // A session not DONE, or with work left, keeps its earlier step.
        assert_eq!(
            of("queued", &[("bucket", r#""WORKING""#), ("idle_min", "2")]),
            "keep: working"
        );
        assert_eq!(
            of(
                "queued",
                &[("idle_min", "41"), ("blockers", r#"["2 dirty files"]"#)]
            ),
            "keep: land it: 2 dirty files"
        );
    }

    #[test]
    fn a_probe_item_parks_and_names_its_watch() {
        let mut row = json::parse(
            r#"{"bucket":"STALLED","idle_min":90,"age_min":300,"blockers":["its item p waits until watch w reads OK, every phase done or queued"]}"#,
        )
        .unwrap();
        add(&mut row, &cfg());
        let c = row.at("close");
        assert_eq!(c.at("verdict").text(), "after");
        assert_eq!(
            c.at("why").text(),
            "park its item p in review (agent-queue move p review; the shepherd parks it once quiet): its watch w still trips, so agent-land and move done refuse to close it ok, and reap closes it once the watch reads OK: every phase is done or queued"
        );
        assert_eq!(c.at("items").to_json(), r#"["p"]"#);
    }

    #[test]
    fn keys_keep_their_places_and_a_repo_row_has_no_verdict() {
        let (out, err) = add_all(
            r#"{"close":1,"bucket":"NIGHTLY","pct":2} {"bucket":"DONE","phases_done":2,"phases_total":3,"idle_min":90,"age_min":300}"#,
            &cfg(),
        );
        assert_eq!(err, None);
        assert_eq!(out[0], r#"{"close":null,"bucket":"NIGHTLY","pct":null}"#);
        assert_eq!(
            out[1],
            r#"{"bucket":"DONE","phases_done":2,"phases_total":3,"idle_min":90,"age_min":300,"pct":66,"close":{"verdict":"now","why":"quiet 90m, nothing to land"}}"#
        );
        let (out, err) = add_all(r#"{"bucket":"NIGHTLY"} nope"#, &cfg());
        assert_eq!(out.len(), 1);
        assert!(err.is_some());
    }
}
