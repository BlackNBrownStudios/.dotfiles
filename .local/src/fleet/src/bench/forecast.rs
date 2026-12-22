//! fleet-bench forecast (native/epics_run.rs): when the live work should be done, and in what order.
//! `forecast` builds the one object forecast_json printed: each open phase of each live session on
//! the schedule (`schedule`), the fleet's all-done-by at both ends of the band (`fleet_finish`),
//! the drain against the last window's flow, the board rows queued behind, and the agent queue's
//! items placed on the dispatcher's slots (`qplace`). `text` prints it as `fleet-bench forecast`
//! does. The pace arithmetic it shares with `eta` (phase_s, basis_label, accuracy, pace_pick)
//! lives in sample.rs.

use super::flow;
use super::sample::{self, Cal, Pace};
use super::vals::{add, each, opt, round2};
use crate::clock;
use crate::json::{self, Value};
use crate::queue::writers::row_shaped;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

/// What forecast_json read: the clock, the window, the live rows and every file it slurped.
pub struct Input<'a> {
    pub t: i64,
    /// `BENCH_WINDOW_H`: hours of scores the slow ratio reads.
    pub win: f64,
    /// session_id -> the open phase names of its plan.
    pub names: &'a Value,
    /// The dispatch queue's rows, one JSON line each; "" when not asked for.
    pub queue: &'a str,
    /// The agent queue's items, one JSON line each; none when it could not be read.
    pub items: Option<&'a str>,
    /// slug -> the open phases of the plan an item names.
    pub iphases: &'a Value,
    /// The dispatcher's slot count, "" when unknown.
    pub slots: &'a str,
    /// The last window's flow, null when only the items are read.
    pub flow: &'a Value,
    pub pace: &'a Pace,
    pub cal: &'a Cal,
    /// The project map, null when there is none.
    pub map: &'a Value,
    pub live: &'a [Value],
    /// progress_pace: the progress rows that moved a session's phases.
    pub progress: &'a [Value],
    pub scores: &'a [Value],
}

/// The value at `floor((n - 1) * q)` of the sorted list.
fn pct(mut v: Vec<f64>, q: f64) -> Value {
    v.sort_by(|a, b| a.total_cmp(b));
    match v.len() {
        0 => Value::Null,
        n => Value::Num(v[((n - 1) as f64 * q).floor() as usize]),
    }
}

/// jq's `max` over values: the last largest in jq order, null of none.
pub(super) fn max_of<'a>(vs: impl Iterator<Item = &'a Value>) -> Value {
    vs.fold(None, |m: Option<&Value>, v| match m {
        Some(m) if json::cmp(v, m).is_lt() => Some(m),
        _ => Some(v),
    })
    .cloned()
    .unwrap_or(Value::Null)
}

/// The JQ_LIB `schedule`: each live session with phases left and an estimate, every open phase
/// given a p50 end (phase_s of its estimate) and a slow end (the raw phase_s times `slow`), in plan
/// order. A session past its ETA has its current phase due now and the rest after it.
pub fn schedule(live: &[Value], t: i64, slow: f64, names: &Value) -> Vec<Value> {
    let t = t as f64;
    let mut out = Vec::new();
    for r in live {
        let (total, done, est) = (r.at("phases_total"), r.at("phases_done"), r.at("eta"));
        if r.at("finished").truthy() || [total, done, est].contains(&&Value::Null) {
            continue;
        }
        let left = total.f() - done.f();
        if left <= 0.0 {
            continue;
        }
        let (p, s) = (
            sample::phase_s(est, false),
            sample::phase_s(est, true) * slow,
        );
        let made = est.at("made_epoch").f();
        let (p1, s1) = ((made + p).max(t), (made + s).max(t));
        let nm = match r.at("session_id") {
            Value::Str(sid) => names.at(sid),
            _ => &Value::Null,
        };
        let phases: Vec<Value> = (0..left.ceil() as i64)
            .map(|i| {
                let name = match flow::nth(nm, i as f64) {
                    n if n.truthy() => n.clone(),
                    _ => Value::Str(format!("phase {}", json::num(done.f() + i as f64 + 1.0))),
                };
                let i = i as f64;
                Value::obj(vec![
                    ("name", name),
                    ("p50", Value::Num((p1 + i * p).round())),
                    ("slow", Value::Num((s1 + i * s).round())),
                ])
            })
            .collect();
        let last = phases.last().cloned().unwrap_or(Value::Null);
        let mut row = Value::obj(
            super::sample::SESSION_KEYS
                .map(|k| (k, r.at(k).clone()))
                .into(),
        );
        row.put("left", Value::Num(left));
        row.put("late_min", r.at("late_min").clone());
        row.put("basis", sample::basis_label(est));
        row.put("phases", Value::Arr(phases));
        row.put("finish_p50", last.at("p50").clone());
        row.put("finish_slow", last.at("slow").clone());
        out.push(row);
    }
    out
}

/// The JQ_LIB `fleet_finish`: the median, p90 and last session finish at both ends of the band.
pub fn fleet_finish(sch: &[Value]) -> Vec<(&'static str, Value)> {
    let ends = |k: &str| -> Vec<f64> { sch.iter().map(|r| r.at(k).f()).collect() };
    let mut out = Vec::new();
    for (k, name) in [("finish_p50", "p50"), ("finish_slow", "slow")] {
        let v = ends(k);
        let (med, p90) = (
            sample::median(v.clone()).map(f64::floor),
            pct(v.clone(), 0.9),
        );
        let last = v.into_iter().reduce(f64::max);
        let keys: [&'static str; 3] = match name {
            "p50" => ["median_p50", "p90_p50", "last_p50"],
            _ => ["median_slow", "p90_slow", "last_slow"],
        };
        out.extend([(keys[0], opt(med)), (keys[1], p90), (keys[2], opt(last))]);
    }
    out
}

/// The non-empty lines of `s`, each one JSON value (`split("\n") | map(select(. != "") |
/// fromjson)`).
fn lines(s: &str, what: &str) -> Result<Vec<Value>, String> {
    s.split('\n')
        .filter(|l| !l.is_empty())
        .map(|l| json::parse(l).ok_or_else(|| format!("{what}: a line is no JSON: {l}")))
        .collect()
}

