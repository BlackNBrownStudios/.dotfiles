//! What the canary verb computes (call-graph band 1, plan P145; the verb itself is
//! `canary_cmd`, P248): the context ablation's verdict over the graded scores, the task list and
//! the lanes. The cli arm reads the files and the words; this module is the jq each verb ran.

use super::kpi::{self, graded, ratio, Canary, Obj};
use super::models;
use super::reds::key;
use super::vals::{cnt, entry_key, items, round1, round2, s};
use crate::json::put_key as put;
use crate::json::{self, or_dash, Value};
use std::collections::HashMap;

/// The ablation settings canary ablate needs: a task list, reps of at least 1, the prune gain.
pub fn ablation_ok(cfg: &Value) -> bool {
    let tasks = matches!(cfg.at("tasks"), Value::Arr(t) if !t.is_empty());
    let reps = cfg.at("reps").as_f64().is_some_and(|r| r >= 1.0);
    tasks && reps && cfg.at("min_gain_pts").as_f64().is_some()
}

/// The context conditions, smallest first: the walk keeps the smaller on a tie.
const ORDER: [&str; 3] = ["minimal", "domain", "full"];

/// One condition's cell: the first `reps` graded runs of each task (oldest first), their passes
/// against the `want` runs, the runs not graded, the pass rate, and each path the runs opened with
/// its count (the condition's leak audit: the paths its runs read). A run not run or an instrument
/// fault is no run.
fn cell(rows: &[Canary], c: &str, reps: f64, want: f64) -> Value {
    let cr: Vec<&Canary> = rows
        .iter()
        .filter(|g| g.row.at("context").as_str() == Some(c))
        .collect();
    let by_id = json::group_by(cr.iter().filter(|g| g.pass != Value::Null).collect(), |g| {
        g.row.at("id").clone()
    });
    // `.[:reps]`: jq rounds a slice's end up
    let ran: Vec<&&Canary> = by_id
        .into_iter()
        .flat_map(|g| {
            let mut g = json::sort_by(g, |g| g.row.at("epoch").clone());
            g.truncate(reps.ceil() as usize);
            g
        })
        .collect();
    let passes = ran.iter().filter(|g| g.pass == Value::Bool(true)).count();
    let opened: Vec<Value> = ran
        .iter()
        .flat_map(|g| items(g.row.at("opened")).unwrap_or_default())
        .cloned()
        .collect();
    let opened = json::group_by(opened, Value::clone)
        .into_iter()
        .map(|g| (entry_key(&g[0]), cnt(g.len())))
        .collect();
    let rate = match ran.len() {
        0 => Value::Null,
        n => Value::Num((passes as f64 / n as f64 * 100.0).round()),
    };
    let not_run = cr.iter().filter(|g| g.pass == Value::Null).count();
    Value::obj(vec![
        ("condition", s(c)),
        ("runs", cnt(ran.len())),
        ("passes", cnt(passes)),
        ("want", Value::Num(want)),
        ("not_run", cnt(not_run)),
        ("rate", rate),
        ("opened", Value::Obj(opened)),
    ])
}

/// The registered rule's pick among the cells: walking up from minimal, a larger condition is kept
/// only at `gain` points or more over the one kept so far (compared as exact fractions).
fn kept(cells: &[Value], gain: f64) -> usize {
    let (mut kept, mut p, mut n) = (0, cells[0].at("passes").f(), cells[0].at("runs").f());
    for (i, c) in cells.iter().enumerate().skip(1) {
        let (cp, cn) = (c.at("passes").f(), c.at("runs").f());
        if n > 0.0 && cn > 0.0 && (cp * n - p * cn) * 100.0 >= gain * n * cn {
            (kept, p, n) = (i, cp, cn);
        }
    }
    kept
}

/// canary ablate: each condition's graded runs of the registered tasks on the claude harness, and
/// the registered rule's verdict, pending until every condition has its `reps` runs of each task.
pub fn ablate(cfg: &Value, k: Vec<Value>) -> Value {
    let tasks = cfg.at("tasks").items();
    let reps = cfg.at("reps").as_f64().unwrap_or(0.0);
    let want = tasks.len() as f64 * reps;
    let claude = s("claude");
    let rows: Vec<Canary> = graded(k)
        .into_iter()
        .filter(|g| {
            g.row.or("harness", &claude) == &claude
                && tasks.contains(g.row.at("id"))
                && g.row
                    .at("context")
                    .as_str()
                    .is_some_and(|x| ORDER.contains(&x))
        })
        .collect();
    let cells: Vec<Value> = ORDER.iter().map(|c| cell(&rows, c, reps, want)).collect();
    let complete = cells.iter().all(|c| c.at("runs").f() >= want);
    let pick = kept(&cells, cfg.at("min_gain_pts").as_f64().unwrap_or(0.0));
    let rule = format!(
        "a larger condition is kept over the smaller one kept so far only at {} points or more; ties go to less text",
        cfg.at("min_gain_pts").text()
    );
    Value::obj(vec![
        ("rule", Value::Str(rule)),
        ("tasks", cnt(tasks.len())),
        ("reps", cfg.at("reps").clone()),
        ("conditions", Value::Arr(cells)),
        ("complete", Value::Bool(complete)),
        ("verdict", s(if complete { ORDER[pick] } else { "pending" })),
        ("provisional", s(ORDER[pick])),
    ])
}

