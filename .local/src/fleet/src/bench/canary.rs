//! The canary verbs that score a log (canary.sh's canary_dream, canary_shepherd and canary_ablate,
//! bash-callgraph band 1, plan P145): the dream sweeps and the shepherd's passes compared by
//! model, and the context ablation's verdict over the graded scores. The cli arm reads the files
//! and the words; this module is the jq each verb ran.

use super::forecast::max_of;
use super::kpi::{graded, ratio, Canary};
use super::reds::key;
use super::vals::{add, cnt, entry_key, items, or_dash, s};
use crate::json::{self, Value};
use std::collections::HashMap;

/// `(.by_session // [])[] | {sid, usd}` of one cost document (a token snapshot's fleet_cost, or
/// the live fleet cost file).
pub fn cost_rows(doc: &Value) -> Vec<Value> {
    items(doc.at("by_session"))
        .unwrap_or_default()
        .into_iter()
        .map(|r| {
            Value::obj(vec![
                ("sid", r.at("sid").clone()),
                ("usd", r.at("usd").clone()),
            ])
        })
        .collect()
}

/// The token snapshots (`YYYY-MM-DD.json`) from `since` on, in name order: their fleet_cost rows,
/// and the files that would not parse to a value, each costing its own day only.
pub fn snapshots(dir: &str, since: &str) -> (Vec<Value>, Vec<String>) {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|d| {
            d.filter_map(|e| e.ok()?.file_name().into_string().ok())
                .collect()
        })
        .unwrap_or_default();
    names.retain(|n| {
        let b = n.as_bytes();
        n.len() == 15
            && n.ends_with(".json")
            && [0, 1, 2, 3, 5, 6, 8, 9]
                .iter()
                .all(|&i| b[i].is_ascii_digit())
            && b[4] == b'-'
            && b[7] == b'-'
            && n[..10] >= *since
    });
    names.sort();
    let (mut rows, mut bad) = (Vec::new(), Vec::new());
    for n in names {
        let f = format!("{dir}/{n}");
        match super::outcomes::read(std::path::Path::new(&f))
            .ok()
            .and_then(|t| json::parse(&t))
        {
            Some(d) if d.truthy() => rows.extend(cost_rows(d.at("fleet_cost"))),
            _ => bad.push(f),
        }
    }
    (rows, bad)
}

/// The entry's `by_sid`: each session's dollars added up over its rows.
fn by_sid(rows: &[Value]) -> HashMap<String, Value> {
    let mut groups: HashMap<String, Vec<&Value>> = HashMap::new();
    for r in rows {
        groups
            .entry(entry_key(r.at("sid")))
            .or_default()
            .push(r.at("usd"));
    }
    groups.into_iter().map(|(k, v)| (k, add(v))).collect()
}

/// canary dream: one row per model over trial.tsv's sweeps on or after `since` (a `%F` day). A
/// sweep's cost is its session's snapshot days added up, or its live 24h row when that is larger;
/// trial.tsv's own cost column is not read.
pub fn dream(trial: &str, since: &str, snap: &[Value], live: &[Value]) -> Vec<Value> {
    let (snap, live) = (by_sid(snap), by_sid(live));
    // jq's max: null sorts below any number, so a missing day loses to the other
    let best = |sid: &str| max_of([snap.get(sid), live.get(sid)].into_iter().flatten());
    let num_or_0 = |t: &str| json::tonumber(t).unwrap_or(Value::Num(0.0));
    let sweeps: Vec<[Value; 5]> = trial
        .split('\n')
        .map(|l| l.split('\t').collect::<Vec<_>>())
        .filter(|f| f.len() >= 8 && f[0] >= since)
        .map(|f| [s(f[2]), best(f[3]), s(f[5]), num_or_0(f[6]), num_or_0(f[7])])
        .collect();
    json::group_by(sweeps, |r| r[0].clone())
        .into_iter()
        .map(|g| {
            let len = g.len() as f64;
            let costs: Vec<&Value> = g
                .iter()
                .map(|r| &r[1])
                .filter(|v| **v != Value::Null)
                .collect();
            let costed = costs.len() as f64;
            let total = add(costs.iter().copied()).as_f64().unwrap_or(0.0);
            let lessons = add(g.iter().map(|r| &r[3])).as_f64().unwrap_or(0.0);
            let refused = g
                .iter()
                .filter(|r| r[4].as_f64().is_some_and(|x| x > 0.0))
                .count();
            let stalled = g
                .iter()
                .filter(|r| matches!(r[2].as_str(), Some("FAILED" | "STALLED")))
                .count();
            Value::obj(vec![
                ("model", g[0][0].clone()),
                ("sweeps", cnt(g.len())),
                ("costed", cnt(costs.len())),
                ("cost_per_sweep", ratio(total, costed)),
                ("lessons_per_sweep", ratio(lessons, len)),
                ("refused_share", ratio(refused as f64, len)),
                ("stalled_share", ratio(stalled as f64, len)),
            ])
        })
        .collect()
}

