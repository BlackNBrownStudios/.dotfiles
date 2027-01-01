//! `fleet-shepherd due`: the lines a pass is due, read from the state document and the samples.
//! Infra and findings lead (2026-10-29 and 10-31: passes moved sessions for hours while a gate
//! stall and a full disk went unnamed), then the state's own lines and the pace, then the checks.
//!
//! The shepherd skill's nudge rules (steps 3 and 4), by each bucket's actor in the fleet-states.md
//! bucket table and the row's close verdict: a kept row (`rows::kept`) is not nudged; a row whose close
//! verdict is now is close_sample's alone; a row holding an open ask it filed is left alone, its
//! window being where the question waits; a STALLED row not yet closable gets its bucket nudge once
//! (a blind one gets none and no takeover: ar-8381), and so does a DONE or LANDED row the close flow
//! keeps for work left here (`held`); any other LANDED one closes on the quiet timer. A NEEDS row on
//! a dialog or plan approval is escalated once, and one on its own pending ask is not: the ask is the
//! human's on the asks board, and a line the shepherd cannot clear came back every check (ar-2763).
//! A STALLED row whose nudge survived, or a headless run no nudge reaches, is taken over; a shared
//! test red is owned by the item or quarantine row shared_sample found or filed. PARKED is fleet-pace's.

use super::rows::{
    ask_wait, close_refused, gateway_run, kept, n, or, or_empty, ptag, s, say_tail, tostring, Doc,
};
use super::{checks, infra, ledger, sys, Ctx};
use fleet_base::clock::epoch_of;
use fleet_base::json::Value;
use std::collections::HashSet;

/// Minutes a session's nudge line waits after it was last nudged.
const NUDGE_GAP_MIN: i64 = 60; // mechanism: one nudge an hour, so a session has time to act on the last

/// `.owners | join(",")`, null members as "".
fn owners(r: &Value) -> String {
    r.at("owners")
        .items()
        .iter()
        .map(or_empty)
        .collect::<Vec<_>>()
        .join(",")
}

/// `due`: the lines, exit 1 for none, 2 for a state document it cannot read.
pub fn due(ctx: &Ctx) -> i32 {
    match due_lines(ctx) {
        Err(rc) => rc,
        Ok(out) if out.is_empty() => 1,
        Ok(out) => {
            println!("{}", out.join("\n"));
            0
        }
    }
}

/// The due lines, in the order a pass reads them; `Err(2)`, said, for a state document it cannot
/// read.
pub fn due_lines(ctx: &Ctx) -> Result<Vec<String>, i32> {
    if std::fs::File::open(&ctx.state).is_err() {
        return Err(ledger::die(&format!(
            "no state document at {}",
            ctx.state.display()
        )));
    }
    let Some(doc) = Doc::read(&ctx.state) else {
        return Err(ledger::die(&format!(
            "unreadable state document {}",
            ctx.state.display()
        )));
    };
    let mut out = infra::infra_due(ctx);
    out.extend(checks::findings_due(ctx));
    out.extend(main_lines(&doc));
    out.extend(shared_lines(ctx, &doc));
    out.extend(session_lines(ctx, &doc));
    out.extend(pace_lines(ctx, &doc));
    out.extend(checks::blocked_due(ctx));
    out.extend(checks::limit_due(ctx, &doc));
    out.extend(checks::overdue_due(ctx, &doc));
    out.extend(checks::landing_due(ctx, &doc));
    out.extend(checks::improve_due());
    Ok(out)
}

/// A nightly red nobody owns, not escalated and past its wait.
fn main_lines(doc: &Doc) -> Vec<String> {
    let now = sys::now() as f64;
    let wait_ok = |v: &Value| match v {
        Value::Null | Value::Bool(_) => true,
        v => v.as_f64().is_some_and(|w| w <= now),
    };
    doc.doc
        .at("main")
        .items()
        .iter()
        .filter(|r| {
            !r.at("escalated").truthy()
                && r.at("owners").items().is_empty()
                && wait_ok(r.at("wait_until"))
        })
        .map(|r| {
            format!(
                "nightly red: {} ({})",
                tostring(r.at("repo")),
                or(r.at("reason"), "-")
            )
        })
        .collect()
}

