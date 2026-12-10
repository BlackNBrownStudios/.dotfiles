//! fleet-bench flow, vs and the forecast scores (lib/forecast.sh): phases in against phases out
//! over the session samples (progress rows), a frozen forecast against what the fleet did since,
//! and the score of a frozen forecast once it resolves. Each prints what the jq it replaced
//! printed, byte for byte, except a computed -0, which json::num prints as 0.
//!
//! A plan is its file name, since every account plan dir links to one tree (no file: the session
//! alone). Each (session, plan file) makes one step per sample: the first starts it with its open
//! phases, every later one ticks, adds or removes phases against the one before. Only the session
//! that sampled a plan first brings its phases in (open); a later session starting it resumes
//! phases another session left (resumed, resume 1), counted when they came in, so they never count
//! twice. A resume step carries prev_end, the last sample of the session that had the plan before
//! it. A session gone from the newest sample whose plan no later session took up ends with an end
//! step: left, the phases it left open, and began, when its plan first came in.
//!
//! A sample row with no number for its epoch is skipped, and a phase count that is not a number
//! counts as none (the sampler writes numbers or null; the jq failed on a string count).

use crate::clock;
use crate::json::{self, Value};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};

type Obj = Vec<(String, Value)>;

fn n(x: f64) -> Value {
    Value::Num(x)
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

fn max(xs: impl Iterator<Item = f64>) -> Option<f64> {
    xs.reduce(f64::max)
}

fn min(xs: impl Iterator<Item = f64>) -> Option<f64> {
    xs.reduce(f64::min)
}

/// `.[i]` on an array as jq indexes it: a negative index counts from the end, past either end is
/// null.
pub(crate) fn nth(a: &Value, i: f64) -> &Value {
    let items = a.items();
    let i = i.floor() as i64;
    let i = if i < 0 { i + items.len() as i64 } else { i };
    usize::try_from(i)
        .ok()
        .and_then(|i| items.get(i))
        .unwrap_or(&Value::Null)
}

/// jq's `hm`: `strflocaltime("%a %H:%M")`, `-` for null.
pub(crate) fn hm(v: &Value) -> String {
    v.as_f64()
        .map_or_else(|| "-".into(), |t| clock::local_hm(t.floor() as i64))
}

/// The number at `k` in `v`, 0 when it is none.
fn num_at(v: &Value, k: &str) -> f64 {
    v.at(k).as_f64().unwrap_or(0.0)
}

/// The value at `k` in `v` as jq interpolates it.
fn txt(v: &Value, k: &str) -> String {
    v.at(k).text()
}

/// One sample row: the fields the flow reads.
struct Row<'a> {
    epoch: f64,
    sid: &'a Value,
    plan_file: &'a Value,
    total: Option<f64>,
    done: Option<f64>,
    project: &'a Value,
    finished: bool,
}

impl<'a> Row<'a> {
    fn new(v: &'a Value) -> Option<Row<'a>> {
        Some(Row {
            epoch: v.at("epoch").as_f64()?,
            sid: v.at("session_id"),
            plan_file: v.at("plan_file"),
            total: v.at("phases_total").as_f64(),
            done: v.at("phases_done").as_f64(),
            project: v.at("project"),
            finished: v.at("finished").truthy(),
        })
    }

    /// Its open phases, when it counts both.
    fn open(&self) -> Option<f64> {
        Some(self.total? - self.done?)
    }

    /// Its open phases, 0 when it does not count both or counts more done than total.
    fn open0(&self) -> f64 {
        self.open().unwrap_or(0.0).max(0.0)
    }

    /// Finished, or every phase done.
    fn done_all(&self) -> bool {
        self.finished || matches!((self.done, self.total), (Some(d), Some(t)) if d >= t)
    }

    fn plan(&self) -> String {
        match self.plan_file {
            Value::Str(s) if s != "-" && !s.is_empty() => {
                s.rsplit('/').next().unwrap_or_default().into()
            }
            v if v.truthy() && !matches!(v, Value::Str(_)) => v.text(),
            _ => format!("session {}", self.sid.text()),
        }
    }
}

/// One step of flow_steps.
#[derive(Clone)]
struct Step<'a> {
    epoch: f64,
    sid: &'a Value,
    project: &'a Value,
    start: f64,
    open: f64,
    resumed: f64,
    resume: f64,
    ticked: f64,
    added: f64,
    removed: f64,
    left: f64,
    began: f64,
    prev_end: Option<f64>,
}

/// A plan's first sample in one session: when, by whom, and its last sample.
struct Start<'a> {
    epoch: f64,
    sid: &'a Value,
    last: f64,
}

/// flow_sum: the sums of `steps` over a window from `a`; abandoned is the phases left by plans
/// that ended or were switched away from unfinished and came in after `a`: they count apart,
/// never in in.
#[derive(Default)]
struct Sum {
    ticked: f64,
    added: f64,
    removed: f64,
    started: f64,
    started_open: f64,
    resumed: f64,
    resumed_plans: f64,
    abandoned: f64,
}

