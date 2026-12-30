//! The stage registry and the ingest record: the registry check, the one pass over the record, the
//! 24h flow over it, and the intake runner's passes.

use super::{digits_n, epoch, num, tally};
use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::collections::HashSet;

/// The actions that end a wait at a dispatch gate: a start, a promotion, or the row or item
/// leaving the queue. A note on the row (item-set, tagged, edited) is not a move, so it leaves the
/// wait open.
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
const STEP_ACTIONS: [&str; 10] = [
    "added",
    "asked",
    "filed",
    "moved",
    "dup",
    "dropped",
    "refused",
    "left",
    "sweep-stopped",
    "land-failed",
];

fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// How an event left the board, or None for one that did not.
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

/// Who wrote an event: the human (writer "human" or none), a runner by its NAME, else a session.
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

/// The flow registry as the snapshot reads it.
pub(super) struct Reg {
    pub(super) states: Vec<Value>,
    /// {id, from, to}, the registry's arrows (pipeline.json keeps the `stages` key)
    pub(super) stages: Vec<Value>,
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

/// A spec's where and unless are null or objects of lists of strings, its has null or a list of
/// strings.
fn lists_ok(m: &Value) -> bool {
    prefix_map(m.at("where")) && prefix_map(m.at("unless")) && str_list(m.at("has"))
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
        && lists_ok(l);
    ok.then(|| Value::obj(vec![("id", id.clone()), ("ledger", l.clone())]))
}

fn unique_ids(xs: &[Value]) -> bool {
    let ids: HashSet<String> = xs.iter().map(|x| x.at("id").text()).collect();
    ids.len() == xs.len()
}

/// The registry's arrows as {id, from, to}, and as {id, stage, forward, distinct} for each whose
/// ledger names a stage and a forward list; None where jq would fail on one.
fn arrows_of(raw: &[Value]) -> Option<(Vec<Value>, Vec<Value>)> {
    let mut stages = Vec::new();
    let mut arrows = Vec::new();
    for a in raw {
        let l = field(a, "ledger")?;
        stages.push(Value::obj(vec![
            ("id", field(a, "id")?.clone()),
            ("from", a.at("from").clone()),
            ("to", a.at("to").clone()),
        ]));
        let fwd = field(l, "forward")?;
        if field(l, "stage")?.as_str().is_some() && matches!(fwd, Value::Arr(f) if !f.is_empty()) {
            arrows.push(Value::obj(vec![
                ("id", a.at("id").clone()),
                ("stage", l.at("stage").clone()),
                ("forward", fwd.clone()),
                ("distinct", l.at("distinct").clone()),
            ]));
        }
    }
    Some((stages, arrows))
}

/// The registry's list under `k`, None when it is not one.
fn list<'a>(r: &'a Value, k: &str) -> Option<&'a [Value]> {
    match field(r, k)? {
        Value::Arr(a) => Some(a),
        _ => None,
    }
}

/// The ledger specs of the loops or exits: none for null, None for a list with a bad spec.
fn specs(r: &Value, k: &str) -> Option<Vec<Value>> {
    match field(r, k)? {
        Value::Null => Some(Vec::new()),
        Value::Arr(a) => a.iter().map(ledger_spec).collect(),
        _ => None,
    }
}

/// A forward move's spec: a string action, with where, unless and has of strings.
fn fwd_ok(m: &Value) -> bool {
    field(m, "action").is_some_and(|a| a.as_str().is_some()) && lists_ok(m)
}