/// A shared red: escalated when no item owns it, else its owners told once who does.
fn shared_lines(ctx: &Ctx, doc: &Doc) -> Vec<String> {
    let items = shared_items(ctx);
    let mut out = Vec::new();
    for r in doc
        .doc
        .at("shared")
        .items()
        .iter()
        .filter(|r| !r.at("escalated").truthy())
    {
        let (id, fact, test) = (
            tostring(r.at("id")),
            tostring(r.at("fact")),
            tostring(r.at("test")),
        );
        let item = r
            .at("fact")
            .as_str()
            .and_then(|f| items.iter().rev().find(|(k, _)| k == f))
            .map(|(_, v)| v.as_str());
        let Some(item) = item else {
            out.push(format!(
                "shared red: {}; then: fleet-sessions escalate {id} \"{fact}\"",
                tostring(r.at("reason"))
            ));
            continue;
        };
        if r.at("nudged").truthy() || r.at("owners").items().is_empty() {
            continue;
        }
        let tell = owners(r);
        let mark = format!("; then: fleet-sessions mark {id} \"{fact}\"");
        out.push(if let Some(row) = item.strip_prefix("row:") {
            format!("nudge SHARED: {test} is quarantined on main under board row {row}; tell {tell}: do not gate again on it, merge main to take the quarantine{mark}")
        } else if let Some(b) = item.strip_prefix("board:") {
            let mut b = b.split(':');
            let (proj, row) = (b.next().unwrap_or(""), b.next().map_or("null", |x| x));
            format!("nudge SHARED: {test} is owned by board row {row} on {proj}, which dispatch starts; tell {tell}: do not gate again on it, merge main once it lands{mark}")
        } else {
            format!("nudge SHARED: {test} is owned by queue item {item}; tell {tell}: do not gate again on it, merge main once {item} lands{mark}")
        });
    }
    out
}

/// The ledger's `.shared` file: `<fact>\t<item>` lines, the item that owns each shared red.
fn shared_items(ctx: &Ctx) -> Vec<(String, String)> {
    sys::slurp(&ctx.ledger.join(".shared"))
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            (f.len() == 2).then(|| (f[0].to_string(), f[1].to_string()))
        })
        .collect()
}

fn idle_bucket(doc: &Doc, r: &Value) -> bool {
    doc.finished(r) || matches!(s(r.at("bucket")), "STALLED" | "CHAT")
}

/// A row whose typed close is still due is close_sample's; one typed a close that no longer holds is
/// nudged like any other (ar-13404: a close mark read as a nudge, so no nudge and no takeover came).
fn sighted_or_held(doc: &Doc, r: &Value) -> bool {
    !close_refused(r)
        && ((s(r.at("bucket")) == "STALLED" && !r.at("blind").truthy()) || doc.held(r))
}

/// A session's own line: its nudge, its escalation, or its needs nudge.
fn session_lines(ctx: &Ctx, doc: &Doc) -> Vec<String> {
    let off = held_off(ctx, doc);
    let free = |r: &Value| {
        r.at("session_id")
            .as_str()
            .is_none_or(|sid| !off.contains(sid))
    };
    let mut out = Vec::new();
    for r in doc.sessions().iter().filter(|r| !kept(r)) {
        let bucket = tostring(r.at("bucket"));
        let head = format!("{}{}", tostring(r.at("target")), ptag(r));
        if doc.close_nudge(r).is_some() || (bucket == "STALLED" && gateway_run(r)) {
            continue;
        } else if idle_bucket(doc, r) && !r.at("nudged").truthy() {
            if n(r.at("own_asks")) <= 0.0 && sighted_or_held(doc, r) && free(r) {
                out.push(format!(
                    "nudge {bucket}: {head} {}{}",
                    or_empty(r.at("fact")),
                    say_tail(r)
                ));
            }
        } else if bucket == "NEEDS" && !r.at("escalated").truthy() && !ask_wait(r) {
            let (reason, sid, fact) = (
                or_empty(r.at("reason")),
                tostring(r.at("session_id")),
                tostring(r.at("fact")),
            );
            out.push(format!("escalate {bucket}: {head} {reason}; then: fleet-sessions escalate {sid} \"{fact}\""));
        } else if doc.needs_nudge(r, ctx.needs_nudge_min) && free(r) {
            out.push(format!(
                "nudge NEEDS: {head} {}{}",
                or_empty(r.at("fact")),
                say_tail(r)
            ));
        }
    }
    out
}

