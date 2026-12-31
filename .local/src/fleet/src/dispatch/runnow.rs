//! The queue reads of fleet-dispatch that jq decided (lib/human-ask.sh's `fresh_ask`, `runs_now`) and
//! the chain test (plan P130): the order a pass starts items in and the high items queued too long.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table); each reads the queue
//! items as JSON on stdin, as `jq -s` did, and refuses a stdin that does not parse, as jq failed:
//! pass-order --now N --fresh-h H            the items in the order a pass tries them, one JSON line each (queue.sh pass_order)
//! run-now-label < item                      `urgent` or `ask`, the word the run log names an item that runs now by (queue.sh prep_floor)
//! item-without [--slug S] [--slugs-file F] [--items-file F] < items   the items whose slug none of those name (queue.sh round_picks, claude_only_skip)
//! round-pool --pick S [--reserved R] < pool the pool behind the pick S: the items after it and the one R reserved units for (queue.sh round_picks)

use super::op::{item, lines, text_out, Ops};
use fleet_base::call::{need, whole, Call};
use fleet_base::clock;
use fleet_base::json::{self, Value};
use fleet_store::queue::order::{chain_high, human_ask, str_or_empty};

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

/// ASK_JQ's `runs_now`: what reserves run units: urgent, or a fresh ask.
pub(crate) fn runs_now(it: &Value, now: i64, h: f64) -> Result<bool, String> {
    Ok(it.at("priority").as_str() == Some("urgent") || fresh_ask(it, now, h)?)
}

/// `urgent` or `ask`: the word the run log names an item that runs now by.
pub(crate) fn runs_now_label(it: &Value) -> &'static str {
    if it.at("priority").as_str() == Some("urgent") {
        "urgent"
    } else {
        "ask"
    }
}

/// The slugs a call names: `--slug`, and the lines of `--slugs-file` and the items of `--items-file`.
fn named(c: &Call) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = c.flag("--slug").map(String::from).into_iter().collect();
    if let Some(f) = c.flag("--slugs-file") {
        let text = c.read_file("--slugs-file", f)?;
        out.extend(text.lines().filter(|l| !l.is_empty()).map(String::from));
    }
    if let Some(f) = c.flag("--items-file") {
        let text = c.read_file("--items-file", f)?;
        out.extend(json::slurp(&text, f)?.iter().map(|i| i.at("slug").text()));
    }
    Ok(out)
}

/// `select(.slug as $s | any($d[]; .slug == $s) | not)`: the items none of `gone` names.
pub(crate) fn item_without<'a>(items: &'a [Value], gone: &[String]) -> Vec<&'a Value> {
    items
        .iter()
        .filter(|it| {
            it.at("slug")
                .as_str()
                .is_none_or(|s| !gone.iter().any(|g| g == s))
        })
        .collect()
}

/// round_picks' pool once `pick` is taken: the items behind it, and the one `reserved` units for;
/// with `pick` not in the pool, every item but it.
pub(crate) fn round_pool<'a>(pool: &'a [Value], pick: &str, reserved: &str) -> Vec<&'a Value> {
    let at = pool
        .iter()
        .position(|it| it.at("slug").as_str() == Some(pick));
    pool.iter()
        .enumerate()
        .filter(|(i, it)| {
            let slug = it.at("slug").as_str();
            slug != Some(pick) && (at.is_none_or(|k| *i > k) || slug == Some(reserved))
        })
        .map(|(_, it)| it)
        .collect()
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
    ("run-now-label", &[], 0, |c| {
        Ok(text_out(runs_now_label(&item(c)?)))
    }),
    (
        "item-without",
        &["--slug", "--slugs-file", "--items-file"],
        0,
        |c| {
            let items = slurp(&c.stdin_text()?)?;
            let gone = named(c)?;
            lines(
                item_without(&items, &gone)
                    .iter()
                    .map(|i| i.to_json())
                    .collect(),
            )
        },
    ),
    ("round-pool", &["--pick", "--reserved"], 0, |c| {
        let pool = slurp(&c.stdin_text()?)?;
        let reserved = c.flag("--reserved").unwrap_or_default();
        lines(
            round_pool(&pool, need(c, "--pick")?, reserved)
                .iter()
                .map(|i| i.to_json())
                .collect(),
        )
    }),
];

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json::parse;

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
    fn the_run_log_names_an_item_that_runs_now_urgent_or_ask() {
        assert_eq!(
            runs_now_label(&parse(r#"{"priority":"urgent"}"#).unwrap()),
            "urgent"
        );
        // NEGATIVE CONTROL: any other priority is the human's ask
        assert_eq!(
            runs_now_label(&parse(r#"{"priority":"high"}"#).unwrap()),
            "ask"
        );
        assert_eq!(runs_now_label(&Value::Null), "ask");
    }

    #[test]
    fn items_without_drops_each_named_slug_and_keeps_the_order() {
        let q = items(&[r#"{"slug":"a"}"#, r#"{"slug":"b"}"#, r#"{"slug":"c"}"#]);
        let left = |gone: &[&str]| -> Vec<String> {
            let gone: Vec<String> = gone.iter().map(|s| s.to_string()).collect();
            item_without(&q, &gone)
                .iter()
                .map(|i| i.at("slug").text())
                .collect()
        };
        assert_eq!(left(&["b"]), ["a", "c"]);
        assert_eq!(left(&["a", "c"]), ["b"]);
        // NEGATIVE CONTROL: none named, or one not in the queue, drops nothing
        assert_eq!(left(&[]), ["a", "b", "c"]);
        assert_eq!(left(&["z"]), ["a", "b", "c"]);
    }

    #[test]
    fn the_round_pool_is_what_follows_the_pick_and_the_item_that_reserved_units() {
        let q = items(&[
            r#"{"slug":"a"}"#,
            r#"{"slug":"b"}"#,
            r#"{"slug":"c"}"#,
            r#"{"slug":"d"}"#,
        ]);
        let pool = |pick: &str, reserved: &str| -> Vec<String> {
            round_pool(&q, pick, reserved)
                .iter()
                .map(|i| i.at("slug").text())
                .collect()
        };
        assert_eq!(pool("b", ""), ["c", "d"]);
        // the reserved item ahead of the pick stays
        assert_eq!(pool("c", "a"), ["a", "d"]);
        // NEGATIVE CONTROL: a pick outside the pool leaves every other item, and the reserved one
        // is not the pick itself
        assert_eq!(pool("z", ""), ["a", "b", "c", "d"]);
        assert_eq!(pool("c", "c"), ["d"]);
    }

    #[test]
    fn a_stdin_that_stops_being_json_is_refused() {
        assert_eq!(slurp("{\"a\":1}\n{\"b\":2}").unwrap().len(), 2);
        assert!(slurp("{\"a\":1}\nnot json").is_err());
        assert_eq!(slurp("").unwrap().len(), 0);
    }
}