impl Sum {
    fn of<'s>(steps: impl IntoIterator<Item = &'s &'s Step<'s>>, a: f64) -> Sum {
        let mut s = Sum::default();
        for x in steps {
            s.ticked += x.ticked;
            s.added += x.added;
            s.removed += x.removed;
            s.started += x.start;
            s.started_open += x.open;
            s.resumed += x.resumed;
            s.resumed_plans += x.resume;
            if x.began > a {
                s.abandoned += x.left;
            }
        }
        s
    }

    fn inflow(&self) -> f64 {
        self.started_open + self.added - self.abandoned
    }

    fn obj(&self) -> Obj {
        [
            ("ticked", self.ticked),
            ("added", self.added),
            ("removed", self.removed),
            ("started", self.started),
            ("started_open", self.started_open),
            ("resumed", self.resumed),
            ("resumed_plans", self.resumed_plans),
            ("abandoned", self.abandoned),
            ("in", self.inflow()),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), n(v)))
        .collect()
    }
}

/// The sample rows and their steps, read once for every window.
pub struct Log<'a> {
    rows: Vec<Row<'a>>,
    steps: Vec<Step<'a>>,
    /// Row indexes in epoch order, and in session order: a baseline scored per sample asks
    /// both for every session, and a scan of the whole log each time took seconds.
    by_epoch: Vec<usize>,
    by_sid: Vec<usize>,
}

impl<'a> Log<'a> {
    pub fn new(values: &'a [Value]) -> Log<'a> {
        let rows: Vec<Row> = values.iter().filter_map(Row::new).collect();
        let steps = steps(&rows);
        let mut by_epoch: Vec<usize> = (0..rows.len()).collect();
        by_epoch.sort_by(|&a, &b| rows[a].epoch.total_cmp(&rows[b].epoch));
        let mut by_sid = by_epoch.clone();
        by_sid.sort_by(|&a, &b| json::cmp(rows[a].sid, rows[b].sid));
        Log {
            rows,
            steps,
            by_epoch,
            by_sid,
        }
    }

    /// The rows sampled at `e`.
    fn at_epoch(&self, e: f64) -> impl Iterator<Item = &Row<'a>> {
        let lo = self.by_epoch.partition_point(|&i| self.rows[i].epoch < e);
        let hi = self.by_epoch.partition_point(|&i| self.rows[i].epoch <= e);
        self.by_epoch[lo..hi].iter().map(|&i| &self.rows[i])
    }

    /// The rows of session `sid`, in epoch order.
    fn of_sid(&self, sid: &Value) -> impl Iterator<Item = &Row<'a>> {
        let by = |i: &usize| json::cmp(self.rows[*i].sid, sid);
        let lo = self.by_sid.partition_point(|i| by(i) == Ordering::Less);
        let hi = self.by_sid.partition_point(|i| by(i) != Ordering::Greater);
        self.by_sid[lo..hi].iter().map(|&i| &self.rows[i])
    }

    /// The newest sample at or before `t`.
    fn last_at(&self, t: f64) -> Option<f64> {
        let k = self.by_epoch.partition_point(|&i| self.rows[i].epoch <= t);
        k.checked_sub(1).map(|k| self.rows[self.by_epoch[k]].epoch)
    }

    /// The first sample after `t`.
    fn first_after(&self, t: f64) -> Option<f64> {
        let k = self.by_epoch.partition_point(|&i| self.rows[i].epoch <= t);
        self.by_epoch.get(k).map(|&i| self.rows[i].epoch)
    }

    /// The open phases in the newest sample at or before `t`.
    fn open_at(&self, t: f64) -> f64 {
        let Some(s) = self.last_at(t) else { return 0.0 };
        self.at_epoch(s)
            .filter(|r| !r.finished)
            .filter_map(Row::open)
            .filter(|&o| o > 0.0)
            .sum()
    }

    fn window(&self, a: f64, b: f64) -> Vec<&Step<'a>> {
        self.steps
            .iter()
            .filter(|x| x.epoch > a && x.epoch <= b)
            .collect()
    }
}

/// flow_steps: the steps of every (session, plan file), in jq's group order.
fn steps<'a>(rows: &[Row<'a>]) -> Vec<Step<'a>> {
    let mut tracked: Vec<&Row> = rows.iter().filter(|r| r.open().is_some()).collect();
    let Some(last) = max(tracked.iter().map(|r| r.epoch)) else {
        return vec![];
    };
    tracked
        .sort_by(|a, b| json::cmp(a.sid, b.sid).then_with(|| json::cmp(a.plan_file, b.plan_file)));
    let mut groups: Vec<Vec<&Row>> = tracked
        .chunk_by(|a, b| a.sid == b.sid && a.plan_file == b.plan_file)
        .map(<[&Row]>::to_vec)
        .collect();
    let mut starts: HashMap<String, Vec<Start>> = HashMap::new();
    for g in &mut groups {
        g.sort_by(|a, b| a.epoch.total_cmp(&b.epoch));
        let (r0, rl) = (g[0], g[g.len() - 1]);
        let s = Start {
            epoch: r0.epoch,
            sid: r0.sid,
            last: rl.epoch,
        };
        starts.entry(r0.plan()).or_default().push(s);
    }
    let mut out = vec![];
    for g in &groups {
        out.extend(group_steps(g, &starts[&g[0].plan()], last));
    }
    out
}

