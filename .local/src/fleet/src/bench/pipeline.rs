//! fleet-bench's pipeline snapshot: chain.sh's `pipeline_json` and the readers it called (the stage
//! registry check, `ingest_flow`, `intake_passes`, `pipeline_gates`), computed over what chain.sh
//! gathers. The field rules are documented at `pipeline_json` in chain.sh; this file keeps jq's
//! order of values, `//`, `group_by`'s stable sort and `max_by`'s last maximum.

use super::board;
use crate::clock;
use crate::json::{self, Value};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// The actions that end a wait at a dispatch gate (chain.sh's old PIPELINE_GATE_ENDS): a start, a
/// promotion, or the row or item leaving the queue. A note on the row (item-set, tagged, edited) is
/// not a move, so it leaves the wait open.
const GATE_ENDS: [&str; 17] = [
    "skipped",
    "started",
    "running",
    "item-added",
    "item-claimed",
    "promoted",
    "item-moved",
    "item-cancelled",
    "requeued",
    "unstarted",
    "dropped",
    "done",
    "dup",
    "merged",
    "reaped",
    "settled",
    "rehomed",
];

/// The ingest actions the inbox, backlog and review steps read.
const STEP_ACTIONS: [&str; 9] = [
    "added",
    "filed",
    "moved",
    "dup",
    "dropped",
    "refused",
    "left",
    "sweep-stopped",
    "land-failed",
];

const DAY: i64 = 86_400;

fn obj(kv: Vec<(&str, Value)>) -> Value {
    Value::Obj(kv.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

fn num(x: f64) -> Value {
    Value::Num(x)
}

fn st(x: &str) -> Value {
    Value::Str(x.to_string())
}

fn or_null(x: Option<f64>) -> Value {
    x.map_or(Value::Null, Value::Num)
}

/// jq's `. + {k: v}` on an object.
fn put(o: &mut Value, k: &str, v: Value) {
    if let Value::Obj(kv) = o {
        match kv.iter_mut().find(|(x, _)| x == k) {
            Some(slot) => slot.1 = v,
            None => kv.push((k.to_string(), v)),
        }
    }
}

/// fmt.sh's `epoch`: the first 19 characters read as UTC by jq's `fromdateiso8601`, less the
/// `+hh:mm` offset found after them; None for null, "", a non-string or a time jq cannot read.
pub fn epoch(v: &Value) -> Option<i64> {
    let s = v.as_str().filter(|s| !s.is_empty())?;
    let head = json::head(s, 19);
    // iso_epoch cuts a `.digits` first (jq's `ep`); `epoch` has no such cut, so strptime refuses it
    if head.contains('.') {
        return None;
    }
    let u = clock::iso_epoch(&format!("{head}Z"))?;
    Some(u - offset(&s[head.len()..]))
}

/// The first `[+-]hh:?mm` in `rest`, in seconds east; 0 with none.
fn offset(rest: &str) -> i64 {
    let b = rest.as_bytes();
    let d = |j: usize| {
        b.get(j)
            .filter(|c| c.is_ascii_digit())
            .map(|c| i64::from(c - b'0'))
    };
    for i in 0..b.len() {
        if b[i] != b'+' && b[i] != b'-' {
            continue;
        }
        let (Some(h1), Some(h2)) = (d(i + 1), d(i + 2)) else {
            continue;
        };
        let j = if b.get(i + 3) == Some(&b':') && d(i + 4).is_some() && d(i + 5).is_some() {
            i + 4
        } else {
            i + 3
        };
        let (Some(m1), Some(m2)) = (d(j), d(j + 1)) else {
            continue;
        };
        let sign = if b[i] == b'-' { -1 } else { 1 };
        return sign * ((h1 * 10 + h2) * 3600 + (m1 * 10 + m2) * 60);
    }
    0
}

/// The whole minutes from `e` to `t`.
fn mins(t: i64, e: f64) -> f64 {
    ((t as f64 - e) / 60.0).floor()
}

/// The entry's `mdur`: minutes as 2d3h, 1h04m or 9m.
pub fn mdur(x: f64) -> String {
    let m = x.floor();
    if m >= 1440.0 {
        let m = m as i64;
        format!("{}d{}h", m / 1440, m % 1440 / 60)
    } else if m >= 60.0 {
        let m = m as i64;
        format!("{}h{:02}m", m / 60, m % 60)
    } else {
        format!("{}m", json::num(m))
    }
}

/// The entry's `tally`: each value counted, most first then by value, the top 3 as {reason, n}.
fn tally(mut xs: Vec<Value>) -> Value {
    xs.sort_by(json::cmp);
    let mut groups: Vec<(Value, usize)> = Vec::new();
    for x in xs {
        match groups.last_mut() {
            Some((r, n)) if json::cmp(r, &x) == Ordering::Equal => *n += 1,
            _ => groups.push((x, 1)),
        }
    }
    groups.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| json::cmp(&a.0, &b.0)));
    Value::Arr(
        groups
            .into_iter()
            .take(3)
            .map(|(r, n)| obj(vec![("reason", r), ("n", num(n as f64))]))
            .collect(),
    )
}

/// pipeline_json's `pct($p)`: the value at rank ceil(n * p / 100), at least the first.
fn pct_rank(xs: &[f64], p: f64) -> Value {
    let mut v = xs.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
    if v.is_empty() {
        return Value::Null;
    }
    let i = ((v.len() as f64 * p / 100.0).ceil()).max(1.0) as usize - 1;
    num(v[i])
}

/// The entry's `pct($q)`: the value at index floor((n - 1) * q).
fn pct_index(xs: &[f64], q: f64) -> Value {
    let mut v = xs.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
    if v.is_empty() {
        return Value::Null;
    }
    num(v[((v.len() - 1) as f64 * q).floor() as usize])
}

fn max_of(xs: &[f64]) -> Value {
    or_null(xs.iter().copied().reduce(f64::max))
}

/// jq's `gsub("[0-9]+"; "N")`.
fn digits_n(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut run = false;
    for c in s.chars() {
        if c.is_ascii_digit() {
            if !run {
                out.push('N');
            }
            run = true;
        } else {
            out.push(c);
            run = false;
        }
    }
    out
}

fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The entry's `out_kind`: how an event left the board, or None for one that did not.
fn out_kind(e: &Value) -> Option<&'static str> {
    match e.at("action").as_str() {
        Some("merged") => return Some("merged"),
        Some("done") => return Some("done"),
        Some("dup") => return Some("dup"),
        Some("dropped") => {}
        _ => return None,
    }
    let why = e.at("why").as_str().unwrap_or("");
    if why.starts_with("dup:") {
        return Some("dup");
    }
    let Some(rest) = why.strip_prefix("dropped: ") else {
        return Some("dropped");
    };
    // jq's `.` stops at a newline, so each `.*` stays on the first line
    let line = rest.split('\n').next().unwrap_or("");
    let moved = rest
        .strip_prefix("moved")
        .is_some_and(|r| !r.chars().next().is_some_and(word));
    let kept = line
        .strip_prefix("kept in ")
        .is_some_and(|r| r.contains("improvements.md"));
    let sheet = line
        .strip_prefix("on the ")
        .is_some_and(|r| r.contains(" sheet"));
    let sent = line
        .match_indices("sent to the ")
        .any(|(i, _)| !line[..i].chars().next_back().is_some_and(word));
    Some(if moved || kept || sheet || sent {
        "moved"
    } else {
        "dropped"
    })
}