/// canary ablate's text: the rule, a line per condition, the verdict.
pub fn ablate_text(v: &Value) -> String {
    let mut out = format!(
        "canary ablate: {} tasks x {} reps a condition; {}\n",
        v.at("tasks").text(),
        v.at("reps").text(),
        v.at("rule").text()
    );
    for c in v.at("conditions").items() {
        out += &format!(
            "{}\t{}/{} of {} runs\tpass {}%\t{} not run\t{} paths opened\n",
            c.at("condition").text(),
            c.at("passes").text(),
            c.at("runs").text(),
            c.at("want").text(),
            or_dash(c.at("rate")),
            c.at("not_run").text(),
            c.at("opened").len()
        );
    }
    out += &if v.at("complete") == &Value::Bool(true) {
        format!("verdict: keep {}\n", v.at("verdict").text())
    } else {
        format!(
            "verdict: pending (provisional {})\n",
            v.at("provisional").text()
        )
    };
    out
}

/// canary_tasks' check on one value of a task file, in the jq select's order so an index error
/// shows where jq's would: the strings id, project, base and task, a merge string or an
/// `oracle.script` with `oracle.answer.{script,cmd}`, a whole `pts` of at least 1, and the
/// `oracle.paths` and `oracle.cmd` arrays.
pub fn task_ok(t: &Value) -> Result<bool, String> {
    let is = |v: &Value, want: &str| {
        matches!(
            (v, want),
            (Value::Str(_), "string") | (Value::Arr(_), "array")
        )
    };
    let at =
        |path: &[&str]| -> Result<&Value, String> { path.iter().try_fold(t, |v, k| key(v, k)) };
    for k in ["id", "project", "base"] {
        if !is(at(&[k])?, "string") {
            return Ok(false);
        }
    }
    if !is(at(&["merge"])?, "string")
        && !(is(at(&["oracle", "script"])?, "string")
            && is(at(&["oracle", "answer", "script"])?, "string")
            && is(at(&["oracle", "answer", "cmd"])?, "array"))
    {
        return Ok(false);
    }
    if !is(at(&["task"])?, "string") {
        return Ok(false);
    }
    match at(&["pts"])?.as_f64() {
        Some(p) if p >= 1.0 && p == p.floor() => {}
        _ => return Ok(false),
    }
    Ok(is(at(&["oracle", "paths"])?, "array") && is(at(&["oracle", "cmd"])?, "array"))
}

/// A graded score's `instrument` as `canary_graded` leaves it: true for a fault, else the row's.
fn instrument(g: &Canary) -> Value {
    match g.fault {
        true => Value::Bool(true),
        false => g.row.at("instrument").clone(),
    }
}

/// canary_list's row per task: its newest graded score (the last of the newest) and its runs.
pub fn task_list(tasks: &[Value], scores: Vec<Value>) -> Vec<Value> {
    let k = graded(scores);
    let row = |t: &Value| {
        let rs: Vec<&Canary> = k.iter().filter(|g| g.row.at("id") == t.at("id")).collect();
        let l = rs.iter().copied().reduce(|a, b| {
            match json::cmp(b.row.at("epoch"), a.row.at("epoch")) {
                std::cmp::Ordering::Less => a,
                _ => b,
            }
        });
        let or_null = |key| l.map_or(Value::Null, |g| g.row.or(key, &Value::Null).clone());
        let inst = l.map(instrument).filter(Value::truthy);
        Value::obj(vec![
            ("id", t.at("id").clone()),
            ("project", t.at("project").clone()),
            ("pr", t.at("pr").clone()),
            ("pts", t.at("pts").clone()),
            ("last_run", or_null("run")),
            ("last_pass", l.map_or(Value::Null, |g| g.pass.clone())),
            ("last_end", or_null("end_reason")),
            ("last_instrument", inst.unwrap_or(Value::Bool(false))),
            ("runs", Value::Num(rs.len() as f64)),
        ])
    };
    tasks.iter().map(row).collect()
}

/// `canary verdict <run> --json`: the run's task, lane, verdict and why it got it. A run that did
/// not pass says why from its oracle log (`<run>.log`, None when there is none; oracle_reason),
/// unless the week's positive control failed or the session ended outside the model, which the
/// score row says on its own.
pub(super) fn run_row(word: &str, g: &Canary, log: Option<&str>) -> Value {
    let r = &g.row;
    let rc = r.at("rc");
    let batch = g.fault && rc != &Value::Num(127.0) && rc != &Value::Num(98.0);
    let why = match (word, r.at("end_reason").as_str()) {
        ("pass", _) => String::new(),
        _ if batch => "the week's positive control failed, so no run that week is graded".into(),
        ("not-run", Some(end)) => format!("the session ended outside the model ({end})"),
        _ => log.map_or_else(|| "no oracle log".to_string(), oracle_reason),
    };
    let keys = ["run", "id", "harness", "model", "effort", "end_reason"];
    let mut row: Vec<_> = keys.map(|k| (k, r.at(k).clone())).into();
    row.extend([("verdict", s(word)), ("reason", s(&why))]);
    Value::obj(row)
}

/// The line of an oracle log that says why a run failed: the oracle's own `oracle:` line, else the
/// first failed test (TAP `not ok`, pytest `FAILED`), else the first error line, else its last
/// line; empty for an empty log.
pub fn oracle_reason(log: &str) -> String {
    let lines: Vec<&str> = log
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let first = |says: &dyn Fn(&str) -> bool| lines.iter().copied().find(|l| says(l));
    first(&|l| l.starts_with("oracle: "))
        .map(|l| l.trim_start_matches("oracle: "))
        .or_else(|| first(&|l| l.starts_with("not ok ") || l.starts_with("FAILED ")))
        .or_else(|| first(&|l| l.to_ascii_lowercase().starts_with("error")))
        .or_else(|| lines.last().copied())
        .unwrap_or("")
        .to_string()
}