/// The steps of one (session, plan file) group, its rows in epoch order; `s` is every start of
/// its plan, `last` the newest sample.
fn group_steps<'a>(r: &[&Row<'a>], s: &[Start], last: f64) -> Vec<Step<'a>> {
    let (r0, rl) = (r[0], r[r.len() - 1]);
    let first = s
        .iter()
        .min_by(|a, b| {
            a.epoch
                .total_cmp(&b.epoch)
                .then_with(|| json::cmp(a.sid, b.sid))
        })
        .expect("a plan has the start of its own group");
    let z = Step {
        epoch: r0.epoch,
        sid: r0.sid,
        project: r0.project,
        start: 0.0,
        open: 0.0,
        resumed: 0.0,
        resume: 0.0,
        ticked: 0.0,
        added: 0.0,
        removed: 0.0,
        left: 0.0,
        began: first.epoch,
        prev_end: None,
    };
    let mut out = vec![open_step(r0, s, first, &z)];
    out.extend(r.windows(2).map(|w| tick_step(w[0], w[1], &z)));
    if rl.epoch < last && !s.iter().any(|x| x.epoch > r0.epoch) {
        let left = rl.open0();
        out.push(Step {
            epoch: rl.epoch,
            left,
            ..z
        });
    }
    out
}

/// A group's first step: its plan starts here, new when no session started the plan before it,
/// else resumed with the open phases and the end of the session that held it last.
fn open_step<'a>(r0: &Row<'a>, s: &[Start], first: &Start, z: &Step<'a>) -> Step<'a> {
    let o = r0.open0();
    let new = first.sid == r0.sid && first.epoch == r0.epoch;
    let before = |x: &&Start| {
        x.epoch < r0.epoch || (x.epoch == r0.epoch && json::cmp(x.sid, r0.sid) == Ordering::Less)
    };
    Step {
        start: 1.0,
        open: if new { o } else { 0.0 },
        resumed: if new { 0.0 } else { o },
        resume: if new { 0.0 } else { 1.0 },
        prev_end: if new {
            None
        } else {
            max(s.iter().filter(before).map(|x| x.last))
        },
        ..z.clone()
    }
}

/// The step of sample `c` after `p`: the phases ticked, added and removed between them.
fn tick_step<'a>(p: &Row<'a>, c: &Row<'a>, z: &Step<'a>) -> Step<'a> {
    let dt = c.total.unwrap_or(0.0) - p.total.unwrap_or(0.0);
    let dd = c.done.unwrap_or(0.0) - p.done.unwrap_or(0.0);
    Step {
        epoch: c.epoch,
        ticked: dd.max(0.0),
        added: dt.max(0.0),
        removed: (-dt).max(0.0),
        ..z.clone()
    }
}

/// flow($a; $b): what came in and what went out between `a` and `b`. dropped is the open phases
/// that left with a session that ended unfinished or switched plans: the remainder of the
/// balance, where abandoned ones (Sum) are already out of in, and resumed phases are open phases
/// another session took up again. handed is the resumed phases whose earlier session was still
/// sampled at the window start or later, so they were in the balance already and no drop.
pub fn flow(log: &Log, a: f64, b: f64) -> Obj {
    let h = (b - a) / 3600.0;
    let per = |x: f64| {
        if h > 0.0 {
            n(round2(x / h))
        } else {
            Value::Null
        }
    };
    let st = log.window(a, b);
    let (o0, o1) = (log.open_at(a), log.open_at(b));
    let f = Sum::of(&st, a);
    let s0 = log.last_at(a).unwrap_or(-1.0);
    let handed: f64 = st
        .iter()
        .filter(|x| x.resume == 1.0 && x.prev_end.unwrap_or(-2.0) >= s0)
        .map(|x| x.resumed)
        .sum();
    let inflow = f.inflow();
    let dropped = o0 + inflow + f.abandoned + f.resumed - handed - f.removed - f.ticked - o1;
    let mut o: Obj = vec![
        ("from".into(), n(a)),
        ("to".into(), n(b)),
        ("hours".into(), n(round2(h))),
    ];
    o.extend(f.obj());
    o.extend([
        ("net_in".into(), n(inflow - f.removed)),
        ("in_per_h".into(), per(inflow)),
        ("out_per_h".into(), per(f.ticked)),
        ("net_in_per_h".into(), per(inflow - f.removed)),
        ("open_start".into(), n(o0)),
        ("open_end".into(), n(o1)),
        ("handed".into(), n(handed)),
        ("dropped".into(), n(dropped)),
        ("by_project".into(), by_project(&st, a)),
        ("hourly".into(), hourly(&st, a, o0)),
    ]);
    o
}

/// The window's sums per project, most ticked first (ties in jq's order of the projects).
fn by_project(st: &[&Step], a: f64) -> Value {
    let mut st = st.to_vec();
    st.sort_by(|x, y| json::cmp(x.project, y.project));
    let mut rows: Vec<(f64, Obj)> = st
        .chunk_by(|x, y| json::cmp(x.project, y.project) == Ordering::Equal)
        .map(|g| {
            let s = Sum::of(g, a);
            let mut o: Obj = vec![("project".into(), g[0].project.clone())];
            o.extend(s.obj());
            (s.ticked, o)
        })
        .collect();
    rows.sort_by(|x, y| y.0.total_cmp(&x.0));
    Value::Arr(rows.into_iter().map(|(_, o)| Value::Obj(o)).collect())
}

/// The window's sums per clock hour, each with the open scope and the phases done so far.
fn hourly(st: &[&Step], a: f64, o0: f64) -> Value {
    let mut hours: BTreeMap<i64, Vec<&Step>> = BTreeMap::new();
    for x in st {
        hours
            .entry((x.epoch / 3600.0).floor() as i64)
            .or_default()
            .push(x);
    }
    let (mut scope, mut done) = (o0, 0.0);
    let rows = hours.into_iter().map(|(hr, g)| {
        let s = Sum::of(&g, a);
        scope += s.inflow() - s.removed;
        done += s.ticked;
        let mut o: Obj = vec![("hour".into(), n(hr as f64 * 3600.0))];
        o.extend(s.obj());
        o.extend([("scope".into(), n(scope)), ("done".into(), n(done))]);
        Value::Obj(o)
    });
    Value::Arr(rows.collect())
}