/// The entry's `door($runners)`: who wrote an event.
fn door(e: &Value, runners: &HashSet<String>) -> String {
    let by = e.at("by");
    if !by.truthy() || matches!(by.as_str(), Some("" | "human")) {
        return "human".into();
    }
    match by.as_str() {
        Some(b) if runners.contains(b) => b.into(),
        _ => "session".into(),
    }
}

/// The flow registry as pipeline_json reads it.
pub struct Reg {
    states: Vec<Value>,
    /// {id, from, to}, the registry's arrows (pipeline.json keeps the `stages` key)
    stages: Vec<Value>,
    /// {id, stage, forward, distinct}: the arrows whose ledger names a stage and a forward list
    arrows: Vec<Value>,
    loops: Vec<Value>,
    exits: Vec<Value>,
}

/// null, or an object of lists of strings (a ledger's `where` and `unless`).
fn prefix_map(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::Obj(kv) => kv
            .iter()
            .all(|(_, l)| matches!(l, Value::Arr(a) if a.iter().all(|s| s.as_str().is_some()))),
        _ => false,
    }
}

/// null, or a list of strings (a ledger's `has`).
fn str_list(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::Arr(a) => a.iter().all(|s| s.as_str().is_some()),
        _ => false,
    }
}

/// `.k` where jq would fail on a value that is neither an object nor null.
fn field<'a>(v: &'a Value, k: &str) -> Option<&'a Value> {
    matches!(v, Value::Obj(_) | Value::Null).then(|| v.at(k))
}

/// `{id, ledger}` of a loop or exit, valid when its ledger names a stage and an action and its
/// where, unless and has are lists of strings.
fn ledger_spec(x: &Value) -> Option<Value> {
    let (id, l) = (field(x, "id")?, field(x, "ledger")?);
    let ok = id.as_str().is_some()
        && field(l, "stage")?.as_str().is_some()
        && l.at("action").as_str().is_some()
        && prefix_map(l.at("where"))
        && prefix_map(l.at("unless"))
        && str_list(l.at("has"));
    ok.then(|| obj(vec![("id", id.clone()), ("ledger", l.clone())]))
}

fn unique_ids(xs: &[Value]) -> bool {
    let ids: HashSet<String> = xs.iter().map(|x| x.at("id").text()).collect();
    ids.len() == xs.len()
}

/// pipeline_registry: the registry's states, arrows and the ledger specs ingest_flow counts; None
/// when it names no state, has a state or arrow with no id, a spec that is not a stage and an
/// action with lists of strings, or two arrows, loops or exits with one id.
pub fn registry(r: &Value) -> Option<Reg> {
    let ids = |k: &str| -> Option<Vec<Value>> {
        match field(r, k)? {
            Value::Arr(a) => Some(a.clone()),
            _ => None,
        }
    };
    let states = ids("states")?
        .iter()
        .map(|s| field(s, "id").cloned())
        .collect::<Option<Vec<_>>>()?;
    let raw = ids("arrows")?;
    let mut stages = Vec::new();
    let mut arrows = Vec::new();
    for a in &raw {
        let l = field(a, "ledger")?;
        stages.push(obj(vec![
            ("id", field(a, "id")?.clone()),
            ("from", a.at("from").clone()),
            ("to", a.at("to").clone()),
        ]));
        let fwd = field(l, "forward")?;
        if field(l, "stage")?.as_str().is_some() && matches!(fwd, Value::Arr(f) if !f.is_empty()) {
            arrows.push(obj(vec![
                ("id", a.at("id").clone()),
                ("stage", l.at("stage").clone()),
                ("forward", fwd.clone()),
                ("distinct", l.at("distinct").clone()),
            ]));
        }
    }
    let specs = |k: &str| -> Option<Vec<Value>> {
        match field(r, k)? {
            Value::Null => Some(Vec::new()),
            Value::Arr(a) => a.iter().map(ledger_spec).collect(),
            _ => None,
        }
    };
    let (loops, exits) = (specs("loops")?, specs("exits")?);
    let fwd_ok = |m: &Value| {
        field(m, "action").is_some_and(|a| a.as_str().is_some())
            && prefix_map(m.at("where"))
            && prefix_map(m.at("unless"))
            && str_list(m.at("has"))
    };
    let ok = !states.is_empty()
        && states.iter().all(|s| s.as_str().is_some())
        && stages.iter().all(|s| s.at("id").as_str().is_some())
        && arrows.iter().all(|a| {
            matches!(a.at("distinct"), Value::Null | Value::Str(_))
                && a.at("forward").items().iter().all(fwd_ok)
        })
        && unique_ids(&arrows)
        && unique_ids(&loops)
        && unique_ids(&exits);
    ok.then_some(Reg {
        states,
        stages,
        arrows,
        loops,
        exits,
    })
}

/// ingest_flow's `starts($f; $ps)`: the event's field is a string starting with one of `ps`.
fn starts(e: &Value, f: &str, ps: &Value) -> bool {
    e.at(f).as_str().is_some_and(|v| {
        ps.items()
            .iter()
            .any(|p| p.as_str().is_some_and(|p| v.starts_with(p)))
    })
}

/// ingest_flow's `hit($l)`: the event carries the ledger spec's stage and action, each `where`
/// field starts with one of its prefixes, each `has` field is set and no `unless` field starts
/// with one of its prefixes.
fn hit(e: &Value, stage: &Value, l: &Value) -> bool {
    let entries = |k: &str| match l.at(k) {
        Value::Obj(kv) => kv.clone(),
        _ => Vec::new(),
    };
    e.at("stage") == stage
        && e.at("action") == l.at("action")
        && entries("where").iter().all(|(f, ps)| starts(e, f, ps))
        && l.at("has").items().iter().all(|k| {
            !matches!(e.at(&k.text()), Value::Null) && e.at(&k.text()).as_str() != Some("")
        })
        && !entries("unless").iter().any(|(f, ps)| starts(e, f, ps))
}

/// What the ingest record holds for the snapshot, read in one pass.
pub struct Ingest {
    /// every event of the 24h before t (ingest_flow's window)
    flow: Vec<Value>,
    /// the intake and land-failed events, {ts, action, text, why}; None when a line the action
    /// cut kept is not JSON, as the slurping jq failed
    steps: Option<Vec<Value>>,
    /// the events that start or end a wait at a dispatch gate, each with its epoch, up to t
    gates: Vec<(i64, Value)>,
    /// the promote stage's events over the 24h before t, each with its epoch
    promote: Vec<(i64, Value)>,
}

