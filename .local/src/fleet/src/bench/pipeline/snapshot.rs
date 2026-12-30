//! The snapshot hub-core and the sampler read, as `jq -c` printed it: a row per step and stage
//! scored against its bound, the record's drift, the bottleneck and the headline.

use super::gates::{gates, promote};
use super::ingest::{flow, Reg};
use super::steps::{events, steps_now, Reads, Step};
use super::{inbox, max_of, min_since, num, or_null, st};
use fleet_base::json::{self, Value};
use std::cmp::Ordering;
use std::collections::HashMap;

/// The pipeline record's flow fields each row carries, in the order it prints them.
const FLOW_KEYS: [&str; 6] = [
    "in_1h",
    "out_1h",
    "in_24h",
    "out_24h",
    "dwell_p50_min",
    "dwell_p90_min",
];

/// The minutes the intake runner may sit stopped.
const INTAKE_STOPPED_MAX_MIN: f64 = 360.0; // limit(size): bounds what the watch names, three of the runner's two-hourly passes; no work waits on it

/// The minutes a step's age p90 may reach before it scores over, 1.5 times the p90 it ran at. They
/// rank the Flow page's rows and its bottleneck; what is red is each item's own watch (pr-stranded,
/// shepherd-stuck, queue-starved).
fn step_age_bound(step: &str) -> Option<f64> {
    match step {
        "inbox" => inbox::late_min(),
        "running" => Some(8580.0),
        "review" => Some(7680.0),
        _ => None,
    }
}

/// What every step and stage row reads.
struct Ctx<'a> {
    r: &'a Reads,
    now: HashMap<&'static str, Step>,
    /// the pipeline record's steps by name
    flows: HashMap<String, &'a Value>,
    /// the dispatch hold's minutes: 0 with headroom and no hold, None with neither
    held_min: Option<f64>,
    blank: Step,
    empty: Value,
}

impl<'a> Ctx<'a> {
    fn new(r: &'a Reads) -> Self {
        let held_min = match r.stop.at("since") {
            Value::Null => (r.headroom != Value::Null).then_some(0.0),
            s => s.as_f64().map(|s| min_since(r.t, s)),
        };
        let flows = (r.record.at("steps").items().iter())
            .map(|s| (s.at("step").text(), s))
            .collect();
        let blank = Step {
            n: Value::Null,
            ages: Vec::new(),
            why: Value::Null,
        };
        Ctx {
            r,
            now: steps_now(r),
            flows,
            held_min,
            blank,
            empty: Value::Obj(Vec::new()),
        }
    }
}

/// x / b to two places for a bound over 0, else null.
fn ratio(x: Option<f64>, b: Option<f64>) -> Value {
    match (x, b) {
        (Some(x), Some(b)) if b > 0.0 => num((x / b * 100.0).round() / 100.0),
        _ => Value::Null,
    }
}

/// A row's measure and its bound: the dispatch hold's and the starved minutes, the intake runner's
/// stopped minutes and their limit, else the age p90 (0 for an empty step) and the step's bound.
fn measure(c: &Ctx, id: &str, w: &Step, p90: &Value, bound: Option<f64>) -> (Value, Value) {
    let r = c.r;
    match id {
        "dispatch" => (or_null(c.held_min), r.headroom.at("starved_min").clone()),
        "intake" => (
            r.intake.at("stopped_min").clone(),
            num(INTAKE_STOPPED_MAX_MIN),
        ),
        _ => (
            match (p90, &w.n) {
                (Value::Null, n) if n.as_f64() == Some(0.0) => num(0.0),
                (p, _) => p.clone(),
            },
            or_null(bound),
        ),
    }
}

fn verdict(c: &Ctx, id: &str, score: &Value) -> &'static str {
    let stopped = (id == "dispatch" && c.r.stop != Value::Null)
        || (id == "intake" && c.r.intake.at("held") != &Value::Null);
    match score.as_f64() {
        _ if stopped => "stopped",
        None => "-",
        Some(x) if x >= 1.0 => "over",
        Some(x) if x >= 0.8 => "near",
        Some(_) => "ok",
    }
}

/// `v` where `on`, else null.
fn when(on: bool, v: &Value) -> Value {
    if on {
        v.clone()
    } else {
        Value::Null
    }
}