/// The session ids a nudge line waits on (ar-1576: three passes sent a hand-started session the
/// plan-finished nudge in minutes, the human still in it): the human typed into it in the last
/// lease, or it was sent any nudge in the last nudge gap. A remote session has no local
/// transcript, so only the gap holds it.
fn held_off(ctx: &Ctx, doc: &Doc) -> HashSet<String> {
    let now = sys::now();
    let nudges = sys::slurp(&ctx.ledger.join("nudges.jsonl"));
    let mut held = HashSet::new();
    for r in doc.sessions() {
        let could = !kept(r)
            && doc.close_nudge(r).is_none()
            && (doc.needs_nudge(r, ctx.needs_nudge_min)
                || (idle_bucket(doc, r)
                    && !r.at("nudged").truthy()
                    && n(r.at("own_asks")) == 0.0
                    && sighted_or_held(doc, r)));
        let sid = tostring(r.at("session_id"));
        if !could || held.contains(&sid) {
            continue;
        }
        let at = nudged_at(&nudges, &sid);
        if (at > 0 && now - at < NUDGE_GAP_MIN * 60)
            || last_human_epoch(&sid, 1).is_some_and(|at| now - at < ctx.lease_min * 60)
        {
            held.insert(sid);
        }
    }
    held
}

/// The newest nudge the ledger claims for `sid`, 0 with none: store-sync merges two machines'
/// lines as a union, so the last line is not the newest.
fn nudged_at(nudges: &str, sid: &str) -> i64 {
    nudges
        .lines()
        .filter_map(fleet_base::json::parse)
        .filter(|v| s(v.at("kind")) == "nudge" && s(v.at("sid")) == sid)
        .filter_map(|v| epoch_of(&tostring(v.at("at"))))
        .fold(0, i64::max)
}

/// The epoch of the human's last turn in the session's transcript, counting from human entry
/// `first` (a pass skips 1, its own prompt). None with no transcript or no such turn.
pub fn last_human_epoch(sid: &str, first: usize) -> Option<i64> {
    let tp = crate::ask::session::transcript(sid)?;
    let body = std::fs::read_to_string(tp).ok()?;
    let mut stamps = Vec::new();
    for l in body.lines().filter(|l| !l.trim().is_empty()) {
        let Some(v) = fleet_base::json::parse(l) else {
            break;
        };
        if s(v.at("type")) == "user" && s(v.at("turnOrigin")) == "human" {
            stamps.push(tostring(v.at("timestamp")));
        }
    }
    let last = stamps
        .into_iter()
        .skip(first.saturating_sub(1))
        .rfind(|t| !t.is_empty())?;
    epoch_of(&last)
}

/// The pace lines: a hold the machine no longer needs, a machine over budget with no hold, a
/// host over its mark, and a park nothing else resumes.
fn pace_lines(ctx: &Ctx, doc: &Doc) -> Vec<String> {
    let verdict = sys::run(sys::cmd(&["fleet-assess"]))
        .out
        .lines()
        .find_map(|l| {
            l.strip_prefix("verdict: ").map(|v| {
                v.chars()
                    .take_while(char::is_ascii_uppercase)
                    .collect::<String>()
            })
        })
        .unwrap_or_default();
    let fleet = sys::run(sys::cmd(&["fleet-assess", "--fleet"]));
    let mut out = if fleet.rc == 0 {
        Vec::new()
    } else {
        fleet_pace(&fleet.out)
    };
    let col1 = |argv: &[&str]| -> Vec<String> {
        sys::run(sys::cmd(argv))
            .out
            .lines()
            .map(|l| l.split('\t').next().unwrap_or("").to_string())
            .collect()
    };
    let holds = col1(&["agent-hold", "list", "--kind", "load"]);
    let ended = col1(&["agent-hold", "list", "--expired"]);
    if !ended.is_empty() {
        out.push(format!(
            "pace: ended hold {} (past its until); then: agent-hold release each",
            ended.join(",")
        ));
    }
    // `restore` is fleet-dispatch restore's own hold: it lifts it itself once none waits.
    let lift: Vec<&String> = holds.iter().filter(|h| *h != "restore").collect();
    if !lift.is_empty() && verdict == "CLEAR" {
        let lift: Vec<&str> = lift.iter().map(|h| h.as_str()).collect();
        out.push(format!(
            "pace: hold {} while the machine reads CLEAR",
            lift.join(",")
        ));
    } else if holds.is_empty() && verdict == "HOLD" {
        // FLEET_SHEPHERD_URGENT_RE matches this text: reword both together.
        out.push("pace: machine reads HOLD with no hold set".into());
    } else if holds.is_empty() && verdict == "CLEAR" {
        let parked = parked_free(ctx, doc);
        if !parked.is_empty() {
            out.push(format!("pace: parked {parked} while the machine reads CLEAR with no hold; then: claude-acct unpark each"));
        }
    }
    out
}