/// flow's text, with the hourly lines when `f` has them.
pub fn flow_text(f: &Value) -> String {
    let num = |k: &str| num_at(f, k);
    let t = |k: &str| txt(f, k);
    let mut out = vec![
        format!(
            "flow {} -> {} ({}h)",
            hm(f.at("from")),
            hm(f.at("to")),
            json::num((num("hours") * 10.0).round() / 10.0)
        ),
        format!(
            "  out: {} phases ticked ({}/h)",
            t("ticked"),
            t("out_per_h")
        ),
    ];
    out.extend(balance_lines(f));
    let d = num("out_per_h") - num("net_in_per_h");
    out.push(if d > 0.0 {
        format!("  net: draining {}/h", json::num(round2(d)))
    } else {
        format!(
            "  net: not draining (in {}/h, out {}/h)",
            t("net_in_per_h"),
            t("out_per_h")
        )
    });
    out.extend(breakdown_lines(f));
    out.join("\n") + "\n"
}

/// flow text's in, open, abandoned and resumed lines.
fn balance_lines(f: &Value) -> Vec<String> {
    let num = |k: &str| num_at(f, k);
    let t = |k: &str| txt(f, k);
    let mut out = Vec::new();
    let less = if num("abandoned") > 0.0 {
        format!(", less {} abandoned", t("abandoned"))
    } else {
        String::new()
    };
    out.push(format!(
        "  in:  {} phases ({}/h): {} plans started with {} open, {} added to running plans{less}; {} removed by rewrites",
        t("in"),
        t("in_per_h"),
        json::num(num("started") - num("resumed_plans")),
        t("started_open"),
        t("added"),
        t("removed")
    ));
    let dropped = if num("dropped") > 0.0 {
        format!(
            "; {} left open by sessions that ended or switched plans",
            t("dropped")
        )
    } else {
        String::new()
    };
    out.push(format!(
        "  open: {} at start, {} at end{dropped}",
        t("open_start"),
        t("open_end")
    ));
    if num("abandoned") > 0.0 {
        out.push(format!("  abandoned: {} phases came in with plans that ended or were switched away from unfinished, kept out of in", t("abandoned")));
    }
    if num("resumed_plans") > 0.0 {
        out.push(format!("  resumed: {} phases in {} plans another session left, taken up again and not counted in again", t("resumed"), t("resumed_plans")));
    }
    out
}

/// flow text's line per project, then one per hour when `f` has them.
fn breakdown_lines(f: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for p in f.at("by_project").items() {
        out.push(format!(
            "  {}: {} out, {} in, {} removed",
            txt(p, "project"),
            txt(p, "ticked"),
            txt(p, "in"),
            txt(p, "removed")
        ));
    }
    for x in f.at("hourly").items() {
        let g = |k: &str| txt(x, k);
        out.push(format!(
            "  {}  +{} -{} in, {} out, scope {}, done {}",
            hm(x.at("hour")),
            g("in"),
            g("removed"),
            g("ticked"),
            g("scope"),
            g("done")
        ));
    }
    out
}

/// A number a baseline must hold, or what is missing.
fn need(v: &Value, what: &str) -> Result<f64, String> {
    v.as_f64()
        .ok_or_else(|| format!("baseline: {what} is not a number"))
}

/// One schedule entry of a baseline against its steps since `m`, as vs counts it.
fn vs_row(s: &Value, mine: &[&Step], cur: Option<&Row>, t: f64) -> Result<Value, String> {
    let tv = n(t);
    let due = |k: &str| {
        let ph = s.at("phases").items();
        ph.iter()
            .filter(|p| json::cmp(p.at(k), &tv) != Ordering::Greater)
            .count() as f64
    };
    let sum = |f: fn(&Step) -> f64| mine.iter().map(|x| f(x)).sum::<f64>();
    let left = need(s.at("left"), "a schedule left")?;
    let (exp, act) = (due("p50"), sum(|x| x.ticked).min(left));
    let state = match cur {
        None => "gone",
        Some(r) if r.done_all() || act >= left => "finished",
        Some(_) if act > exp => "ahead",
        Some(_) if act < exp => "behind",
        Some(_) => "on track",
    };
    let p50 = |i: f64| need(nth(s.at("phases"), i).at("p50"), "a phase p50");
    let early = match state {
        "behind" => n(((t - p50(act)?) / 60.0).floor()),
        "ahead" => n(((p50(act - 1.0)? - t) / 60.0).floor()),
        _ => Value::Null,
    };
    let next = nth(s.at("phases"), act).at("name");
    Ok(Value::Obj(vec![
        ("target".into(), s.at("target").clone()),
        ("session_id".into(), s.at("session_id").clone()),
        ("left".into(), s.at("left").clone()),
        ("expected".into(), n(exp)),
        ("expected_slow".into(), n(due("slow"))),
        ("ticked".into(), n(act)),
        ("added".into(), n(sum(|x| x.added))),
        ("removed".into(), n(sum(|x| x.removed))),
        ("new_plans".into(), n(sum(|x| x.start))),
        ("state".into(), Value::Str(state.into())),
        (
            "next".into(),
            if next.truthy() {
                next.clone()
            } else {
                Value::Null
            },
        ),
        ("min".into(), early),
    ]))
}