/// The work-minutes a step held over 24h: the record's minutes of what left it, plus each age
/// still in it cut to a day; null with either unread (the intake step and a step whose source did
/// not read carry no ages).
fn work_min(c: &Ctx, id: &str, f: &Value) -> Value {
    let (Some(left), Some(w)) = (f.at("left_work_min_24h").as_f64(), c.now.get(id)) else {
        return Value::Null;
    };
    if id == "intake" {
        return Value::Null;
    }
    num(left + w.ages.iter().map(|a| a.min(1440.0)).sum::<f64>())
}

/// One step's or stage's row: its WIP and ages, the record's flow, and its score against its bound.
fn row(c: &Ctx, s: &Value, kind: &str) -> Value {
    let (r, id) = (c.r, s.as_str().unwrap_or(""));
    let w = c.now.get(id).unwrap_or(&c.blank);
    let f = (c.flows.get(&s.text()).copied())
        .filter(|f| f.truthy())
        .unwrap_or(&c.empty);
    let bound = step_age_bound(id);
    let p90 = json::pct_of(w.ages.clone(), 90);
    let (m, b) = measure(c, id, w, &p90, bound);
    let score = ratio(m.as_f64(), b.as_f64());
    let rat = ratio(p90.as_f64(), bound);
    let v = verdict(c, id, &score);
    let why = if w.why.truthy() {
        w.why.clone()
    } else {
        Value::Arr(Vec::new())
    };
    let mut kv = vec![
        (kind, s.clone()),
        ("wip", w.n.clone()),
        ("age_p50_min", json::pct_of(w.ages.clone(), 50)),
        ("age_p90_min", p90),
        ("oldest_min", max_of(&w.ages)),
    ];
    kv.extend(FLOW_KEYS.map(|k| (k, f.at(k).clone())));
    kv.extend([
        ("work_min_24h", work_min(c, id, f)),
        ("bound", or_null(bound)),
        ("ratio", rat),
        ("measure", m),
        ("measure_bound", b),
        ("score", score),
        ("verdict", st(v)),
        ("why", why),
        ("clears", when(id == "dispatch", r.stop.at("clears"))),
        ("problems_n", f.at("problems_n").clone()),
        (
            "problems",
            f.or("problems", &Value::Arr(Vec::new())).clone(),
        ),
        (
            "blocked",
            when(id == "queued" && r.stop != Value::Null, r.stop.at("line")),
        ),
    ]);
    let mut o = Value::obj(kv);
    if id == "dispatch" {
        o.put("held", r.stop.or("why", r.headroom.at("held")).clone());
        o.put("held_kind", r.headroom.at("held_kind").clone());
    } else if id == "intake" {
        o.put("held", r.intake.at("held").clone());
    }
    o
}

/// An arrow's row: a step row keyed `stage`, its ends and its forward moves over 24h.
fn stage_row(c: &Ctx, a: &Value, ev: &Value) -> Value {
    let mut o = row(c, a.at("id"), "stage");
    o.put("from", a.at("from").clone());
    o.put("to", a.at("to").clone());
    let moves = ev.at("arrows").at(&a.at("id").text()).clone();
    o.put("moves_24h", moves);
    o
}

/// How many queue items the record places at another step than theirs (or that it never placed,
/// queued since its items_since), plus the ones it places that the queue no longer holds.
fn drift(r: &Reads) -> Value {
    let (Some(a), rec @ Value::Obj(_)) = (&r.items, &r.record) else {
        return Value::Null;
    };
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

/// The row the headline names: a stopped one, else an over one, the largest score first (none
/// reads as 0).
fn worst<'v>(all: &[&'v Value]) -> Option<&'v Value> {
    let by_score = |verdict: &str| {
        let mut v: Vec<&Value> = (all.iter().copied())
            .filter(|x| x.at("verdict").as_str() == Some(verdict))
            .collect();
        v.sort_by(|a, b| {
            let k = |x: &Value| -x.at("score").as_f64().unwrap_or(0.0);
            k(a).partial_cmp(&k(b)).unwrap_or(Ordering::Equal)
        });
        v
    };
    by_score("stopped")
        .into_iter()
        .chain(by_score("over"))
        .next()
}

