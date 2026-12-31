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
use fleet_base::ere::Ere;
use fleet_base::json::{self, Value};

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
    let ask_waits = f.other.iter().any(|b| ask_item(b).is_some());
    let unlanded = f
        .other
        .iter()
        .copied()
        .find(|b| unlanded(b) && !(ask_waits && open_pr(b)));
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

    /// fleet_sessions_bucket.bats `closed`: a DONE row quiet 90m of 300m with nothing left, `patch`'s
    /// keys over it (jq `+`), read by `asker` (its SELF), with its `pct` and `close` added.
    fn closed_as(patch: &str, asker: &str) -> Value {
        let mut row = json::parse(
            r#"{"bucket":"DONE","target":"lab/x-agent-1:1","idle_min":90,"age_min":300,"finished":true,"own_asks":0,"blockers":[],"labels":[],"dispatch":null,"item":null,"phases_done":null,"phases_total":null}"#,
        )
        .unwrap();
        let patch = json::parse(patch).unwrap_or_else(|| panic!("not JSON: {patch}"));
        for (k, v) in patch.entries() {
            row.put(k, v.clone());
        }
        add(
            &mut row,
            &Cfg {
                asker: asker.into(),
                ..cfg()
            },
        );
        row
    }

    /// The bats `verdict`: "<verdict>: <why>" of [`closed_as`].
    fn verdict_as(patch: &str, asker: &str) -> String {
        let c = closed_as(patch, asker);
        let c = c.at("close");
        format!("{}: {}", c.at("verdict").text(), c.at("why").text())
    }

    fn v(patch: &str) -> String {
        verdict_as(patch, "")
    }

    const ITEM_WHY: &str = "after: close its item s (agent-land its last PR without --partial, or agent-queue move <slug> done --status ok --why <why no PR> when it opened none; the shepherd moves it done once quiet): every phase is done or queued";
    const PARKED: &str = "keep: parked: its claude is gone, work is left here";

    /// The flow's steps in order, (row patch, "<verdict>: <why>").
    const FLOW: &[(&str, &str)] = &[
        // Not ours to judge while work is left here; with nothing left it closes like any row, on the park's age.
        (r#"{"bucket":"PARKED","blockers":["PR #9 open, CI PASS"]}"#, PARKED),
        (r#"{"bucket":"PARKED","blockers":["open ask Ab12"]}"#, PARKED),
        (r#"{"bucket":"PARKED","idle_min":9000,"age_min":null}"#, "now: quiet 9000m, nothing to land"),
        (r#"{"bucket":"PARKED","idle_min":5,"age_min":null}"#, "after: quiet 5m of 60m"),
        (r#"{"bucket":"PARKED","idle_min":9000,"labels":["manual"]}"#, "keep: manual: the human keeps it"),
        (r#"{"bucket":"PARKED","idle_min":9000,"labels":["stay"]}"#, "now: quiet 9000m, nothing to land"),
        (r#"{"bucket":"PARKED","idle_min":100,"labels":["stay"]}"#, "keep: stay: kept open as the human asked, quiet 100m of 24h"),
        // An open plan phase holds nothing; only the item to close is left: after, for the shepherd.
        (r#"{"bucket":"PARKED","idle_min":9000,"blockers":["next phase: 3"]}"#, "now: quiet 9000m, nothing to land"),
        (r#"{"bucket":"PARKED","idle_min":9000,"blockers":["its item s is still open with every phase done or queued"]}"#, ITEM_WHY),
        (r#"{"bucket":"PARKED","blockers":["its item s is running here"]}"#, PARKED),
        // A headless run's replay: fleet-dispatch reap closes it.
        (r#"{"activity":"done","bucket":"DONE","idle_min":600}"#, "keep: headless run: fleet-dispatch reap closes its replay once its item leaves review"),
        // A pane restore reopened adds the quiet it had before its server died (ar-4141).
        (r#"{"idle_min":90,"age_min":10}"#, "after: quiet 10m of 60m"),
        (r#"{"idle_min":90,"age_min":10,"quiet_before_min":70}"#, "now: quiet 80m, nothing to land"),
        (r#"{"idle_min":90,"age_min":10,"quiet_before_min":20}"#, "after: quiet 30m of 60m"),
        (r#"{"idle_min":5,"age_min":10,"quiet_before_min":70}"#, "after: quiet 5m of 60m"),
        // A worker row runs the same chain.
        (r#"{"host":"ms-a2"}"#, "now: quiet 90m, nothing to land"),
        (r#"{"host":"ms-a2","idle_min":5}"#, "after: quiet 5m of 60m"),
        // The human's explicit keep, which never expires (ar-4124), and a prompt in its pane.
        (r#"{"labels":["manual"]}"#, "keep: manual: the human keeps it"),
        (r#"{"labels":["manual"],"idle_min":9000,"age_min":9000}"#, "keep: manual: the human keeps it"),
        // A session's own stay expires like chat (ar-4041).
        (r#"{"bucket":"CHAT","labels":["stay"],"idle_min":1439,"age_min":2000}"#, "keep: stay: kept open as the human asked, quiet 1439m of 24h"),
        (r#"{"bucket":"CHAT","labels":["stay"],"idle_min":1440,"age_min":2000}"#, "now: quiet 1440m, nothing to land"),
        (r#"{"labels":["stay"],"idle_min":1500,"age_min":2000,"blockers":["PR #9 open"]}"#, "keep: land it: PR #9 open"),
        (r#"{"in_plan_mode":true}"#, "keep: plan mode: the human approves or ends it"),
        (r#"{"bucket":"CHAT","finished":false,"idle_min":1500,"age_min":2000,"in_plan_mode":true}"#, "keep: plan mode: the human approves or ends it"),
        (r#"{"bucket":"NEEDS","finished":false,"reason":"waiting on a prompt or permission","own_asks":1,"blockers":["open ask Ab12"]}"#, "keep: a dialog waits on the human"),
        // A turn under way.
        (r#"{"bucket":"WORKING"}"#, "keep: working"),
        (r#"{"bucket":"NEEDS","finished":false,"reason":"1 pending ask(s), carrying on","own_asks":1,"blockers":["open ask Ab12"]}"#, "keep: working"),
        // Unlanded work.
        (r#"{"blockers":["2 dirty file(s) (a, b), no PR"]}"#, "keep: land it: 2 dirty file(s) (a, b), no PR"),
        (r#"{"bucket":"STALLED","blockers":["commits after merged PR #7"]}"#, "keep: land it: commits after merged PR #7"),
        // An item still running here, or a nightly red it owns, is work left here.
        (r#"{"bucket":"STALLED","blockers":["its item x-1 is running here"]}"#, "keep: work left here: its item x-1 is running here"),
        (r#"{"bucket":"STALLED","blockers":["nightly red after PR #7: tests"]}"#, "keep: work left here: nightly red after PR #7: tests"),
        // Something it set will wake it; the work-left steps before it still name their blocker (ar-3598).
        (r#"{"wake":"a recurring cron b7b7","blockers":["2 dirty file(s) (a, b), no PR"]}"#, "keep: land it: 2 dirty file(s) (a, b), no PR"),
        (r#"{"wake":null}"#, "now: quiet 90m, nothing to land"),
        // Open plan phases are no step: a LANDED row waits the timer like any other.
        (r#"{"bucket":"LANDED","finished":false,"idle_min":5,"next_phase":"3","item":{"slug":"s","is":"own"},"blockers":["next phase: 3"]}"#, "after: quiet 5m of 60m"),
        (r#"{"bucket":"LANDED","finished":false,"next_phase":"3","item":{"slug":"s","is":"own"},"blockers":["next phase: 3"]}"#, "now: quiet 90m, nothing to land"),
        (r#"{"bucket":"STALLED","finished":false,"blockers":["next phase: 3","its item x-1 is running here"]}"#, "keep: work left here: its item x-1 is running here"),
        (r#"{"bucket":"STALLED","finished":false,"item":{"slug":"s","is":"own","origin":"run"},"blockers":["its item s is still open with every phase done or queued"]}"#, ITEM_WHY),
        // A red item whose watch still trips is parked in review (ar-7901).
        (r#"{"bucket":"STALLED","finished":false,"blockers":["its item s waits until watch queue-starved reads OK, every phase done or queued"]}"#, "after: park its item s in review (agent-queue move s review; the shepherd parks it once quiet): its watch queue-starved still trips, so agent-land and move done refuse to close it ok, and reap closes it once the watch reads OK: every phase is done or queued"),
        // The timer: everything else closes once quiet 60 minutes.
        (r#"{}"#, "now: quiet 90m, nothing to land"),
        (r#"{"idle_min":59}"#, "after: quiet 59m of 60m"),
        (r#"{"idle_min":60}"#, "now: quiet 60m, nothing to land"),
        (r#"{"bucket":"NEEDS","finished":false,"reason":"1 pending ask(s)","own_asks":1,"blockers":["open ask Ab12"]}"#, "now: quiet 90m, its ask reopens it on an answer"),
        (r#"{"bucket":"STALLED","finished":false,"blockers":["PR #9 closed without merging"]}"#, "now: quiet 90m, nothing to land"),
        (r#"{"bucket":"CHAT","finished":false,"idle_min":300,"blockers":["no plan file and nothing merged"]}"#, "now: quiet 300m, nothing to land"),
        // An unknown age is quiet 0, so a row with no age never closes on the timer.
        (r#"{"bucket":"CHAT","finished":false,"idle_min":2000,"age_min":null}"#, "after: quiet 0m of 60m"),
    ];

    /// The close verdict cases fleet_sessions_bucket.bats drove through `fleet-sessions close --judge`,
    /// each named as its case was (ar-11838).
    #[test]
    fn each_step_of_the_fleet_states_md_close_flow_first_match_wins() {
        for (patch, want) in FLOW {
            assert_eq!(v(patch), *want, "{patch}");
        }
        let probe = v(
            r#"{"bucket":"STALLED","finished":false,"blockers":["its item s waits until watch queue-starved reads OK, every phase done or queued"]}"#,
        );
        assert!(!probe.contains("move <slug> done"), "{probe}");
        let wakes = "(CronDelete, TaskStop or ScheduleWakeup stop ends it once the work is done)";
        assert_eq!(
            v(r#"{"wake":"a one-shot cron a318 at Thu 04:33"}"#),
            format!("keep: it wakes itself: a one-shot cron a318 at Thu 04:33 {wakes}")
        );
        assert_eq!(
            v(
                r#"{"bucket":"CHAT","finished":false,"idle_min":300,"wake":"a Monitor m1 until Thu 04:33"}"#
            ),
            format!("keep: it wakes itself: a Monitor m1 until Thu 04:33 {wakes}")
        );
        // Asked by itself.
        assert_eq!(
            verdict_as(r#"{"host":"ms-a2","session_id":"s1","idle_min":5}"#, "s1"),
            "now: quiet 5m, nothing to land"
        );
        assert_eq!(
            verdict_as(
                r#"{"session_id":"s1","idle_min":0,"wake":"a recurring cron b7b7"}"#,
                "s1"
            ),
            format!("keep: it wakes itself: a recurring cron b7b7 {wakes}")
        );
        assert_eq!(
            verdict_as(
                r#"{"bucket":"LANDED","session_id":"s1","finished":false,"idle_min":0,"next_phase":"3","blockers":["next phase: 3"]}"#,
                "s1"
            ),
            "now: quiet 0m, nothing to land"
        );
        // pct is null with no checklist (fleet_sessions_bucket.bats "pct from the checklist").
        assert_eq!(closed_as("{}", "").at("pct").to_json(), "null");
    }

    #[test]
    fn a_stalled_conflict_row_keeps_while_its_pr_is_parked_for_review_with_its_item() {
        // 2026-12-17 dotfiles-agent-14 read "now: quiet 60m, nothing to land" with its conflicting PR parked
        // for review (ar-10282). Its bucket and blocker: bucket.rs a_conflicting_pr_handed_to_its_item_is_still_a_blocker.
        assert_eq!(
            v(
                r#"{"bucket":"STALLED","idle_min":60,"blockers":["PR #6116 open, conflicts with the default branch"]}"#
            ),
            "keep: land it: PR #6116 open, conflicts with the default branch"
        );
        // NEGATIVE CONTROL: the base merged in, the handoff holds nothing and the row closes on the timer.
        assert_eq!(
            v(r#"{"bucket":"DONE","idle_min":60,"blockers":[]}"#),
            "now: quiet 60m, nothing to land"
        );
    }

    #[test]
    fn an_open_pr_in_a_sibling_repo_is_unlanded_work_as_a_same_repo_one_is() {
        // ar-3741: the unlanded test matched only "PR #N", so a session read "now: nothing to land"
        // with a sibling-repo PR open and red.
        for b in [
            "PR acme/widgets#2913 open, CI FAIL",
            "PR owner/repo#9 open, waiting on GitHub's merge queue",
            "PR #9 open, CI FAIL",
            "unlanded work in /w/repo2: PR #9 open, CI FAIL",
            "unlanded work in /w/repo2: PR o/r#9 open, CI FAIL",
        ] {
            let patch = format!(r#"{{"bucket":"STALLED","blockers":["{b}"]}}"#);
            assert_eq!(v(&patch), format!("keep: land it: {b}"));
        }
        // Negative controls: a PR closed unmerged, a PR number inside other prose, a repo token with an extra slash.
        for patch in [
            r#"{"bucket":"STALLED","blockers":["PR owner/repo#9 closed without merging"]}"#,
            r#"{"bucket":"DONE","blockers":["its item s waits after PR owner/repo#9 open, CI FAIL"]}"#,
            r#"{"bucket":"STALLED","blockers":["PR a/b/c#9 open"]}"#,
        ] {
            assert_eq!(v(patch), "now: quiet 90m, nothing to land", "{patch}");
        }
    }

    /// close.left of a row, "-" for none.
    fn left(patch: &str) -> String {
        match closed_as(patch, "").at("close").at("left") {
            Value::Null => "-".to_string(),
            l => l.text(),
        }
    }

    /// close.items of a STALLED row with these blockers, comma-joined.
    fn items(blockers: &str) -> String {
        let row = format!(r#"{{"bucket":"STALLED","finished":null,"blockers":{blockers}}}"#);
        match closed_as(&row, "").at("close").at("items") {
            Value::Null => String::new(),
            l => l
                .items()
                .iter()
                .map(Value::text)
                .collect::<Vec<_>>()
                .join(","),
        }
    }

    #[test]
    fn the_work_left_steps_name_the_blocker_that_holds_the_session_as_close_left_no_other_step_does(
    ) {
        assert_eq!(
            left(r#"{"blockers":["2 dirty file(s) (a, b), no PR"]}"#),
            "2 dirty file(s) (a, b), no PR"
        );
        assert_eq!(
            left(
                r#"{"bucket":"LANDED","finished":false,"blockers":["next phase: 3","its item x-1 is running here"]}"#
            ),
            "its item x-1 is running here"
        );
        assert_eq!(
            left(
                r#"{"blockers":["open ask Ab12","its item s is still open with every phase done or queued"]}"#
            ),
            "its item s is still open with every phase done or queued"
        );
        // Negative controls: the timer, a now, and a keep for another reason carry none.
        assert_eq!(left("{}"), "-");
        assert_eq!(left(r#"{"idle_min":5}"#), "-");
        assert_eq!(
            left(r#"{"labels":["manual"],"blockers":["its item x-1 is running here"]}"#),
            "-"
        );
        // The only-item step also names the slugs the shepherd closes (close.items); no other step does.
        assert_eq!(
            items(
                r#"["its item a is still open with every phase done or queued","its item b is still open with every phase done or queued"]"#
            ),
            "a,b"
        );
        assert_eq!(
            items(
                r#"["its item a is still open with every phase done or queued","2 dirty file(s) (a, b), no PR"]"#
            ),
            ""
        );
        assert_eq!(items(r#"["its item x-1 is running here"]"#), "");
    }

    #[test]
    fn no_keep_for_the_humans_presence_or_a_plans_coordinator() {
        // 2026-11-17: the human asked for one timer; presence is not read, and critical work is queued, not watched.
        assert_eq!(
            v(r#"{"human_ago_min":5,"on_screen":true}"#),
            "now: quiet 90m, nothing to land"
        );
        assert_eq!(
            v(
                r#"{"bucket":"DONE","blockers":["coordinating its plan while its phases run as items: p2"]}"#
            ),
            "now: quiet 90m, nothing to land"
        );
    }

    #[test]
    fn a_session_in_manual_permission_mode_is_kept_as_the_manual_label_is_however_quiet() {
        let manual = "keep: manual: the human keeps it";
        assert_eq!(v(r#"{"in_manual_mode":true}"#), manual);
        assert_eq!(
            v(r#"{"bucket":"LANDED","in_manual_mode":true,"idle_min":5000,"age_min":6000}"#),
            manual
        );
        assert_eq!(
            verdict_as(
                r#"{"session_id":"s1","idle_min":0,"in_manual_mode":true}"#,
                "s1"
            ),
            manual
        );
        assert_eq!(v(r#"{"labels":["manual"]}"#), manual);
        // Negative control: out of the mode, the same rows close on the 60-minute timer.
        assert_eq!(
            v(r#"{"in_manual_mode":false}"#),
            "now: quiet 90m, nothing to land"
        );
        assert_eq!(
            v(r#"{"bucket":"LANDED","in_manual_mode":false,"idle_min":5000,"age_min":6000}"#),
            "now: quiet 5000m, nothing to land"
        );
    }

    #[test]
    fn a_session_labelled_chat_stays_until_quiet_fleet_chat_close_h_then_closes_like_any_other() {
        assert_eq!(
            v(r#"{"bucket":"CHAT","labels":["chat"]}"#),
            "keep: chat: quiet 90m of 24h"
        );
        assert_eq!(
            v(r#"{"bucket":"CHAT","labels":["chat"],"idle_min":1439,"age_min":2000}"#),
            "keep: chat: quiet 1439m of 24h"
        );
        assert_eq!(
            v(r#"{"bucket":"CHAT","labels":["chat"],"idle_min":1440,"age_min":2000}"#),
            "now: quiet 1440m, nothing to land"
        );
        // Past the chat timer every other keep still holds it.
        assert_eq!(
            v(r#"{"labels":["chat"],"idle_min":1500,"age_min":2000,"blockers":["PR #9 open"]}"#),
            "keep: land it: PR #9 open"
        );
        // Asked by itself it reads past the timer, as every quiet step does.
        assert_eq!(
            verdict_as(
                r#"{"bucket":"WORKING","session_id":"s1","idle_min":0,"labels":["chat"]}"#,
                "s1"
            ),
            "now: quiet 0m, nothing to land"
        );
        // Negative control: no label, or another label, closes on the 60-minute timer.
        assert_eq!(v(r#"{"bucket":"CHAT"}"#), "now: quiet 90m, nothing to land");
        assert_eq!(
            v(r#"{"bucket":"CHAT","labels":["chatty"]}"#),
            "now: quiet 90m, nothing to land"
        );
    }

    #[test]
    fn a_stay_or_chat_label_is_released_once_the_row_is_done_with_no_ask_open() {
        // ar-8242, ar-8545. The env-less `close --judge` of a DONE stay row stays a bats proof.
        for lab in ["stay", "chat"] {
            let l = format!(r#""labels":["{lab}"]"#);
            // A DONE row reads like any session, so it closes on the idle timer, and not before it.
            assert_eq!(v(&format!("{{{l}}}")), "now: quiet 90m, nothing to land");
            assert_eq!(
                v(&format!(r#"{{{l},"idle_min":5}}"#)),
                "after: quiet 5m of 60m"
            );
            // Not queued or landed, or an ask open: it keeps.
            for patch in [
                format!(r#"{{"bucket":"LANDED","finished":false,{l}}}"#),
                format!(r#"{{"bucket":"CHAT",{l}}}"#),
                format!(r#"{{{l},"own_asks":1}}"#),
                format!(r#"{{{l},"blockers":["open ask Ab12"]}}"#),
            ] {
                let got = v(&patch);
                assert!(got.starts_with(&format!("keep: {lab}:")), "{patch}: {got}");
            }
            // Released: every later keep still holds it.
            assert_eq!(
                v(&format!(r#"{{{l},"blockers":["PR #9 open"]}}"#)),
                "keep: land it: PR #9 open"
            );
            assert_eq!(
                v(&format!(r#"{{"labels":["{lab}","manual"]}}"#)),
                "keep: manual: the human keeps it"
            );
        }
    }

    #[test]
    fn one_chain_whoever_started_the_session() {
        for hand in [
            "{}",
            r#"{"bucket":"NEEDS","finished":false,"reason":"1 pending ask(s)","own_asks":1,"blockers":["open ask Ab12"]}"#,
            r#"{"bucket":"LANDED","finished":false,"next_phase":"3","blockers":["next phase: 3"]}"#,
            r#"{"bucket":"CHAT","finished":false,"idle_min":300,"blockers":["no plan file and nothing merged"]}"#,
        ] {
            for (k, x) in [
                ("dispatch", r#""p: s""#),
                ("item", r#"{"slug":"s","is":"own","origin":"run"}"#),
            ] {
                let mut row = json::parse(hand).unwrap();
                row.put(k, json::parse(x).unwrap());
                assert_eq!(v(hand), v(&row.to_json()), "{hand} + {k}");
            }
        }
    }

    #[test]
    fn a_session_asking_about_itself_reads_as_at_the_end_of_its_turn_the_timer_already_run() {
        // Mid-turn it always reads WORKING and quiet 0: neither the working keep nor the timer is asked.
        assert_eq!(
            verdict_as(
                r#"{"bucket":"WORKING","session_id":"s1","idle_min":0}"#,
                "s1"
            ),
            "now: quiet 0m, nothing to land"
        );
        assert_eq!(
            verdict_as(
                r#"{"session_id":"s1","bucket":"NEEDS","finished":false,"reason":"1 pending ask(s), carrying on","own_asks":1,"blockers":["open ask Ab12"],"idle_min":0}"#,
                "s1"
            ),
            "now: quiet 0m, its ask reopens it on an answer"
        );
        // Negative control: read by anyone else, or for another session, it still keeps.
        assert_eq!(
            v(r#"{"bucket":"WORKING","session_id":"s1"}"#),
            "keep: working"
        );
        assert_eq!(
            verdict_as(r#"{"bucket":"WORKING","session_id":"s1"}"#, "s2"),
            "keep: working"
        );
        assert_eq!(
            verdict_as(r#"{"session_id":"s1","idle_min":5}"#, "s2"),
            "after: quiet 5m of 60m"
        );
        // Every other keep still holds it.
        for (patch, want) in [
            (
                r#"{"bucket":"WORKING","session_id":"s1","labels":["manual"],"idle_min":9000,"age_min":9000}"#,
                "keep: manual: the human keeps it",
            ),
            (
                r#"{"bucket":"WORKING","session_id":"s1","labels":["stay"]}"#,
                "keep: stay: kept open as the human asked, quiet 90m of 24h",
            ),
            (
                r#"{"bucket":"WORKING","session_id":"s1","in_plan_mode":true}"#,
                "keep: plan mode: the human approves or ends it",
            ),
            (
                r#"{"bucket":"WORKING","session_id":"s1","blockers":["PR #9 open"]}"#,
                "keep: land it: PR #9 open",
            ),
        ] {
            assert_eq!(verdict_as(patch, "s1"), want, "{patch}");
        }
    }

    #[test]
    fn a_failed_own_item_the_close_verdict_keeps_it_as_work_left_here_never_closed_done() {
        // 2026-12-08: dotfiles-agent-49's land item read STALLED "every phase done or queued" with its PR
        // closed unmerged, and close_items_sample could move it done ok (ar-8417).
        let s = "ask-ktwlyo-2026-12-08-answered-take-all";
        let failed = format!("its item {s} failed: its PR o/r#5233 closed without merging");
        assert_eq!(
            v(&format!(
                r#"{{"bucket":"STALLED","finished":false,"blockers":["{failed}"]}}"#
            )),
            format!("keep: work left here: {failed}")
        );
        let items = |b: &str| {
            closed_as(
                &format!(r#"{{"bucket":"STALLED","finished":false,"blockers":["{b}"]}}"#),
                "",
            )
            .at("close")
            .at("items")
            .to_json()
        };
        assert_eq!(
            items("its item s failed: its PR o/r#5233 closed without merging"),
            "null"
        );
        // Negative control: the held reason alone is the only-item step, whose items are moved done.
        assert_eq!(
            items("its item s is still open with every phase done or queued"),
            r#"["s"]"#
        );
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

    #[test]
    fn an_ask_blocked_open_pr_closes_once_quiet() {
        let eval = |blockers: &str, idle: u64, asker: &str| {
            let mut row = json::parse(&format!(
                r#"{{"session_id":"s1","bucket":"NEEDS","reason":"1 pending ask(s)","idle_min":{idle},"age_min":{idle},"own_asks":1,"blockers":[{blockers}]}}"#
            ))
            .unwrap();
            add(
                &mut row,
                &Cfg {
                    asker: asker.into(),
                    ..cfg()
                },
            );
            let c = row.at("close");
            (c.at("verdict").text(), c.at("why").text())
        };
        let pr_asked = r#""open ask A1","PR #7335 open, CI PASS","no plan file and nothing merged","its item s waits on ask A1""#;
        assert_eq!(
            eval(pr_asked, 120, ""),
            (
                "now".into(),
                "quiet 120m, its ask reopens it on an answer".into()
            )
        );
        assert_eq!(eval(pr_asked, 20, "").0, "after");
        assert_eq!(eval(pr_asked, 5, "s1").0, "now");
        // Negative controls: no ask-blocked item, dirty tree, or unpushed branch still keeps.
        for (b, want) in [
            (
                r#""PR #7335 open, CI PASS","its item s is running here""#,
                "land it: PR #7335 open, CI PASS",
            ),
            (
                r#""1 dirty file(s): a, no PR","PR #7335 open, CI PASS","its item s waits on ask A1""#,
                "land it: 1 dirty file(s): a, no PR",
            ),
            (
                r#""5 file(s) not on the default branch, no PR","PR #7335 open, CI PASS","its item s waits on ask A1""#,
                "land it: 5 file(s) not on the default branch, no PR",
            ),
        ] {
            let got = eval(b, 7241, "");
            assert_eq!(got.0, "keep", "{b}");
            assert!(got.1.starts_with(want), "{b}: {got:?}");
        }
    }

    /// ar-5184, ar-9523, ar-8167: a finished session that handed its open PR to an item or a board row
    /// closes itself now, under the quiet timer. The verdict reads the DONE bucket and `finished`, not
    /// the reason; that a handed-on PR reads DONE is pinned in bucket/classifier_tests/items.rs.
    #[test]
    fn an_open_pr_handed_on_closes_self_now() {
        let me = Cfg {
            asker: "s1".into(),
            ..cfg()
        };
        for reason in [
            "PR #9 handed to item ucp-3413, which owns it",
            "PR #9 handed to item land-a, which owns it",
            "PR #9 handed back to board row db-527, which owns it",
        ] {
            let mut row = json::parse(&format!(
                r#"{{"session_id":"s1","bucket":"DONE","target":"lab/x-agent-1:1","idle_min":30,"age_min":300,"finished":true,"own_asks":0,"blockers":[],"labels":[],"dispatch":null,"item":null,"phases_done":null,"phases_total":null,"reason":"{reason}"}}"#
            ))
            .unwrap();
            add(&mut row, &me);
            assert_eq!(row.at("close").at("verdict").text(), "now", "{reason}");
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

    /// ar-4141: a claude fleet-dispatch restore started 10 minutes ago on a conversation quiet two
    /// hours. Its age holds it, plus the quiet the pane had when its server was last seen, never the
    /// outage between (facts.rs reads that quiet into quiet_before_min).
    #[test]
    fn a_restored_pane_adds_its_quiet_before_the_reboot_to_its_age() {
        let close = |before: &str| {
            let mut row = json::parse(&format!(
                r#"{{"bucket":"LANDED","idle_min":120,"age_min":10,"quiet_before_min":{before}}}"#
            ))
            .unwrap();
            add(&mut row, &cfg());
            let c = row.at("close");
            format!("{}: {}", c.at("verdict").text(), c.at("why").text())
        };
        assert!(
            close("null").ends_with(": quiet 10m of 60m"),
            "{}",
            close("null")
        );
        assert_eq!(close("90"), "now: quiet 100m, nothing to land");
        assert!(close("5").ends_with(": quiet 15m of 60m"), "{}", close("5"));
        // NEGATIVE CONTROL: the quiet never passes the idle minutes the transcript shows
        assert_eq!(close("500"), "now: quiet 120m, nothing to land");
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
