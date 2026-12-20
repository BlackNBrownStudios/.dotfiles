//! Dispatch's reads of its record logs, decided in jq until P130: the verdicts still in force and
//! the hour's moves and starts.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! latest-verdicts --file F --tries N --skip-cut C   the newest usable verdict of each row in force in the verdicts file F, one JSON line each (verdicts.sh latest_verdicts; C is epoch seconds or empty)
//! hour-events --since EPOCH --reap WORD < log       `move <slug> <from> <to>` and `start <slug> - running` of the log's events since EPOCH (status.sh hour_events)

use super::op::{lines, Ops};
use super::runnow::slurp;
use crate::call::{need, whole};
use crate::clock;
use crate::json::{self, Value};

fn verdict_is(v: &Value, word: &str) -> bool {
    v.at("verdict").as_str() == Some(word)
}

/// IN_FORCE_JQ's `in_force($tries; $skip_cut)` of one row's records in file order: a run of
/// `tries` failures since the last `cleared` (or one marked `hold`) holds the row on the newest;
/// else the records after the last failure, less the skips past `skip_cut`'s age that a human lane
/// or a missing `at` does not exempt.
fn in_force<'a>(
    rows: &[&'a Value],
    tries: f64,
    skip_cut: Option<f64>,
) -> Result<Vec<&'a Value>, String> {
    let cleared = rows.iter().rposition(|v| verdict_is(v, "cleared"));
    let failed: Vec<usize> = (0..rows.len())
        .filter(|&i| verdict_is(rows[i], "failed"))
        .collect();
    let since: Vec<usize> = failed
        .iter()
        .copied()
        .filter(|&i| cleared.is_none_or(|c| i > c))
        .collect();
    if !since.is_empty()
        && (since.len() as f64 >= tries
            || since
                .iter()
                .any(|&i| rows[i].at("hold") == &Value::Bool(true)))
    {
        return Ok(vec![rows[failed[failed.len() - 1]]]);
    }
    let last_failed = failed.last().copied();
    let mut out = Vec::new();
    for (i, v) in rows.iter().enumerate() {
        if last_failed.is_some_and(|f| i <= f)
            || verdict_is(v, "failed")
            || verdict_is(v, "cleared")
        {
            continue;
        }
        let expired = match (skip_cut, verdict_is(v, "skip")) {
            (Some(cut), true)
                if v.at("owner").as_str() != Some("human") && v.at("at") != &Value::Null =>
            {
                let at = match v.at("at") {
                    Value::Str(s) => clock::epoch(s).unwrap_or(0),
                    other => return Err(format!("{} cannot be sliced", other.to_json())),
                };
                (at as f64) < cut
            }
            _ => false,
        };
        if !expired {
            out.push(*v);
        }
    }
    Ok(out)
}

/// verdicts.sh `latest_verdicts`: the lines of the file that are JSON objects, grouped by
/// project, owner and key; of each group's records in force, the last that is no error, else the
/// last of them.
pub fn latest_verdicts(
    text: &str,
    tries: f64,
    skip_cut: Option<f64>,
) -> Result<Vec<String>, String> {
    let rows: Vec<Value> = text
        .lines()
        .filter_map(json::parse)
        .filter(|v| matches!(v, Value::Obj(_)))
        .collect();
    let mut out = Vec::new();
    for group in json::group_by(rows.iter().collect(), |v| {
        Value::Arr(vec![
            v.at("project").clone(),
            v.at("owner").clone(),
            v.at("key").clone(),
        ])
    }) {
        let live = in_force(&group, tries, skip_cut)?;
        let pick = live
            .iter()
            .rev()
            .find(|v| !verdict_is(v, "error"))
            .or(live.last());
        if let Some(v) = pick {
            out.push(v.to_json());
        }
    }
    Ok(out)
}