/// The registry's states, arrows and the ledger specs `flow` counts; None when it names no state,
/// has a state or arrow with no id, a spec that is not a stage and an action with lists of
/// strings, or two arrows, loops or exits with one id.
pub(super) fn registry(r: &Value) -> Option<Reg> {
    let states = list(r, "states")?
        .iter()
        .map(|s| field(s, "id").cloned())
        .collect::<Option<Vec<_>>>()?;
    let (stages, arrows) = arrows_of(list(r, "arrows")?)?;
    let (loops, exits) = (specs(r, "loops")?, specs(r, "exits")?);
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

/// The event's field is a string starting with one of `ps`.
fn starts(e: &Value, f: &str, ps: &Value) -> bool {
    e.at(f).as_str().is_some_and(|v| {
        ps.items()
            .iter()
            .any(|p| p.as_str().is_some_and(|p| v.starts_with(p)))
    })
}

/// The event carries the ledger spec's stage and action, each `where` field starts with one of its
/// prefixes, each `has` field is set and no `unless` field starts with one of its prefixes.
fn hit(e: &Value, stage: &Value, l: &Value) -> bool {
    let entries = |k: &str| match l.at(k) {
        Value::Obj(kv) => kv.as_slice(),
        _ => &[],
    };
    e.at("stage") == stage
        && e.at("action") == l.at("action")
        && entries("where").iter().all(|(f, ps)| starts(e, f, ps))
        && l.at("has").items().iter().all(|k| {
            let v = e.at(&k.text());
            !matches!(v, Value::Null) && v.as_str() != Some("")
        })
        && !entries("unless").iter().any(|(f, ps)| starts(e, f, ps))
}

/// What the ingest record holds for the snapshot, read in one pass.
pub(super) struct Ingest {
    /// every event of the 24h before t
    pub(super) flow: Vec<Value>,
    /// the intake and land-failed events, {ts, action, text, why}; None when a line the action
    /// cut kept is not JSON, as the slurping jq failed
    pub(super) steps: Option<Vec<Value>>,
    /// the events that start or end a wait at a dispatch gate, each with its epoch, up to t
    pub(super) gates: Vec<(i64, Value)>,
    /// the promote stage's events over the 24h before t, each with its epoch
    pub(super) promote: Vec<(i64, Value)>,
}

fn needles(actions: &[&str]) -> Vec<String> {
    actions
        .iter()
        .map(|a| format!("\"action\":\"{a}\""))
        .collect()
}

/// Adds a line's intake and land-failed events to `steps`; a line that is not all JSON objects
/// turns it to None, as the slurping jq failed. Returns the line's value when it holds exactly
/// one, so the caller need not parse it again.
fn keep_steps(line: &str, steps: &mut Option<Vec<Value>>) -> Option<Value> {
    let vals: Result<Vec<Value>, usize> = json::stream(line).map(|r| r.map(|(v, _)| v)).collect();
    let one = match &vals {
        Ok(v) if v.len() == 1 => Some(v[0].clone()),
        _ => None,
    };
    match (vals, steps.as_mut()) {
        (Ok(vals), Some(out)) => {
            for v in vals {
                if !matches!(v, Value::Obj(_)) {
                    *steps = None;
                    return one;
                }
                if v.at("stage").as_str() == Some("intake")
                    || v.at("action").as_str() == Some("land-failed")
                {
                    out.push(Value::obj(vec![
                        ("ts", v.at("ts").clone()),
                        ("action", v.at("action").clone()),
                        ("text", v.at("text").clone()),
                        ("why", v.at("why").clone()),
                    ]));
                }
            }
        }
        _ => *steps = None,
    }
    one
}

/// Reads the ingest record once for every count over it. The action and stage cuts are text
/// matches on the line; the date prefix two days back is the flow window's cheap first cut.
pub(super) fn read_ingest(text: &str, t: i64) -> Ingest {
    let day = clock::local_day(t - 2 * 86_400);
    let (gate_needles, step_needles) = (needles(&GATE_ENDS), needles(&STEP_ACTIONS));
    let mut ing = Ingest {
        flow: Vec::new(),
        steps: Some(Vec::new()),
        gates: Vec::new(),
        promote: Vec::new(),
    };
    for line in text.split_terminator('\n') {
        let kept = if step_needles.iter().any(|n| line.contains(n.as_str())) {
            keep_steps(line, &mut ing.steps)
        } else {
            None
        };
        let parsed = kept.or_else(|| json::parse(line));
        let Some(e) = parsed.as_ref().filter(|v| matches!(v, Value::Obj(_))) else {
            continue;
        };
        let at = std::cell::OnceCell::new();
        let ep = || *at.get_or_init(|| epoch(e.at("ts")));
        if let Some(ts) = e.at("ts").as_str() {
            if json::head(ts, 10) >= day.as_str() {
                let x = ep().unwrap_or(0);
                if x > t - 86_400 && x <= t {
                    ing.flow.push(e.clone());
                }
            }
        }
        if gate_needles.iter().any(|n| line.contains(n.as_str()))
            && (e.at("id").truthy() || e.at("item").truthy())
            && (e.at("action").as_str() != Some("skipped")
                || e.at("stage").as_str() == Some("dispatch"))
        {
            if let Some(x) = ep().filter(|&x| x <= t) {
                ing.gates.push((x, e.clone()));
            }
        }
        if line.contains("\"stage\":\"promote\"") && e.at("stage").as_str() == Some("promote") {
            if let Some(x) = ep().filter(|&x| x <= t && x > t - 86_400) {
                ing.promote.push((x, e.clone()));
            }
        }
    }
    ing
}

/// One {door, rows, lines} per writer, most first: rows it put on a board (an added row, or an
/// inbox line it filed), lines it put in an inbox, which triage later files under its own door.
fn doors(ev: &[Value], runners: &HashSet<String>) -> Value {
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
    let row = |(d, rows, lines): (String, usize, usize)| {
        Value::obj(vec![
            ("door", Value::Str(d)),
            ("rows", num(rows as f64)),
            ("lines", num(lines as f64)),
        ])
    };
    Value::Arr(by.into_iter().map(row).collect())
}

/// Each event counted by `out_kind`.
fn outs(ev: &[Value]) -> Value {
    let kinds = ["merged", "done", "dup", "moved", "dropped"];
    let mut out = [0usize; 5];
    for k in ev.iter().filter_map(out_kind) {
        if let Some(i) = kinds.iter().position(|x| *x == k) {
            out[i] += 1;
        }
    }
    Value::Obj(
        kinds
            .iter()
            .zip(out)
            .map(|(k, n)| (k.to_string(), num(n as f64)))
            .collect(),
    )
}

/// {id: n}, the events each loop's or exit's ledger names.
fn counts(ev: &[Value], specs: &[Value]) -> Value {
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
}

/// {id: n}, each arrow's forward moves only (its ledger `forward` list at its stage), counted
/// once per `distinct` field when it names one (dispatch starts an item more than once: 659 starts
/// were 491 items on 2026-12-02).
fn moves(ev: &[Value], reg: &Reg) -> Value {
    let n = |a: &Value| {
        let stage = a.at("stage");
        let moved = ev.iter().filter(|e| {
            e.at("stage") == stage && a.at("forward").items().iter().any(|m| hit(e, stage, m))
        });
        match a.at("distinct").as_str() {
            None => moved.count(),
            Some(f) => moved
                .map(|e| match e.at(f) {
                    k if !k.truthy() || k.as_str() == Some("") => {
                        format!("ts:{}", e.at("ts").text())
                    }
                    k => format!("id:{}", k.text()),
                })
                .collect::<HashSet<_>>()
                .len(),
        }
    };
    Value::Obj(
        (reg.arrows.iter())
            .map(|a| (a.at("id").text(), num(n(a) as f64)))
            .collect(),
    )
}

/// {doors, out, loops, exits, arrows} over the 24h of events.
pub(super) fn flow(ev: &[Value], reg: &Reg, runners: &HashSet<String>) -> Value {
    Value::obj(vec![
        ("doors", doors(ev, runners)),
        ("out", outs(ev)),
        ("loops", counts(ev, &reg.loops)),
        ("exits", counts(ev, &reg.exits)),
        ("arrows", moves(ev, reg)),
    ])
}

/// What the intake step reads from the runner's agent-proof state.
pub(super) struct IntakeState<'a> {
    /// its activity.log
    pub(super) log: &'a str,
    /// held_since, when it holds an epoch
    pub(super) since: Option<f64>,
    pub(super) why: &'a str,
    /// the runner's state dir name
    pub(super) name: &'a str,
    /// how many `outcome=` lines to read, the newest
    pub(super) tail: usize,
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

/// {why, stopped_min, held}: the intake runner's standing hold and how its passes ended over the
/// 24h before t.
pub(super) fn intake(s: &IntakeState, t: i64) -> Value {
    let lines: Vec<&str> = s
        .log
        .split('\n')
        .filter(|l| l.contains(" outcome="))
        .collect();
    let why = lines[lines.len().saturating_sub(s.tail)..]
        .iter()
        .filter_map(|l| pass_line(l))
        .filter(|(ts, _, _)| {
            epoch(&Value::Str(ts.to_string())).is_some_and(|e| e > t - 86_400 && e <= t)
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
    Value::obj(vec![
        ("why", tally(why)),
        ("stopped_min", num(stopped)),
        ("held", held),
    ])
}

#[cfg(test)]
mod tests {
    use super::super::st;
    use super::*;

    #[test]
    fn out_kind_reads_the_moved_drops() {
        let k = |why: &str| {
            out_kind(&Value::obj(vec![
                ("action", st("dropped")),
                ("why", st(why)),
            ]))
        };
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
}