/// Reads the ingest record once for every count over it. The action and stage cuts are the old
/// greps' text matches on the line; the date prefix two days back is ingest_flow's cheap first cut.
pub fn read_ingest(text: &str, t: i64) -> Ingest {
    let day = clock::local_day(t - 2 * DAY);
    let gate_needles: Vec<String> = GATE_ENDS
        .iter()
        .map(|a| format!("\"action\":\"{a}\""))
        .collect();
    let step_needles: Vec<String> = STEP_ACTIONS
        .iter()
        .map(|a| format!("\"action\":\"{a}\""))
        .collect();
    let mut ing = Ingest {
        flow: Vec::new(),
        steps: Some(Vec::new()),
        gates: Vec::new(),
        promote: Vec::new(),
    };
    let mut lines: Vec<&str> = text.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    for line in lines {
        let parsed = json::parse(line);
        let ev = parsed.as_ref().filter(|v| matches!(v, Value::Obj(_)));
        if step_needles.iter().any(|n| line.contains(n.as_str())) {
            let vals: Result<Vec<Value>, usize> =
                json::stream(line).map(|r| r.map(|(v, _)| v)).collect();
            match (vals, ing.steps.as_mut()) {
                (Ok(vals), Some(steps)) => {
                    for v in vals {
                        if !matches!(v, Value::Obj(_)) {
                            ing.steps = None;
                            break;
                        }
                        if v.at("stage").as_str() == Some("intake")
                            || v.at("action").as_str() == Some("land-failed")
                        {
                            steps.push(obj(vec![
                                ("ts", v.at("ts").clone()),
                                ("action", v.at("action").clone()),
                                ("text", v.at("text").clone()),
                                ("why", v.at("why").clone()),
                            ]));
                        }
                    }
                }
                _ => ing.steps = None,
            }
        }
        let Some(e) = ev else { continue };
        if let Some(ts) = e.at("ts").as_str() {
            if json::head(ts, 10) >= day.as_str() {
                let x = epoch(e.at("ts")).unwrap_or(0);
                if x > t - DAY && x <= t {
                    ing.flow.push(e.clone());
                }
            }
        }
        if gate_needles.iter().any(|n| line.contains(n.as_str()))
            && (e.at("id").truthy() || e.at("item").truthy())
            && (e.at("action").as_str() != Some("skipped")
                || e.at("stage").as_str() == Some("dispatch"))
        {
            if let Some(x) = epoch(e.at("ts")).filter(|&x| x <= t) {
                ing.gates.push((x, e.clone()));
            }
        }
        if line.contains("\"stage\":\"promote\"") && e.at("stage").as_str() == Some("promote") {
            if let Some(x) = epoch(e.at("ts")).filter(|&x| x <= t && x > t - DAY) {
                ing.promote.push((x, e.clone()));
            }
        }
    }
    ing
}

/// ingest_flow: {doors, out, loops, exits, arrows} over the 24h of events. loops and exits are
/// {id: n}, the events each one's ledger names; arrows is {id: n}, the arrow's forward moves only
/// (its ledger `forward` list at its stage), counted once per `distinct` field when it names one
/// (dispatch starts an item more than once: 659 starts were 491 items on 2026-12-02). doors is one
/// {door, rows, lines} per writer, most first: rows it put on a board (an added row, or an inbox
/// line it filed), lines it put in an inbox, which triage later files under its own door. out
/// counts each event by out_kind.
fn flow(ev: &[Value], reg: &Reg, runners: &HashSet<String>) -> Value {
    let mut doors: Vec<(String, bool)> = ev
        .iter()
        .filter(|e| matches!(e.at("action").as_str(), Some("added" | "filed")))
        .map(|e| {
            let line = e.at("action").as_str() == Some("added")
                && e.at("stage").as_str() == Some("intake");
            (door(e, runners), line)
        })
        .collect();
    doors.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    let mut by: Vec<(String, usize, usize)> = Vec::new();
    for (d, line) in doors {
        if by.last().is_none_or(|x| x.0 != d) {
            by.push((d, 0, 0));
        }
        let last = by.last_mut().expect("pushed above");
        if line {
            last.2 += 1;
        } else {
            last.1 += 1;
        }
    }
    by.sort_by(|a, b| {
        (b.1 + b.2)
            .cmp(&(a.1 + a.2))
            .then_with(|| a.0.as_bytes().cmp(b.0.as_bytes()))
    });
    let kinds = ["merged", "done", "dup", "moved", "dropped"];
    let mut out = [0usize; 5];
    for k in ev.iter().filter_map(out_kind) {
        if let Some(i) = kinds.iter().position(|x| *x == k) {
            out[i] += 1;
        }
    }
    let counts = |specs: &[Value]| {
        Value::Obj(
            specs
                .iter()
                .map(|s| {
                    let l = s.at("ledger");
                    let n = ev.iter().filter(|e| hit(e, l.at("stage"), l)).count();
                    (s.at("id").text(), num(n as f64))
                })
                .collect(),
        )
    };
    let arrows = reg
        .arrows
        .iter()
        .map(|a| {
            let stage = a.at("stage");
            let moved: Vec<&Value> = ev
                .iter()
                .filter(|e| {
                    e.at("stage") == stage
                        && a.at("forward").items().iter().any(|m| hit(e, stage, m))
                })
                .collect();
            let n = match a.at("distinct").as_str() {
                None => moved.len(),
                Some(f) => moved
                    .iter()
                    .map(|e| match e.at(f) {
                        k if !k.truthy() || k.as_str() == Some("") => {
                            format!("ts:{}", e.at("ts").text())
                        }
                        k => format!("id:{}", k.text()),
                    })
                    .collect::<HashSet<_>>()
                    .len(),
            };
            (a.at("id").text(), num(n as f64))
        })
        .collect();
    obj(vec![
        (
            "doors",
            Value::Arr(
                by.into_iter()
                    .map(|(d, rows, lines)| {
                        obj(vec![
                            ("door", Value::Str(d)),
                            ("rows", num(rows as f64)),
                            ("lines", num(lines as f64)),
                        ])
                    })
                    .collect(),
            ),
        ),
        (
            "out",
            Value::Obj(
                kinds
                    .iter()
                    .zip(out)
                    .map(|(k, n)| (k.to_string(), num(n as f64)))
                    .collect(),
            ),
        ),
        ("loops", counts(&reg.loops)),
        ("exits", counts(&reg.exits)),
        ("arrows", Value::Obj(arrows)),
    ])
}

/// What intake_passes reads from the runner's agent-proof state.
pub struct IntakeState<'a> {
    /// its activity.log
    pub log: &'a str,
    /// held_since, when it holds an epoch
    pub since: Option<f64>,
    pub why: &'a str,
    /// the runner's state dir name
    pub name: &'a str,
    /// how many `outcome=` lines to read, the newest
    pub tail: usize,
}

/// One activity.log pass line, `[<ts>] outcome=<VERDICT> <rest>`: its time, verdict and rest.
fn pass_line(l: &str) -> Option<(&str, &str, &str)> {
    let r = l.strip_prefix('[')?;
    let end = r.find(']').filter(|&i| i > 0)?;
    let (ts, r) = (&r[..end], r[end + 1..].strip_prefix(" outcome=")?);
    let v_end = r.find(|c: char| !c.is_ascii_uppercase()).unwrap_or(r.len());
    if v_end == 0 {
        return None;
    }
    let rest = &r[v_end..];
    Some((ts, &r[..v_end], rest.strip_prefix(' ').unwrap_or(rest)))
}