/// The first and third words of a `why` that opens `<word> -> <word>` (lower case letters).
fn move_words(why: &str) -> Option<(&str, &str)> {
    let mut w = why.split(' ');
    let (from, arrow, to) = (w.next()?, w.next()?, w.next()?);
    let lower = |c: char| c.is_ascii_lowercase();
    (!from.is_empty() && from.chars().all(lower) && arrow == "->" && to.starts_with(lower))
        .then_some((from, to))
}

/// status.sh `hour_events`: the reap moves (an `item-moved` by `reap` out of a state but queued)
/// and the starts of the log's events at or after `since`, as one line each. The error is the jq
/// that stopped on a `why` no regex reads: the lines before it are the output.
pub fn hour_events(events: &[Value], since: i64, reap: &str) -> (Vec<String>, Option<String>) {
    let (mut out, empty) = (Vec::new(), Value::Str(String::new()));
    for ev in events {
        let ts = match ev.at("ts") {
            Value::Str(s) => clock::epoch(s).unwrap_or(0),
            _ => 0,
        };
        if ts < since {
            continue;
        }
        let item = || ev.or("item", ev.at("id")).text();
        if ev.at("stage").as_str() == Some("queue")
            && ev.at("action").as_str() == Some("item-moved")
            && ev.at("by").as_str() == Some(reap)
        {
            let why = match ev.or("why", &empty) {
                Value::Str(s) => s,
                other => return (out, Some(format!("{} cannot be matched", other.to_json()))),
            };
            if let Some((from, to)) = move_words(why).filter(|(from, _)| *from != "queued") {
                out.push(format!("move {} {from} {to}", item()));
                continue;
            }
        }
        if ev.at("stage").as_str() == Some("dispatch")
            && ev.at("action").as_str() == Some("started")
            && ev.at("item") != &Value::Null
        {
            out.push(format!("start {} - running", ev.at("item").text()));
        }
    }
    (out, None)
}

pub(crate) const OPS: &Ops = &[
    (
        "latest-verdicts",
        &["--file", "--tries", "--skip-cut"],
        0,
        |c| {
            let text = c.read_file("verdicts", need(c, "--file")?)?;
            let cut = match need(c, "--skip-cut")? {
                "" => None,
                n => Some(
                    n.parse()
                        .map_err(|_| "latest-verdicts: --skip-cut is no number".to_string())?,
                ),
            };
            lines(latest_verdicts(&text, whole(c, "--tries")?, cut)?)
        },
    ),
    ("hour-events", &["--since", "--reap"], 0, |c| {
        let events = slurp_lenient(&c.stdin_text()?);
        let (out, err) = hour_events(&events.0, whole(c, "--since")?, need(c, "--reap")?);
        if !out.is_empty() {
            crate::call::emit(out.join("\n"));
        }
        Ok(if err.is_some() || events.1 { 2 } else { 0 })
    }),
];