/// A queue item as forecast_json enriched it for qplace.
struct Item<'a> {
    src: &'a Value,
    slug: &'a str,
    phases: Value,
    /// Seconds a phase takes: as calibrated (P) and at the slow ratio (S).
    p: f64,
    s: f64,
    basis: Value,
    start: f64,
    /// The finish of its live session on the schedule: (p50, slow).
    live: Option<(Value, Value)>,
    after: Option<Vec<String>>,
    why: Option<String>,
}

impl Item<'_> {
    fn state(&self) -> &Value {
        self.src.at("state")
    }

    fn is(&self, state: &str) -> bool {
        self.state().as_str() == Some(state)
    }

    fn pace(&self, slow: bool) -> f64 {
        if slow {
            self.s
        } else {
            self.p
        }
    }
}

/// What qplace placed: slug -> (start, end), and the queued items left behind one that is not.
struct Placed {
    at: HashMap<String, (f64, f64)>,
    behind: Vec<String>,
}

/// The JQ_LIB `qplace`: each item placed on `k` dispatcher slots on the calibrated track, or the
/// slow one. Running items hold a slot until they end (the finish of its live session when that
/// is on the schedule). Each time the earliest slot frees, it goes to the first queued item in
/// queue order whose after: parents have all ended by then, or else to the one ready soonest:
/// fleet-dispatch starts the runnable head. Items with a why, and those behind one, stay unplaced.
fn qplace(e: &[Item], t: f64, k: f64, slow: bool) -> Placed {
    let mut done: HashMap<&str, f64> = HashMap::new();
    let mut at = HashMap::new();
    let mut free = Vec::new();
    for it in e.iter().filter(|it| it.is("running")) {
        let end = match &it.live {
            Some((p, s)) => if slow { s } else { p }.f(),
            None => (it.start + it.phases.f() * it.pace(slow)).max(t).floor(),
        };
        free.push(end);
        done.insert(it.slug, end);
        at.insert(it.slug.to_string(), (it.start, end));
    }
    let idle = (k - free.len() as f64).max(0.0).ceil() as usize;
    free.extend(std::iter::repeat_n(t, idle));
    free.sort_by(f64::total_cmp);
    let mut todo: Vec<&Item> = e
        .iter()
        .filter(|it| it.is("queued") && it.why.is_none())
        .collect();
    while !todo.is_empty() {
        let slot = free.first().copied().unwrap_or(t);
        let can: Vec<(usize, f64)> = todo
            .iter()
            .enumerate()
            .filter_map(|(i, it)| {
                let par = it.after.as_deref().unwrap_or_default();
                par.iter()
                    .map(|p| done.get(p.as_str()).copied())
                    .collect::<Option<Vec<f64>>>()
                    .map(|ends| (i, ends.into_iter().fold(t, f64::max)))
            })
            .collect();
        let pick = can.iter().find(|(_, r)| *r <= slot).or_else(|| {
            can.iter()
                .fold(None, |m: Option<&(usize, f64)>, c| match m {
                    Some(m) if m.1 <= c.1 => Some(m),
                    _ => Some(c),
                })
        });
        let Some(&(i, ready)) = pick else { break };
        let it = todo.remove(i);
        let start = ready.max(slot);
        let end = (start + it.phases.f() * it.pace(slow)).floor();
        if !free.is_empty() {
            free.remove(0);
        }
        free.push(end);
        free.sort_by(f64::total_cmp);
        done.insert(it.slug, end);
        at.insert(it.slug.to_string(), (start, end));
    }
    Placed {
        at,
        behind: todo.iter().map(|it| it.slug.to_string()).collect(),
    }
}

/// A target without its trailing `:<digits>` (`sub(":[0-9]+$"; "")`).
fn strip_pane(s: &str) -> &str {
    match s.rfind(':') {
        Some(i) if i + 1 < s.len() && s[i + 1..].bytes().all(|b| b.is_ascii_digit()) => &s[..i],
        _ => s,
    }
}

/// The repos' pace and the fleet's, as `pace_of` builds each: {P, S, basis}.
fn pace_of(
    m: f64,
    basis: String,
    acc: &HashMap<String, &Value>,
    slow: f64,
) -> Result<Value, String> {
    let kind = sample::kind(&Value::Str(basis.clone()))?;
    let fac = match acc.get(&kind).map(|r| r.at("factor")) {
        Some(f) if f.truthy() => f.f(),
        _ => 1.0,
    };
    let basis = match fac != 1.0 {
        true => format!("{basis} x{}", json::num(fac)),
        false => basis,
    };
    Ok(Value::obj(vec![
        ("P", Value::Num(m * 60.0 * fac)),
        ("S", Value::Num(m * 60.0 * slow)),
        ("basis", Value::Str(basis)),
    ]))
}

/// The repos' paces (each repo with basis_min progress rows) and the fleet's, from progress_pace.
fn paces(i: &Input, slow: f64) -> Result<(Value, Value), String> {
    let mut prog = Vec::with_capacity(i.progress.len());
    for r in i.progress {
        sample::key(r.at("project"))?;
        prog.push(r);
    }
    let byp = sample::paces(
        prog,
        |r| r.at("project").clone(),
        |r| Value::Arr(vec![r.at("session_id").clone(), r.at("plan_file").clone()]),
    );
    let every: Vec<f64> = byp.iter().flat_map(|(_, v)| v.iter().copied()).collect();
    let acc = sample::factors(i.scores, i.cal)?;
    let idx = sample::accuracy_index(&acc);
    let (minb, def) = (i.pace.basis_min, i.pace.default_min);
    let mut prp = Value::Obj(Vec::new());
    for (repo, v) in &byp {
        if v.len() as f64 >= minb {
            let (m, b) = sample::pace_pick(minb, def, &[("project-median", v)])?;
            prp.put(repo, pace_of(m, b, &idx, slow)?);
        }
    }
    let (m, b) = sample::pace_pick(minb, def, &[("fleet-median", &every)])?;
    Ok((prp, pace_of(m, b, &idx, slow)?))
}

/// The dispatcher's slots: 1 when unknown, else the number queue_slots printed (jq's tonumber:
/// digits only, "02" among them).
fn slots_of(s: &str) -> Result<Value, String> {
    match s {
        "" => Ok(Value::Num(1.0)),
        s => s
            .parse::<f64>()
            .ok()
            .filter(|x| x.is_finite())
            .map(Value::Num)
            .ok_or_else(|| format!("slots {s:?} is no number")),
    }
}