/// intake_passes: {why, stopped_min, held}, the runner's standing hold and how its passes ended
/// over the 24h before t.
pub fn intake(s: &IntakeState, t: i64) -> Value {
    let lines: Vec<&str> = s
        .log
        .split('\n')
        .filter(|l| l.contains(" outcome="))
        .collect();
    let why = lines[lines.len().saturating_sub(s.tail)..]
        .iter()
        .filter_map(|l| pass_line(l))
        .filter(|(ts, _, _)| {
            epoch(&Value::Str(ts.to_string())).is_some_and(|e| e > t - DAY && e <= t)
        })
        .map(|(_, v, rest)| {
            Value::Str(match v {
                "WORKED" => "worked".into(),
                "NOOP" => "nothing to do".into(),
                v => {
                    let w = rest.find("why: ").map_or("unrecorded", |i| &rest[i + 5..]);
                    let w = digits_n(w);
                    format!("{} ({})", v.to_ascii_lowercase(), json::head(&w, 60))
                }
            })
        })
        .collect();
    let (stopped, held) = match s.since {
        None => (0.0, Value::Null),
        Some(since) => (
            ((t as f64 - since).max(0.0) / 60.0).floor(),
            Value::Str(format!(
                "{} is held ({})",
                s.name,
                if s.why.is_empty() {
                    "no why recorded"
                } else {
                    s.why
                }
            )),
        ),
    };
    obj(vec![
        ("why", tally(why)),
        ("stopped_min", num(stopped)),
        ("held", held),
    ])
}

/// What pipeline_json reads, each None where its source could not be read.
pub struct Reads {
    pub t: i64,
    pub runners: HashSet<String>,
    pub ingest: Option<Ingest>,
    pub intake: Value,
    pub limits: Value,
    pub stop: Value,
    pub items: Option<Vec<Value>>,
    pub done: Option<Vec<Value>>,
    pub rows: Option<Vec<Value>>,
    pub inbox: Option<Vec<Value>>,
    pub backlog: Value,
    pub record: Value,
    pub verdicts: Option<Vec<Value>>,
    pub headroom: Value,
    /// the dispatch passes of the 24h before t, each with its epoch
    pub passes: Option<Vec<(i64, Value)>>,
    pub profile: String,
    pub cap: Option<Vec<Value>>,
    pub low_water: Value,
    pub holder: String,
}

/// A step's WIP, the ages of what sits in it and why.
struct Step {
    n: Value,
    ages: Vec<f64>,
    why: Value,
}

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