/// canary_list's text line of one task row.
pub fn task_line(r: &Value) -> String {
    let last = if r.at("last_run") == &Value::Null {
        "never scored".to_string()
    } else {
        let how = if r.at("last_instrument").truthy() {
            "instrument".to_string()
        } else if r.at("last_pass") == &Value::Null {
            format!(
                "not run ({})",
                r.or("last_end", &Value::Str("?".into())).text()
            )
        } else if r.at("last_pass").truthy() {
            "pass".to_string()
        } else {
            "fail".to_string()
        };
        format!("{}: {how}", r.at("last_run").text())
    };
    format!(
        "{}\t{}\t{} runs\t{last}\t{} pts",
        r.at("id").text(),
        or_dash(r.at("pr")),
        r.at("runs").text(),
        r.at("pts").text()
    )
}

/// jq's `mean(f)` in canary_lanes: the mean of the numbers among `xs`, none of none.
fn mean(xs: impl IntoIterator<Item = Value>) -> Option<f64> {
    let ns: Vec<f64> = xs.into_iter().filter_map(|v| v.as_f64()).collect();
    match ns.len() {
        0 => None,
        n => Some(ns.iter().sum::<f64>() / n as f64),
    }
}

/// `passed`: the runs that passed.
fn passed(rs: &[&Canary]) -> usize {
    rs.iter().filter(|g| g.pass == Value::Bool(true)).count()
}

/// `per_task($i)`: a task's pass rate over `rs`, so a task weighs one however many weeks ran it.
fn per_task(rs: &[&Canary], i: &Value) -> f64 {
    let of: Vec<&Canary> = rs.iter().copied().filter(|g| g.row.at("id") == i).collect();
    passed(&of) as f64 / of.len() as f64
}

/// Where interval `a` sits against `b`, null without both.
fn vs_ci(a: &Value, b: &Value) -> Value {
    if a == &Value::Null || b == &Value::Null {
        return Value::Null;
    }
    let side = if json::cmp(a.at("lo"), b.at("hi")) == std::cmp::Ordering::Greater {
        "above"
    } else if json::cmp(a.at("hi"), b.at("lo")) == std::cmp::Ordering::Less {
        "below"
    } else {
        "overlap"
    };
    Value::Str(side.into())
}

/// canary_lanes: one row per harness, model, effort and context over every graded score, joined
/// to the newest outcome of its session; with `pts` (task id -> size), one per lane and size; with
/// `version`, one per lane and the Claude Code version its runs recorded (`cc_version`, null before
/// score recorded it), so two models compare under one version.
pub fn lanes(
    scores: Vec<Value>,
    outcomes: &[Value],
    pts: Option<&[Value]>,
    version: bool,
) -> Vec<Value> {
    let k = graded(scores);
    let base: Vec<&Canary> = k
        .iter()
        .filter(|g| kpi::canary_base(&g.row) && g.pass != Value::Null)
        .collect();
    let l = Lanes {
        os: outcomes
            .iter()
            .filter_map(|o| Some((o.at("session_id").as_str()?, o)))
            .collect(),
        size: pts.map(|ts| {
            ts.iter()
                .filter_map(|t| Some((t.at("id").as_str()?, t.at("pts"))))
                .collect()
        }),
        bt: json::unique(base.iter().map(|g| g.row.at("id").clone()).collect()),
        base,
        version,
    };
    let mut keyed: Vec<(Value, &Canary)> = k.iter().map(|g| (l.key(&g.row), g)).collect();
    keyed.sort_by(|a, b| json::cmp(&a.0, &b.0));
    let mut groups: Vec<Vec<&Canary>> = Vec::new();
    for (i, (kv, g)) in keyed.iter().enumerate() {
        match i > 0 && json::cmp(&keyed[i - 1].0, kv) == std::cmp::Ordering::Equal {
            true => groups.last_mut().expect("a group").push(g),
            false => groups.push(vec![g]),
        }
    }
    groups.iter().map(|g| l.row(g)).collect()
}

/// What every lane row reads: the newest outcome by session, the task sizes when by size, and
/// the claude base's runs (`canary_base`, ran) and their tasks.
struct Lanes<'a> {
    os: HashMap<&'a str, &'a Value>,
    size: Option<HashMap<&'a str, &'a Value>>,
    base: Vec<&'a Canary>,
    bt: Vec<Value>,
    version: bool,
}