/// An item's hold ("" for none) and the parents an `after <slug>...` hold names, up to " closed ".
fn hold_of(x: &Value) -> Result<(&str, Vec<&str>), String> {
    let h = match x.at("hold") {
        v if !v.truthy() => "",
        Value::Str(s) => s.as_str(),
        v => return Err(format!("hold {} is no string", v.to_json())),
    };
    let rest = h.strip_prefix("after ").unwrap_or(h);
    let rest = rest.find(" closed ").map_or(rest, |c| &rest[..c]);
    let pars = match rest {
        "" => Vec::new(),
        r => r.split(' ').collect(),
    };
    Ok((h, pars))
}

/// What each item is placed against: the paces, the live sessions' finishes and the item slugs.
struct Ctx<'a> {
    t: f64,
    iphases: &'a Value,
    trackers: &'a Value,
    /// The median phases a plan has, for a plan item that names none.
    ppp: &'a Value,
    prp: &'a Value,
    flp: &'a Value,
    /// tmux target without its pane -> its session's (p50, slow) finish on the schedule.
    onsch: HashMap<&'a str, (Value, Value)>,
    active: HashSet<&'a str>,
}

impl Ctx<'_> {
    /// The pace an item runs at: its repo's (its tracker's repo, else its project), else the fleet's.
    fn pace(&self, x: &Value) -> &Value {
        let project = x.at("project");
        let repo = match project {
            Value::Str(p) if self.trackers.at(p).at("repo").truthy() => {
                self.trackers.at(p).at("repo")
            }
            _ => project,
        };
        match repo {
            Value::Str(r) if self.prp.at(r).truthy() => self.prp.at(r),
            _ => self.flp,
        }
    }

    /// The phases an item has: those it names, else its plan's open ones, else the median plan's
    /// for a plan item, else 1.
    fn phases(&self, x: &Value, slug: &str) -> Value {
        let named = match x.at("phases") {
            Value::Str(s) => s.split(' ').filter(|w| !w.is_empty()).count(),
            _ => 0,
        };
        match named {
            n if n > 0 => Value::Num(n as f64),
            _ if self.iphases.at(slug).truthy() => self.iphases.at(slug).clone(),
            _ if x.at("mode").as_str() == Some("plan") => match self.ppp {
                Value::Null => Value::Num(1.0),
                v => v.clone(),
            },
            _ => Value::Num(1.0),
        }
    }

    /// A running item's finish on the schedule, by its session's tmux target.
    fn live(&self, x: &Value) -> Result<Option<(Value, Value)>, String> {
        if x.at("state").as_str() != Some("running") {
            return Ok(None);
        }
        let s = match x.at("session") {
            v if !v.truthy() => "",
            Value::Str(s) => s.as_str(),
            v => return Err(format!("session {} is no string", v.to_json())),
        };
        let at = match s.contains(':') {
            true => s.replacen(':', "/", 1),
            false => format!("lab/{s}"),
        };
        Ok(self.onsch.get(at.as_str()).cloned())
    }

    /// The queue item as qplace reads it.
    fn item<'x>(&self, x: &'x Value) -> Result<Item<'x>, String> {
        let pp = self.pace(x);
        let (h, pars) = hold_of(x)?;
        let slug = sample::key(x.at("slug"))?;
        let start = match x.or("started", x.at("queued")) {
            Value::Str(s) => clock::from_utc_iso(s).map_or(self.t, |v| v as f64),
            _ => self.t,
        };
        let after_h = h.starts_with("after ");
        let on_row = |p: &str| !self.active.contains(p) && row_shaped(p);
        let all_active = pars.iter().all(|p| self.active.contains(p));
        let why = match x.at("state").as_str() {
            _ if on_ask(x) => Some("waiting on you".to_string()),
            Some("review") => Some("on a PR".to_string()),
            // A live wait on a board row (ar-10810): no item to place it behind, and nothing failed.
            _ if after_h && !h.contains(" closed ") && pars.iter().any(|p| on_row(p)) => {
                Some(format!("held: {h}"))
            }
            _ if after_h && !all_active => {
                Some(format!("after {}, which did not finish ok", pars.join(" ")))
            }
            _ if !h.is_empty() && !after_h => Some(format!("held: {h}")),
            _ => None,
        };
        Ok(Item {
            src: x,
            slug,
            phases: self.phases(x, slug),
            p: pp.at("P").f(),
            s: pp.at("S").f(),
            basis: pp.at("basis").clone(),
            start,
            live: self.live(x)?,
            after: (after_h && all_active).then(|| pars.iter().map(|p| p.to_string()).collect()),
            why,
        })
    }
}

fn slow_end(b: &Placed, slug: &str) -> Value {
    b.at.get(slug).map_or(Value::Null, |x| Value::Num(x.1))
}

/// The placed items not already on the schedule as a live session, in queue order.
fn placed(e: &[Item], a: &Placed, b: &Placed) -> Vec<Value> {
    let mut rows = Vec::new();
    for x in e.iter().filter(|x| x.live.is_none()) {
        if let Some(&(start, end)) = a.at.get(x.slug) {
            rows.push(Value::obj(vec![
                ("slug", Value::Str(x.slug.to_string())),
                ("project", x.src.at("project").clone()),
                ("state", x.state().clone()),
                ("phases", x.phases.clone()),
                ("basis", x.basis.clone()),
                ("start", Value::Num(start)),
                ("p50", Value::Num(end)),
                ("slow", slow_end(b, x.slug)),
            ]));
        }
    }
    rows
}

/// The items left off: each with its own why, then those queued behind one.
fn unplaced(e: &[Item], a: &Placed) -> Vec<Value> {
    let row = |slug: &str, why: &str| {
        Value::obj(vec![
            ("slug", Value::Str(slug.to_string())),
            ("why", Value::Str(why.to_string())),
        ])
    };
    let mut out: Vec<Value> = e
        .iter()
        .filter_map(|x| x.why.as_ref().map(|w| row(x.slug, w)))
        .collect();
    out.extend(
        a.behind
            .iter()
            .map(|s| row(s, "behind an item that is not scheduled")),
    );
    out
}