/// The steps' WIP, ages and whys ($now in the jq).
fn steps_now(r: &Reads) -> HashMap<&'static str, Step> {
    let t = r.t;
    let ts = |v: &Value| epoch(v).filter(|_| v.as_str().is_some());
    let g: Option<Vec<(i64, &Value)>> = r.ingest.as_ref().and_then(|i| {
        i.steps.as_ref().map(|s| {
            s.iter()
                .filter_map(|e| Some((ts(e.at("ts"))?, e)))
                .collect()
        })
    });
    let held = |state: &str, f: &str| -> Option<Step> {
        let a = r.items.as_ref()?;
        let at: Vec<&Value> = a
            .iter()
            .filter(|x| x.at("state").as_str() == Some(state))
            .collect();
        Some(Step {
            n: num(at.len() as f64),
            ages: at
                .iter()
                .filter_map(|x| ts(x.at(f)).map(|e| mins(t, e as f64)))
                .collect(),
            why: Value::Null,
        })
    };
    let mut now = HashMap::new();
    if let Some(i) = &r.inbox {
        let mut first: HashMap<&str, i64> = HashMap::new();
        for (e, ev) in g.iter().flatten() {
            if let (Some("added" | "filed" | "moved"), Some(text)) =
                (ev.at("action").as_str(), ev.at("text").as_str())
            {
                let slot = first.entry(text).or_insert(*e);
                *slot = (*slot).min(*e);
            }
        }
        let why = g.as_ref().map_or(Value::Null, |g| {
            tally(
                g.iter()
                    .filter(|(e, ev)| {
                        *e > t - DAY
                            && matches!(
                                ev.at("action").as_str(),
                                Some("dup" | "dropped" | "refused" | "left" | "sweep-stopped")
                            )
                    })
                    .map(|(_, ev)| ev.at("action").clone())
                    .collect(),
            )
        });
        let ages = i
            .iter()
            .filter_map(|x| first.get(x.as_str()?).map(|&e| mins(t, e as f64)))
            .collect();
        now.insert(
            "inbox",
            Step {
                n: num(i.len() as f64),
                ages,
                why,
            },
        );
    }
    if let (Some(b), Some(a), false, true) = (
        &r.rows,
        &r.items,
        r.profile.is_empty(),
        r.backlog != Value::Null,
    ) {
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
        let why = r.verdicts.as_ref().map_or(Value::Null, |v| {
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
        });
        let ages = open
            .iter()
            .filter_map(|x| {
                let since = match x.at("since") {
                    v if !v.truthy() => "",
                    v => v.as_str()?,
                };
                ts(&Value::Str(format!("{since}T00:00:00Z")))
            })
            .map(|e| mins(t, e as f64))
            .collect();
        now.insert(
            "backlog",
            Step {
                n: r.backlog.clone(),
                ages,
                why,
            },
        );
    }
    if let (Some(mut q), Some(a)) = (held("queued", "ready"), &r.items) {
        q.why = tally(
            a.iter()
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
        now.insert("queued", q);
    }
    if r.headroom != Value::Null {
        let why = r.passes.as_ref().map_or(Value::Null, |p| {
            let last: Vec<Value> = (p.iter())
                .filter(|(e, _)| *e > t - 3600)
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
        now.insert(
            "dispatch",
            Step {
                n: r.headroom.at("runnable").clone(),
                ages: Vec::new(),
                why,
            },
        );
    }
    let fin_24h = |x: &&Value| ts(x.at("finished")).is_some_and(|e| e > t - DAY);
    if let Some(mut s) = held("running", "started") {
        if let Some(d) = &r.done {
            s.why = tally(
                d.iter()
                    .filter(fin_24h)
                    .filter_map(|x| x.at("end_reason").as_str().map(st))
                    .collect(),
            );
        }
        now.insert("running", s);
    }
    if let Some(mut s) = held("review", "review") {
        if let Some(g) = &g {
            s.why = tally(
                g.iter()
                    .filter(|(e, ev)| {
                        *e > t - DAY && ev.at("action").as_str() == Some("land-failed")
                    })
                    .map(|(_, ev)| {
                        let why = ev.at("why").as_str().unwrap_or("");
                        let cut = why.split(" (").next().unwrap_or("");
                        Value::Str(format!("land failed, {}", json::head(&digits_n(cut), 60)))
                    })
                    .collect(),
            );
        }
        now.insert("review", s);
    }
    if let Some(s) = held("waiting", "waiting") {
        now.insert("waiting", s);
    }
    // the intake step reads intake_passes' object: it has no n and no ages
    now.insert(
        "intake",
        Step {
            n: r.intake.at("n").clone(),
            ages: Vec::new(),
            why: r.intake.at("why").clone(),
        },
    );
    if let Some(d) = &r.done {
        now.insert(
            "done",
            Step {
                n: num(d.iter().filter(fin_24h).count() as f64),
                ages: Vec::new(),
                why: Value::Null,
            },
        );
    }
    now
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

/// pipeline_json and pipeline_gates: the snapshot hub-core and the sampler read, as `jq -c` prints it.
pub fn snapshot(reg: &Reg, r: &Reads) -> Value {
    let t = r.t;
    let ev = r
        .ingest
        .as_ref()
        .map_or(Value::Null, |i| flow(&i.flow, reg, &r.runners));
    let now = steps_now(r);
    let intake = &r.intake;
    let stop = &r.stop;
    let hr = &r.headroom;
    let held_min = match stop.at("since") {
        Value::Null => (hr != &Value::Null).then_some(0.0),
        s => s.as_f64().map(|s| ((t as f64 - s) / 60.0).floor()),
    };
    let mut flows: HashMap<String, &Value> = HashMap::new();
    for s in r.record.at("steps").items() {
        flows.insert(s.at("step").text(), s);
    }
    let empty = Value::Obj(Vec::new());
    let blank = Step {
        n: Value::Null,
        ages: Vec::new(),
        why: Value::Null,
    };
    let row = |s: &Value, kind: &str| -> Value {
        let id = s.as_str().unwrap_or("");
        let w = now.get(id).unwrap_or(&blank);
        let f = flows
            .get(&s.text())
            .copied()
            .filter(|f| f.truthy())
            .unwrap_or(&empty);
        let bound = r.limits.at(&format!("step_age_p90_{id}_max")).as_f64();
        let p90 = pct_rank(&w.ages, 90.0);
        let (m, b) = match id {
            "dispatch" => (or_null(held_min), hr.at("starved_min").clone()),
            "intake" => (
                intake.at("stopped_min").clone(),
                or_null(r.limits.at("intake_stopped_max").as_f64()),
            ),
            _ => (
                match (&p90, &w.n) {
                    (Value::Null, n) if n.as_f64() == Some(0.0) => num(0.0),
                    (p, _) => p.clone(),
                },
                or_null(bound),
            ),
        };
        let score = match (m.as_f64(), b.as_f64()) {
            (Some(m), Some(b)) if b > 0.0 => num((m / b * 100.0).round() / 100.0),
            _ => Value::Null,
        };
        let ratio = match (bound, p90.as_f64()) {
            (Some(b), Some(p)) if b > 0.0 => num((p / b * 100.0).round() / 100.0),
            _ => Value::Null,
        };
        let stopped = (id == "dispatch" && stop != &Value::Null)
            || (id == "intake" && intake.at("held") != &Value::Null);
        let verdict = match score.as_f64() {
            _ if stopped => "stopped",
            None => "-",
            Some(x) if x >= 1.0 => "over",
            Some(x) if x >= 0.8 => "near",
            Some(_) => "ok",
        };
        let mut o = obj(vec![
            (kind, s.clone()),
            ("wip", w.n.clone()),
            ("age_p50_min", pct_rank(&w.ages, 50.0)),
            ("age_p90_min", p90),
            ("oldest_min", max_of(&w.ages)),
            ("in_1h", f.at("in_1h").clone()),
            ("out_1h", f.at("out_1h").clone()),
            ("in_24h", f.at("in_24h").clone()),
            ("out_24h", f.at("out_24h").clone()),
            ("dwell_p50_min", f.at("dwell_p50_min").clone()),
            ("dwell_p90_min", f.at("dwell_p90_min").clone()),
            ("bound", or_null(bound)),
            ("ratio", ratio),
            ("measure", m),
            ("measure_bound", b),
            ("score", score),
            ("verdict", st(verdict)),
            (
                "why",
                if w.why.truthy() {
                    w.why.clone()
                } else {
                    Value::Arr(Vec::new())
                },
            ),
            (
                "clears",
                if id == "dispatch" {
                    stop.at("clears").clone()
                } else {
                    Value::Null
                },
            ),
            ("problems_n", f.at("problems_n").clone()),
            (
                "problems",
                f.or("problems", &Value::Arr(Vec::new())).clone(),
            ),
            (
                "blocked",
                if id == "queued" && stop != &Value::Null {
                    stop.at("line").clone()
                } else {
                    Value::Null
                },
            ),
        ]);
        if id == "dispatch" {
            put(&mut o, "held", stop.or("why", hr.at("held")).clone());
            put(&mut o, "held_kind", hr.at("held_kind").clone());
        } else if id == "intake" {
            put(&mut o, "held", intake.at("held").clone());
        }
        o
    };
    let rows: Vec<Value> = reg.states.iter().map(|s| row(s, "step")).collect();
    let stages: Vec<Value> = reg
        .stages
        .iter()
        .map(|a| {
            let mut o = row(a.at("id"), "stage");
            put(&mut o, "from", a.at("from").clone());
            put(&mut o, "to", a.at("to").clone());
            put(
                &mut o,
                "moves_24h",
                ev.at("arrows").at(&a.at("id").text()).clone(),
            );
            o
        })
        .collect();
    let rec = &r.record;
    let drift = match (&r.items, rec) {
        (Some(a), Value::Obj(_)) => {
            let mut placed: HashMap<String, &Value> = HashMap::new();
            for s in rec.at("steps").items() {
                for i in s.or("items", &Value::Arr(Vec::new())).items() {
                    placed.insert(i.text(), s.at("step"));
                }
            }
            let state: HashMap<String, &Value> = a
                .iter()
                .map(|x| (x.at("slug").text(), x.at("state")))
                .collect();
            let since = rec.or("items_since", &Value::Null);
            let since = if since.truthy() {
                since.clone()
            } else {
                st("~")
            };
            let apart = a
                .iter()
                .filter(
                    |x| match x.at("slug").as_str().and_then(|k| placed.get(k)) {
                        Some(s) if s.truthy() => *s != x.at("state"),
                        _ => {
                            let q = x.or("queued", &Value::Null);
                            let q = if q.truthy() { q.clone() } else { st("") };
                            json::cmp(&q, &since) != Ordering::Less
                        }
                    },
                )
                .count();
            let gone = placed
                .keys()
                .filter(|k| matches!(state.get(k.as_str()), None | Some(Value::Null)))
                .count();
            num((apart + gone) as f64)
        }
        _ => Value::Null,
    };
    let inbox_open = rec
        .at("steps")
        .items()
        .iter()
        .filter(|s| s.at("step").as_str() == Some("inbox"))
        .find_map(|s| s.at("open").as_f64());
    let inbox_drift = match (inbox_open, &r.inbox) {
        (Some(o), Some(i)) => num((o - i.len() as f64).abs()),
        _ => Value::Null,
    };
    let all: Vec<&Value> = rows.iter().chain(&stages).collect();
    let id_of = |x: &Value| x.or("step", x.at("stage")).clone();
    let score_of = |x: &Value| x.at("score").as_f64();
    // stopped first, the largest score first (none reads as 0), then the largest score past 1
    let by_score = |verdict: &str| {
        let mut v: Vec<&Value> = (all.iter().copied())
            .filter(|x| x.at("verdict").as_str() == Some(verdict))
            .collect();
        v.sort_by(|a, b| {
            let k = |x: &Value| -score_of(x).unwrap_or(0.0);
            k(a).partial_cmp(&k(b)).unwrap_or(Ordering::Equal)
        });
        v
    };
    let worst = by_score("stopped")
        .into_iter()
        .chain(by_score("over"))
        .next();
    let bottleneck = rows
        .iter()
        .filter(|x| x.at("ratio").as_f64().is_some_and(|r| r > 1.0))
        .fold(None::<&Value>, |best, x| match best {
            Some(b) if json::cmp(x.at("ratio"), b.at("ratio")) == Ordering::Less => Some(b),
            _ => Some(x),
        })
        .map_or(Value::Null, |x| {
            obj(vec![
                ("step", x.at("step").clone()),
                ("age_p90_min", x.at("age_p90_min").clone()),
                ("bound", x.at("bound").clone()),
                ("ratio", x.at("ratio").clone()),
            ])
        });
    let headline = worst.map_or(Value::Null, |w| {
        let id = id_of(w);
        let of = match (score_of(w), w.at("measure_bound").as_f64()) {
            (Some(s), Some(b)) => format!(" ({}% of {})", json::num((s * 100.0).round()), mdur(b)),
            _ => String::new(),
        };
        let measure = w.at("measure").as_f64();
        let md = || measure.map(mdur).unwrap_or_else(|| "null".into());
        let m = match id.as_str() {
            Some("dispatch") => match measure {
                None => format!("stopped{of}"),
                Some(_) if w.at("verdict").as_str() == Some("stopped") => {
                    format!("stopped {}{of}", md())
                }
                Some(_) => format!("held {}{of}", md()),
            },
            Some("intake") => format!("stopped {}{of}", md()),
            _ => format!("age p90 {}{of}", md()),
        };
        let y = match w.at("held") {
            h if h.truthy() => Some(h.text()),
            _ => w
                .at("why")
                .items()
                .iter()
                .find(|x| x.at("reason").as_str() != Some("runnable"))
                .map(|x| format!("{} ({})", x.at("reason").text(), x.at("n").text())),
        };
        let clears = w.at("clears");
        let text = format!(
            "{}, {m}{}.{}",
            id.text(),
            y.map_or(String::new(), |y| format!(": {y}")),
            if clears.truthy() {
                format!(" {}.", clears.text())
            } else {
                String::new()
            }
        );
        obj(vec![
            ("step", id),
            ("verdict", w.at("verdict").clone()),
            ("score", w.at("score").clone()),
            ("text", Value::Str(text)),
        ])
    });
    let q = rows
        .iter()
        .find(|x| x.at("step").as_str() == Some("queued"))
        .map_or(Value::Null, |x| x.at("wip").clone());
    let gates = r
        .ingest
        .as_ref()
        .map_or(Value::Null, |i| gates(&i.gates, t));
    let cap = r.cap.as_ref().map_or(Value::Null, |c| cap_today(c, t));
    let promo = r.ingest.as_ref().map_or(Value::Null, |i| {
        let mut p = promote(&i.promote, t, &r.low_water, &r.holder);
        put(&mut p, "queued", q);
        p
    });
    let stages = stages
        .into_iter()
        .map(|mut s| {
            match s.at("stage").as_str() {
                Some("dispatch") => put(&mut s, "gates", gates.clone()),
                Some("intake") => put(&mut s, "cap_today", cap.clone()),
                Some("promote") => put(&mut s, "promote_24h", promo.clone()),
                _ => {}
            }
            s
        })
        .collect();
    obj(vec![
        ("as_of", num(t as f64)),
        ("since", rec.at("since").clone()),
        ("items_since", rec.at("items_since").clone()),
        ("drift", drift),
        ("inbox_drift", inbox_drift),
        ("doors_24h", ev.at("doors").clone()),
        ("out_24h", ev.at("out").clone()),
        ("loops", ev.at("loops").clone()),
        ("exits", ev.at("exits").clone()),
        ("bottleneck", bottleneck),
        ("headline", headline),
        ("steps", Value::Arr(rows)),
        ("stages", Value::Arr(stages)),
    ])
}

/// pipeline_gates' `gates`: the work dispatch passed over, by gate. A row's or item's wait runs
/// from its `skipped` event to its next `skipped` at another gate or its next move; an item's
/// events join its row's through the event that names both.
fn gates(ev: &[(i64, Value)], t: i64) -> Value {
    let mut ev: Vec<&(i64, Value)> = ev.iter().collect();
    ev.sort_by_key(|(e, _)| *e);
    let mut row: HashMap<String, &Value> = HashMap::new();
    for (_, x) in &ev {
        if x.at("id").truthy() && x.at("item").truthy() {
            row.insert(x.at("item").text(), x.at("id"));
        }
    }
    let unit = |x: &Value| -> Value {
        if x.at("id").truthy() {
            return x.at("id").clone();
        }
        let item = x.or("item", &Value::Null);
        let k = if item.truthy() {
            item.text()
        } else {
            String::new()
        };
        match row.get(&k) {
            Some(r) if r.truthy() => (*r).clone(),
            _ => x.at("item").clone(),
        }
    };
    let mut keyed: Vec<(Value, &(i64, Value))> = ev.iter().map(|p| (unit(&p.1), *p)).collect();
    keyed.sort_by(|a, b| json::cmp(&a.0, &b.0));
    // (gate, since, end)
    let mut spans: Vec<(String, i64, Option<i64>)> = Vec::new();
    let mut i = 0;
    while i < keyed.len() {
        let mut open: Option<(String, i64)> = None;
        let mut j = i;
        while j < keyed.len() && json::cmp(&keyed[j].0, &keyed[i].0) == Ordering::Equal {
            let (e, x) = keyed[j].1;
            let g = (x.at("action").as_str() == Some("skipped")).then(|| {
                let why = x.at("why").as_str().unwrap_or("");
                why.strip_prefix("gate=")
                    .map(|r| &r[..r.find(' ').unwrap_or(r.len())])
                    .filter(|g| !g.is_empty())
                    .unwrap_or("unrecorded")
                    .to_string()
            });
            let same = matches!((&g, &open), (Some(g), Some((o, _))) if g == o);
            if !same {
                if let Some((o, since)) = open.take() {
                    spans.push((o, since, Some(*e)));
                }
                open = g.map(|g| (g, *e));
            }
            j += 1;
        }
        if let Some((o, since)) = open {
            spans.push((o, since, None));
        }
        i = j;
    }
    spans.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    let mut out: Vec<(String, Vec<f64>, Vec<f64>)> = Vec::new();
    for (g, since, end) in spans {
        if out.last().is_none_or(|x| x.0 != g) {
            out.push((g, Vec::new(), Vec::new()));
        }
        let last = out.last_mut().expect("pushed above");
        match end {
            None => last.1.push(mins(t, since as f64)),
            Some(end) if end > t - DAY => last.2.push(((end - since) as f64 / 60.0).floor()),
            Some(_) => {}
        }
    }
    let mut out: Vec<(String, Vec<f64>, Vec<f64>)> = out
        .into_iter()
        .filter(|(_, open, w)| !open.is_empty() || !w.is_empty())
        .collect();
    out.sort_by(|a, b| {
        b.1.len()
            .cmp(&a.1.len())
            .then(b.2.len().cmp(&a.2.len()))
            .then_with(|| a.0.as_bytes().cmp(b.0.as_bytes()))
    });
    Value::Arr(
        out.into_iter()
            .map(|(g, open, w)| {
                obj(vec![
                    ("gate", Value::Str(g)),
                    ("held", num(open.len() as f64)),
                    ("oldest_min", max_of(&open)),
                    ("ended_24h", num(w.len() as f64)),
                    ("wait_p50_min", pct_index(&w, 0.5)),
                    ("wait_p90_min", pct_index(&w, 0.9)),
                ])
            })
            .collect(),
    )
}

/// pipeline_gates' `cap_today`: today's local counts from `notes ingest cap`, most refused first.
fn cap_today(rows: &[Value], t: i64) -> Value {
    let day = Value::Str(clock::local_day(t));
    let mut rows: Vec<Value> = rows
        .iter()
        .filter(|x| matches!(x, Value::Obj(_)) && x.at("date") == &day)
        .map(|x| {
            obj(vec![
                ("project", x.at("project").clone()),
                ("admitted", x.at("admitted").clone()),
                ("refused", x.at("refused").clone()),
            ])
        })
        .collect();
    let neg = |x: &Value| x.at("refused").as_f64().map_or(Value::Null, |n| num(-n));
    rows.sort_by(|a, b| {
        json::cmp(&neg(a), &neg(b)).then_with(|| json::cmp(a.at("project"), b.at("project")))
    });
    let sum = |k: &str| num(rows.iter().filter_map(|x| x.at(k).as_f64()).sum());
    obj(vec![
        ("date", day.clone()),
        ("admitted", sum("admitted")),
        ("refused", sum("refused")),
        ("rows", Value::Arr(rows.clone())),
    ])
}

/// jq's `map(.id) | unique | length`.
fn distinct(xs: &[&Value]) -> usize {
    let mut ids: Vec<&Value> = xs.iter().map(|x| x.at("id")).collect();
    ids.sort_by(|a, b| json::cmp(a, b));
    ids.dedup_by(|a, b| json::cmp(a, b) == Ordering::Equal);
    ids.len()
}

/// pipeline_gates' `promote_24h`, before the queued step's wip is added.
fn promote(ev: &[(i64, Value)], t: i64, low_water: &Value, holder: &str) -> Value {
    let with = |a: &str| -> Vec<&Value> {
        ev.iter()
            .filter(|(_, x)| x.at("action").as_str() == Some(a))
            .map(|(_, x)| x)
            .collect()
    };
    let p: Vec<&(i64, Value)> = ev
        .iter()
        .filter(|(_, x)| x.at("action").as_str() == Some("promoted"))
        .collect();
    let blank = Value::Str(String::new());
    let mut boards: Vec<(Value, usize)> = Vec::new();
    let mut froms: Vec<Value> = p
        .iter()
        .map(|(_, x)| x.or("from", &blank).clone())
        .collect();
    froms.sort_by(json::cmp);
    for f in froms {
        match boards.last_mut() {
            Some((b, n)) if json::cmp(b, &f) == Ordering::Equal => *n += 1,
            _ => boards.push((f, 1)),
        }
    }
    boards.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| json::cmp(&a.0, &b.0)));
    let unrec = Value::Str("unrecorded".into());
    let mut why: Vec<(Value, Value, &Value)> = ev
        .iter()
        .filter(|(_, x)| x.at("action").as_str() != Some("promoted"))
        .map(|(_, x)| {
            let w = match x.or("why", &unrec) {
                Value::Str(s) => Value::Str(json::head(s, 80).to_string()),
                w => w.clone(),
            };
            (x.at("action").clone(), w, x)
        })
        .collect();
    why.sort_by(|a, b| json::cmp(&a.0, &b.0).then_with(|| json::cmp(&a.1, &b.1)));
    let mut top: Vec<(Value, Value, Vec<&Value>)> = Vec::new();
    for (a, w, x) in why {
        match top.last_mut() {
            Some((ta, tw, xs)) if json::cmp(ta, &a).is_eq() && json::cmp(tw, &w).is_eq() => {
                xs.push(x)
            }
            _ => top.push((a, w, vec![x])),
        }
    }
    let mut top: Vec<(Value, Value, usize)> = top
        .into_iter()
        .map(|(a, w, xs)| (a, w, distinct(&xs)))
        .collect();
    top.sort_by(|a, b| {
        b.2.cmp(&a.2)
            .then_with(|| json::cmp(&a.0, &b.0))
            .then_with(|| json::cmp(&a.1, &b.1))
    });
    obj(vec![
        ("promoted", num(p.len() as f64)),
        ("held", num(distinct(&with("held")) as f64)),
        ("refused", num(distinct(&with("refused")) as f64)),
        (
            "last_min",
            p.iter()
                .map(|(e, _)| *e)
                .max()
                .map_or(Value::Null, |e| num(mins(t, e as f64))),
        ),
        (
            "by_board",
            Value::Arr(
                boards
                    .into_iter()
                    .take(4)
                    .map(|(b, n)| obj(vec![("project", b), ("n", num(n as f64))]))
                    .collect(),
            ),
        ),
        (
            "why_top",
            Value::Arr(
                top.into_iter()
                    .take(3)
                    .map(|(a, w, n)| obj(vec![("action", a), ("why", w), ("n", num(n as f64))]))
                    .collect(),
            ),
        ),
        ("low_water", low_water.clone()),
        (
            "holder",
            if holder.is_empty() {
                Value::Null
            } else {
                st(holder)
            },
        ),
    ])
}

/// Where pipeline-json reads each source chain.sh gathered; None for one it could not read.
pub struct Sources<'a> {
    pub t: i64,
    pub registry: &'a Path,
    /// kpi-thresholds as one JSON object
    pub limits: &'a Path,
    pub profile: &'a str,
    pub ingest: Option<&'a Path>,
    /// the runner confs (LEDGER_CONF_DIR), whose NAMEs are ingest_flow's runner doors
    pub conf_dir: Option<&'a Path>,
    /// the intake runner's agent-proof state (BENCH_INTAKE_DIR) and how many pass lines to read
    pub intake_dir: Option<&'a str>,
    pub intake_tail: usize,
    pub stopped: Option<&'a Path>,
    pub items: Option<&'a Path>,
    pub done: Option<&'a Path>,
    pub feed: Option<&'a Path>,
    pub record: Option<&'a Path>,
    pub verdicts: Option<&'a Path>,
    pub headroom: Option<&'a Path>,
    pub passes: Option<&'a Path>,
    pub cap: Option<&'a Path>,
    pub low_water: Option<f64>,
    pub holder: &'a str,
}