/// vs($b; $t): a frozen forecast `b` against what happened by `t`: per baseline session the
/// phases expected by now (p50 and slow) against the phases it ticked, and the scope that came in.
pub fn vs(log: &Log, b: &Value, t: f64) -> Result<Value, String> {
    let m = need(b.at("made_epoch"), "made_epoch")?;
    let last = log.last_at(t);
    let st = log.window(m, t);
    let sched = b.at("schedule").items();
    let mut rows = vec![];
    for s in sched {
        let sid = s.at("session_id");
        let cur = last.and_then(|l| log.at_epoch(l).filter(|r| r.sid == sid).last());
        let mine: Vec<&Step> = st.iter().copied().filter(|x| x.sid == sid).collect();
        rows.push(vs_row(s, &mine, cur, t)?);
    }
    let f = Value::Obj(flow(log, m, t));
    let fa = |k: &str| f.at(k).clone();
    let total = |k: &str| n(rows.iter().filter_map(|r| r.at(k).as_f64()).sum());
    let mut states: Vec<&str> = rows.iter().filter_map(|r| r.at("state").as_str()).collect();
    states.sort_unstable();
    let states = states
        .chunk_by(|a, b| a == b)
        .map(|g| (g[0].to_string(), n(g.len() as f64)))
        .collect();
    let mut since: Vec<&Value> = st
        .iter()
        .filter(|x| x.start == 1.0 && !sched.iter().any(|s| s.at("session_id") == x.sid))
        .map(|x| x.sid)
        .collect();
    since.sort_by(|a, b| json::cmp(a, b));
    since.dedup_by(|a, b| a == b);
    Ok(Value::Obj(vec![
        ("label".into(), b.at("label").clone()),
        ("made_epoch".into(), b.at("made_epoch").clone()),
        ("now".into(), n(t)),
        ("hours".into(), n(round2((t - m) / 3600.0))),
        ("expected".into(), total("expected")),
        ("expected_slow".into(), total("expected_slow")),
        ("ticked".into(), total("ticked")),
        ("ticked_all".into(), fa("ticked")),
        ("states".into(), Value::Obj(states)),
        ("added".into(), total("added")),
        ("removed".into(), total("removed")),
        ("new_plans".into(), total("new_plans")),
        ("started_since".into(), n(since.len() as f64)),
        ("in".into(), fa("in")),
        ("in_per_h".into(), fa("net_in_per_h")),
        (
            "in_per_h_frozen".into(),
            b.at("drain").at("in_per_h").clone(),
        ),
        ("out_per_h".into(), fa("out_per_h")),
        ("sessions".into(), Value::Arr(rows)),
    ]))
}

/// vs's text: the totals, then the sessions behind and ahead, the furthest off first.
pub fn vs_text(v: &Value) -> String {
    let t = |k: &str| txt(v, k);
    let states = v.at("states");
    let seen: Vec<String> = ["finished", "ahead", "on track", "behind", "gone"]
        .iter()
        .filter(|k| !matches!(states.at(k), Value::Null))
        .map(|k| format!("{} {k}", states.at(k).text()))
        .collect();
    let mut out = vec![
        format!("vs baseline {} (frozen {}, {}h ago)", t("label"), hm(v.at("made_epoch")), t("hours")),
        format!("  ticked: {} of the {} phases expected by now ({} at the slow end), {} fleet-wide", t("ticked"), t("expected"), t("expected_slow"), t("ticked_all")),
        format!("  sessions: {}", seen.join(", ")),
        format!("  scope: +{} added to baseline plans, -{} removed, {} new plans in them, {} sessions started since", t("added"), t("removed"), t("new_plans"), t("started_since")),
        format!("  inflow: {}/h since against {}/h when frozen, out {}/h", t("in_per_h"), t("in_per_h_frozen"), t("out_per_h")),
    ];
    for (state, tail) in [("behind", "m past due on "), ("ahead", "m early")] {
        let mut rows: Vec<&Value> = v
            .at("sessions")
            .items()
            .iter()
            .filter(|r| r.at("state").as_str() == Some(state))
            .collect();
        rows.sort_by(|a, b| json::cmp(b.at("min"), a.at("min")));
        if !rows.is_empty() {
            out.push(format!("  {state}:"));
        }
        for r in rows {
            let target = r.at("target").text();
            let target = target
                .split_once('/')
                .map_or(target.as_str(), |(_, rest)| rest);
            let next = if state == "behind" {
                txt(r, "next")
            } else {
                String::new()
            };
            out.push(format!(
                "    {target}: {} of {} expected, {}{tail}{next}",
                txt(r, "ticked"),
                txt(r, "expected"),
                txt(r, "min")
            ));
        }
    }
    out.join("\n") + "\n"
}