/// The step whose age p90 is furthest past its bound, the last of equals.
fn bottleneck_of(rows: &[Value]) -> Value {
    rows.iter()
        .filter(|x| x.at("ratio").as_f64().is_some_and(|r| r > 1.0))
        .fold(None::<&Value>, |best, x| match best {
            Some(b) if json::cmp(x.at("ratio"), b.at("ratio")) == Ordering::Less => Some(b),
            _ => Some(x),
        })
        .map_or(Value::Null, |x| {
            Value::obj(vec![
                ("step", x.at("step").clone()),
                ("age_p90_min", x.at("age_p90_min").clone()),
                ("bound", x.at("bound").clone()),
                ("ratio", x.at("ratio").clone()),
            ])
        })
}

/// The worst row in one line: its step, measure against its bound, why and what clears it.
fn headline_of(w: &Value) -> Value {
    let id = w.or("step", w.at("stage")).clone();
    let dur = |x: f64| agent_core::fmt::dur_min(Some(x.floor() as i64));
    let of = match (w.at("score").as_f64(), w.at("measure_bound").as_f64()) {
        (Some(s), Some(b)) => format!(" ({}% of {})", json::num((s * 100.0).round()), dur(b)),
        _ => String::new(),
    };
    // a stopped step with no age reads "stopped", where the old jq's mdur failed the whole snapshot
    let measure = w.at("measure").as_f64();
    let md = measure.map_or(String::new(), |m| format!(" {}", dur(m)));
    let m = match id.as_str() {
        Some("dispatch") if measure.is_some() && w.at("verdict").as_str() != Some("stopped") => {
            format!("held{md}{of}")
        }
        Some("dispatch" | "intake") => format!("stopped{md}{of}"),
        _ => format!("age p90{md}{of}"),
    };
    let y = match w.at("held") {
        h if h.truthy() => Some(h.text()),
        _ => (w.at("why").items().first())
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
    Value::obj(vec![
        ("step", id),
        ("verdict", w.at("verdict").clone()),
        ("score", w.at("score").clone()),
        ("text", Value::Str(text)),
    ])
}

/// The stages with their extra counts: the dispatch stage's gates and the promote stage's 24h with
/// the queued step's wip.
fn with_counts(stages: Vec<Value>, r: &Reads, rows: &[Value]) -> Vec<Value> {
    let q = (rows.iter())
        .find(|x| x.at("step").as_str() == Some("queued"))
        .map_or(Value::Null, |x| x.at("wip").clone());
    let ing = r.ingest.as_ref();
    let gates = ing.map_or(Value::Null, |i| gates(&i.gates, r.t));
    let promo = ing.map_or(Value::Null, |i| {
        let mut p = promote(&i.promote, r.t, &r.holder);
        p.put("queued", q);
        p
    });
    let add = |mut s: Value| {
        match s.at("stage").as_str() {
            Some("dispatch") => s.put("gates", gates.clone()),
            Some("promote") => s.put("promote_24h", promo.clone()),
            _ => {}
        }
        s
    };
    stages.into_iter().map(add).collect()
}

/// The pipeline snapshot, as `jq -c` printed it.
pub(super) fn snapshot(reg: &Reg, r: &Reads) -> Value {
    let ev = (r.ingest.as_ref()).map_or(Value::Null, |i| flow(&i.flow, reg, &r.runners));
    let c = Ctx::new(r);
    let rows: Vec<Value> = reg.states.iter().map(|s| row(&c, s, "step")).collect();
    let stages: Vec<Value> = reg.stages.iter().map(|a| stage_row(&c, a, &ev)).collect();
    let all: Vec<&Value> = rows.iter().chain(&stages).collect();
    let headline = worst(&all).map_or(Value::Null, headline_of);
    let stages = with_counts(stages, r, &rows);
    let rec = &r.record;
    Value::obj(vec![
        ("as_of", num(r.t as f64)),
        ("since", rec.at("since").clone()),
        ("items_since", rec.at("items_since").clone()),
        ("drift", drift(r)),
        ("doors_24h", ev.at("doors").clone()),
        ("out_24h", ev.at("out").clone()),
        ("loops", ev.at("loops").clone()),
        ("exits", ev.at("exits").clone()),
        ("bottleneck", bottleneck_of(&rows)),
        ("headline", headline),
        (
            "inbox_late",
            inbox::late(r.inbox.as_deref(), &events(r), r.t, inbox::late_min()),
        ),
        ("steps", Value::Arr(rows)),
        ("stages", Value::Arr(stages)),
        ("lanes", rec.or("lanes", &Value::Null).clone()),
    ])
}