fn read(p: &Path) -> Option<String> {
    let bytes = std::fs::read(p).ok()?;
    Some(
        String::from_utf8(bytes)
            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()),
    )
}

/// Every JSON value of a file; None when it cannot be read or is not JSON (a failed `jq -s`).
fn all(p: Option<&Path>) -> Option<Vec<Value>> {
    board::values(p?).ok()
}

/// The file's first value that `keep` takes (`jq -ce 'select(...)'` then `[0]`); null when none
/// does or the file is not JSON throughout.
fn first_where(p: Option<&Path>, keep: fn(&Value) -> bool) -> Value {
    all(p)
        .and_then(|vs| vs.into_iter().find(keep))
        .unwrap_or(Value::Null)
}

/// The runner names ingest_flow counts as doors: each conf's first `NAME=`, else its file name.
fn runners(dir: Option<&Path>) -> HashSet<String> {
    let Some(entries) = dir.and_then(|d| std::fs::read_dir(d).ok()) else {
        return HashSet::new();
    };
    entries
        .filter_map(|e| {
            let name = e.ok()?.file_name().into_string().ok()?;
            let stem = name
                .strip_suffix(".conf")
                .filter(|_| !name.starts_with('.'))?;
            let text = read(&dir?.join(&name)).unwrap_or_default();
            let n = text
                .lines()
                .find_map(|l| l.strip_prefix("NAME="))
                .unwrap_or("");
            Some(if n.is_empty() {
                stem.to_string()
            } else {
                n.to_string()
            })
        })
        .collect()
}

