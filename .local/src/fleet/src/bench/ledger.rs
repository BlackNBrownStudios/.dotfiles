//! The pending-asks pages of `fleet-bench asks` and the ledger's two counts, read from the
//! `hub needs --json` document (hub Home's order, which nothing here re-ranks). A text in it is
//! `{role, text, full}`, as `hub_core::display::Shown` serializes: hub-core's
//! `home::bench_tests` feeds a real one through `page`, so a change to either side fails there.
//! A field of another type fails the call, rather than print a blank or a guess.

use super::R;
use fleet_base::json::{self, Value};

/// One pending ask, as `hub_core::home::needs` ranked and scored it.
struct Ask {
    id: String,
    project: String,
    question: String,
    /// The option the asker recommends, "" for none.
    recommend: String,
    /// The tmux target of its live session, "" for none.
    target: String,
    /// It holds up a live session.
    live: bool,
    /// What it holds, in words, "" for nothing.
    holds: String,
    age_min: f64,
}

/// The whole words of a text the hub wrote: `full` when `text` is a cut of it.
fn words(v: &Value, k: &str) -> R<String> {
    let t = v.at(k);
    (t.at("full").as_str())
        .or_else(|| t.at("text").as_str())
        .map(String::from)
        .ok_or_else(|| format!("{k} {} is not a hub text", t.to_json()))
}

fn ask(n: &Value) -> R<Ask> {
    let score = n.at("score");
    Ok(Ask {
        id: n.at("id").text(),
        project: n.at("project").text(),
        question: words(n, "text")?,
        recommend: match n.at("recommend") {
            Value::Null => String::new(),
            _ => words(n, "recommend")?,
        },
        target: n.at("target").as_str().unwrap_or("").to_string(),
        live: score.at("session").truthy(),
        holds: words(score, "holds")?,
        age_min: (score.at("age_min").as_f64())
            .ok_or_else(|| format!("age_min {} is not a number", score.at("age_min").to_json()))?,
    })
}

/// The asks of the hub's document; an Err when it could not read agent-ask, rather than no asks.
fn asks(doc: &Value) -> R<Vec<Ask>> {
    let (Value::Arr(needs), Value::Arr(errors)) = (doc.at("needs"), doc.at("errors")) else {
        return Err("the hub's document has no needs and errors lists".into());
    };
    for e in errors {
        let e = words(&Value::obj(vec![("error", e.clone())]), "error")?;
        if e.contains("agent-ask") {
            return Err(e);
        }
    }
    needs
        .iter()
        .filter(|n| n.at("kind").as_str() == Some("ask"))
        .map(ask)
        .collect()
}

/// An ask's wait as `agent_core::fmt::age` shows one (minutes, hours under two days, else days).
fn wait(a: &Ask) -> String {
    agent_core::fmt::age((a.age_min * 60.0) as i64)
}