/// When one baseline session ended by `t`: finished, gone (by the first sample that no longer
/// had it) or still open.
fn session_end(
    log: &Log,
    st: &[&Step],
    s: &Value,
    m: f64,
    t: f64,
    last: Option<f64>,
) -> Result<(Option<f64>, &'static str), String> {
    let sid = s.at("session_id");
    let left = need(s.at("left"), "a schedule left")?;
    let r: Vec<&Row> = log
        .of_sid(sid)
        .filter(|r| r.sid == sid && r.epoch > m && r.epoch <= t)
        .collect();
    // done when it says so, or once it has ticked as many phases as it had open, as vs counts it
    let mut mine: Vec<&&Step> = st.iter().filter(|x| x.sid == sid).collect();
    mine.sort_by(|a, b| a.epoch.total_cmp(&b.epoch));
    let mut ticked = (0.0, None);
    for x in mine {
        ticked.0 += x.ticked;
        if ticked.1.is_none() && ticked.0 >= left {
            ticked.1 = Some(x.epoch);
        }
    }
    let said = min(r.iter().filter(|r| r.done_all()).map(|r| r.epoch));
    if let Some(fin) = min(said.into_iter().chain(ticked.1)) {
        return Ok((Some(fin), "finished"));
    }
    let seen = max(r.iter().map(|r| r.epoch)).unwrap_or(m);
    Ok(match last {
        Some(l) if seen < l => (log.first_after(seen), "gone"),
        _ => (None, "open"),
    })
}

/// forecast_score($b; $t; $hz): the score of baseline `b` at `t` once it resolves: every one of its
/// sessions finished or gone, or `hz` hours passed. None until then, so a baseline is scored once;
/// none for a baseline with no scheduled session, which has no end to measure.
pub fn forecast_score(log: &Log, b: &Value, t: f64, hz: f64) -> Result<Option<Value>, String> {
    let m = need(b.at("made_epoch"), "made_epoch")?;
    let (last, st) = (log.last_at(t), log.window(m, t));
    let ends = b
        .at("schedule")
        .items()
        .iter()
        .map(|s| session_end(log, &st, s, m, t, last))
        .collect::<Result<Vec<_>, _>>()?;
    let open = ends.iter().filter(|(e, _)| e.is_none()).count();
    if ends.is_empty() || (open > 0 && t - m < hz * 3600.0) {
        return Ok(None);
    }
    let end = if open == 0 {
        max(ends.iter().filter_map(|e| e.0)).unwrap_or(t)
    } else {
        t
    };
    let f = Value::Obj(flow(log, m, end));
    Ok(Some(score_obj(b, t, m, end, &ends, &f)))
}

