//! fleet-bench flow: phases in against phases out over the session samples (progress rows).
//! It prints what the jq it replaced printed, byte for byte, except a computed -0, which json::num prints as 0.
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

use super::vals::{n, round2};
use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};

type Obj = Vec<(String, Value)>;

fn max(xs: impl Iterator<Item = f64>) -> Option<f64> {
    xs.reduce(f64::max)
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
    /// Row indexes in epoch order, so a window's samples are a binary search, not a scan.
    by_epoch: Vec<usize>,
}

impl<'a> Log<'a> {
    pub fn new(values: &'a [Value]) -> Log<'a> {
        let rows: Vec<Row> = values.iter().filter_map(Row::new).collect();
        let steps = steps(&rows);
        let mut by_epoch: Vec<usize> = (0..rows.len()).collect();
        by_epoch.sort_by(|&a, &b| rows[a].epoch.total_cmp(&rows[b].epoch));
        Log {
            rows,
            steps,
            by_epoch,
        }
    }

    /// The rows sampled at `e`.
    fn at_epoch(&self, e: f64) -> impl Iterator<Item = &Row<'a>> {
        let lo = self.by_epoch.partition_point(|&i| self.rows[i].epoch < e);
        let hi = self.by_epoch.partition_point(|&i| self.rows[i].epoch <= e);
        self.by_epoch[lo..hi].iter().map(|&i| &self.rows[i])
    }

    /// The newest sample at or before `t`.
    fn last_at(&self, t: f64) -> Option<f64> {
        let k = self.by_epoch.partition_point(|&i| self.rows[i].epoch <= t);
        k.checked_sub(1).map(|k| self.rows[self.by_epoch[k]].epoch)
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

    fn rows() -> Vec<Value> {
        json::stream(ROWS).map(|r| r.unwrap().0).collect()
    }

    fn flow_json(log: &Log, a: f64, b: f64) -> String {
        Value::Obj(flow(log, a, b)).to_json()
    }

    // Each expected line is what the jq flow printed for these rows.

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
}