/// A file's text as `$(cat f)` holds it: trailing newlines cut.
fn trimmed(p: &Path) -> Option<String> {
    read(p).map(|s| s.trim_end_matches('\n').to_string())
}

/// intake_passes over the runner's state dir; null when its log cannot be read or holds no pass
/// line (the grep in the old pipe failed it).
fn intake_at(dir: Option<&str>, tail: usize, t: i64) -> Value {
    let Some(d) = dir else { return Value::Null };
    let Some(log) = read(&Path::new(d).join("activity.log")) else {
        return Value::Null;
    };
    if !log.split('\n').any(|l| l.contains(" outcome=")) {
        return Value::Null;
    }
    let since = trimmed(&Path::new(d).join("held_since"))
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse::<f64>().ok());
    let why = trimmed(&Path::new(d).join("held_why")).unwrap_or_default();
    let s = IntakeState {
        log: &log,
        since,
        why: &why,
        name: d.rsplit('/').next().unwrap_or(d),
        tail,
    };
    intake(&s, t)
}

/// The dispatch pass record's lines of the 24h before t, each with its epoch.
fn passes_at(p: Option<&Path>, t: i64) -> Option<Vec<(i64, Value)>> {
    let text = read(p?)?;
    Some(
        text.split('\n')
            .filter_map(json::parse)
            .filter(|v| matches!(v, Value::Obj(_)))
            .filter_map(|v| Some((epoch(v.at("ts"))?, v)))
            .filter(|(e, _)| *e > t - DAY)
            .collect(),
    )
}