/// canary dream's text line for one model row.
pub fn dream_line(r: &Value) -> String {
    format!(
        "{}\t{} sweeps\t${}/sweep over {}\tlessons/sweep {}\trefused {}\tfailed or stalled {}\n",
        r.at("model").text(),
        r.at("sweeps").text(),
        or_dash(r.at("cost_per_sweep")),
        r.at("costed").text(),
        or_dash(r.at("lessons_per_sweep")),
        or_dash(r.at("refused_share")),
        or_dash(r.at("stalled_share")),
    )
}

/// One scored shepherd pass that names its lane.
struct Pass {
    at: String,
    model: String,
    noop: bool,
    /// nudges, survived, missed, wrong, parks
    n: [Value; 5],
}

/// passes.tsv's scored passes at or after `since` that name a lane (a row from before the lane
/// columns, or with model `-`, is skipped). Err names a count column that is not a number.
fn passes_since(passes: &str, since: &str) -> Result<Vec<Pass>, String> {
    let mut rows = Vec::new();
    for l in passes.split('\n') {
        let f: Vec<&str> = l.split('\t').collect();
        if f.len() < 10 || f[0] < since || f[4].is_empty() || f[4] == "-" {
            continue;
        }
        let num = |i: usize| {
            json::tonumber(f[i]).ok_or_else(|| format!("{}: {:?} is not a number", f[0], f[i]))
        };
        rows.push(Pass {
            at: f[0].into(),
            model: f[4].into(),
            noop: f[2] == "NOOP",
            n: [num(5)?, num(6)?, num(7)?, num(8)?, num(9)?],
        });
    }
    Ok(rows)
}

/// A lane's first and last pass.
fn span(p: &[Pass]) -> (&str, &str) {
    let at = p.iter().map(|p| p.at.as_str());
    (at.clone().min().unwrap_or(""), at.max().unwrap_or(""))
}

/// One lane's row over its passes inside the shared span `from` to `to`.
fn lane_row(l: &[&Pass], from: &str, to: &str) -> Value {
    let sum = |i: usize| add(l.iter().map(|p| &p.n[i]));
    let len = l.len() as f64;
    let nudges = sum(0);
    let n = nudges.as_f64().unwrap_or(0.0);
    let survived = sum(1).as_f64().unwrap_or(0.0);
    let noop = l.iter().filter(|p| p.noop).count() as f64;
    Value::obj(vec![
        ("model", s(&l[0].model)),
        ("from", s(from)),
        ("to", s(to)),
        ("passes", cnt(l.len())),
        ("noop_share", ratio(noop, len)),
        ("nudges", nudges),
        ("progress_share", ratio(n - survived, n)),
        (
            "missed_per_pass",
            ratio(sum(2).as_f64().unwrap_or(0.0), len),
        ),
        ("wrong_parks", sum(3)),
        ("parks", sum(4)),
    ])
}

/// canary shepherd: one row per model lane over passes.tsv's passes at or after `since` (`%F
/// %H:%M`), each cut to the span every lane ran, so a lane's counts are not over a longer stretch
/// than another's; promote the canary model only on equal scores. Err is the line the verb fails on: lanes that never ran together, or a count
/// column that is not a number.
pub fn shepherd(passes: &str, since: &str, days: i64) -> Result<Vec<Value>, String> {
    let lanes = json::group_by(passes_since(passes, since)?, |p| s(&p.model));
    let spans: Vec<(&str, &str)> = lanes.iter().map(|l| span(l)).collect();
    let Some(from) = spans.iter().map(|s| s.0).max() else {
        return Ok(Vec::new());
    };
    let to = spans.iter().map(|s| s.1).min().unwrap_or("");
    if from > to {
        let each: Vec<String> = lanes
            .iter()
            .zip(&spans)
            .map(|(l, (a, b))| format!("{} {a} to {b}", l[0].model))
            .collect();
        return Err(format!(
            "the lanes share no span ({}): they never ran together in these {days} days",
            each.join(", ")
        ));
    }
    // A lane with no pass inside the shared span is left out: the jq it replaces failed on one
    // (null arithmetic), so no output depended on it.
    Ok(lanes
        .iter()
        .map(|l| {
            l.iter()
                .filter(|p| p.at.as_str() >= from && p.at.as_str() <= to)
                .collect::<Vec<_>>()
        })
        .filter(|l| !l.is_empty())
        .map(|l| lane_row(&l, from, to))
        .collect())
}

