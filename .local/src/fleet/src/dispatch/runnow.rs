//! The queue reads of fleet-dispatch that ASK_JQ (lib/human-ask.sh's `fresh_ask`, plus `runs_now`) and
//! the chain test decided in jq (plan P130): the order a pass starts items in, the sessions a run-now
//! item may park, and the high items queued too long.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table); each reads the queue
//! items as JSON on stdin, as `jq -s` did, and refuses a stdin that does not parse, as jq failed:
//! pass-order --now N --fresh-h H            the items in the order a pass tries them, one JSON line each (queue.sh pass_order)
//! preempt-victims --now N --fresh-h H --me HOST --units U   `<slug> <server> <session> <sessions>` of each runner session a run-now item of U units may park (queue.sh)
//! starved-items --now N --fresh-h H --cut EPOCH             `<slug> (<priority>[, red][, ask], queued <time>)` of each urgent, high or run-now item queued (`t`) before EPOCH (`starved`, starved.rs)

use super::op::{lines, Ops};
use crate::call::{need, whole, Call};
use crate::clock;
use crate::json::{self, Value};
use crate::queue::order::{chain_high, human_ask, str_or_empty};

/// The queue items on stdin, as `jq -s` reads them.
pub(crate) fn slurp(text: &str) -> Result<Vec<Value>, String> {
    json::slurp(text, "stdin")
}

/// ASK_JQ's `fresh_ask($now; $h)`: a human ask whose `asked` day ends inside the last `h` hours.
pub(crate) fn fresh_ask(it: &Value, now: i64, h: f64) -> Result<bool, String> {
    let day = match it.or("asked", &Value::Null) {
        Value::Str(s) => clock::from_utc_iso(&format!("{s}T00:00:00Z")).ok(),
        _ => None,
    };
    let Some(t) = day else { return Ok(false) };
    if !(h > 0.0 && (t + 86400) as f64 > now as f64 - h * 3600.0) {
        return Ok(false);
    }
    human_ask(it)
}

/// ASK_JQ's `runs_now`: what preempts and reserves run units: urgent, or a fresh ask.
pub(crate) fn runs_now(it: &Value, now: i64, h: f64) -> Result<bool, String> {
    Ok(it.at("priority").as_str() == Some("urgent") || fresh_ask(it, now, h)?)
}

/// `(" " + (.tags // "") + " ") | contains(" <t> ")`: a tags string that is no string is jq's error.
fn has(it: &Value, t: &str) -> Result<bool, String> {
    Ok(format!(" {} ", str_or_empty(it, "tags")?).contains(&format!(" {t} ")))
}

/// `.pos` as a count the human placed the item at: a whole number, as a number or its digits.
fn placed(it: &Value) -> Result<Option<f64>, String> {
    let text = match it.or("pos", &Value::Null) {
        Value::Null => return Ok(None),
        Value::Str(s) => s.clone(),
        v => v.to_json(),
    };
    let digits = text.strip_suffix('\n').unwrap_or(&text);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Ok(None);
    }
    // jq's test sees `$` before a final newline, and tonumber of that text fails
    if digits.len() != text.len() {
        return Err(format!("{text:?} cannot be parsed as a number"));
    }
    Ok(text.parse().ok())
}

/// `(.tags // "") | tostring | test("(^|\\s)cause:\\S")`: a red the item owns the cause of.
fn owns_red(it: &Value) -> bool {
    let tags = match it.or("tags", &Value::Null) {
        Value::Null => String::new(),
        v => v.text(),
    };
    tags.match_indices("cause:").any(|(i, m)| {
        let before = tags[..i].chars().next_back();
        let after = tags[i + m.len()..].chars().next();
        before.is_none_or(char::is_whitespace) && after.is_some_and(|c| !c.is_whitespace())
    })
}

fn keep(
    items: Vec<&Value>,
    f: impl Fn(&Value) -> Result<bool, String>,
) -> Result<(Vec<&Value>, Vec<&Value>), String> {
    let (mut yes, mut no) = (Vec::new(), Vec::new());
    for it in items {
        if f(it)? {
            yes.push(it);
        } else {
            no.push(it);
        }
    }
    Ok((yes, no))
}