/// slug -> {p50, slow}: when each item ends, live or placed.
fn ends(e: &[Item], a: &Placed, b: &Placed) -> Value {
    let mut ends = Value::Obj(Vec::new());
    for x in e {
        let v = match (&x.live, a.at.get(x.slug)) {
            (Some((p, s)), _) => vec![("p50", p.clone()), ("slow", s.clone())],
            (None, Some(&(_, end))) => {
                vec![("p50", Value::Num(end)), ("slow", slow_end(b, x.slug))]
            }
            (None, None) => continue,
        };
        ends.put(x.slug, Value::obj(v));
    }
    ends
}

/// tmux target without its pane -> its session's (p50, slow) finish on the schedule.
fn on_schedule(sch: &[Value]) -> Result<HashMap<&str, (Value, Value)>, String> {
    let mut onsch = HashMap::new();
    for r in sch {
        let target = sample::key(r.at("target"))?;
        let ends = (r.at("finish_p50").clone(), r.at("finish_slow").clone());
        onsch.insert(strip_pane(target), ends);
    }
    Ok(onsch)
}

/// A queued item a pending ask holds (agent-queue's `ask:` hold): it waits on the human.
fn on_ask(x: &Value) -> bool {
    x.at("state").as_str() == Some("queued")
        && x.at("hold").as_str().is_some_and(|h| h.starts_with("ask:"))
}

/// The items' count, then how many are in each state; `waiting` is the queued items an ask holds,
/// which `queued` leaves out, so the four add up to the count.
fn state_counts(it: &[Value]) -> Vec<(&'static str, Value)> {
    let count = |s: &str| {
        let n = it
            .iter()
            .filter(|x| x.at("state").as_str() == Some(s) && !on_ask(x));
        Value::Num(n.count() as f64)
    };
    let mut out = vec![("count", Value::Num(it.len() as f64))];
    out.extend(["running", "queued", "review"].map(|s| (s, count(s))));
    let held = it.iter().filter(|x| on_ask(x)).count();
    out.push(("waiting", Value::Num(held as f64)));
    out
}

/// The `.items` block: the agent queue's items placed behind the live work.
fn items(
    i: &Input,
    text: &str,
    sch: &[Value],
    r24: Option<f64>,
    ppp: &Value,
) -> Result<Value, String> {
    let (t, slow) = (i.t as f64, r24.unwrap_or(1.0));
    let it = lines(text, "items")?;
    let active = it
        .iter()
        .map(|x| sample::key(x.at("slug")))
        .collect::<Result<HashSet<_>, _>>()?;
    let (prp, flp) = paces(i, slow)?;
    let onsch = on_schedule(sch)?;
    let k = slots_of(i.slots)?;
    let c = Ctx {
        t,
        iphases: i.iphases,
        trackers: i.map.at("trackers"),
        ppp,
        prp: &prp,
        flp: &flp,
        onsch,
        active,
    };
    let e = it
        .iter()
        .map(|x| c.item(x))
        .collect::<Result<Vec<_>, _>>()?;
    let (a, b) = (qplace(&e, t, k.f(), false), qplace(&e, t, k.f(), true));
    let rows = placed(&e, &a, &b);
    let on = e.iter().filter(|x| x.live.is_some()).count();
    let mut out = state_counts(&it);
    out.extend([
        ("slots", k),
        ("slots_known", Value::Bool(!i.slots.is_empty())),
        ("on_schedule", Value::Num(on as f64)),
        (
            "phases",
            Value::Num(rows.iter().map(|r| r.at("phases").f()).sum()),
        ),
        ("finish_p50", max_of(rows.iter().map(|r| r.at("p50")))),
        ("finish_slow", max_of(rows.iter().map(|r| r.at("slow")))),
        ("not_scheduled", Value::Arr(unplaced(&e, &a))),
        (
            "schedule",
            Value::Arr(json::sort_by(rows, |r| r.at("p50").clone())),
        ),
        ("ends", ends(&e, &a, &b)),
    ]);
    drop(c);
    out.push(("pace", Value::obj(vec![("repos", prp), ("fleet", flp)])));
    Ok(Value::obj(out))
}

/// The median slot of the scores done in the last window: how much slower than estimated.
fn slow_ratio(i: &Input) -> Option<f64> {
    let since = Value::Num(i.t as f64 - i.win * 3600.0);
    sample::median(
        i.scores
            .iter()
            .filter(|s| json::cmp(s.at("done_epoch"), &since).is_ge())
            .map(|s| s.at("ratio"))
            .filter(|r| r.truthy())
            .map(Value::f)
            .collect(),
    )
}

/// When the open phases drain at the last window's net flow, null when they do not.
fn drain(f: &Value, t: f64, open: f64) -> Value {
    if *f == Value::Null {
        return Value::Null;
    }
    let net = f.at("out_per_h").f() - f.at("net_in_per_h").f();
    let epoch = match net > 0.0 {
        true => Value::Num((t + open / net * 3600.0).floor()),
        false => Value::Null,
    };
    Value::obj(vec![
        ("out_per_h", f.at("out_per_h").clone()),
        ("in_per_h", f.at("net_in_per_h").clone()),
        ("epoch", epoch),
    ])
}

/// The median of each plan's most phases on record: what a plan not yet read is taken to have.
fn phases_per_plan(progress: &[Value]) -> Value {
    let withp: Vec<&Value> = progress
        .iter()
        .filter(|r| *r.at("phases_total") != Value::Null)
        .collect();
    let plan = |r: &&Value| Value::Arr(vec![r.at("session_id").clone(), r.at("plan_file").clone()]);
    opt(sample::median(
        json::group_by(withp, plan)
            .into_iter()
            .map(|g| max_of(g.iter().map(|r| r.at("phases_total"))).f())
            .collect(),
    ))
}

/// The board rows queued behind the live work, null when the queue was not asked for.
fn queue_block(text: &str, ppp: &Value) -> Result<Value, String> {
    if text.is_empty() {
        return Ok(Value::Null);
    }
    let q = lines(text, "queue")?;
    let ready = q
        .iter()
        .filter(|r| r.at("state").as_str() == Some("ready"))
        .count();
    Ok(Value::obj(vec![
        ("rows", Value::Num(q.len() as f64)),
        ("ready", Value::Num(ready as f64)),
        ("phases_per_plan", ppp.clone()),
        ("phases", Value::Num((q.len() as f64 * ppp.f()).floor())),
    ]))
}

