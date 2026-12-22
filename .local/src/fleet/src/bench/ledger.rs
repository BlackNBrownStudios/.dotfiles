//! The pending-asks pages ledger.sh ran as jq over ask_rows' array (hub Home's order): the digest
//! page (asks_md), the one plain line (asks_line) and the ledger's two counts (ledger_asks).
//! ledger.sh keeps the read. A field jq could not have read the same way (an age that is not a
//! number, a question that is not text) fails the call, as it failed the jq.

use super::R;
use fleet_base::json::{self, Value};
use std::cmp::Ordering;

fn rows(v: &Value) -> R<&[Value]> {
    match v {
        Value::Arr(a) => Ok(a),
        other => Err(format!("the asks are not a list: {}", other.to_json())),
    }
}

/// An ask's wait as `agent_core::fmt::age` shows one (minutes, hours under two days, else days).
fn wait(row: &Value) -> R<String> {
    let h = row
        .at("age_h")
        .as_f64()
        .ok_or_else(|| format!("age_h {} is not a number", row.at("age_h").to_json()))?;
    Ok(agent_core::fmt::age((h * 3600.0) as i64))
}

fn question(row: &Value) -> R<&str> {
    row.at("question")
        .as_str()
        .ok_or_else(|| format!("question {} is not text", row.at("question").to_json()))
}

/// A field shown as `-` when it is "".
fn or_dash(row: &Value, k: &str) -> String {
    match row.at(k) {
        Value::Str(s) if s.is_empty() => "-".into(),
        v => v.text(),
    }
}

/// A question as a table cell: its pipes escaped, past 140 codepoints cut with "...".
fn cell(q: &str) -> String {
    let q = q.replace('|', "\\|");
    let h = json::head(&q, 140);
    if h.len() < q.len() {
        format!("{h}...")
    } else {
        q
    }
}

/// One section of the page: its table, or "None.".
fn section(out: &mut String, rows: &[&Value], who: (&str, &str)) -> R<()> {
    if rows.is_empty() {
        *out += "None.\n";
        return Ok(());
    }
    *out += &format!(
        "| Ask | {} | Age | Holds | Recommend | Question |\n|---|---|---|---|---|---|\n",
        who.0
    );
    for r in rows {
        *out += &format!(
            "| {} | {} | {} | {} | {} | {} |\n",
            r.at("id").text(),
            r.at(who.1).text(),
            wait(r)?,
            or_dash(r, "holds"),
            or_dash(r, "recommend"),
            cell(question(r)?)
        );
    }
    Ok(())
}

/// asks_md's digest page: the asks blocking a live session, then the rest; `last` is when the
/// sessions were sampled.
pub fn page(v: &Value, last: &str) -> R<String> {
    let rows = rows(v)?;
    let (live, rest): (Vec<&Value>, Vec<&Value>) = rows.iter().partition(|r| r.at("live").truthy());
    let mut out = format!(
        "# Pending asks\n\n{} pending. Sessions as sampled {last}. In hub Home's order: what each holds (its session, plan phases left, queued items after it) times how long it waited; fields: the fleet-bench skill.\n\n## Blocking a live session\n\n",
        rows.len()
    );
    section(&mut out, &live, ("Session", "target"))?;
    out += "\n## No live session behind them\n\nHeadless asks and asks whose session has ended. Answer, or drop with `agent-ask drop <id>` when it no longer applies.\n\n";
    section(&mut out, &rest, ("Project", "project"))?;
    Ok(out)
}

/// The "topic" of a question that opens `topic: ` (3 to 60 codepoints, none of `:?.!`).
fn topic(q: &str) -> Option<&str> {
    let end = q.find([':', '?', '.', '!']).unwrap_or(q.len());
    let n = q[..end].chars().count();
    (q[end..].starts_with(": ") && (3..=60).contains(&n)).then(|| &q[..end])
}

/// An ask named without its question: its topic, else its project, and its id.
fn name(row: &Value) -> R<String> {
    let t = match topic(question(row)?) {
        Some(t) => t.to_string(),
        None => format!("a {} question", row.at("project").text()),
    };
    Ok(format!("{t}, ask {}", row.at("id").text()))
}

/// The question's first sentence, its whitespace runs one space; all of it when none ends.
fn first_sentence(row: &Value) -> R<String> {
    let mut q = String::new();
    for c in question(row)?.chars() {
        // every space in q is a whitespace run's, so a run already open ends in one
        if !c.is_whitespace() {
            q.push(c);
        } else if !q.ends_with(' ') {
            q.push(' ');
        }
    }
    let ends = |i: usize, c: char| {
        "?.!".contains(c) && matches!(q[i + 1..].chars().next(), None | Some(' '))
    };
    Ok(match q.char_indices().find(|&(i, c)| ends(i, c)) {
        Some((i, _)) => q[..=i].to_string(),
        None => q,
    })
}

