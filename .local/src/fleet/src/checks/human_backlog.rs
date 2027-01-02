//! human-backlog - does too much reach the human, and who sends the most of it?
//!
//!   human-backlog --max-day N --max-open N
//!
//! Two counts, each red above its bound: the asks that reached the human in the last 24 hours, from the
//! ask files, and the things waiting on them now, `hub needs --json`'s headline. The bounds are the
//! Sentinel watch human-backlog's, which runs this. A red line leads with the biggest asker, the watch's
//! `fault:`, so each asker that floods the list gets its own fix item: `RED <asker>: ...`.
//! The asker is the ask's `agent:` (the code that posted it, queue/asktool.rs), else the sessions of its
//! project, else, with no session either, its unnamed code: a poster that should name itself. The day starts no earlier than the watch's fix watermark, SENTINEL_SINCE: what a merged fix
//! answered is not counted again. Exit 0 within both bounds, 1 over one, 2 with `unreadable: ...` when a
//! count cannot be read.

use crate::bench::native::conf::fix_since;
use agent_core::asks::{self, Ask, Scope};
use fleet_base::clock;
use fleet_base::json;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::process::{Command, Stdio};

const USAGE: &str = "usage: human-backlog --max-day N --max-open N";
/// mechanism: a unit, the "day" both the bound and the line name.
const DAY_SECS: i64 = 86_400;

/// The most of each count that is no fault.
#[derive(Clone, Copy)]
struct Bounds {
    day: usize,
    open: usize,
}

/// The bounds from the flags; None when one is missing, not a number or unknown.
fn bounds(args: &[String]) -> Option<Bounds> {
    let (mut day, mut open) = (None, None);
    for pair in args.chunks(2) {
        let [flag, n] = pair else { return None };
        let n = Some(n.parse().ok()?);
        match flag.as_str() {
            "--max-day" => day = n,
            "--max-open" => open = n,
            _ => return None,
        }
    }
    Some(Bounds {
        day: day?,
        open: open?,
    })
}

/// When the ask reached the human; None when it did not: post refused it or joined it to another, the
/// judge or a hold answered it, or the judge's answer is armed and still to run. One routed to their
/// sheet reached them, and the close of its row, which they do, is written as a hold's answer.
fn reached_at(a: &Ask) -> Option<i64> {
    let closed = a.get("closed_reason");
    let joined = closed.starts_with("joined ") || closed.contains(": joined the row of ask ");
    let at_post = closed.starts_with("refused at post") || joined;
    let routed = closed.starts_with("routed at ");
    let pending = a.get("status") == "pending";
    let armed = pending && !a.get("assume_at").is_empty();
    let by = a.get("answered_by");
    if at_post || armed || !(routed || matches!(by, "" | "human")) {
        return None;
    }
    // "error" is a judge call that failed, which leaves the ask to the human; any other verdict on a
    // pending ask with no armed answer is one the judge may not give yet.
    let theirs = matches!(a.get("judge"), "human" | "error");
    if !(theirs || routed || by == "human" || pending) {
        return None;
    }
    // With the judge off a question is never judged: it reached the human when it was posted.
    let judged = a.get("judged_at");
    clock::iso_epoch(if judged.is_empty() {
        a.get("created")
    } else {
        judged
    })
}

/// Who posted the ask; one with no name and no session came from code that left its name out. No colon: the watch's `fault:` reads up to the first one.
fn asker(a: &Ask) -> String {
    match a.get("agent") {
        "" if a.get("session").is_empty() && a.get("claude_session").is_empty() => {
            format!("unnamed code on {}", a.get("project"))
        }
        "" => format!("sessions on {}", a.get("project")),
        by => by.replace(':', "-"),
    }
}

/// The asker of each ask that reached the human in the day before `now`, after `since`, and of every
/// ask by id.
fn askers(
    root: &Path,
    now: i64,
    since: i64,
) -> Result<(Vec<String>, HashMap<String, String>), String> {
    let from = since.max(now - DAY_SECS);
    let files = asks::files(root, Scope::All);
    if files.is_empty() {
        return Err(format!("no ask file under {}", root.display()));
    }
    let (mut day, mut by_id) = (Vec::new(), HashMap::new());
    for f in files {
        // A file gone since the listing is an ask archived meanwhile.
        let Some(a) = Ask::read(&f) else { continue };
        let who = asker(&a);
        if reached_at(&a).is_some_and(|t| t > from && t <= now) {
            day.push(who.clone());
        }
        by_id.insert(a.id_or(&f).to_string(), who);
    }
    Ok((day, by_id))
}

/// What waits on the human: the hub's headline count, and who each listed need is from.
fn waiting(
    hub: &str,
    by_id: &HashMap<String, String>,
) -> Result<(usize, Vec<String>), &'static str> {
    let v = json::parse(hub).ok_or("hub needs --json printed no JSON")?;
    if !v.at("errors").items().is_empty() {
        return Err("hub needs --json could not read every source (its .errors)");
    }
    let n = (v.at("figures").at("needs_headline").as_f64())
        .filter(|n| *n >= 0.0 && n.fract() == 0.0)
        .ok_or("hub needs --json has no whole needs_headline")?;
    let from = (v.at("needs").items().iter())
        .map(|r| {
            let id = r.at("id").text();
            by_id.get(&id).cloned().unwrap_or_else(|| {
                format!("{} {} rows", r.at("kind").text(), r.at("need").text()).replace(':', "-")
            })
        })
        .collect();
    Ok((n as usize, from))
}