impl Lanes<'_> {
    /// A score's task size when the lanes are by size: null for a task gone from the file.
    fn pts_of(&self, r: &Value) -> Option<Value> {
        let m = self.size.as_ref()?;
        let id = r.or("id", &Value::Null).as_str().unwrap_or("");
        Some(m.get(id).map_or(Value::Null, |v| (*v).clone()))
    }

    /// The group_by key: harness, model, effort, a context other than full, the Claude Code version
    /// when by version, then the size.
    fn key(&self, r: &Value) -> Value {
        let none = s("");
        let ctx = match r.or("context", &none) {
            c if c == &s("full") => none.clone(),
            c => c.clone(),
        };
        let mut key = vec![
            r.or("harness", &s("claude")).clone(),
            r.or("model", &none).clone(),
            r.or("effort", &none).clone(),
            ctx,
        ];
        if self.version {
            key.push(r.at("cc_version").clone());
        }
        key.extend(
            self.pts_of(r)
                .map(|p| if p.truthy() { p } else { Value::Num(0.0) }),
        );
        Value::Arr(key)
    }

    /// One lane's row over its scores `g`. A run not run counts as not_run (an instrument fault
    /// as instrument), in no rate or mean.
    fn row(&self, g: &[&Canary]) -> Value {
        let first = &g[0].row;
        let mut o = Obj::new();
        put(&mut o, "harness", first.or("harness", &s("claude")).clone());
        put(&mut o, "model", first.or("model", &Value::Null).clone());
        put(&mut o, "effort", first.or("effort", &Value::Null).clone());
        if first.at("context").truthy() && first.at("context") != &s("full") {
            put(&mut o, "context", first.at("context").clone());
        }
        if self.version {
            put(&mut o, "cc_version", first.at("cc_version").clone());
        }
        if let Some(p) = self.pts_of(first) {
            put(&mut o, "pts", p);
        }
        let inst = g.iter().filter(|c| instrument(c).truthy()).count();
        let ran: Vec<&Canary> = g
            .iter()
            .copied()
            .filter(|c| c.pass != Value::Null)
            .collect();
        let (n, got) = (ran.len() as f64, passed(&ran) as f64);
        let ids = json::unique(ran.iter().map(|c| c.row.at("id").clone()).collect());
        put(&mut o, "runs", Value::Num(n));
        put(
            &mut o,
            "not_run",
            Value::Num((g.len() - ran.len() - inst) as f64),
        );
        put(&mut o, "instrument", Value::Num(inst as f64));
        put(&mut o, "tasks", Value::Num(ids.len() as f64));
        put(&mut o, "pass_rate", ratio(got, n));
        put(&mut o, "pass_ci", models::wilson(got, n));
        let isbase = g.iter().any(|c| kpi::canary_base(&c.row));
        self.same_tasks(&mut o, &ran, &ids, isbase);
        self.per_run(&mut o, &ran);
        Value::Obj(o)
    }

    /// The same-task columns: the lane's pass rate and claude's over the tasks it shares with the
    /// base, each task weighing one, so their intervals are over the tasks; none on the base lane.
    fn same_tasks(&self, o: &mut Obj, ran: &[&Canary], ids: &[Value], isbase: bool) {
        let st: Vec<Value> = ids
            .iter()
            .filter(|i| self.bt.contains(i))
            .cloned()
            .collect();
        let ns = st.len() as f64;
        let rate = |rs: &[&Canary]| match isbase {
            true => None,
            false => mean(st.iter().map(|i| Value::Num(per_task(rs, i)))),
        };
        let (ps, cs) = (rate(ran), rate(&self.base));
        let ci = |r: Option<f64>| r.map_or(Value::Null, |r| models::wilson(r * ns, ns));
        let (pci, cci) = (ci(ps), ci(cs));
        put(
            o,
            "same_tasks",
            if isbase { Value::Null } else { Value::Num(ns) },
        );
        put(
            o,
            "pass_rate_same",
            crate::json::num_or_null(ps.map(round2)),
        );
        put(o, "pass_same_ci", pci.clone());
        put(
            o,
            "claude_pass_rate_same",
            crate::json::num_or_null(cs.map(round2)),
        );
        put(o, "claude_same_ci", cci.clone());
        put(o, "vs_claude", vs_ci(&pci, &cci));
    }

    /// The per-run columns, each a mean over the runs joined to their session's outcome row.
    fn per_run(&self, o: &mut Obj, ran: &[&Canary]) {
        let none = s("");
        let rs: Vec<Option<&Value>> = ran
            .iter()
            .map(|c| {
                let sid = c.row.or("session_id", &none).as_str().unwrap_or("");
                self.os.get(sid).copied()
            })
            .collect();
        let per = |f: fn(&Value) -> &Value| {
            mean(rs.iter().map(|o| o.map_or(Value::Null, |o| f(o).clone())))
        };
        let joined = rs.iter().filter(|o| o.is_some_and(Value::truthy)).count();
        put(o, "joined", Value::Num(joined as f64));
        let min = per(|o| o.at("duration_s")).map(|m| round1(m / 60.0));
        put(o, "min_per_run", crate::json::num_or_null(min));
        let turns = per(|o| o.at("activity").at("api_messages")).map(round1);
        put(o, "turns_per_run", crate::json::num_or_null(turns));
        put(
            o,
            "cost_per_run",
            crate::json::num_or_null(per(|o| o.at("cost_usd")).map(round1)),
        );
        put(
            o,
            "tokens_per_run",
            crate::json::num_or_null(per(|o| o.at("tokens_total")).map(f64::round)),
        );
    }
}

/// The entry's `lane_label`: a canary lane as list and scorecard print it.
fn lane_label(r: &Value) -> String {
    let tag = |k, mark| match r.at(k).truthy() {
        true => format!("{mark}{}", r.at(k).text()),
        false => String::new(),
    };
    format!(
        "{}/{}{}{}",
        r.at("harness").text(),
        or_dash(r.at("model")),
        tag("effort", "@"),
        tag("context", "#")
    )
}