/// `fleet-assess --fleet`'s failing lines cut to their hosts, so a line stays the same while they
/// do (a skip matches its text).
pub fn fleet_pace(text: &str) -> Vec<String> {
    let over = fleet_base::ere::Ere::new(r"^(fleet: OVER [^(]*[^ (]) \(.*");
    let cap = fleet_base::ere::Ere::new(r"^(cap: [^ ]+ NOT (live|deployed)).*");
    text.lines()
        .filter_map(|l| {
            [&over, &cap]
                .into_iter()
                .find(|e| e.is_match(l))
                .map(|e| format!("pace: {}", e.group(l, 1)))
        })
        .collect()
}

/// The parked rows on a CLEAR machine whose park has no other owner: a park file's `why=` other
/// than `park` (budget, pr) names who resumes it.
fn parked_free(ctx: &Ctx, doc: &Doc) -> String {
    let mut owned = HashSet::new();
    for f in std::fs::read_dir(&ctx.parked_dir)
        .into_iter()
        .flatten()
        .flatten()
    {
        let (mut why, mut target) = (String::new(), String::new());
        for l in sys::slurp(&f.path()).lines() {
            match l.split_once('=') {
                Some(("why", w)) => why = w.to_string(),
                Some(("target", t)) => target = t.to_string(),
                _ => {}
            }
        }
        if !why.is_empty() && why != "park" {
            owned.insert(target);
        }
    }
    doc.sessions()
        .iter()
        // A gone row has no ledger and its window is another session's: no unpark (ar-12715).
        .filter(|r| s(r.at("bucket")) == "PARKED" && s(r.at("activity")) != "gone" && !kept(r))
        .filter(|r| r.at("target").as_str().is_none_or(|t| !owned.contains(t)))
        .map(|r| format!("{}{}", tostring(r.at("target")), ptag(r)))
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fleet_pace_cuts_each_failing_line_to_its_hosts() {
        let text = "fleet: OVER razer, asus (load 9.1, 8.0)\ncap: agent-host NOT live on razer\nfleet: ok\ncap: x NOT deployed yet";
        assert_eq!(
            fleet_pace(text),
            [
                "pace: fleet: OVER razer, asus",
                "pace: cap: agent-host NOT live",
                "pace: cap: x NOT deployed"
            ]
        );
    }

    /// ar-13404: a STALLED session typed a close hours earlier was never nudged, so never taken over.
    #[test]
    fn a_typed_close_holds_a_nudge_only_while_it_is_due() {
        let d = Doc {
            doc: Value::Null,
            fin: vec!["DONE".into()],
        };
        let due = |r: &str| sighted_or_held(&d, &fleet_base::json::parse(r).unwrap());
        assert!(due(
            r#"{"bucket":"STALLED","close_sent":true,"close":{"verdict":"keep"}}"#
        ));
        assert!(due(
            r#"{"bucket":"DONE","close_sent":true,"close":{"verdict":"keep","left":"its item"}}"#
        ));
        assert!(!due(
            r#"{"bucket":"STALLED","close_sent":true,"close":{"verdict":"now"}}"#
        ));
        assert!(!due(
            r#"{"bucket":"DONE","close_sent":true,"close":{"verdict":"now","left":"its item"}}"#
        ));
    }

    #[test]
    fn nudged_at_is_the_newest_nudge_for_the_session() {
        let ledger = "{\"kind\":\"nudge\",\"sid\":\"a\",\"at\":\"2026-12-01T10:00:00Z\"}\nnot json\n{\"kind\":\"nudge\",\"sid\":\"a\",\"at\":\"2026-12-01T12:00:00Z\"}\n{\"kind\":\"nudge\",\"sid\":\"a\",\"at\":\"2026-12-01T11:00:00Z\"}\n{\"kind\":\"say\",\"sid\":\"a\",\"at\":\"2026-12-02T00:00:00Z\"}";
        assert_eq!(
            nudged_at(ledger, "a"),
            epoch_of("2026-12-01T12:00:00Z").unwrap()
        );
        assert_eq!(nudged_at(ledger, "b"), 0);
    }
}
