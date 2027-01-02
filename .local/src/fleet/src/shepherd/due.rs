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
        if (at > 0 && sys::within(now - at, NUDGE_GAP_MIN))
            || last_human_epoch(&sid, 1).is_some_and(|at| sys::within(now - at, ctx.lease_min))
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
    human_epoch(&std::fs::read_to_string(tp).ok()?, first)
}

/// [`last_human_epoch`] of a transcript's text, read up to its first line that does not parse.
fn human_epoch(body: &str, first: usize) -> Option<i64> {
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
    let verdict = machine_verdict(&sys::run(sys::cmd(&["fleet-assess"])).out);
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
    out.extend(machine_pace(&verdict, &holds, &ended, || {
        parked_free(ctx, doc)
    }));
    out
}

/// The word `fleet-assess` gives this machine: CLEAR, HOLD ..., "" when it gave none.
fn machine_verdict(text: &str) -> String {
    text.lines()
        .find_map(|l| l.strip_prefix("verdict: "))
        .map(|v| v.chars().take_while(char::is_ascii_uppercase).collect())
        .unwrap_or_default()
}

/// This machine's pace lines, from its verdict, its load holds and the ended ones; `parked` names the
/// parked rows nothing else resumes.
fn machine_pace(
    verdict: &str,
    holds: &[String],
    ended: &[String],
    parked: impl FnOnce() -> String,
) -> Vec<String> {
    let mut out = Vec::new();
    if !ended.is_empty() {
        out.push(format!(
            "pace: ended hold {} (past its until); then: agent-hold release each",
            ended.join(",")
        ));
    }
    // `restore` is fleet-dispatch restore's own hold: it lifts it itself once none waits.
    let lift: Vec<&str> = holds
        .iter()
        .map(String::as_str)
        .filter(|h| *h != "restore")
        .collect();
    if !lift.is_empty() && verdict == "CLEAR" {
        out.push(format!(
            "pace: hold {} while the machine reads CLEAR",
            lift.join(",")
        ));
    } else if holds.is_empty() && verdict == "HOLD" {
        // FLEET_SHEPHERD_URGENT_RE matches this text: reword both together.
        out.push("pace: machine reads HOLD with no hold set".into());
    } else if holds.is_empty() && verdict == "CLEAR" {
        let parked = parked();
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
    use crate::shepherd::cli::tests::ctx;
    use fleet_base::test_util::Scratch;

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

    fn doc(text: &str) -> Doc {
        Doc {
            doc: fleet_base::json::parse(text).unwrap(),
            fin: vec!["DONE".into(), "LANDED".into()],
        }
    }

    /// A Ctx on an empty ledger; the Scratch keeps its directory for the test.
    fn on_ledger(name: &str) -> (Scratch, Ctx) {
        let d = Scratch::new(name);
        let c = ctx(&d.0);
        std::fs::create_dir_all(&c.ledger).unwrap();
        (d, c)
    }

    #[test]
    fn a_nightly_red_is_due_until_owned_escalated_or_waiting() {
        let later = sys::now() + 3600;
        let past = sys::now() - 3600;
        let d = doc(&format!(
            r#"{{"main":[{{"repo":"a","reason":"red 3 nights"}},{{"repo":"b","wait_until":{past}}},
            {{"repo":"c","wait_until":{later}}},{{"repo":"d","escalated":true}},{{"repo":"e","owners":["hub:1"]}},
            {{"repo":"f","wait_until":false}},{{"repo":"g","wait_until":"soon"}}]}}"#
        ));
        assert_eq!(
            main_lines(&d),
            [
                "nightly red: a (red 3 nights)",
                "nightly red: b (-)",
                "nightly red: f (-)"
            ]
        );
    }

    #[test]
    fn a_shared_red_is_escalated_with_no_owner_and_told_once_with_one() {
        let (_d, c) = on_ledger("due-shared");
        std::fs::write(
            c.ledger.join(".shared"),
            "f1\told\nf1\tar-1\nf2\trow:ar-2\nf3\tboard:proj:ar-3\nf4\tar-4\tthird field\nf5\tar-5\nf6\tar-6\n",
        )
        .unwrap();
        let d = doc(r#"{"shared":[
            {"id":"i1","fact":"f1","test":"T1","owners":["hub:a","hub:b"]},
            {"id":"i2","fact":"f2","test":"T2","owners":["hub:a"]},
            {"id":"i3","fact":"f3","test":"T3","owners":["hub:a"]},
            {"id":"i4","fact":"f4","test":"T4","reason":"T4 red in 2 PRs","owners":["hub:a"]},
            {"id":"i5","fact":"f5","test":"T5","owners":["hub:a"],"nudged":true},
            {"id":"i6","fact":"f6","test":"T6","owners":[]},
            {"id":"i7","fact":"f7","test":"T7","escalated":true}]}"#);
        assert_eq!(
            shared_lines(&c, &d),
            [
                "nudge SHARED: T1 is owned by queue item ar-1; tell hub:a,hub:b: do not gate again on it, merge main once ar-1 lands; then: fleet-sessions mark i1 \"f1\"",
                "nudge SHARED: T2 is quarantined on main under board row ar-2; tell hub:a: do not gate again on it, merge main to take the quarantine; then: fleet-sessions mark i2 \"f2\"",
                "nudge SHARED: T3 is owned by board row ar-3 on proj, which dispatch starts; tell hub:a: do not gate again on it, merge main once it lands; then: fleet-sessions mark i3 \"f3\"",
                "shared red: T4 red in 2 PRs; then: fleet-sessions escalate i4 \"f4\"",
            ]
        );
    }

    #[test]
    fn a_session_line_is_a_nudge_an_escalation_or_a_needs_nudge() {
        let (_d, c) = on_ledger("due-sessions");
        let d = doc(r#"{"sessions":[
            {"target":"hub:a","pane":"%1","session_id":"due-a","bucket":"STALLED","fact":"idle 40m"},
            {"target":"hub:b","session_id":"due-b","bucket":"STALLED","nudged":true},
            {"target":"hub:c","session_id":"due-c","bucket":"STALLED","own_asks":1},
            {"target":"hub:d","session_id":"due-d","bucket":"STALLED","labels":["stay"]},
            {"target":"hub:e","session_id":"due-e","bucket":"DONE","close":{"verdict":"now"}},
            {"target":"hub:f","session_id":"ses_eval1","harness":"opencode","bucket":"STALLED"},
            {"target":"hub:g","session_id":"due-g","bucket":"CHAT"},
            {"target":"hub:h","session_id":"due-h","bucket":"NEEDS","reason":"plan approval","fact":"plan"},
            {"target":"hub:i","session_id":"due-i","bucket":"NEEDS","reason":"1 pending ask"},
            {"target":"hub:j","session_id":"due-j","bucket":"NEEDS","reason":"1 pending ask","fact":"ask 3h",
             "asks":1,"own_asks":1,"activity":"idle","idle_min":120},
            {"target":"hub:k","session_id":"due-k","bucket":"NEEDS","reason":"dialog","escalated":true},
            {"target":"hub:l","session_id":"due-l","bucket":"DONE","fact":"its item","close":{"left":"ar-1"}},
            {"target":"hub:m","session_id":"due-m","bucket":"WORKING"}]}"#);
        assert_eq!(
            session_lines(&c, &d),
            [
                "nudge STALLED: hub:a [%1] idle 40m",
                "escalate NEEDS: hub:h plan approval; then: fleet-sessions escalate due-h \"plan\"",
                "nudge NEEDS: hub:j ask 3h",
                "nudge DONE: hub:l its item",
            ]
        );
    }

    #[test]
    fn a_nudge_waits_an_hour_after_the_last_one() {
        let (_d, c) = on_ledger("due-held");
        let nudge = |sid: &str, min: i64| {
            let at = fleet_base::clock::utc_z(sys::now() - min * 60);
            format!("{{\"kind\":\"nudge\",\"sid\":\"{sid}\",\"at\":\"{at}\"}}\n")
        };
        std::fs::write(
            c.ledger.join("nudges.jsonl"),
            nudge("held-new", 50) + &nudge("held-old", 70) + &nudge("held-kept", 5),
        )
        .unwrap();
        let d = doc(
            r#"{"sessions":[{"target":"a","session_id":"held-new","bucket":"STALLED"},
            {"target":"b","session_id":"held-old","bucket":"STALLED"},
            {"target":"c","session_id":"held-never","bucket":"STALLED"},
            {"target":"d","session_id":"held-kept","bucket":"STALLED","labels":["manual"]}]}"#,
        );
        assert_eq!(held_off(&c, &d), HashSet::from(["held-new".to_string()]));
        assert_eq!(
            session_lines(&c, &d),
            ["nudge STALLED: b ", "nudge STALLED: c "]
        );
    }

    #[test]
    fn the_verdict_is_the_capital_word_after_its_label() {
        assert_eq!(
            machine_verdict("load 3\nverdict: CLEAR (load 3)\n"),
            "CLEAR"
        );
        assert_eq!(machine_verdict("verdict: HOLD"), "HOLD");
        assert_eq!(machine_verdict("load 3"), "");
    }

    #[test]
    fn a_hold_is_named_on_a_clear_machine_and_a_missing_one_on_a_held_machine() {
        let pace = |verdict: &str, holds: &[&str], parked: &str| {
            let holds: Vec<String> = holds.iter().map(ToString::to_string).collect();
            machine_pace(verdict, &holds, &[], || parked.to_string())
        };
        assert_eq!(
            pace("CLEAR", &["gpu", "restore", "cpu"], "hub:p"),
            ["pace: hold gpu,cpu while the machine reads CLEAR"]
        );
        assert!(
            pace("CLEAR", &["restore"], "hub:p").is_empty(),
            "dispatch lifts its own restore hold"
        );
        assert!(pace("HOLD", &["gpu"], "").is_empty());
        assert_eq!(
            pace("HOLD", &[], ""),
            ["pace: machine reads HOLD with no hold set"]
        );
        assert_eq!(
            pace("CLEAR", &[], "hub:p"),
            ["pace: parked hub:p while the machine reads CLEAR with no hold; then: claude-acct unpark each"]
        );
        assert!(pace("CLEAR", &[], "").is_empty());
        assert!(pace("", &[], "hub:p").is_empty(), "no verdict, no line");
        assert_eq!(
            machine_pace("", &[], &["a".into(), "b".into()], String::new),
            ["pace: ended hold a,b (past its until); then: agent-hold release each"]
        );
    }

    #[test]
    fn a_park_another_flow_resumes_is_not_named() {
        let (_d, c) = on_ledger("due-parked");
        std::fs::create_dir_all(&c.parked_dir).unwrap();
        let park = |name: &str, text: &str| std::fs::write(c.parked_dir.join(name), text).unwrap();
        park("1", "why=budget\ntarget=hub:budget\n");
        park("2", "why=park\ntarget=hub:mine\n");
        park("3", "target=hub:nowhy\n");
        let d = doc(r#"{"sessions":[{"target":"hub:budget","bucket":"PARKED"},
            {"target":"hub:mine","pane":"%2","bucket":"PARKED"},{"target":"hub:nowhy","bucket":"PARKED"},
            {"target":"hub:gone","bucket":"PARKED","activity":"gone"},
            {"target":"hub:kept","bucket":"PARKED","labels":["stay"]},{"target":"hub:w","bucket":"WORKING"}]}"#);
        assert_eq!(parked_free(&c, &d), "hub:mine [%2], hub:nowhy");
    }

    #[test]
    fn a_state_document_that_cannot_be_read_is_exit_2() {
        let (_d, c) = on_ledger("due-nostate");
        assert_eq!(due(&c), 2, "no document");
        std::fs::write(&c.state, "{not json").unwrap();
        assert_eq!(due(&c), 2, "no JSON in it");
    }

    #[test]
    fn the_humans_last_turn_skips_a_passs_own_prompt_and_every_tool_result() {
        let turn = |origin: &str, at: &str| {
            format!(
                r#"{{"type":"user","turnOrigin":"{origin}","timestamp":"2026-12-01T10:{at}:00.000Z"}}"#
            )
        };
        let at = |min: &str| epoch_of(&format!("2026-12-01T10:{min}:00.000Z"));
        let prompt = turn("human", "00");
        let one = format!("{prompt}\n\n{}\n", turn("tool", "05"));
        assert_eq!(human_epoch(&one, 1), at("00"));
        assert_eq!(human_epoch(&one, 2), None, "nobody but its prompt");
        let two = format!("{one}{}\n", turn("human", "07"));
        assert_eq!(human_epoch(&two, 2), at("07"));
        let torn = format!("{one}{{\"type\n{}\n", turn("human", "07"));
        assert_eq!(human_epoch(&torn, 2), None, "read up to the torn line");
    }
}