/// canary list --by's text line of one lane row.
pub fn lane_line(r: &Value) -> String {
    let n = |k| r.at(k).as_f64().unwrap_or(0.0);
    let mut l = lane_label(r);
    if let Value::Obj(kv) = r {
        if kv.iter().any(|(k, _)| k == "pts") {
            l += &format!("\t{} pts", or_dash(r.at("pts")));
        }
        if kv.iter().any(|(k, _)| k == "cc_version") {
            l += &format!("\tcc {}", or_dash(r.at("cc_version")));
        }
    }
    l += &format!("\t{} runs", r.at("runs").text());
    if n("not_run") > 0.0 {
        l += &format!(" (+{} not run)", r.at("not_run").text());
    }
    if n("instrument") > 0.0 {
        l += &format!(" (+{} instrument)", r.at("instrument").text());
    }
    l += &format!(
        "\t{} tasks\tpass {}",
        r.at("tasks").text(),
        models::ci_cell(r.at("pass_rate"), r.at("pass_ci"), r.at("runs"))
    );
    if r.at("same_tasks") != &Value::Null {
        let st = r.at("same_tasks");
        l += &format!(
            "\tsame {}: pass {} vs claude {}",
            st.text(),
            models::ci_cell(r.at("pass_rate_same"), r.at("pass_same_ci"), st),
            models::ci_cell(r.at("claude_pass_rate_same"), r.at("claude_same_ci"), st)
        );
        if r.at("vs_claude").truthy() {
            l += &format!(", {}", r.at("vs_claude").text());
        }
    }
    let d = |k| or_dash(r.at(k));
    format!(
        "{l}\t{} joined\t{} min\t{} turns\t${}\t{} tokens",
        r.at("joined").text(),
        d("min_per_run"),
        d("turns_per_run"),
        d("cost_per_run"),
        d("tokens_per_run")
    )
}