/// A field shown as `-` when it is "".
fn or_dash(s: &str) -> &str {
    if s.is_empty() {
        "-"
    } else {
        s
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

/// One section of the page: its table, or "None."; `who` heads and reads the second column.
fn section(out: &mut String, asks: &[&Ask], head: &str, who: fn(&Ask) -> &str) {
    if asks.is_empty() {
        *out += "None.\n";
        return;
    }
    *out += &format!(
        "| Ask | {head} | Age | Holds | Recommend | Question |\n|---|---|---|---|---|---|\n"
    );
    for a in asks {
        *out += &format!(
            "| {} | {} | {} | {} | {} | {} |\n",
            a.id,
            who(a),
            wait(a),
            or_dash(&a.holds),
            or_dash(&a.recommend),
            cell(&a.question)
        );
    }
}

/// The digest page: the asks blocking a live session, then the rest; `last` is when the
/// sessions were sampled.
pub fn page(doc: &Value, last: &str) -> R<String> {
    let asks = asks(doc)?;
    let (live, rest): (Vec<&Ask>, Vec<&Ask>) = asks.iter().partition(|a| a.live);
    let mut out = format!(
        "# Pending asks\n\n{} pending. Sessions as sampled {last}. In hub Home's order: what each holds (its session, plan phases left, queued items after it) times how long it waited; fields: the fleet-bench skill.\n\n## Blocking a live session\n\n",
        asks.len()
    );
    section(&mut out, &live, "Session", |a| &a.target);
    out += "\n## No live session behind them\n\nHeadless asks and asks whose session has ended. Answer, or drop with `agent-ask drop <id>` when it no longer applies.\n\n";
    section(&mut out, &rest, "Project", |a| &a.project);
    Ok(out)
}

/// The "topic" of a question that opens `topic: ` (3 to 60 codepoints, none of `:?.!`).
fn topic(q: &str) -> Option<&str> {
    let end = q.find([':', '?', '.', '!']).unwrap_or(q.len());
    let n = q[..end].chars().count();
    (q[end..].starts_with(": ") && (3..=60).contains(&n)).then(|| &q[..end])
}

/// An ask named without its question: its topic, else its project, and its id.
fn name(a: &Ask) -> String {
    match topic(&a.question) {
        Some(t) => format!("{t}, ask {}", a.id),
        None => format!("a {} question, ask {}", a.project, a.id),
    }
}

/// The question's first sentence, its whitespace runs one space; all of it when none ends.
fn first_sentence(question: &str) -> String {
    let mut q = String::new();
    for c in question.chars() {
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
    match q.char_indices().find(|&(i, c)| ends(i, c)) {
        Some((i, _)) => q[..=i].to_string(),
        None => q,
    }
}

fn meta(a: &Ask) -> String {
    match a.recommend.as_str() {
        "" => format!(" ({})", wait(a)),
        r => format!(" ({}, recommend {r})", wait(a)),
    }
}

/// The briefing's one plain line: the count, the first `top` questions with their age and
/// recommendation as many as fit in `max` codepoints (the first always, by name when its
/// question is too long), and where to see them all. "" when nothing waits.
pub fn line(doc: &Value, top: usize, max: f64) -> R<String> {
    let asks = asks(doc)?;
    let live = asks.iter().filter(|a| a.live).count();
    let count = match asks.len() {
        0 => return Ok(String::new()),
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
    for a in asks.iter().take(top) {
        let m = meta(a);
        let (full, short) = (first_sentence(&a.question) + &m, name(a) + &m);
        let with = |x: &String| [&l[..], std::slice::from_ref(x)].concat();
        if fits(&with(&full)) {
            l.push(full);
        } else if l.is_empty() || fits(&with(&short)) {
            l.push(short);
        }
    }
    Ok(format!("{head}{}{tail}\n", l.join("; ")))
}

/// The ledger's counts: every pending ask, and those older than `stale_days`.
pub fn counts(doc: &Value, stale_days: f64) -> R<String> {
    let asks = asks(doc)?;
    let limit = stale_days * 24.0 * 60.0;
    let stale = asks.iter().filter(|a| a.age_min > limit).count();
    Ok(format!("asks_pending={}\nasks_stale={stale}\n", asks.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    #[test]
    fn the_first_sentence_ends_at_a_stop_before_a_space_or_the_end() {
        let q = first_sentence;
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

    const DOC: &str = r#"{"errors":[{"role":"note","text":"Prometheus: reading"}],"needs":[
      {"kind":"ask","id":"a1","project":"p","text":{"role":"note","text":"Ship...","full":"Ship | it? More."},
       "recommend":{"role":"note","text":"yes"},"target":"s:1","score":{"session":true,"holds":{"role":"note","text":""},"age_min":210}},
      {"kind":"session","id":"s:2","project":"p","text":{"role":"note","text":"dialog"},"score":{"session":true,"holds":{"role":"note","text":""},"age_min":1}},
      {"kind":"ask","id":"a2","project":"q","text":{"role":"note","text":"Old one."},
       "target":null,"score":{"session":false,"holds":{"role":"note","text":"2 items"},"age_min":24000}}]}"#;

    #[test]
    fn page_line_and_counts_read_the_hubs_document() {
        let doc = v(DOC);
        let p = page(&doc, "Tue 13:41").unwrap();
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
            line(&doc, 2, 200.0).unwrap(),
            "2 questions wait on you, 1 holding up a session. Top: Ship | it? (3h, recommend yes); Old one. (16d). List: fleet-bench asks.\n"
        );
        assert_eq!(
            line(&doc, 1, 10.0).unwrap(),
            "2 questions wait on you, 1 holding up a session. Top: a p question, ask a1 (3h, recommend yes). List: fleet-bench asks.\n"
        );
        assert_eq!(
            counts(&doc, 14.0).unwrap(),
            "asks_pending=2\nasks_stale=1\n"
        );
        let none = v(r#"{"needs":[],"errors":[]}"#);
        assert_eq!(page(&none, "never").unwrap().matches("None.").count(), 2);
        assert_eq!(line(&none, 1, 160.0).unwrap(), "");
    }

    #[test]
    fn a_question_too_long_for_the_line_is_named_by_its_topic_and_never_cut() {
        let doc = |q: &str| {
            v(&format!(
                r#"{{"errors":[],"needs":[{{"kind":"ask","id":"a","project":"game","text":{{"role":"note","text":"{q}"}},"score":{{"session":false,"holds":{{"role":"note","text":""}},"age_min":120}}}}]}}"#
            ))
        };
        let long = "should the nightly retry every red shard on the spare runner pool before it pages anyone";
        assert_eq!(
            line(&doc(&format!("Nightly retries: {long}")), 1, 160.0).unwrap(),
            "1 question waits on you, none holding up a session. Top: Nightly retries, ask a (2h). List: fleet-bench asks.\n"
        );
        assert_eq!(
            line(&doc("Should the nightly retry every red shard on the spare runner pool before it pages anyone"), 1, 100.0).unwrap(),
            "1 question waits on you, none holding up a session. Top: a game question, ask a (2h). List: fleet-bench asks.\n"
        );
    }

    #[test]
    fn a_document_it_cannot_read_is_an_error_and_never_a_blank_or_no_asks() {
        let bad = |from: &str, to: &str| {
            assert!(DOC.contains(from), "{from}");
            page(&v(&DOC.replace(from, to)), "never").unwrap_err()
        };
        // a text as a plain string, the shape before #5974
        let e = bad(r#"{"role":"note","text":"Old one."}"#, r#""Old one.""#);
        assert!(e.contains("is not a hub text"), "{e}");
        let e = bad(r#"{"role":"note","text":"yes"}"#, r#""yes""#);
        assert!(e.contains("recommend"), "{e}");
        assert!(bad(r#""age_min":210"#, r#""age_min":null"#).contains("not a number"));
        assert!(bad("Prometheus: reading", "agent-ask could not be read").contains("agent-ask"));
        assert!(page(&v("[]"), "never").is_err());
    }
}