/// pipeline_json: the snapshot over what chain.sh gathered, or why the registry cannot be read.
pub fn json(src: &Sources) -> Result<Value, String> {
    let bad = || {
        format!(
            "pipeline: the stage registry {} cannot be read, so there are no steps to count",
            src.registry.display()
        )
    };
    let reg = match board::values(src.registry).map_err(|_| bad())?.as_slice() {
        [r] => registry(r).ok_or_else(bad)?,
        _ => return Err(bad()),
    };
    let t = src.t;
    let feed = first_where(src.feed, |v| matches!(v.at("rows"), Value::Arr(_)));
    let inbox = match feed.at("inbox").at("lines") {
        Value::Arr(l) => Some(l.iter().map(|x| x.at("text").clone()).collect()),
        _ => None,
    };
    let reads = Reads {
        t,
        runners: runners(src.conf_dir),
        ingest: src.ingest.and_then(read).map(|text| read_ingest(&text, t)),
        intake: intake_at(src.intake_dir, src.intake_tail, t),
        limits: board::first(src.limits).unwrap_or(Value::Null),
        stop: first_where(src.stopped, |v| matches!(v, Value::Obj(_))),
        items: all(src.items),
        done: all(src.done),
        rows: match feed.at("rows") {
            Value::Arr(r) => Some(r.clone()),
            _ => None,
        },
        inbox,
        backlog: Some(feed.at("totals").at("backlog"))
            .filter(|v| v.as_f64().is_some())
            .map_or(Value::Null, Value::clone),
        record: first_where(src.record, |v| matches!(v.at("steps"), Value::Arr(_))),
        verdicts: all(src.verdicts),
        headroom: first_where(src.headroom, |v| matches!(v, Value::Obj(_))),
        passes: passes_at(src.passes, t),
        profile: src.profile.to_string(),
        cap: all(src.cap),
        low_water: or_null(src.low_water),
        holder: src.holder.to_string(),
    };
    Ok(snapshot(&reg, &reads))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_takes_the_offset_after_the_seconds() {
        let e = |s: &str| epoch(&Value::Str(s.into()));
        assert_eq!(e("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(e("1970-01-01T01:00:00+01:00"), Some(0));
        assert_eq!(e("1970-01-01T00:00:00.123-0130"), Some(5400));
        assert_eq!(e("1970-01-01T00:00:00"), Some(0));
        assert_eq!(e("1970-1-1T0:0:0.12345Z"), None);
        assert_eq!(e(""), None);
        assert_eq!(epoch(&Value::Null), None);
    }

    #[test]
    fn mdur_and_tally_read_as_the_entry_wrote_them() {
        assert_eq!(mdur(9.7), "9m");
        assert_eq!(mdur(64.0), "1h04m");
        assert_eq!(mdur(3060.0), "2d3h");
        let t = tally(["b", "a", "b", "c", "d"].iter().map(|s| st(s)).collect());
        assert_eq!(
            t.to_json(),
            r#"[{"reason":"b","n":2},{"reason":"a","n":1},{"reason":"c","n":1}]"#
        );
    }

    #[test]
    fn out_kind_reads_the_moved_drops() {
        let k = |why: &str| out_kind(&obj(vec![("action", st("dropped")), ("why", st(why))]));
        assert_eq!(k("dup: ar-1"), Some("dup"));
        assert_eq!(k("dropped: moved to ar-2"), Some("moved"));
        assert_eq!(k("dropped: movedx"), Some("dropped"));
        assert_eq!(k("dropped: kept in agent/improvements.md"), Some("moved"));
        assert_eq!(k("dropped: on the human sheet"), Some("moved"));
        assert_eq!(k("dropped: it was sent to the lab"), Some("moved"));
        assert_eq!(k("dropped: resent to the lab"), Some("dropped"));
        assert_eq!(k("stale"), Some("dropped"));
    }

    #[test]
    fn hold_kind_reads_the_first_word() {
        assert_eq!(hold_kind("hold:after ar-1"), "after");
        assert_eq!(hold_kind("judge (2026)"), "judge");
        assert_eq!(hold_kind("hold: x"), "hold");
        assert_eq!(hold_kind("(x)"), "held");
    }

    #[test]
    fn registry_refuses_a_spec_with_no_action_and_two_ids() {
        let reg = |s: &str| registry(&json::parse(s).expect("json")).is_some();
        let ok = r#"{"states":[{"id":"inbox"}],"arrows":[{"id":"a","from":"x","to":"y","ledger":{"stage":"intake","forward":[{"action":"added"}]}}],"loops":[{"id":"l","ledger":{"stage":"s","action":"x","where":{"by":["a"]}}}]}"#;
        assert!(reg(ok));
        assert!(!reg(r#"{"states":[],"arrows":[]}"#));
        assert!(!reg(&ok.replace(r#""action":"x""#, r#""action":1"#)));
        assert!(!reg(&ok.replace(r#""by":["a"]"#, r#""by":"a""#)));
        assert!(!reg(&ok.replace(
            r#""loops":[{"id":"l""#,
            r#""exits":[{"id":"e","ledger":{"stage":"s","action":"x"}},{"id":"e""#
        )));
    }

    #[test]
    fn gates_close_a_wait_on_the_next_move() {
        let ev = |e: i64, a: &str, why: &str| {
            (
                e,
                obj(vec![
                    ("id", st("ar-1")),
                    ("action", st(a)),
                    ("why", st(why)),
                    ("stage", st("dispatch")),
                ]),
            )
        };
        let g = gates(
            &[
                ev(0, "skipped", "gate=judge x"),
                ev(60, "skipped", "gate=judge y"),
                ev(600, "started", ""),
            ],
            3600,
        );
        assert_eq!(
            g.to_json(),
            r#"[{"gate":"judge","held":0,"oldest_min":null,"ended_24h":1,"wait_p50_min":10,"wait_p90_min":10}]"#
        );
    }
}