fn meta(row: &Value) -> R<String> {
    let rec = row.at("recommend");
    let rec = if *rec != Value::Str(String::new()) {
        format!(", recommend {}", rec.text())
    } else {
        String::new()
    };
    Ok(format!(" ({}{rec})", wait(row)?))
}

/// asks_line's one plain line: the count, the first `top` questions with their age and
/// recommendation as many as fit in `max` codepoints (the first always, by name when its
/// question is too long), and where to see them all.
pub fn line(v: &Value, top: usize, max: f64) -> R<String> {
    let rows = rows(v)?;
    let live = rows.iter().filter(|r| r.at("live").truthy()).count();
    let count = match rows.len() {
        1 => "1 question waits on you".to_string(),
        n => format!("{n} questions wait on you"),
    };
    let held = match live {
        0 => ", none holding up a session".to_string(),
        l => format!(", {l} holding up a session"),
    };
    let head = format!("{count}{held}. Top: ");
    let tail = ". List: fleet-bench asks.";
    let fits = |l: &[String]| {
        let n = head.chars().count() + l.join("; ").chars().count() + tail.chars().count();
        n as f64 <= max
    };
    let mut l: Vec<String> = Vec::new();
    for r in rows.iter().take(top) {
        let m = meta(r)?;
        let (full, short) = (first_sentence(r)? + &m, name(r)? + &m);
        let with = |x: &String| [&l[..], std::slice::from_ref(x)].concat();
        if fits(&with(&full)) {
            l.push(full);
        } else if l.is_empty() || fits(&with(&short)) {
            l.push(short);
        }
    }
    Ok(format!("{head}{}{tail}\n", l.join("; ")))
}

/// ledger_asks' counts: every pending ask, and those older than `stale_days`.
pub fn counts(v: &Value, stale_days: f64) -> R<String> {
    let rows = rows(v)?;
    let limit = Value::Num(stale_days * 24.0);
    let stale = rows
        .iter()
        .filter(|r| json::cmp(r.at("age_h"), &limit) == Ordering::Greater)
        .count();
    Ok(format!("asks_pending={}\nasks_stale={stale}\n", rows.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    #[test]
    fn the_first_sentence_ends_at_a_stop_before_a_space_or_the_end() {
        let q =
            |s: &str| first_sentence(&v(&format!(r#"{{"question":{}}}"#, json::quote(s)))).unwrap();
        assert_eq!(q("Merge it?  Context\nhere."), "Merge it?");
        assert_eq!(q("v1.2 ships. Then"), "v1.2 ships.");
        assert_eq!(q("no stop"), "no stop");
        assert_eq!(q("  lead\tand trail  "), " lead and trail ");
    }

    #[test]
    fn a_topic_is_3_to_60_codepoints_before_colon_space() {
        assert_eq!(topic("Deploy: now?"), Some("Deploy"));
        assert_eq!(topic("ab: x"), None);
        assert_eq!(topic("why? x: y"), None);
        assert_eq!(topic("a:b"), None);
        assert_eq!(topic(&format!("{}: x", "y".repeat(61))), None);
    }

    #[test]
    fn page_line_and_counts_read_the_rows() {
        let rows = v(r#"[
          {"id":"a1","project":"p","question":"Ship | it? More.","recommend":"yes","target":"s:1","live":true,"holds":"","age_h":3.5},
          {"id":"a2","project":"q","question":"Old one.","recommend":"","target":null,"live":false,"holds":"2 items","age_h":400}]"#);
        let p = page(&rows, "Tue 13:41").unwrap();
        assert!(
            p.contains("| a1 | s:1 | 3h | - | yes | Ship \\| it? More. |\n"),
            "{p}"
        );
        assert!(
            p.contains("| a2 | q | 16d | 2 items | - | Old one. |\n"),
            "{p}"
        );
        assert!(
            p.contains("2 pending. Sessions as sampled Tue 13:41."),
            "{p}"
        );
        assert_eq!(
            line(&rows, 2, 200.0).unwrap(),
            "2 questions wait on you, 1 holding up a session. Top: Ship | it? (3h, recommend yes); Old one. (16d). List: fleet-bench asks.\n"
        );
        assert_eq!(
            line(&rows, 1, 10.0).unwrap(),
            "2 questions wait on you, 1 holding up a session. Top: a p question, ask a1 (3h, recommend yes). List: fleet-bench asks.\n"
        );
        assert_eq!(
            counts(&rows, 14.0).unwrap(),
            "asks_pending=2\nasks_stale=1\n"
        );
        assert_eq!(page(&v("[]"), "never").unwrap().matches("None.").count(), 2);
        assert!(line(&v(r#"[{"question":"q","age_h":null}]"#), 1, 9.0).is_err());
    }

    #[test]
    fn a_wait_reads_as_fmt_age() {
        let w = |h: &str| wait(&v(&format!(r#"{{"age_h":{h}}}"#))).unwrap();
        assert_eq!(
            (w("0.5"), w("47.9"), w("48")),
            ("30m".into(), "47h".into(), "2d".into())
        );
    }
}
