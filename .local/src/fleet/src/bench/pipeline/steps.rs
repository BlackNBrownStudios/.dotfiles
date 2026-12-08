//! Each step's WIP now, the ages of what sits in it and why (`$now` in the old jq).

use super::ingest::Ingest;
use super::{digits_n, epoch, mins, num, obj, st, tally};
use crate::json::{self, Value};
use std::collections::{HashMap, HashSet};

/// What the snapshot reads, each None where its source could not be read.
pub(super) struct Reads {
    pub(super) t: i64,
    pub(super) runners: HashSet<String>,
    pub(super) ingest: Option<Ingest>,
    pub(super) intake: Value,
    pub(super) limits: Value,
    pub(super) stop: Value,
    pub(super) items: Option<Vec<Value>>,
    pub(super) done: Option<Vec<Value>>,
    pub(super) rows: Option<Vec<Value>>,
    pub(super) inbox: Option<Vec<Value>>,
    pub(super) backlog: Value,
    pub(super) record: Value,
    pub(super) verdicts: Option<Vec<Value>>,
    pub(super) headroom: Value,
    /// the dispatch passes of the 24h before t, each with its epoch
    pub(super) passes: Option<Vec<(i64, Value)>>,
    pub(super) profile: String,
    pub(super) cap: Option<Vec<Value>>,
    pub(super) low_water: Value,
    pub(super) holder: String,
}

/// A step's WIP, the ages of what sits in it and why.
pub(super) struct Step {
    pub(super) n: Value,
    pub(super) ages: Vec<f64>,
    pub(super) why: Value,
}

/// The intake and land-failed events with their epochs; None when the record could not be read.
type Events<'a> = Option<Vec<(i64, &'a Value)>>;

/// The entry's `rowkey | strings`: the row a queue item works.
fn live_key(item: &Value) -> Option<String> {
    match item.at("row") {
        v if v.truthy() => v.as_str().map(str::to_owned),
        _ => item
            .or("from", &Value::Str(String::new()))
            .as_str()?
            .strip_prefix("board:")
            .map(str::to_owned),
    }
}

fn key2(v: &Value, a: &str, b: &str) -> String {
    format!("{}:{}", v.at(a).text(), v.at(b).text())
}

/// A dispatch pass in a few words: a start (on a floor or not), else the gate pass_record wrote.
fn pass_why(p: &Value) -> Value {
    if p.at("outcome").as_str() == Some("WORKED") {
        return st(if p.at("floor").truthy() {
            "started on a floor"
        } else {
            "started"
        });
    }
    match p.at("gate") {
        Value::Null => st("no gate recorded"),
        Value::Str(s) if s.is_empty() => st("no gate recorded"),
        g => g.clone(),
    }
}

/// The kind of a queued item's hold: `capture("^(hold:)?(?<k>[^ :(]+)").k // "held"`.
fn hold_kind(s: &str) -> &str {
    let run = |s: &str| -> usize {
        s.char_indices()
            .find(|(_, c)| matches!(c, ' ' | ':' | '('))
            .map_or(s.len(), |(i, _)| i)
    };
    if let Some(r) = s.strip_prefix("hold:") {
        let n = run(r);
        if n > 0 {
            return &r[..n];
        }
    }
    match run(s) {
        0 => "held",
        n => &s[..n],
    }
}

fn events(r: &Reads) -> Events<'_> {
    let s = r.ingest.as_ref()?.steps.as_ref()?;
    Some(
        s.iter()
            .filter_map(|e| Some((epoch(e.at("ts"))?, e)))
            .collect(),
    )
}

/// The queue's items in `state`, aged by their `f` time; None when the queue could not be read.
fn held(r: &Reads, state: &str, f: &str) -> Option<Step> {
    let at: Vec<&Value> = (r.items.as_ref()?.iter())
        .filter(|x| x.at("state").as_str() == Some(state))
        .collect();
    Some(Step {
        n: num(at.len() as f64),
        ages: at
            .iter()
            .filter_map(|x| epoch(x.at(f)).map(|e| mins(r.t, e as f64)))
            .collect(),
        why: Value::Null,
    })
}

/// The inbox's lines, aged from the first event that names their text; why is how lines left it
/// over 24h.
fn inbox_step(r: &Reads, g: &Events) -> Option<Step> {
    let (i, t) = (r.inbox.as_ref()?, r.t);
    let mut first: HashMap<&str, i64> = HashMap::new();
    for (e, ev) in g.iter().flatten() {
        if let (Some("added" | "filed" | "moved"), Some(text)) =
            (ev.at("action").as_str(), ev.at("text").as_str())
        {
            let slot = first.entry(text).or_insert(*e);
            *slot = (*slot).min(*e);
        }
    }
    let left = |(e, ev): &&(i64, &Value)| {
        *e > t - 86_400
            && matches!(
                ev.at("action").as_str(),
                Some("dup" | "dropped" | "refused" | "left" | "sweep-stopped")
            )
    };
    let why = g.as_ref().map_or(Value::Null, |g| {
        tally(
            (g.iter().filter(left))
                .map(|(_, ev)| ev.at("action").clone())
                .collect(),
        )
    });
    let ages = i
        .iter()
        .filter_map(|x| first.get(x.as_str()?).map(|&e| mins(t, e as f64)))
        .collect();
    Some(Step {
        n: num(i.len() as f64),
        ages,
        why,
    })
}