/// forecast_json: the one forecast object, keys in the order the jq built them.
pub fn forecast(i: &Input) -> Result<Value, String> {
    let t = i.t as f64;
    let r24 = slow_ratio(i);
    let sch = schedule(i.live, i.t, r24.unwrap_or(1.0), i.names);
    let open: f64 = sch.iter().map(|r| r.at("left").f()).sum();
    let unscheduled = i
        .live
        .iter()
        .filter(|r| {
            !r.at("finished").truthy()
                && (*r.at("phases_total") == Value::Null || *r.at("eta") == Value::Null)
        })
        .count();
    let ppp = phases_per_plan(i.progress);
    let queue = queue_block(i.queue, &ppp)?;
    let items = match i.items {
        None => Value::Null,
        Some(text) => items(i, text, &sch, r24, &ppp)?,
    };
    let mut out = vec![
        ("made_epoch", Value::Num(t)),
        ("made_at", Value::Str(clock::local_iso(i.t))),
        ("slow_ratio", opt(r24)),
        ("sessions", Value::Num(sch.len() as f64)),
        ("unscheduled", Value::Num(unscheduled as f64)),
        ("open", Value::Num(open)),
    ];
    out.extend(fleet_finish(&sch));
    out.extend([
        ("drain", drain(i.flow, t, open)),
        ("queue", queue),
        ("schedule", Value::Arr(sch)),
        ("items", items),
    ]);
    Ok(Value::obj(out))
}

fn gt0(v: &Value) -> bool {
    json::cmp(v, &Value::Num(0.0)).is_gt()
}

/// The forecast's header, its band at both ends and the drain.
fn head_lines(fc: &Value, out: &mut Vec<String>) {
    let hm = flow::hm;
    let mut head = format!(
        "forecast {}: {} sessions with a plan, {} phases open",
        hm(fc.at("made_epoch")),
        fc.at("sessions").text(),
        fc.at("open").text()
    );
    if gt0(fc.at("unscheduled")) {
        head += &format!(
            " ({} more with no plan or no estimate)",
            fc.at("unscheduled").text()
        );
    }
    out.push(head);
    out.push(format!(
        "  all done by: median {}, p90 {}, last {} (each estimate as calibrated)",
        hm(fc.at("median_p50")),
        hm(fc.at("p90_p50")),
        hm(fc.at("last_p50"))
    ));
    out.push(format!(
        "        slow: median {}, p90 {}, last {} (at the last 24h scored ratio, {}x)",
        hm(fc.at("median_slow")),
        hm(fc.at("p90_slow")),
        hm(fc.at("last_slow")),
        fc.or("slow_ratio", &Value::Str("none, so 1".into())).text()
    ));
    let d = fc.at("drain");
    out.push(match d.at("epoch") {
        Value::Null => format!(
            "  drain: not draining at current inflow (in {}/h, out {}/h): no time until one of them changes",
            d.at("in_per_h").text(),
            d.at("out_per_h").text()
        ),
        e => format!(
            "  drain: {} at {}/h out against {}/h in (last 24h)",
            hm(e),
            d.at("out_per_h").text(),
            d.at("in_per_h").text()
        ),
    });
}

/// The agent queue's line and what it left unscheduled, then the board rows queued after.
fn queue_lines(fc: &Value, out: &mut Vec<String>) {
    let i = fc.at("items");
    if *i == Value::Null {
        out.push("  agent queue: unreadable".into());
    } else if *i.at("count") == Value::Num(0.0) {
        out.push("  agent queue: empty".into());
    } else {
        let mut l = format!(
            "  agent queue: {} items ({} running, {} queued, {} on a PR, {} waiting on you), {} phases on {} dispatch slots",
            i.at("count").text(),
            i.at("running").text(),
            i.at("queued").text(),
            i.at("review").text(),
            i.at("waiting").text(),
            i.at("phases").text(),
            i.at("slots").text()
        );
        if !i.at("schedule").items().is_empty() {
            l += &format!(
                ": all done by {}, slow {}",
                flow::hm(i.at("finish_p50")),
                flow::hm(i.at("finish_slow"))
            );
        }
        if gt0(i.at("on_schedule")) {
            l += &format!(
                " ({} running already counted above)",
                i.at("on_schedule").text()
            );
        }
        out.push(l);
        let ns = i.at("not_scheduled").items();
        if !ns.is_empty() {
            let groups = json::group_by(ns.iter().collect(), |r| r.at("why").clone())
                .into_iter()
                .map(|g| format!("{} {}", g.len(), g[0].at("why").text()))
                .collect::<Vec<_>>()
                .join(", ");
            out.push(format!("    not scheduled: {}: {groups}", ns.len()));
        }
    }
    let q = fc.at("queue");
    if *q != Value::Null {
        out.push(format!(
            "  queued after this: {} board rows ({} ready to start), about {} phases at the median {} per plan",
            q.at("rows").text(),
            q.at("ready").text(),
            q.at("phases").text(),
            q.or("phases_per_plan", &Value::Str("-".into())).text()
        ));
    }
}

/// What is due now, then the next ten phases and placed items in expected order.
fn next_lines(fc: &Value, out: &mut Vec<String>) -> Result<(), String> {
    // (t, slow, target, name) of every scheduled phase and placed item
    let mut all: Vec<(&Value, &Value, Value, &Value)> = Vec::new();
    for s in fc.at("schedule").items() {
        for p in s.at("phases").items() {
            all.push((
                p.at("p50"),
                p.at("slow"),
                s.at("target").clone(),
                p.at("name"),
            ));
        }
    }
    for r in fc.at("items").at("schedule").items() {
        let target = Value::Str(format!("queue:{}", r.at("project").text()));
        all.push((r.at("p50"), r.at("slow"), target, r.at("slug")));
    }
    let all = json::sort_by(all, |a| a.0.clone());
    let now = fc.at("made_epoch");
    let due: Vec<_> = all.iter().filter(|a| json::cmp(a.0, now).is_le()).collect();
    if !due.is_empty() {
        let mut targets: Vec<&Value> = due.iter().map(|a| &a.2).collect();
        targets.sort_by(|a, b| json::cmp(a, b));
        targets.dedup_by(|a, b| json::cmp(a, b).is_eq());
        out.push(format!(
            "  due now, past their estimate: {} phases in {} sessions",
            due.len(),
            targets.len()
        ));
    }
    out.push("  next phases, in expected order:".into());
    for (t, slow, target, name) in all.iter().filter(|a| json::cmp(a.0, now).is_gt()).take(10) {
        let target = sample::key(target)?;
        let target = target.find('/').map_or(target, |i| &target[i + 1..]);
        let name = match name {
            Value::Str(s) if s.chars().count() > 70 => {
                s.chars().take(67).collect::<String>() + "..."
            }
            n => n.text(),
        };
        out.push(format!(
            "    {}  (slow {})  {target}  {name}",
            flow::hm(t),
            flow::hm(slow)
        ));
    }
    Ok(())
}