/// The values jq read before a text stopped being JSON, and whether it did.
fn slurp_lenient(text: &str) -> (Vec<Value>, bool) {
    match slurp(text) {
        Ok(v) => (v, false),
        Err(_) => (json::values(text), true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;

    fn rows(t: &str) -> String {
        t.lines().map(|l| l.trim().to_string() + "\n").collect()
    }

    fn latest(t: &str, tries: f64, cut: Option<f64>) -> Vec<String> {
        latest_verdicts(&rows(t), tries, cut).unwrap()
    }

    #[test]
    fn a_row_in_force_keeps_its_newest_record_that_is_no_error() {
        let out = latest(
            r#"{"project":"p","owner":"a","key":"k","verdict":"dispatch","n":1}
               {"project":"p","owner":"a","key":"k","verdict":"error","n":2}
               not json
               [1]
               {"project":"p","owner":"a","key":"j","verdict":"error","n":3}"#,
            3.0,
            None,
        );
        assert_eq!(out.len(), 2);
        assert!(out.iter().any(|l| l.contains(r#""n":1"#)));
        // a row with only errors keeps its last error
        assert!(out.iter().any(|l| l.contains(r#""n":3"#)));
        // NEGATIVE CONTROL: the error that followed the dispatch is not the one kept
        assert!(!out.iter().any(|l| l.contains(r#""n":2"#)));
    }

    #[test]
    fn failures_expire_what_came_before_and_tries_or_a_hold_pin_the_row() {
        let base = r#"{"project":"p","owner":"a","key":"k","verdict":"skip","n":1}
            {"project":"p","owner":"a","key":"k","verdict":"failed","n":2}
            {"project":"p","owner":"a","key":"k","verdict":"dispatch","n":3}"#;
        assert!(latest(base, 3.0, None)[0].contains(r#""n":3"#));
        // NEGATIVE CONTROL: at one try the failure holds the row, whatever came after
        assert!(latest(base, 1.0, None)[0].contains(r#""n":2"#));
        let held = base.replace(r#""failed","n":2"#, r#""failed","hold":true,"n":2"#);
        assert!(latest(&held, 9.0, None)[0].contains(r#""n":2"#));
        let cleared = format!(
            "{base}\n{}",
            r#"{"project":"p","owner":"a","key":"k","verdict":"cleared","n":4}"#
        );
        // the cleared record starts the count again, so one try no longer pins the failure
        assert!(latest(&cleared, 1.0, None)[0].contains(r#""n":3"#));
    }

    #[test]
    fn an_old_skip_is_out_of_force_unless_its_lane_is_the_humans_or_it_has_no_time() {
        let t = r#"{"project":"p","owner":"a","key":"k","verdict":"skip","at":"2027-01-01T00:00:00Z","n":1}
            {"project":"p","owner":"human","key":"h","verdict":"skip","at":"2027-01-01T00:00:00Z","n":2}
            {"project":"p","owner":"a","key":"u","verdict":"skip","n":3}"#;
        let cut = Some(1_800_000_000.0);
        let out = latest(t, 3.0, cut);
        assert_eq!(out.len(), 2);
        assert!(!out.iter().any(|l| l.contains(r#""n":1"#)));
        // NEGATIVE CONTROL: with no cut the old skip is in force
        assert_eq!(latest(t, 3.0, None).len(), 3);
    }

    #[test]
    fn the_hours_moves_are_reap_moves_out_of_a_state_but_queued_and_the_starts() {
        let ev: Vec<Value> = [
            r#"{"ts":"2027-01-15T07:30:00Z","stage":"queue","action":"item-moved","by":"reap","item":"a","why":"running -> done (x)"}"#,
            r#"{"ts":"2027-01-15T07:31:00Z","stage":"queue","action":"item-moved","by":"reap","item":"b","why":"queued -> running"}"#,
            r#"{"ts":"2027-01-15T07:32:00Z","stage":"queue","action":"item-moved","by":"other","item":"c","why":"running -> done"}"#,
            r#"{"ts":"2027-01-15T07:33:00Z","stage":"dispatch","action":"started","item":"d"}"#,
            r#"{"ts":"2027-01-15T07:34:00Z","stage":"dispatch","action":"started"}"#,
            r#"{"ts":"2027-01-14T01:00:00Z","stage":"dispatch","action":"started","item":"old"}"#,
            r#"{"stage":"dispatch","action":"started","item":"nots"}"#,
            r#"{"ts":"2027-01-15T07:35:00Z","stage":"queue","action":"item-moved","by":"reap","id":"e","why":"nonsense"}"#,
        ]
        .iter()
        .map(|l| parse(l).unwrap())
        .collect();
        let (out, err) = hour_events(&ev, 1_799_997_600, "reap");
        assert_eq!(out, ["move a running done", "start d - running"]);
        assert!(err.is_none());
        // NEGATIVE CONTROL: a why that is no string stops the read where jq errored
        let bad = [parse(r#"{"ts":"2027-01-15T07:35:00Z","stage":"queue","action":"item-moved","by":"reap","why":5}"#).unwrap()];
        assert!(hour_events(&bad, 0, "reap").1.is_some());
    }
}