/// queue.sh `pass_order`: every red (a tripped watch's first), then the items a person placed (by
/// `pos`), the human's run-now items, items that own a red's cause, ready chain successors, short
/// items, and the rest, each group in queue order.
pub fn pass_order(items: &[Value], now: i64, h: f64) -> Result<Vec<String>, String> {
    let all: Vec<&Value> = items.iter().collect();
    let (reds, unred) = keep(all, |it| has(it, "red"))?;
    let mut watched = Vec::new();
    for it in reds {
        watched.push((!has(it, "watch")?, it));
    }
    watched.sort_by_key(|(unwatched, _)| *unwatched);
    let mut pos = Vec::new();
    let mut rest = Vec::new();
    for it in unred {
        match placed(it)? {
            Some(n) => pos.push((n, it)),
            None => rest.push(it),
        }
    }
    pos.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (human, rest) = keep(rest, |it| runs_now(it, now, h))?;
    let (owners, rest) = keep(rest, |it| Ok(owns_red(it)))?;
    let (chain, rest) = keep(rest, chain_high)?;
    let (short, rest) = keep(rest, |it| Ok(it.at("short") == &Value::Bool(true)))?;
    Ok(watched
        .into_iter()
        .map(|(_, it)| it)
        .chain(pos.into_iter().map(|(_, it)| it))
        .chain(human)
        .chain(owners)
        .chain(chain)
        .chain(short)
        .chain(rest)
        .map(Value::to_json)
        .collect())
}

/// The units a weight takes in a preempt's sort key: heavy is 2, any other weight 1.
fn weight_key(it: &Value) -> f64 {
    if it.or("weight", &Value::Str("light".into())).as_str() == Some("heavy") {
        2.0
    } else {
        1.0
    }
}

/// queue.sh `preempt_victims`: the runner sessions of this host's claude items (state past
/// queued, started by dispatch, in a `<server>:<session>` form, not themselves run-now), biggest
/// weight at or over `units` first, then the lowest priority, then the newest start.
pub fn preempt_victims(
    items: &[Value],
    me: &str,
    units: f64,
    now: i64,
    h: f64,
) -> Result<Vec<String>, String> {
    let mut mine = Vec::new();
    for it in items {
        let (empty, claude) = (Value::Str(String::new()), Value::Str("claude".into()));
        let host = it.or("host", &empty);
        let agent = it.or("agent", &claude);
        let session = it.or("session", &empty).as_str();
        if it.at("state").as_str() != Some("queued")
            && it.at("by").as_str() == Some("dispatch")
            && (host.as_str() == Some("") || host.as_str() == Some(me))
            && agent.as_str() == Some("claude")
            && !runs_now(it, now, h)?
            && session.is_some_and(|s| s.contains(':'))
        {
            mine.push(it);
        }
    }
    let rank = |it: &Value| match it.or("priority", &Value::Str("high".into())).as_str() {
        Some("normal") => 2.0,
        Some("low") => 3.0,
        _ => 1.0,
    };
    let key = |it: &&Value| {
        json::Value::Arr(vec![
            Value::Bool(weight_key(it) >= units),
            Value::Num(rank(it)),
            it.or("started", &Value::Str(String::new())).clone(),
        ])
    };
    let mut sorted = json::sort_by(mine, key);
    sorted.reverse();
    Ok(sorted
        .into_iter()
        .map(|it| {
            let s = it.at("session").as_str().unwrap_or("");
            let (server, session) = s.split_once(':').unwrap_or((s, ""));
            let sessions = it.or("sessions", &Value::Str(String::new())).text();
            format!("{} {server} {session} {sessions}", it.at("slug").text())
        })
        .collect())
}

/// The former bash `starved_items`: the urgent, high and run-now items whose `t` is before `cut`, oldest
/// first, each as its slug, priority, the red or ask mark and its queued time.
pub fn starved_items(
    items: &[Value],
    cut: &Value,
    now: i64,
    h: f64,
) -> Result<Vec<String>, String> {
    let mut hits = Vec::new();
    for it in items {
        let prio = it.at("priority").as_str();
        let due = prio == Some("urgent") || prio == Some("high") || runs_now(it, now, h)?;
        let t = it.at("t");
        if due && t != &Value::Null && json::cmp(t, cut).is_lt() {
            hits.push(it);
        }
    }
    let mut out = Vec::new();
    for it in json::sort_by(hits, |it| it.at("t").clone()) {
        let red = if has(it, "red")? { ", red" } else { "" };
        let ask = if it.at("priority").as_str() != Some("urgent") && fresh_ask(it, now, h)? {
            ", ask"
        } else {
            ""
        };
        out.push(format!(
            "{} ({}{red}{ask}, queued {})",
            it.at("slug").text(),
            it.at("priority").text(),
            it.at("queued").text()
        ));
    }
    Ok(out)
}