/// `fleet-bench forecast` as text: the header, the band, the drain, the agent queue, and the next
/// ten phases in expected order.
pub fn text(fc: &Value) -> Result<String, String> {
    let mut out = Vec::new();
    head_lines(fc, &mut out);
    queue_lines(fc, &mut out);
    next_lines(fc, &mut out)?;
    Ok(out.iter().map(|l| format!("{l}\n")).collect())
}

/// Each epic of each project in the epics document, with its project.
fn epics(doc: &Value) -> Result<Vec<(&Value, &Value)>, String> {
    let mut out = Vec::new();
    for p in each(doc.at("projects"))? {
        for e in each(p.at("epics"))? {
            out.push((p.at("project"), e));
        }
    }
    Ok(out)
}

/// forecast.sh's epic_freeze: a baseline for each epic with an ETA that has none, or whose scope (its total or
/// total weight) moved since its last.
pub fn epic_freeze(doc: &Value, t: i64) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    for (p, e) in epics(doc)? {
        let (b, eta) = (e.at("baseline"), e.at("eta"));
        let total = add([e.at("open"), e.at("done")]);
        let weight = add([e.at("open_weight"), e.at("done_weight")]);
        let moved = b == &Value::Null || b.at("total") != &total || b.at("total_weight") != &weight;
        if eta == &Value::Null || !moved {
            continue;
        }
        let reason = if b == &Value::Null {
            "first seen"
        } else {
            "scope"
        };
        out.push(Value::obj(vec![
            ("project", p.clone()),
            ("epic", e.at("id").clone()),
            ("title", e.at("title").clone()),
            ("made_epoch", Value::Num(t as f64)),
            ("reason", Value::Str(reason.into())),
            ("total", total),
            ("total_weight", weight),
            ("done_weight", e.at("done_weight").clone()),
            ("p50", eta.at("p50").clone()),
            ("slow", eta.at("slow").clone()),
            ("cal_p50", eta.at("cal_p50").clone()),
            ("basis", eta.at("basis").clone()),
        ]));
    }
    Ok(out)
}

/// forecast.sh's epic_score: a score for each landed or verified epic whose newest baseline has none: how far
/// its landing fell from the baseline's p50, as a ratio of the time it gave and in minutes.
pub fn epic_score(doc: &Value, t: i64) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    let tv = Value::Num(t as f64);
    for (p, e) in epics(doc)? {
        let (b, step, score) = (e.at("baseline"), e.at("step").as_str(), e.at("score"));
        let owed = score == &Value::Null || score.at("made_epoch") != b.at("made_epoch");
        if b == &Value::Null || !matches!(step, Some("landed" | "verified")) || !owed {
            continue;
        }
        let (made, p50) = (b.at("made_epoch"), b.at("p50"));
        let p50n = p50
            .as_f64()
            .ok_or_else(|| format!("epic {}: its baseline has no p50", e.at("id").text()))?;
        let ratio = match json::cmp(p50, made) {
            Ordering::Greater => Value::Num(round2((t as f64 - made.f()) / (p50n - made.f()))),
            _ => Value::Null,
        };
        let ahead = json::cmp(&tv, p50) != Ordering::Greater;
        out.push(Value::obj(vec![
            ("project", p.clone()),
            ("epic", e.at("id").clone()),
            ("title", e.at("title").clone()),
            ("made_epoch", made.clone()),
            ("reason", b.at("reason").clone()),
            ("baselines", b.at("n").clone()),
            ("basis", b.at("basis").clone()),
            ("landed_epoch", tv.clone()),
            ("pred_p50", p50.clone()),
            ("pred_slow", b.at("slow").clone()),
            ("ratio", ratio),
            ("error_min", Value::Num(((t as f64 - p50n) / 60.0).floor())),
            (
                "within_slow",
                Value::Bool(json::cmp(&tv, b.at("slow")) != Ordering::Greater),
            ),
            (
                "verdict",
                Value::Str(if ahead { "ahead" } else { "behind" }.into()),
            ),
            ("prs", e.at("prs").clone()),
        ]));
    }
    Ok(out)
}