/// canary_lanes_section's table row of one lane row.
pub fn lane_table_row(r: &Value) -> String {
    let (at, d) = (|k| r.at(k), |k| kpi::dash(r.at(k)));
    let cost = match at("cost_per_run") {
        Value::Null => "-".to_string(),
        c => format!("${}", c.text()),
    };
    let st = at("same_tasks");
    format!(
        "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {cost} | {} |",
        lane_label(r),
        at("runs").text(),
        at("not_run").text(),
        at("instrument").text(),
        at("tasks").text(),
        models::ci_cell(at("pass_rate"), at("pass_ci"), at("runs")),
        d("same_tasks"),
        models::ci_cell(at("pass_rate_same"), at("pass_same_ci"), st),
        models::ci_cell(at("claude_pass_rate_same"), at("claude_same_ci"), st),
        d("vs_claude"),
        d("min_per_run"),
        d("turns_per_run"),
        d("tokens_per_run")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(t: &str) -> Value {
        json::parse(t).unwrap()
    }

    fn run(cond: &str, epoch: u32, pass: bool) -> Value {
        v(&format!(
            r#"{{"epoch":{epoch},"run":"r{epoch}","id":"greet","harness":"claude","context":"{cond}","pass":{pass},"rc":0,"opened":["a"]}}"#
        ))
    }

    #[test]
    fn ablate_walks_up_from_minimal_at_the_registered_gain() {
        let cfg = v(r#"{"tasks":["greet"],"reps":2,"min_gain_pts":50}"#);
        assert!(ablation_ok(&cfg));
        assert!(!ablation_ok(&v(
            r#"{"tasks":[],"reps":2,"min_gain_pts":50}"#
        )));
        let k = vec![
            run("minimal", 1, true),
            run("minimal", 2, false),
            run("domain", 3, true),
            run("domain", 4, false),
            run("full", 5, true),
            run("full", 6, true),
            run("full", 7, false),
        ];
        let got = ablate(&cfg, k.clone());
        assert_eq!(got.at("verdict"), &s("full"));
        assert_eq!(
            got.at("conditions").items()[2].at("runs"),
            &cnt(2),
            "reps cut"
        );
        assert_eq!(
            got.at("conditions").items()[0].at("opened").to_json(),
            r#"{"a":2}"#
        );
        let text = ablate_text(&got);
        assert!(text.contains("full\t2/2 of 2 runs\tpass 100%\t0 not run\t1 paths opened\n"));
        assert!(text.ends_with("verdict: keep full\n"));
        let strict = v(r#"{"tasks":["greet"],"reps":2,"min_gain_pts":51}"#);
        assert_eq!(ablate(&strict, k).at("verdict"), &s("minimal"));
        let short = ablate(&cfg, vec![run("minimal", 1, true), run("domain", 2, true)]);
        assert_eq!(short.at("verdict"), &s("pending"));
        assert_eq!(short.at("provisional"), &s("minimal"));
        assert!(ablate_text(&short).ends_with("verdict: pending (provisional minimal)\n"));
    }

    #[test]
    fn task_ok_asks_what_the_jq_select_asked() {
        let ok = r#"{"id":"a","project":"p","base":"main","merge":"x","task":"t","pts":2,"oracle":{"paths":[],"cmd":[]}}"#;
        assert_eq!(task_ok(&v(ok)), Ok(true));
        let scripted = r#"{"id":"a","project":"p","base":"main","task":"t","pts":1,"oracle":{"script":"s","answer":{"script":"a","cmd":[]},"paths":[],"cmd":[]}}"#;
        assert_eq!(task_ok(&v(scripted)), Ok(true));
        for bad in [
            ok.replace(r#""pts":2"#, r#""pts":1.5"#),
            ok.replace(r#""pts":2"#, r#""pts":0"#),
            ok.replace(r#""pts":2"#, r#""pts":"2""#),
            ok.replace(r#""merge":"x","#, ""),
            ok.replace(r#""id":"a","#, ""),
            ok.replace(r#""cmd":[]"#, r#""cmd":"c""#),
            "null".into(),
        ] {
            assert_eq!(task_ok(&v(&bad)), Ok(false), "{bad}");
        }
        // jq's index errors: a non-object task, or an oracle that is not one, once it is read
        assert!(task_ok(&v("[1]")).is_err());
        assert!(task_ok(&v(&ok.replace(r#"{"paths":[],"cmd":[]}"#, r#""o""#))).is_err());
        // a merge string means the oracle's script is never read
        assert_eq!(
            task_ok(&v(&ok
                .replace(r#""pts":2"#, r#""pts":0"#)
                .replace(r#"{"paths":[],"cmd":[]}"#, r#""o""#))),
            Ok(false)
        );
    }
    /// The scores and outcomes the P147 parity run fed the jq and the port (2026-12-19): a claude
    /// baseline, an effort lane, a context lane, a not-run, an rc 127 fault and an epoch tie on `fix`.
    fn canary_fixture() -> (Vec<Value>, Vec<Value>, Vec<Value>) {
        let rows = |t: &str| t.lines().map(v).collect::<Vec<_>>();
        let tasks = rows(
            r#"{"id":"fix","project":"p","pts":3}
{"id":"greet","project":"p","pr":5,"pts":1}
{"id":"never","project":"q","pts":2}"#,
        );
        let scores = rows(
            r#"{"epoch":100,"run":"r1","id":"greet","harness":"claude","model":"opus","pass":true,"rc":0,"session_id":"s1"}
{"epoch":110,"run":"r2","id":"fix","harness":"claude","model":"opus","pass":false,"rc":1,"session_id":"s2"}
{"epoch":120,"run":"r3","id":"fix","harness":"claude","model":"opus","pass":true,"rc":0,"session_id":"s3"}
{"epoch":130,"run":"r4","id":"greet","harness":"agy","model":"flash","pass":true,"rc":0,"session_id":"s4"}
{"epoch":140,"run":"r5","id":"fix","harness":"agy","model":"flash","pass":null,"end_reason":"limit","rc":0,"session_id":"s5"}
{"epoch":150,"run":"r6","id":"fix","harness":"agy","model":"flash","pass":false,"rc":127,"session_id":"s6"}
{"epoch":160,"run":"r7","id":"greet","harness":"claude","model":"sonnet","effort":"high","pass":false,"rc":1,"session_id":"s7"}
{"epoch":170,"run":"r8","id":"greet","harness":"claude","model":"opus","context":"minimal","pass":true,"rc":0,"session_id":"s8"}
{"epoch":150,"run":"r9","id":"fix","harness":"codex","model":"sol","pass":true,"rc":0,"session_id":"s9"}"#,
        );
        let outcomes = rows(
            r#"{"session_id":"s1","duration_s":600,"activity":{"api_messages":10},"cost_usd":0.5,"tokens_total":1000}
{"session_id":"s3","duration_s":300,"activity":{"api_messages":4},"cost_usd":0.25,"tokens_total":501}
{"session_id":"s4","duration_s":90,"activity":{"api_messages":3},"tokens_total":10}
{"session_id":"s7","duration_s":60,"cost_usd":1.26,"tokens_total":7}"#,
        );
        (tasks, scores, outcomes)
    }

    #[test]
    fn run_row_says_each_verdict_and_why_a_run_that_did_not_pass_got_it() {
        let (_, scores, _) = canary_fixture();
        let row = |run: &str, log: Option<&str>| {
            let (word, g) = kpi::canary_verdict(scores.clone(), run).unwrap();
            run_row(word, &g, log).to_json()
        };
        assert_eq!(
            row(
                "r2",
                Some("1..2\nok 1 a\nnot ok 2 the greeting says hello\n# (in test file t.bats)\n")
            ),
            r#"{"run":"r2","id":"fix","harness":"claude","model":"opus","effort":null,"end_reason":null,"verdict":"fail","reason":"not ok 2 the greeting says hello"}"#
        );
        assert_eq!(
            row("r1", Some("1..1\nok 1 a\n")),
            r#"{"run":"r1","id":"greet","harness":"claude","model":"opus","effort":null,"end_reason":null,"verdict":"pass","reason":""}"#
        );
        assert!(row("r5", None).contains(
            r#""verdict":"not-run","reason":"the session ended outside the model (limit)"}"#
        ));
        assert!(row(
            "r6",
            Some("oracle: bats is missing, so the oracle could not run\n")
        )
        .contains(
            r#""verdict":"instrument","reason":"bats is missing, so the oracle could not run"}"#
        ));
        assert!(row("r7", None).contains(r#""reason":"no oracle log"}"#));
        // A run in a week whose positive control failed is instrument for that, whatever its log says.
        let week = r#"{"epoch":100,"run":"c1","id":"greet","control":true,"pass":false,"rc":1}
{"epoch":110,"run":"x1","id":"fix","harness":"codex","model":"sol","pass":true,"rc":0}"#;
        let (word, g) = kpi::canary_verdict(week.lines().map(v).collect(), "x1").unwrap();
        assert_eq!(
            run_row(word, &g, Some("ok 1 a\n")).at("reason").text(),
            "the week's positive control failed, so no run that week is graded"
        );
    }

    #[test]
    fn oracle_reason_picks_the_oracles_line_then_a_failed_test_then_an_error_then_the_last() {
        let cases = [
            (
                "oracle: changed files are not only a.md: a.md b\n",
                "changed files are not only a.md: a.md b",
            ),
            (
                "1..2\nok 1 x\nnot ok 2 y fails\n# detail\n",
                "not ok 2 y fails",
            ),
            (
                "=== ERRORS ===\nImportError: no\nFAILED t.py::f - AssertionError\n",
                "FAILED t.py::f - AssertionError",
            ),
            (
                "   Compiling x\nerror: no matching package named `anyhow` found\nhelp: retry\n",
                "error: no matching package named `anyhow` found",
            ),
            ("something\n\nthe last line\n\n", "the last line"),
            ("", ""),
        ];
        for (log, want) in cases {
            assert_eq!(oracle_reason(log), want, "{log:?}");
        }
    }

    #[test]
    fn task_list_keeps_the_last_of_the_newest_score_as_the_jq_did() {
        let (tasks, scores, _) = canary_fixture();
        let got = task_list(&tasks, scores);
        let json: Vec<String> = got.iter().map(Value::to_json).collect();
        assert_eq!(
            json,
            [
                r#"{"id":"fix","project":"p","pr":null,"pts":3,"last_run":"r9","last_pass":true,"last_end":null,"last_instrument":false,"runs":5}"#,
                r#"{"id":"greet","project":"p","pr":5,"pts":1,"last_run":"r8","last_pass":true,"last_end":null,"last_instrument":false,"runs":4}"#,
                r#"{"id":"never","project":"q","pr":null,"pts":2,"last_run":null,"last_pass":null,"last_end":null,"last_instrument":false,"runs":0}"#
            ]
        );
        let lines: Vec<String> = got.iter().map(task_line).collect();
        assert_eq!(
            lines,
            [
                "fix\t-\t5 runs\tr9: pass\t3 pts",
                "greet\t5\t4 runs\tr8: pass\t1 pts",
                "never\t-\t0 runs\tnever scored\t2 pts"
            ]
        );
        // the branches the fixture's newest rows do not reach, as the jq's if chain orders them
        let row = |last: &str| {
            v(&format!(
                r#"{{"id":"a","pr":null,"runs":1,"pts":1,"last_run":"r"{last}}}"#
            ))
        };
        assert_eq!(
            task_line(&row(r#","last_instrument":true,"last_pass":null"#)),
            "a\t-\t1 runs\tr: instrument\t1 pts"
        );
        assert_eq!(
            task_line(&row(r#","last_pass":null,"last_end":"limit""#)),
            "a\t-\t1 runs\tr: not run (limit)\t1 pts"
        );
        assert_eq!(
            task_line(&row(r#","last_pass":null"#)),
            "a\t-\t1 runs\tr: not run (?)\t1 pts"
        );
        assert_eq!(
            task_line(&row(r#","last_pass":false"#)),
            "a\t-\t1 runs\tr: fail\t1 pts"
        );
        // the rc 127 run is the newest of its task when it is the last at its epoch
        let (tasks, mut scores, _) = canary_fixture();
        scores.swap(5, 8);
        assert_eq!(
            task_list(&tasks, scores)[0].at("last_instrument"),
            &Value::Bool(true)
        );
    }

    #[test]
    fn lanes_match_the_jq_by_lane_and_by_size() {
        let (tasks, scores, outcomes) = canary_fixture();
        let by_lane = lanes(scores.clone(), &outcomes, None, false);
        let json: Vec<String> = by_lane.iter().map(Value::to_json).collect();
        assert_eq!(
            json,
            [
                r#"{"harness":"agy","model":"flash","effort":null,"runs":1,"not_run":1,"instrument":1,"tasks":1,"pass_rate":1,"pass_ci":{"lo":0.21,"hi":1},"same_tasks":1,"pass_rate_same":1,"pass_same_ci":{"lo":0.21,"hi":1},"claude_pass_rate_same":1,"claude_same_ci":{"lo":0.21,"hi":1},"vs_claude":"overlap","joined":1,"min_per_run":1.5,"turns_per_run":3,"cost_per_run":null,"tokens_per_run":10}"#,
                r#"{"harness":"claude","model":"opus","effort":null,"runs":3,"not_run":0,"instrument":0,"tasks":2,"pass_rate":0.667,"pass_ci":{"lo":0.21,"hi":0.94},"same_tasks":null,"pass_rate_same":null,"pass_same_ci":null,"claude_pass_rate_same":null,"claude_same_ci":null,"vs_claude":null,"joined":2,"min_per_run":7.5,"turns_per_run":7,"cost_per_run":0.4,"tokens_per_run":751}"#,
                r#"{"harness":"claude","model":"opus","effort":null,"context":"minimal","runs":1,"not_run":0,"instrument":0,"tasks":1,"pass_rate":1,"pass_ci":{"lo":0.21,"hi":1},"same_tasks":1,"pass_rate_same":1,"pass_same_ci":{"lo":0.21,"hi":1},"claude_pass_rate_same":1,"claude_same_ci":{"lo":0.21,"hi":1},"vs_claude":"overlap","joined":0,"min_per_run":null,"turns_per_run":null,"cost_per_run":null,"tokens_per_run":null}"#,
                r#"{"harness":"claude","model":"sonnet","effort":"high","runs":1,"not_run":0,"instrument":0,"tasks":1,"pass_rate":0,"pass_ci":{"lo":0,"hi":0.79},"same_tasks":1,"pass_rate_same":0,"pass_same_ci":{"lo":0,"hi":0.79},"claude_pass_rate_same":1,"claude_same_ci":{"lo":0.21,"hi":1},"vs_claude":"overlap","joined":1,"min_per_run":1,"turns_per_run":null,"cost_per_run":1.3,"tokens_per_run":7}"#,
                r#"{"harness":"codex","model":"sol","effort":null,"runs":1,"not_run":0,"instrument":0,"tasks":1,"pass_rate":1,"pass_ci":{"lo":0.21,"hi":1},"same_tasks":1,"pass_rate_same":1,"pass_same_ci":{"lo":0.21,"hi":1},"claude_pass_rate_same":0.5,"claude_same_ci":{"lo":0.05,"hi":0.95},"vs_claude":"overlap","joined":0,"min_per_run":null,"turns_per_run":null,"cost_per_run":null,"tokens_per_run":null}"#
            ]
        );
        assert_eq!(
            lane_line(&by_lane[0]),
            "agy/flash\t1 runs (+1 not run) (+1 instrument)\t1 tasks\tpass 1 (0.21-1, n 1)\tsame 1: pass 1 (0.21-1, n 1) vs claude 1 (0.21-1, n 1), overlap\t1 joined\t1.5 min\t3 turns\t$-\t10 tokens"
        );
        assert_eq!(
            lane_line(&by_lane[1]),
            "claude/opus\t3 runs\t2 tasks\tpass 0.667 (0.21-0.94, n 3)\t2 joined\t7.5 min\t7 turns\t$0.4\t751 tokens"
        );
        assert_eq!(
            lane_table_row(&by_lane[2]),
            "| claude/opus#minimal | 1 | 0 | 0 | 1 | 1 (0.21-1, n 1) | 1 | 1 (0.21-1, n 1) | 1 (0.21-1, n 1) | overlap | - | - | - | - |"
        );
        assert_eq!(
            lane_table_row(&by_lane[3]),
            "| claude/sonnet@high | 1 | 0 | 0 | 1 | 0 (0-0.79, n 1) | 1 | 0 (0-0.79, n 1) | 1 (0.21-1, n 1) | overlap | 1 | - | $1.3 | 7 |"
        );
        let by_size = lanes(scores.clone(), &outcomes, Some(&tasks), false);
        assert_eq!(by_size.len(), 7);
        assert_eq!(
            by_size[1].to_json(),
            r#"{"harness":"agy","model":"flash","effort":null,"pts":3,"runs":0,"not_run":1,"instrument":1,"tasks":0,"pass_rate":null,"pass_ci":null,"same_tasks":0,"pass_rate_same":null,"pass_same_ci":null,"claude_pass_rate_same":null,"claude_same_ci":null,"vs_claude":null,"joined":0,"min_per_run":null,"turns_per_run":null,"cost_per_run":null,"tokens_per_run":null}"#
        );
        assert_eq!(
            lane_line(&by_size[1]),
            "agy/flash\t3 pts\t0 runs (+1 not run) (+1 instrument)\t0 tasks\tpass -\tsame 0: pass - vs claude -\t0 joined\t- min\t- turns\t$-\t- tokens"
        );
        assert_eq!(
            lane_table_row(&by_size[1]),
            "| agy/flash | 0 | 1 | 1 | 0 | - | 0 | - | - | - | - | - | - | - |"
        );
        assert_eq!(
            lane_line(&by_size[3]),
            "claude/opus\t3 pts\t2 runs\t1 tasks\tpass 0.5 (0.09-0.91, n 2)\t1 joined\t5 min\t4 turns\t$0.3\t501 tokens"
        );
        assert!(lanes(Vec::new(), &[], None, false).is_empty());
    }

    #[test]
    fn lanes_split_by_the_claude_code_version_each_run_recorded() {
        let (_, scores, outcomes) = canary_fixture();
        let by_lane = lanes(scores.clone(), &outcomes, None, false);
        let mut versioned = scores;
        for r in versioned.iter_mut() {
            match r.at("run").as_str() {
                Some("r1" | "r2") => r.put("cc_version", s("2.1.356")),
                Some("r3") => r.put("cc_version", s("2.1.357")),
                _ => {}
            }
        }
        let by_version = lanes(versioned, &outcomes, None, true);
        let opus: Vec<String> = by_version
            .iter()
            .filter(|r| r.at("model") == &s("opus") && !r.at("context").truthy())
            .map(lane_line)
            .collect();
        assert_eq!(
            opus,
            [
                "claude/opus\tcc 2.1.356\t2 runs\t2 tasks\tpass 0.5 (0.09-0.91, n 2)\t1 joined\t10 min\t10 turns\t$0.5\t1000 tokens",
                "claude/opus\tcc 2.1.357\t1 runs\t1 tasks\tpass 1 (0.21-1, n 1)\t1 joined\t5 min\t4 turns\t$0.3\t501 tokens"
            ]
        );
        assert_eq!(by_version.len(), by_lane.len() + 1);
        assert_eq!(lane_line(&by_version[0]).split('\t').nth(1), Some("cc -"));
    }

    #[test]
    fn vs_ci_ranks_only_intervals_apart() {
        let none = models::wilson(0.0, 0.0);
        let (a, b) = (v(r#"{"lo":0.6,"hi":0.9}"#), v(r#"{"lo":0.1,"hi":0.5}"#));
        assert_eq!(vs_ci(&a, &b), s("above"));
        assert_eq!(vs_ci(&b, &a), s("below"));
        assert_eq!(vs_ci(&a, &v(r#"{"lo":0.5,"hi":0.6}"#)), s("overlap"));
        assert_eq!(vs_ci(&a, &Value::Null), Value::Null);
        assert_eq!(vs_ci(&none, &a), Value::Null);
    }
}