fn fresh(c: &Call) -> Result<(i64, f64), String> {
    Ok((whole(c, "--now")?, whole(c, "--fresh-h")?))
}

pub(crate) const OPS: &Ops = &[
    ("pass-order", &["--now", "--fresh-h"], 0, |c| {
        let (now, h) = fresh(c)?;
        lines(pass_order(&slurp(&c.stdin_text()?)?, now, h)?)
    }),
    (
        "preempt-victims",
        &["--now", "--fresh-h", "--me", "--units"],
        0,
        |c| {
            let (now, h) = fresh(c)?;
            let units = whole(c, "--units")?;
            lines(preempt_victims(
                &slurp(&c.stdin_text()?)?,
                need(c, "--me")?,
                units,
                now,
                h,
            )?)
        },
    ),
    ("starved-items", &["--now", "--fresh-h", "--cut"], 0, |c| {
        let (now, h) = fresh(c)?;
        let cut = json::parse(need(c, "--cut")?).ok_or("starved-items: --cut is no JSON value")?;
        lines(starved_items(&slurp(&c.stdin_text()?)?, &cut, now, h)?)
    }),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;

    fn items(lines: &[&str]) -> Vec<Value> {
        lines.iter().map(|l| parse(l).unwrap()).collect()
    }

    const NOW: i64 = 1_800_000_000; // 2027-01-15T08:00:00Z

    fn slugs(out: Vec<String>) -> Vec<String> {
        out.iter()
            .map(|l| parse(l).unwrap().at("slug").text())
            .collect()
    }

    #[test]
    fn the_order_is_reds_placed_run_now_cause_owners_chain_short_then_the_rest() {
        let q = items(&[
            r#"{"slug":"rest"}"#,
            r#"{"slug":"short","short":true}"#,
            r#"{"slug":"chain","after":"x","priority":"high","plan":"p"}"#,
            r#"{"slug":"owner","tags":"cause:abc"}"#,
            r#"{"slug":"urgent","priority":"urgent"}"#,
            r#"{"slug":"placed2","pos":2}"#,
            r#"{"slug":"placed1","pos":"1"}"#,
            r#"{"slug":"red","tags":"red"}"#,
            r#"{"slug":"watch","tags":"red watch"}"#,
        ]);
        assert_eq!(
            slugs(pass_order(&q, NOW, 24.0).unwrap()),
            ["watch", "red", "placed1", "placed2", "urgent", "owner", "chain", "short", "rest"]
        );
    }

    #[test]
    fn a_pos_that_is_no_whole_number_is_not_a_place_and_a_tags_that_is_no_string_fails() {
        let q = items(&[
            r#"{"slug":"b","pos":"x"}"#,
            r#"{"slug":"a","pos":1.5}"#,
            r#"{"slug":"c","pos":null}"#,
        ]);
        // NEGATIVE CONTROL: none is placed, so the queue keeps its order
        assert_eq!(slugs(pass_order(&q, NOW, 24.0).unwrap()), ["b", "a", "c"]);
        let bad = items(&[r#"{"slug":"a","tags":["red"]}"#]);
        assert!(pass_order(&bad, NOW, 24.0).is_err());
    }

    #[test]
    fn a_red_with_a_pos_stays_a_red_and_only_a_whole_cause_tag_owns_one() {
        let q = items(&[
            r#"{"slug":"r1","tags":"red"}"#,
            r#"{"slug":"b2","pos":2}"#,
            r#"{"slug":"b1","pos":1}"#,
            r#"{"slug":"r2","tags":"red","pos":3}"#,
        ]);
        assert_eq!(
            slugs(pass_order(&q, NOW, 24.0).unwrap()),
            ["r1", "r2", "b1", "b2"]
        );
        // NEGATIVE CONTROL: a tag that only starts with "cause", or a bare "cause:", owns no red
        let q = items(&[
            r#"{"slug":"z","priority":"high"}"#,
            r#"{"slug":"o1","tags":"caused-by-x"}"#,
            r#"{"slug":"o2","tags":"needs:cluster cause:"}"#,
            r#"{"slug":"o3","tags":"needs:cluster cause:ff3d2046"}"#,
        ]);
        assert_eq!(
            slugs(pass_order(&q, NOW, 24.0).unwrap()),
            ["o3", "z", "o1", "o2"]
        );
        // with no red, place, run-now, cause, chain or short item the order is the queue's
        let q = items(&[
            r#"{"slug":"b"}"#,
            r#"{"slug":"a","tags":""}"#,
            r#"{"slug":"c","priority":"high","plan":"/p.md"}"#,
        ]);
        assert_eq!(slugs(pass_order(&q, NOW, 24.0).unwrap()), ["b", "a", "c"]);
        assert!(pass_order(&[], NOW, 24.0).unwrap().is_empty());
    }

    #[test]
    fn a_fresh_ask_is_a_human_ask_asked_inside_the_window() {
        let ask = |asked: &str, extra: &str| {
            parse(&format!(
                r##"{{"tags":"#requested","asked":"{asked}"{extra}}}"##
            ))
            .unwrap()
        };
        assert!(fresh_ask(&ask("2027-01-15", ""), NOW, 24.0).unwrap());
        // NEGATIVE CONTROL: a day past the window, an agent's ask, no window, no day
        assert!(!fresh_ask(&ask("2027-01-13", ""), NOW, 24.0).unwrap());
        assert!(!fresh_ask(&ask("2027-01-15", r#","asker":"agent""#), NOW, 24.0).unwrap());
        assert!(!fresh_ask(&ask("2027-01-15", ""), NOW, 0.0).unwrap());
        assert!(!fresh_ask(&parse(r##"{"tags":"#requested"}"##).unwrap(), NOW, 24.0).unwrap());
        assert!(runs_now(&parse(r#"{"priority":"urgent"}"#).unwrap(), NOW, 0.0).unwrap());
    }

    #[test]
    fn preempt_victims_take_the_big_low_and_newest_first() {
        let q = items(&[
            r#"{"slug":"a","state":"running","by":"dispatch","session":"s:a","priority":"normal","started":"1","sessions":"x y"}"#,
            r#"{"slug":"b","state":"running","by":"dispatch","session":"s:b","priority":"low","started":"2","weight":"heavy"}"#,
            r#"{"slug":"c","state":"running","by":"dispatch","session":"s:c","priority":"low","started":"3"}"#,
            r#"{"slug":"q","state":"queued","by":"dispatch","session":"s:q"}"#,
            r#"{"slug":"h","state":"running","by":"dispatch","session":"s:h","host":"other"}"#,
            r#"{"slug":"u","state":"running","by":"dispatch","session":"s:u","priority":"urgent"}"#,
            r#"{"slug":"n","state":"running","by":"dispatch","session":"nocolon"}"#,
            r#"{"slug":"g","state":"running","by":"dispatch","session":"s:g","agent":"codex"}"#,
            r#"{"slug":"m","state":"running","by":"hand","session":"s:m"}"#,
        ]);
        let out = preempt_victims(&q, "me", 2.0, NOW, 24.0).unwrap();
        // heavy meets 2 units, so b first; then the light ones, low before normal
        assert_eq!(out, ["b s b ", "c s c ", "a s a x y"]); // u is itself run-now, so no victim
    }

    #[test]
    fn starved_items_are_the_old_high_ones_with_their_marks() {
        let q = items(&[
            r#"{"slug":"late","priority":"high","t":50,"queued":"q2"}"#,
            r#"{"slug":"old","priority":"urgent","t":10,"queued":"q1","tags":"x red"}"#,
            r#"{"slug":"lowold","priority":"low","t":5,"queued":"q0"}"#,
            r#"{"slug":"new","priority":"high","t":500,"queued":"q3"}"#,
            r#"{"slug":"none","priority":"high","queued":"q4"}"#,
            r##"{"slug":"ask","priority":"normal","t":20,"queued":"q5","tags":"#requested","asked":"2027-01-15"}"##,
        ]);
        let cut = parse("100").unwrap();
        assert_eq!(
            starved_items(&q, &cut, NOW, 24.0).unwrap(),
            [
                "old (urgent, red, queued q1)",
                "ask (normal, ask, queued q5)",
                "late (high, queued q2)"
            ]
        );
        // NEGATIVE CONTROL: with no ask window the normal ask is not starved
        assert_eq!(starved_items(&q, &cut, NOW, 0.0).unwrap().len(), 2);
    }

    #[test]
    fn a_stdin_that_stops_being_json_is_refused() {
        assert_eq!(slurp("{\"a\":1}\n{\"b\":2}").unwrap().len(), 2);
        assert!(slurp("{\"a\":1}\nnot json").is_err());
        assert_eq!(slurp("").unwrap().len(), 0);
    }
}