/// The name that occurs most, the first by name on a tie, and how often.
fn biggest(from: &[String]) -> (&str, usize) {
    let mut by: BTreeMap<&str, usize> = BTreeMap::new();
    for who in from {
        *by.entry(who).or_default() += 1;
    }
    by.into_iter()
        .rev()
        .max_by_key(|&(_, n)| n)
        .unwrap_or(("unknown asker", 0))
}

/// The line and the exit code for both counts. The day's count names the asker when it is over, since
/// that is the inflow; else the open list does.
fn verdict(day: &[String], open: usize, open_from: &[String], max: Bounds) -> (String, i32) {
    let counts = format!(
        "{} asks reached the human in 24 h (bound {}), {open} things wait on them (bound {})",
        day.len(),
        max.day,
        max.open
    );
    let (from, what) = if day.len() > max.day {
        (day, "of the day's asks")
    } else if open > max.open {
        (open_from, "of what waits")
    } else {
        return (counts, 0);
    };
    let (who, n) = biggest(from);
    (format!("RED {who}: {n} {what}; {counts}"), 1)
}

fn hub_needs() -> Result<String, String> {
    let out = fleet_base::output(
        Command::new("hub")
            .args(["needs", "--json"])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    )
    .map_err(|e| format!("hub needs --json did not run: {e}"))?;
    if !out.status.success() {
        return Err(format!("hub needs --json failed: {}", out.status));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn check(max: Bounds) -> Result<(String, i32), String> {
    let (day, by_id) = askers(&asks::root(), clock::now(), fix_since())?;
    let (open, from) = waiting(&hub_needs()?, &by_id)?;
    Ok(verdict(&day, open, &from, max))
}

/// The check: `args` after its name, the exit code.
pub fn cli(args: &[String]) -> i32 {
    let Some(max) = bounds(args) else {
        eprintln!("{USAGE}");
        return 2;
    };
    let (line, code) = check(max).unwrap_or_else(|why| (format!("unreadable: {why}"), 2));
    println!("{line}");
    code
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;

    const MAX: Bounds = Bounds { day: 10, open: 20 };
    const AT: &str = "2027-01-02T01:00:00-0800";

    fn words(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    fn now() -> i64 {
        clock::iso_epoch(AT).unwrap() + 60
    }

    fn write(d: &Scratch, id: &str, fields: &str) {
        let dir = d.0.join("demo");
        std::fs::create_dir_all(&dir).unwrap();
        let text = format!("id: {id}\nproject: demo\n{fields}\n");
        std::fs::write(dir.join(format!("{id}.md")), text).unwrap();
    }

    /// `n` asks by `agent` that wait on the human.
    fn flood(d: &Scratch, agent: &str, n: usize) {
        for i in 0..n {
            let f = format!("agent: {agent}\nstatus: pending\njudge: human\njudged_at: {AT}");
            write(d, &format!("{agent}{i}"), &f);
        }
    }

    /// `hub needs --json` with one need for each id.
    fn hub(ids: &[String]) -> String {
        let rows: Vec<String> = (ids.iter())
            .map(|i| format!(r#"{{"id":"{i}","kind":"ask","need":"ask"}}"#))
            .collect();
        format!(
            r#"{{"needs":[{}],"figures":{{"needs_headline":{}}},"errors":[]}}"#,
            rows.join(","),
            ids.len()
        )
    }

    /// The whole check over the files in `d` and that many open asks of `agent`.
    fn run(d: &Scratch, now: i64, agent: &str, open: usize) -> (String, i32) {
        let (day, by_id) = askers(&d.0, now, 0).unwrap();
        let ids: Vec<String> = (0..open).map(|i| format!("{agent}{i}")).collect();
        let (n, from) = waiting(&hub(&ids), &by_id).unwrap();
        verdict(&day, n, &from, MAX)
    }

    #[test]
    fn eleven_asks_in_a_day_trip_and_ten_do_not() {
        let d = Scratch::new("human-backlog-day");
        flood(&d, "dispatch-merge", 7);
        flood(&d, "triage", 3);
        let (line, code) = run(&d, now(), "triage", 3);
        assert_eq!(code, 0, "{line}");
        flood(&d, "triage", 4);
        let (line, code) = run(&d, now(), "triage", 4);
        assert_eq!(code, 1);
        assert_eq!(line, "RED dispatch-merge: 7 of the day's asks; 11 asks reached the human in 24 h (bound 10), 4 things wait on them (bound 20)");
        // A day on, none of them reached the human in the last 24 hours.
        assert_eq!(run(&d, now() + DAY_SECS, "triage", 4).1, 0);
    }

    #[test]
    fn twenty_one_open_trip_and_twenty_do_not() {
        let d = Scratch::new("human-backlog-open");
        flood(&d, "triage", 21);
        let later = now() + 2 * DAY_SECS;
        let (line, code) = run(&d, later, "triage", 20);
        assert_eq!(code, 0, "{line}");
        let (line, code) = run(&d, later, "triage", 21);
        assert_eq!(code, 1);
        assert!(
            line.starts_with("RED triage: 21 of what waits; 0 asks"),
            "{line}"
        );
    }

    #[test]
    fn what_came_before_the_fix_watermark_is_not_counted_again() {
        let d = Scratch::new("human-backlog-since");
        flood(&d, "dispatch-merge", 11);
        let at = clock::iso_epoch(AT).unwrap();
        assert_eq!(askers(&d.0, now(), at - 1).unwrap().0.len(), 11);
        assert!(askers(&d.0, now(), at).unwrap().0.is_empty());
    }

    #[test]
    fn only_an_ask_the_human_had_to_see_reached_them() {
        let reached = |f: &str| reached_at(&Ask::parse(&format!("{f}\njudged_at: {AT}"))).is_some();
        assert!(reached("status: pending\njudge: human"));
        assert!(reached("status: pending\njudge: error"));
        assert!(reached(
            "status: answered\njudge: human\nanswered_by: human"
        ));
        assert!(reached(
            "status: answered\njudge: take-recommend\nanswered_by: human"
        ));
        assert!(reached(
            "status: cancelled\njudge: human\nclosed_reason: superseded"
        ));
        assert!(reached("status: pending\njudge: take-recommend"));
        assert!(!reached(
            "status: pending\njudge: take-recommend\nassume_at: 2027-01-02T09:00:00-0800"
        ));
        assert!(!reached(
            "status: answered\njudge: take-recommend\nanswered_by: judge"
        ));
        assert!(!reached(
            "status: cancelled\njudge: take-recommend\nclosed_reason: superseded"
        ));
        assert!(!reached(
            "status: cancelled\njudge: human\nclosed_reason: refused at post: an action"
        ));
        assert!(!reached(
            "status: cancelled\njudge: human\nclosed_reason: joined A1: the same question"
        ));
        // An action on the human's sheet, its row open and then done.
        let routed = "judge: human\nclosed_reason: routed at post: an action, not a decision";
        assert!(reached(&format!("status: cancelled\n{routed}")));
        assert!(reached(&format!(
            "status: answered\nanswered_by: hold\n{routed}"
        )));
        assert!(!reached(&format!(
            "status: cancelled\n{routed}, already on the demo sheet: joined the row of ask A1"
        )));
        assert!(!reached(
            "status: answered\njudge: human\nanswered_by: hold"
        ));
        // Never judged, as with the judge off: counted from its posting, and not once refused there.
        let unjudged = |f: &str| reached_at(&Ask::parse(&format!("{f}\ncreated: {AT}")));
        assert_eq!(unjudged("status: pending"), clock::iso_epoch(AT));
        assert!(unjudged("status: cancelled\nclosed_reason: refused at post: x").is_none());
    }

    #[test]
    fn the_asker_is_the_posting_code_else_the_sessions_else_unnamed_code() {
        let of = |f: &str| asker(&Ask::parse(f));
        assert_eq!(of("agent: triage\nproject: demo"), "triage");
        assert_eq!(
            of("agent: \nproject: demo\nsession: s1"),
            "sessions on demo"
        );
        assert_eq!(of("agent: \nproject: demo"), "unnamed code on demo");
        assert_eq!(of("agent: a:b\nproject: demo"), "a-b");
    }

    #[test]
    fn a_need_that_is_no_ask_is_named_by_its_row_and_a_tie_by_name() {
        let needs = r#"{"needs":[{"id":"s1","kind":"session","need":"turn"}],"figures":{"needs_headline":1},"errors":[]}"#;
        let (_, from) = waiting(needs, &HashMap::new()).unwrap();
        assert_eq!(from, ["session turn rows"]);
        assert_eq!(biggest(&words("b a b a c")), ("a", 2));
    }

    #[test]
    fn a_count_that_cannot_be_read_is_never_all_clear() {
        let none = HashMap::new();
        for bad in [
            "",
            r#"{"needs":[],"figures":{},"errors":[]}"#,
            r#"{"needs":[],"figures":{"needs_headline":1.5},"errors":[]}"#,
            r#"{"needs":[],"figures":{"needs_headline":0},"errors":["agent-ask: unreadable"]}"#,
        ] {
            assert!(waiting(bad, &none).is_err(), "{bad}");
        }
        let d = Scratch::new("human-backlog-empty");
        assert!(askers(&d.0, now(), 0).is_err());
    }

    #[test]
    fn both_bounds_are_required() {
        let b = bounds(&words("--max-open 20 --max-day 10")).unwrap();
        assert_eq!((b.day, b.open), (10, 20));
        for bad in [
            "",
            "--max-day 10",
            "--max-day 10 --max-open",
            "--max-day x --max-open 20",
            "--max-day 10 --open 20",
        ] {
            assert!(bounds(&words(bad)).is_none(), "{bad}");
        }
    }
}