/// A resolved baseline's score: `ends` holds each scheduled session's end and how it ended, `end`
/// the last of them, or `t` when some are still open, and `f` the flow from `m` to `end`.
fn score_obj(
    b: &Value,
    t: f64,
    m: f64,
    end: f64,
    ends: &[(Option<f64>, &str)],
    f: &Value,
) -> Value {
    let open = ends.iter().filter(|(e, _)| e.is_none()).count();
    let ratio = |p: &Value| match p.as_f64() {
        Some(p) if p > m => n(round2((end - m) / (p - m))),
        _ => Value::Null,
    };
    let (p50, slow) = (b.at("last_p50"), b.at("last_slow"));
    let how = |h: &str| n(ends.iter().filter(|e| e.1 == h).count() as f64);
    let fa = |k: &str| f.at(k).clone();
    let done = open == 0;
    Value::Obj(vec![
        ("label".into(), b.at("label").clone()),
        ("made_epoch".into(), b.at("made_epoch").clone()),
        ("scored_epoch".into(), n(t)),
        (
            "resolved_by".into(),
            Value::Str(if done { "all done" } else { "horizon" }.into()),
        ),
        ("sessions".into(), n(ends.len() as f64)),
        ("finished".into(), how("finished")),
        ("gone".into(), how("gone")),
        ("open".into(), n(open as f64)),
        (
            "actual_last".into(),
            if done { n(end) } else { Value::Null },
        ),
        (
            "bound".into(),
            Value::Str(if done { "exact" } else { "lower" }.into()),
        ),
        ("pred_last_p50".into(), p50.clone()),
        ("pred_last_slow".into(), slow.clone()),
        ("pred_drain".into(), b.at("drain").at("epoch").clone()),
        ("ratio_p50".into(), ratio(p50)),
        ("ratio_slow".into(), ratio(slow)),
        (
            "error_min".into(),
            p50.as_f64()
                .map_or(Value::Null, |p| n(((end - p) / 60.0).floor())),
        ),
        (
            "within_slow".into(),
            Value::Bool(slow.as_f64().is_some_and(|s| end <= s)),
        ),
        ("in".into(), fa("in")),
        ("ticked".into(), fa("ticked")),
        ("in_per_h".into(), fa("net_in_per_h")),
        (
            "in_per_h_frozen".into(),
            b.at("drain").at("in_per_h").clone(),
        ),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    const E: f64 = 1_800_000_000.0;

    /// s1 runs plan a.md, ticking, adding and removing phases; s2 runs a plan of its own and
    /// leaves it open; s3 resumes a.md from another directory; s5 counts no phases.
    const ROWS: &str = r#"
{"epoch":1800000000,"session_id":"s1","plan_file":"/p/a.md","phases_total":3,"phases_done":0,"project":"x","finished":false}
{"epoch":1800000000,"session_id":"s2","plan_file":"-","phases_total":2,"phases_done":0,"project":"y","finished":false}
{"epoch":1800000600,"session_id":"s1","plan_file":"/p/a.md","phases_total":4,"phases_done":1,"project":"x","finished":false}
{"epoch":1800000600,"session_id":"s2","plan_file":"-","phases_total":2,"phases_done":1,"project":"y","finished":false}
{"epoch":1800001200,"session_id":"s1","plan_file":"/p/a.md","phases_total":3,"phases_done":2,"project":"x","finished":false}
{"epoch":1800001200,"session_id":"s3","plan_file":"/q/a.md","phases_total":3,"phases_done":2,"project":"x","finished":false}
{"epoch":1800001200,"session_id":"s5","plan_file":null,"phases_total":null,"phases_done":null,"project":"z","finished":false}
{"epoch":1800004000,"session_id":"s1","plan_file":"/p/a.md","phases_total":3,"phases_done":3,"project":"x","finished":true}
{"epoch":1800004000,"session_id":"s3","plan_file":"/q/a.md","phases_total":3,"phases_done":3,"project":"x","finished":false}
"#;

    const BASELINE: &str = r#"{"label":"t1","made_epoch":1799999900,"last_p50":1800003000,"last_slow":1800006000,"drain":{"in_per_h":1.5,"epoch":null},"schedule":[
 {"session_id":"s1","target":"lab/dotfiles-agent-1:1","left":3,"phases":[{"name":"one","p50":1800000300,"slow":1800000900},{"name":"two","p50":1800000500,"slow":1800001500},{"name":"three","p50":1800003000,"slow":1800006000}]},
 {"session_id":"s2","target":"lab/dotfiles-agent-2:1","left":2,"phases":[{"name":"a","p50":1800002000,"slow":1800002500},{"name":"b","p50":1800002600,"slow":1800002900}]},
 {"session_id":"s3","target":"lab/dotfiles-agent-3:1","left":3,"phases":[{"name":"c","p50":1800000100,"slow":1800000200},{"name":"d","p50":1800000200,"slow":1800000400},{"name":"e","p50":1800000300,"slow":1800000500}]}]}"#;

    fn rows() -> Vec<Value> {
        json::stream(ROWS).map(|r| r.unwrap().0).collect()
    }

    fn baseline() -> Value {
        json::parse(BASELINE).unwrap()
    }

    fn flow_json(log: &Log, a: f64, b: f64) -> String {
        Value::Obj(flow(log, a, b)).to_json()
    }

    // Each expected line is what the jq flow, vs and forecast_score printed for these rows.

    #[test]
    fn a_flow_counts_starts_ticks_scope_and_a_resumed_and_an_abandoned_plan() {
        let rows = rows();
        let log = Log::new(&rows);
        assert_eq!(
            flow_json(&log, E - 100.0, E + 4000.0),
            r#"{"from":1799999900,"to":1800004000,"hours":1.14,"ticked":5,"added":1,"removed":1,"started":3,"started_open":5,"resumed":1,"resumed_plans":1,"abandoned":1,"in":5,"net_in":4,"in_per_h":4.39,"out_per_h":4.39,"net_in_per_h":3.51,"open_start":0,"open_end":0,"handed":1,"dropped":0,"by_project":[{"project":"x","ticked":4,"added":1,"removed":1,"started":2,"started_open":3,"resumed":1,"resumed_plans":1,"abandoned":0,"in":4},{"project":"y","ticked":1,"added":0,"removed":0,"started":1,"started_open":2,"resumed":0,"resumed_plans":0,"abandoned":1,"in":1}],"hourly":[{"hour":1800000000,"ticked":3,"added":1,"removed":1,"started":3,"started_open":5,"resumed":1,"resumed_plans":1,"abandoned":1,"in":5,"scope":4,"done":3},{"hour":1800003600,"ticked":2,"added":0,"removed":0,"started":0,"started_open":0,"resumed":0,"resumed_plans":0,"abandoned":0,"in":0,"scope":4,"done":5}]}"#
        );
        let mut mid = flow(&log, E + 600.0, E + 1200.0);
        mid.retain(|(k, _)| k != "by_project" && k != "hourly");
        assert_eq!(
            Value::Obj(mid).to_json(),
            r#"{"from":1800000600,"to":1800001200,"hours":0.17,"ticked":1,"added":0,"removed":1,"started":1,"started_open":0,"resumed":1,"resumed_plans":1,"abandoned":0,"in":0,"net_in":-1,"in_per_h":0,"out_per_h":6,"net_in_per_h":-6,"open_start":4,"open_end":2,"handed":1,"dropped":0}"#
        );
    }

    #[test]
    fn a_flow_over_no_samples_or_no_time_has_no_rates() {
        let log = Log::new(&[]);
        assert_eq!(
            flow_json(&log, 0.0, 0.0),
            r#"{"from":0,"to":0,"hours":0,"ticked":0,"added":0,"removed":0,"started":0,"started_open":0,"resumed":0,"resumed_plans":0,"abandoned":0,"in":0,"net_in":0,"in_per_h":null,"out_per_h":null,"net_in_per_h":null,"open_start":0,"open_end":0,"handed":0,"dropped":0,"by_project":[],"hourly":[]}"#
        );
    }

    #[test]
    fn flow_text_names_the_window_the_balance_and_each_hour() {
        let rows = rows();
        let f = Value::Obj(flow(&Log::new(&rows), E - 100.0, E + 4000.0));
        let hm = |t: f64| clock::local_hm(t as i64);
        let want = format!(
            "flow {} -> {} (1.1h)
  out: 5 phases ticked (4.39/h)
  in:  5 phases (4.39/h): 2 plans started with 5 open, 1 added to running plans, less 1 abandoned; 1 removed by rewrites
  open: 0 at start, 0 at end
  abandoned: 1 phases came in with plans that ended or were switched away from unfinished, kept out of in
  resumed: 1 phases in 1 plans another session left, taken up again and not counted in again
  net: draining 0.88/h
  x: 4 out, 4 in, 1 removed
  y: 1 out, 1 in, 0 removed
  {}  +5 -1 in, 3 out, scope 4, done 3
  {}  +0 -0 in, 2 out, scope 4, done 5
",
            hm(E - 100.0),
            hm(E + 4000.0),
            hm(E),
            hm(E + 3600.0)
        );
        assert_eq!(flow_text(&f), want);
    }

    #[test]
    fn vs_sets_each_session_behind_ahead_gone_on_track_or_finished() {
        let rows = rows();
        let log = Log::new(&rows);
        let vs_at = |t: f64| vs(&log, &baseline(), t).unwrap();
        assert_eq!(
            vs_at(E + 700.0).to_json(),
            r#"{"label":"t1","made_epoch":1799999900,"now":1800000700,"hours":0.22,"expected":5,"expected_slow":3,"ticked":2,"ticked_all":2,"states":{"ahead":1,"behind":1,"gone":1},"added":1,"removed":0,"new_plans":2,"started_since":0,"in":5,"in_per_h":22.5,"in_per_h_frozen":1.5,"out_per_h":9,"sessions":[{"target":"lab/dotfiles-agent-1:1","session_id":"s1","left":3,"expected":2,"expected_slow":0,"ticked":1,"added":1,"removed":0,"new_plans":1,"state":"behind","next":"two","min":3},{"target":"lab/dotfiles-agent-2:1","session_id":"s2","left":2,"expected":0,"expected_slow":0,"ticked":1,"added":0,"removed":0,"new_plans":1,"state":"ahead","next":"b","min":21},{"target":"lab/dotfiles-agent-3:1","session_id":"s3","left":3,"expected":3,"expected_slow":3,"ticked":0,"added":0,"removed":0,"new_plans":0,"state":"gone","next":"c","min":null}]}"#
        );
        let states = |v: Value| v.at("states").to_json();
        assert_eq!(
            states(vs_at(E + 1300.0)),
            r#"{"behind":1,"gone":1,"on track":1}"#
        );
        assert_eq!(states(vs_at(E + 4000.0)), r#"{"finished":2,"gone":1}"#);
        assert_eq!(
            vs_text(&vs_at(E + 700.0)),
            format!(
                "vs baseline t1 (frozen {}, 0.22h ago)
  ticked: 2 of the 5 phases expected by now (3 at the slow end), 2 fleet-wide
  sessions: 1 ahead, 1 behind, 1 gone
  scope: +1 added to baseline plans, -0 removed, 2 new plans in them, 0 sessions started since
  inflow: 22.5/h since against 1.5/h when frozen, out 9/h
  behind:
    dotfiles-agent-1:1: 1 of 2 expected, 3m past due on two
  ahead:
    dotfiles-agent-2:1: 1 of 0 expected, 21m early
",
                clock::local_hm(E as i64 - 100)
            )
        );
    }

    #[test]
    fn a_baseline_is_scored_once_all_its_sessions_end_or_its_horizon_passes() {
        let rows = rows();
        let log = Log::new(&rows);
        let score = |t: f64, hz: f64| {
            forecast_score(&log, &baseline(), t, hz)
                .unwrap()
                .map(|v| v.to_json())
        };
        assert_eq!(score(E + 1300.0, 48.0), None, "two sessions still open");
        assert_eq!(
            score(E + 1300.0, 0.1).unwrap(),
            r#"{"label":"t1","made_epoch":1799999900,"scored_epoch":1800001300,"resolved_by":"horizon","sessions":3,"finished":0,"gone":1,"open":2,"actual_last":null,"bound":"lower","pred_last_p50":1800003000,"pred_last_slow":1800006000,"pred_drain":null,"ratio_p50":0.45,"ratio_slow":0.23,"error_min":-29,"within_slow":true,"in":5,"ticked":3,"in_per_h":10.29,"in_per_h_frozen":1.5}"#
        );
        assert_eq!(
            score(E + 4000.0, 48.0).unwrap(),
            r#"{"label":"t1","made_epoch":1799999900,"scored_epoch":1800004000,"resolved_by":"all done","sessions":3,"finished":2,"gone":1,"open":0,"actual_last":1800004000,"bound":"exact","pred_last_p50":1800003000,"pred_last_slow":1800006000,"pred_drain":null,"ratio_p50":1.32,"ratio_slow":0.67,"error_min":16,"within_slow":true,"in":5,"ticked":5,"in_per_h":3.51,"in_per_h_frozen":1.5}"#
        );
        let none = json::parse(r#"{"label":"n","made_epoch":1799999900,"schedule":[]}"#).unwrap();
        assert_eq!(
            forecast_score(&log, &none, E + 9e5, 0.0).unwrap(),
            None,
            "no session: no end to measure"
        );
        let bad = json::parse(r#"{"label":"b","schedule":[]}"#).unwrap();
        assert!(forecast_score(&log, &bad, E, 0.0).is_err(), "no made_epoch");
    }

    #[test]
    fn an_index_counts_from_the_end_when_negative_and_is_null_past_either_end() {
        let a = json::parse("[1,2,3]").unwrap();
        assert_eq!(nth(&a, 0.0).to_json(), "1");
        assert_eq!(nth(&a, -1.0).to_json(), "3");
        assert_eq!(nth(&a, 3.0).to_json(), "null");
        assert_eq!(nth(&a, -4.0).to_json(), "null");
    }
}