/// canary shepherd's text line for one lane row.
pub fn shepherd_line(r: &Value) -> String {
    format!(
        "{}\t{} passes\tnoop {}\t{} nudges\tprogress {}\tmissed/pass {}\twrong parks {}/{}\t{} to {}\n",
        r.at("model").text(),
        r.at("passes").text(),
        or_dash(r.at("noop_share")),
        r.at("nudges").text(),
        or_dash(r.at("progress_share")),
        or_dash(r.at("missed_per_pass")),
        r.at("wrong_parks").text(),
        r.at("parks").text(),
        r.at("from").text(),
        r.at("to").text(),
    )
}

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

#[cfg(test)]
mod tests {
    use super::*;

    fn v(t: &str) -> Value {
        json::parse(t).unwrap()
    }

    #[test]
    fn dream_costs_each_sweep_by_its_session_not_the_trial_column() {
        let trial = "2026-11-18\ta\topus\ts1\t99\tWORKED\t2\t0\n\
                     2026-11-19\tb\topus\ts2\t99\tSTALLED\t0\t1\n\
                     2026-11-19\tc\tsonnet\ts3\t99\tWORKED\t1\t0\n\
                     2026-11-19\td\tsonnet\t-\t-\tFAILED\t-\t-\n\
                     2026-10-01\te\tsonnet\ts0\t99\tWORKED\t9\t9\n";
        let snap: Vec<Value> = [r#"{"sid":"s1","usd":1.5}"#, r#"{"sid":"s9","usd":7}"#]
            .into_iter()
            .chain([r#"{"sid":"s1","usd":0.5}"#, r#"{"sid":"s2","usd":1.0}"#])
            .map(v)
            .collect();
        let live = cost_rows(&v(
            r#"{"by_session":[{"sid":"s2","usd":0.4},{"sid":"s1","usd":3.0},{"sid":"s3","usd":0.5}]}"#,
        ));
        let got: Vec<String> = dream(trial, "2026-11-06", &snap, &live)
            .iter()
            .map(Value::to_json)
            .collect();
        assert_eq!(
            got,
            [
                r#"{"model":"opus","sweeps":2,"costed":2,"cost_per_sweep":2,"lessons_per_sweep":1,"refused_share":0.5,"stalled_share":0.5}"#,
                r#"{"model":"sonnet","sweeps":2,"costed":1,"cost_per_sweep":0.5,"lessons_per_sweep":0.5,"refused_share":0,"stalled_share":0.5}"#
            ]
        );
        let line = dream_line(&dream(trial, "2026-11-06", &snap, &live)[1]);
        assert_eq!(
            line,
            "sonnet\t2 sweeps\t$0.5/sweep over 1\tlessons/sweep 0.5\trefused 0\tfailed or stalled 0.5\n"
        );
    }

    #[test]
    fn shepherd_cuts_each_lane_to_the_shared_span_and_refuses_lanes_apart() {
        let passes = "2026-11-06 09:50\tp9\tWORKED\tx\tsonnet\t1\t0\t0\t0\t0\n\
                      2026-11-06 10:00\tp1\tWORKED\tx\topus\t2\t0\t0\t0\t1\n\
                      2026-11-06 10:15\tp2\tNOOP\tx\topus\t0\t0\t0\t0\t0\n\
                      2026-11-06 10:30\tp3\tWORKED\tx\tsonnet\t2\t1\t1\t1\t1\n\
                      2026-11-06 10:45\tp4\tWORKED\tx\n\
                      2026-11-06 10:50\tp5\tWORKED\tx\t-\t1\t0\t0\t0\t0\n\
                      2026-11-06 11:30\tp6\tWORKED\tx\topus\t1\t1\t3\t0\t0\n";
        let got: Vec<String> = shepherd(passes, "2026-10-31 12:00", 7)
            .unwrap()
            .iter()
            .map(Value::to_json)
            .collect();
        assert_eq!(
            got,
            [
                r#"{"model":"opus","from":"2026-11-06 10:00","to":"2026-11-06 10:30","passes":2,"noop_share":0.5,"nudges":2,"progress_share":1,"missed_per_pass":0,"wrong_parks":0,"parks":1}"#,
                r#"{"model":"sonnet","from":"2026-11-06 10:00","to":"2026-11-06 10:30","passes":1,"noop_share":0,"nudges":2,"progress_share":0.5,"missed_per_pass":1,"wrong_parks":1,"parks":1}"#
            ]
        );
        let apart = "2026-11-06 10:00\tp1\tW\tx\topus\t2\t0\t0\t0\t1\n\
                     2026-11-06 11:00\tp2\tW\tx\tsonnet\t2\t0\t2\t0\t1\n";
        assert_eq!(
            shepherd(apart, "", 7).unwrap_err(),
            "the lanes share no span (opus 2026-11-06 10:00 to 2026-11-06 10:00, sonnet 2026-11-06 11:00 to 2026-11-06 11:00): they never ran together in these 7 days"
        );
        assert!(shepherd("", "", 7).unwrap().is_empty());
        assert!(shepherd("a\tp\tW\tx\topus\tx\t0\t0\t0\t0", "", 7).is_err());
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
}