/// epics_sample's split of the scores: each project's lines (compact, newline-ended), by project
/// name, for its `epics/scores.jsonl`. A score whose project is not text goes nowhere, as its
/// `select(.project == $p)` matched none.
pub fn score_files(scores: &[Value]) -> Vec<(String, String)> {
    let mut by: std::collections::BTreeMap<String, String> = Default::default();
    for s in scores {
        if let Value::Str(p) = s.at("project") {
            let file = by.entry(p.clone()).or_default();
            file.push_str(&s.to_json());
            file.push('\n');
        }
    }
    by.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    fn vals(s: &str) -> Vec<Value> {
        s.lines().filter(|l| !l.is_empty()).map(v).collect()
    }

    const PACE: Pace = Pace {
        default_min: 30.0,
        basis_min: 2.0,
    };
    const CAL: Cal = Cal {
        min_n: 3.0,
        lo: 0.5,
        hi: 3.0,
    };

    fn input<'a>(
        live: &'a [Value],
        items: Option<&'a str>,
        slots: &'a str,
        nul: &'a Value,
    ) -> Input<'a> {
        Input {
            t: 10_000,
            win: 24.0,
            names: nul,
            queue: "",
            items,
            iphases: nul,
            slots,
            flow: nul,
            pace: &PACE,
            cal: &CAL,
            map: nul,
            live,
            progress: &[],
            scores: &[],
        }
    }

    /// A session at 1 of 3 phases whose estimate made at 4000 ends at 10000: a phase is 3000s.
    const LIVE: &str = r#"{"session_id":"s1","target":"lab/s1:2","project":"p","phases_done":1,"phases_total":3,"eta":{"made_epoch":4000,"eta_epoch":10000,"phases_done":1,"phases_total":3,"basis":"session(4)"}}"#;

    #[test]
    fn a_session_gets_each_open_phase_a_p50_and_a_slow_end_from_its_own_estimate() {
        let live = vals(LIVE);
        let names = v(r#"{"s1":["build"]}"#);
        let s = schedule(&live, 9000, 2.0, &names);
        assert_eq!(s.len(), 1);
        assert_eq!(
            s[0].to_json(),
            r#"{"session_id":"s1","target":"lab/s1:2","project":"p","bucket":null,"phases_done":1,"phases_total":3,"left":2,"late_min":null,"basis":"session(4)","phases":[{"name":"build","p50":9000,"slow":10000},{"name":"phase 3","p50":12000,"slow":16000}],"finish_p50":12000,"finish_slow":16000}"#
        );
        let late = schedule(&live, 20_000, 1.0, &Value::Obj(vec![]));
        assert_eq!(
            late[0].at("finish_p50"),
            &Value::Num(23_000.0),
            "a late session's phase is due now"
        );
    }

    #[test]
    fn a_finished_unestimated_or_done_session_has_no_schedule() {
        let live = vals(
            r#"{"session_id":"a","phases_done":1,"phases_total":3,"finished":true,"eta":{}}
{"session_id":"b","phases_done":1,"phases_total":3,"eta":null}
{"session_id":"c","phases_done":3,"phases_total":3,"eta":{}}"#,
        );
        assert!(schedule(&live, 0, 1.0, &Value::Null).is_empty());
    }

    #[test]
    fn fleet_finish_takes_the_floored_median_the_p90_and_the_last() {
        let sch = vals(
            r#"{"finish_p50":10,"finish_slow":20}
{"finish_p50":15,"finish_slow":40}"#,
        );
        let f = Value::obj(fleet_finish(&sch));
        assert_eq!(
            f.to_json(),
            r#"{"median_p50":12,"p90_p50":10,"last_p50":15,"median_slow":30,"p90_slow":20,"last_slow":40}"#
        );
        let none = Value::obj(fleet_finish(&[]));
        assert_eq!(none.at("median_p50"), &Value::Null);
        assert_eq!(none.at("last_slow"), &Value::Null);
    }

    #[test]
    fn a_target_loses_only_a_trailing_pane_number() {
        assert_eq!(strip_pane("lab/s1:2"), "lab/s1");
        assert_eq!(strip_pane("lab/s1:"), "lab/s1:");
        assert_eq!(strip_pane("lab/s1:x2"), "lab/s1:x2");
        assert_eq!(strip_pane("lab/s1"), "lab/s1");
    }

    #[test]
    fn queued_items_take_the_free_slots_in_queue_order_and_wait_on_their_parents() {
        let nul = Value::Null;
        let items = r#"{"slug":"a","project":"p","state":"queued","queued":"1970-01-01T00:00:00Z"}
{"slug":"b","project":"p","state":"queued","hold":"after a"}
{"slug":"c","project":"p","state":"queued"}
{"slug":"w","project":"p","state":"queued","tags":"ask:a1","hold":"ask:a1 (pending)"}
{"slug":"d","project":"p","state":"queued","hold":"after w closed ok"}
{"slug":"e","project":"p","state":"queued","hold":"after gone"}
{"slug":"f","project":"p","state":"queued","hold":"after lv-50"}
"#;
        let fc = forecast(&input(&[], Some(items), "2", &nul)).unwrap();
        let i = fc.at("items");
        let ends = i.at("ends");
        // a phase is the default 30 min, 1800s; two slots free at 10000
        assert_eq!(ends.at("a").at("p50"), &Value::Num(11_800.0));
        assert_eq!(ends.at("c").at("p50"), &Value::Num(11_800.0));
        assert_eq!(
            ends.at("b").at("p50"),
            &Value::Num(13_600.0),
            "b starts when a ends"
        );
        assert_eq!(
            ends.at("d"),
            &Value::Null,
            "d waits on w, which is not placed"
        );
        assert_eq!(
            i.at("not_scheduled").to_json(),
            r#"[{"slug":"w","why":"waiting on you"},{"slug":"e","why":"after gone, which did not finish ok"},{"slug":"f","why":"held: after lv-50"},{"slug":"d","why":"behind an item that is not scheduled"}]"#
        );
        assert_eq!(i.at("slots"), &Value::Num(2.0));
        assert_eq!(i.at("slots_known"), &Value::Bool(true));
        assert_eq!(i.at("phases"), &Value::Num(3.0));
        assert_eq!(i.at("finish_p50"), &Value::Num(13_600.0));
        assert_eq!(
            i.at("pace").at("fleet").to_json(),
            r#"{"P":1800,"S":1800,"basis":"default"}"#
        );
    }

    #[test]
    fn a_running_item_on_the_schedule_ends_with_its_session() {
        let nul = Value::Null;
        let live = vals(LIVE);
        let items = r#"{"slug":"r","project":"p","state":"running","session":"lab:s1"}
{"slug":"q","project":"p","state":"queued"}
"#;
        let fc = forecast(&input(&live, Some(items), "", &nul)).unwrap();
        let i = fc.at("items");
        assert_eq!(i.at("on_schedule"), &Value::Num(1.0));
        assert_eq!(
            i.at("ends").at("r").to_json(),
            r#"{"p50":13000,"slow":13000}"#,
            "no scored ratio, so slow is 1x"
        );
        assert_eq!(
            i.at("ends").at("q").at("p50"),
            &Value::Num(14_800.0),
            "one slot, after r"
        );
        assert_eq!(i.at("slots_known"), &Value::Bool(false));
    }

    #[test]
    fn a_bad_slug_or_slots_value_fails_as_jq_does() {
        let nul = Value::Null;
        assert!(forecast(&input(&[], Some(r#"{"slug":3}"#), "", &nul)).is_err());
        assert!(forecast(&input(&[], Some("{}"), "x", &nul)).is_err());
        assert!(forecast(&input(&[], Some("nope"), "", &nul)).is_err());
    }

    #[test]
    fn an_unreadable_queue_has_no_items_and_the_text_says_so() {
        let nul = Value::Null;
        let live = vals(LIVE);
        let fc = forecast(&input(&live, None, "", &nul)).unwrap();
        assert_eq!(fc.at("items"), &Value::Null);
        assert_eq!(fc.at("sessions"), &Value::Num(1.0));
        assert_eq!(fc.at("open"), &Value::Num(2.0));
        assert_eq!(fc.at("drain"), &Value::Null);
        let txt = text(&fc).unwrap();
        let lines: Vec<&str> = txt.lines().collect();
        assert!(
            lines[0].ends_with(": 1 sessions with a plan, 2 phases open"),
            "{txt}"
        );
        assert!(
            lines[2].ends_with("(at the last 24h scored ratio, none, so 1x)"),
            "{txt}"
        );
        assert_eq!(lines[3], "  drain: not draining at current inflow (in null/h, out null/h): no time until one of them changes");
        assert_eq!(lines[4], "  agent queue: unreadable");
        assert_eq!(
            lines[5],
            "  due now, past their estimate: 1 phases in 1 sessions"
        );
        assert_eq!(lines[6], "  next phases, in expected order:");
        assert_eq!(lines.len(), 8, "{txt}");
        assert!(lines[7].ends_with("  s1:2  phase 3"), "{txt}");
    }

    #[test]
    fn the_drain_and_queue_read_the_flow_and_the_plans_phase_counts() {
        let nul = Value::Null;
        let live = vals(LIVE);
        let flow = v(r#"{"out_per_h":3,"net_in_per_h":1}"#);
        let progress = vals(
            r#"{"project":"p","session_id":"a","plan_file":"x","phases_total":2}
{"project":"p","session_id":"a","plan_file":"x","phases_total":4}
{"project":"p","session_id":"b","plan_file":"y","phases_total":6}"#,
        );
        let mut i = input(&live, Some(""), "", &nul);
        i.flow = &flow;
        i.progress = &progress;
        i.queue = "{\"state\":\"ready\"}\n{\"state\":\"open\"}\n";
        let fc = forecast(&i).unwrap();
        assert_eq!(
            fc.at("drain").to_json(),
            r#"{"out_per_h":3,"in_per_h":1,"epoch":13600}"#
        );
        assert_eq!(
            fc.at("queue").to_json(),
            r#"{"rows":2,"ready":1,"phases_per_plan":5,"phases":10}"#
        );
        let txt = text(&fc).unwrap();
        assert!(txt.contains("\n  agent queue: empty\n"), "{txt}");
        assert!(
            txt.contains("about 10 phases at the median 5 per plan"),
            "{txt}"
        );
    }

    // `jq -c --argjson t 1000 '<epic_freeze>'` and `<epic_score>` (JQ_LIB's round2) on the same
    // document print these lines.
    const EPICS: &str = r#"{"projects":[{"project":"p","epics":[
        {"id":"e1","title":"new","open":2,"done":1,"open_weight":3,"done_weight":1.5,"eta":{"p50":2000,"slow":3000,"cal_p50":2100,"basis":"pace"}},
        {"id":"e2","title":"same","open":2,"done":1,"open_weight":3,"done_weight":1,"baseline":{"total":3,"total_weight":4},"eta":{"p50":1}},
        {"id":"e3","open":1,"baseline":{"total":3,"total_weight":null},"eta":{"p50":5}},
        {"id":"e4","title":"noeta","open":1},
        {"id":"e5","title":"landed","step":"landed","prs":[7],"baseline":{"made_epoch":100,"p50":700,"slow":900,"reason":"scope","n":2,"basis":"pace"}},
        {"id":"e6","step":"verified","score":{"made_epoch":100},"baseline":{"made_epoch":100,"p50":700}},
        {"id":"e7","step":"verified","score":{"made_epoch":50},"baseline":{"made_epoch":100,"p50":1100,"slow":1200}},
        {"id":"e8","step":"open","baseline":{"made_epoch":100,"p50":700}}]}]}"#;

    fn lines(vs: &[Value]) -> Vec<String> {
        vs.iter().map(Value::to_json).collect()
    }

    #[test]
    fn epic_freeze_matches_jq() {
        let got = lines(&epic_freeze(&v(EPICS), 1000).unwrap_or_default());
        assert_eq!(
            got,
            [
                r#"{"project":"p","epic":"e1","title":"new","made_epoch":1000,"reason":"first seen","total":3,"total_weight":4.5,"done_weight":1.5,"p50":2000,"slow":3000,"cal_p50":2100,"basis":"pace"}"#,
                r#"{"project":"p","epic":"e3","title":null,"made_epoch":1000,"reason":"scope","total":1,"total_weight":null,"done_weight":null,"p50":5,"slow":null,"cal_p50":null,"basis":null}"#,
            ]
        );
    }

    #[test]
    fn epic_score_matches_jq() {
        let got = lines(&epic_score(&v(EPICS), 1000).unwrap_or_default());
        assert_eq!(
            got,
            [
                r#"{"project":"p","epic":"e5","title":"landed","made_epoch":100,"reason":"scope","baselines":2,"basis":"pace","landed_epoch":1000,"pred_p50":700,"pred_slow":900,"ratio":1.5,"error_min":5,"within_slow":false,"verdict":"behind","prs":[7]}"#,
                r#"{"project":"p","epic":"e7","title":null,"made_epoch":100,"reason":null,"baselines":null,"basis":null,"landed_epoch":1000,"pred_p50":1100,"pred_slow":1200,"ratio":0.9,"error_min":-2,"within_slow":true,"verdict":"ahead","prs":null}"#,
            ]
        );
    }

    #[test]
    fn epics_without_projects_fail_as_jq_does() {
        assert!(epic_freeze(&v(r#"{"projects":null}"#), 1).is_err());
        assert!(epic_score(&v(r#"{"projects":[{"epics":3}]}"#), 1).is_err());
    }

    #[test]
    fn score_files_split_by_project() {
        let rows = [
            v(r#"{"project":"b","n":1}"#),
            v(r#"{"project":"a","n":2}"#),
            v(r#"{"project":null}"#),
            v(r#"{"project":"b","n":3}"#),
        ];
        let files = score_files(&rows);
        assert_eq!(
            files,
            vec![
                ("a".to_string(), "{\"project\":\"a\",\"n\":2}\n".to_string()),
                (
                    "b".to_string(),
                    "{\"project\":\"b\",\"n\":1}\n{\"project\":\"b\",\"n\":3}\n".to_string()
                ),
            ]
        );
    }
}