/// The open agent rows by the judge's verdict on each, "no verdict yet" for one it has not read.
fn backlog_why(r: &Reads, open: &[&Value]) -> Value {
    r.verdicts.as_ref().map_or(Value::Null, |v| {
        let vk: HashMap<String, &Value> = v
            .iter()
            .filter(|x| x.at("lane").as_str() == Some("agent"))
            .map(|x| (key2(x, "project", "key"), x))
            .collect();
        tally(
            open.iter()
                .map(|x| match vk.get(&key2(x, "project", "id")) {
                    Some(v) if v.truthy() => Value::Str(format!(
                        "{}: {}",
                        v.at("verdict").text(),
                        v.at("rule").text()
                    )),
                    _ => st("no verdict yet"),
                })
                .collect(),
        )
    })
}

/// The profile's open agent rows no live item works, aged from their `since` day.
fn backlog_step(r: &Reads) -> Option<Step> {
    let (b, a) = (r.rows.as_ref()?, r.items.as_ref()?);
    if r.profile.is_empty() || r.backlog == Value::Null {
        return None;
    }
    let live: HashSet<String> = a.iter().filter_map(live_key).collect();
    let open: Vec<&Value> = b
        .iter()
        .filter(|x| {
            x.at("profile").as_str() == Some(r.profile.as_str())
                && x.at("lane").as_str() == Some("agent")
                && x.at("automation") != &Value::Bool(false)
                && matches!(x.at("state").as_str(), Some("open" | "doing"))
                && !live.contains(&key2(x, "project", "id"))
        })
        .collect();
    let ages = open
        .iter()
        .filter_map(|x| {
            let since = match x.at("since") {
                v if !v.truthy() => "",
                v => v.as_str()?,
            };
            epoch(&Value::Str(format!("{since}T00:00:00Z")))
        })
        .map(|e| mins(r.t, e as f64))
        .collect();
    Some(Step {
        n: r.backlog.clone(),
        ages,
        why: backlog_why(r, &open),
    })
}

/// The queued items, why each waits: runnable, or the kind of its hold.
fn queued_step(r: &Reads) -> Option<Step> {
    let mut q = held(r, "queued", "ready")?;
    q.why = tally(
        (r.items.as_ref()?.iter())
            .filter(|x| x.at("state").as_str() == Some("queued"))
            .map(|x| {
                let h = x.or("hold", x.or("outside_hold", &Value::Null));
                match h.as_str() {
                    None if !h.truthy() => st("runnable"),
                    Some("") => st("runnable"),
                    Some(s) => st(hold_kind(s)),
                    None => st("held"),
                }
            })
            .collect(),
    );
    Some(q)
}

/// What dispatch could start, by how its passes of the last hour ended.
fn dispatch_step(r: &Reads) -> Option<Step> {
    if r.headroom == Value::Null {
        return None;
    }
    let why = r.passes.as_ref().map_or(Value::Null, |p| {
        let last: Vec<Value> = (p.iter())
            .filter(|(e, _)| *e > r.t - 3600)
            .map(|(_, x)| pass_why(x))
            .collect();
        if last.is_empty() {
            Value::Arr(vec![obj(vec![
                ("reason", st("no pass in the last hour")),
                ("n", num(0.0)),
            ])])
        } else {
            tally(last)
        }
    });
    Some(Step {
        n: r.headroom.at("runnable").clone(),
        ages: Vec::new(),
        why,
    })
}

fn fin_24h(t: i64, x: &Value) -> bool {
    epoch(x.at("finished")).is_some_and(|e| e > t - 86_400)
}

/// The running items, why the last 24h's ended.
fn running_step(r: &Reads) -> Option<Step> {
    let mut s = held(r, "running", "started")?;
    if let Some(d) = &r.done {
        s.why = tally(
            d.iter()
                .filter(|x| fin_24h(r.t, x))
                .filter_map(|x| x.at("end_reason").as_str().map(st))
                .collect(),
        );
    }
    Some(s)
}

/// The items in review, why the last 24h's landings failed.
fn review_step(r: &Reads, g: &Events) -> Option<Step> {
    let mut s = held(r, "review", "review")?;
    if let Some(g) = g {
        s.why = tally(
            g.iter()
                .filter(|(e, ev)| {
                    *e > r.t - 86_400 && ev.at("action").as_str() == Some("land-failed")
                })
                .map(|(_, ev)| {
                    let why = ev.at("why").as_str().unwrap_or("");
                    let cut = why.split(" (").next().unwrap_or("");
                    Value::Str(format!("land failed, {}", json::head(&digits_n(cut), 60)))
                })
                .collect(),
        );
    }
    Some(s)
}

/// Each step's WIP, ages and whys; a step whose source could not be read is left out.
pub(super) fn steps_now(r: &Reads) -> HashMap<&'static str, Step> {
    let g = events(r);
    // the intake step reads the intake object: it has no n and no ages
    let intake = Step {
        n: r.intake.at("n").clone(),
        ages: Vec::new(),
        why: r.intake.at("why").clone(),
    };
    let done = r.done.as_ref().map(|d| Step {
        n: num(d.iter().filter(|x| fin_24h(r.t, x)).count() as f64),
        ages: Vec::new(),
        why: Value::Null,
    });
    [
        ("inbox", inbox_step(r, &g)),
        ("backlog", backlog_step(r)),
        ("queued", queued_step(r)),
        ("dispatch", dispatch_step(r)),
        ("running", running_step(r)),
        ("review", review_step(r, &g)),
        ("waiting", held(r, "waiting", "waiting")),
        ("intake", Some(intake)),
        ("done", done),
    ]
    .into_iter()
    .filter_map(|(k, s)| Some((k, s?)))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hold_kind_reads_the_first_word() {
        assert_eq!(hold_kind("hold:after ar-1"), "after");
        assert_eq!(hold_kind("judge (2026)"), "judge");
        assert_eq!(hold_kind("hold: x"), "hold");
        assert_eq!(hold_kind("(x)"), "held");
    }
}
