//! fleet-bench scorecard (lib/scorecard.sh): the sections cmd_scorecard composes and the verbs that
//! print one (headline, sessions, bottleneck), over the files the bash gathers. Each prints what the
//! jq it replaced printed, byte for byte. Arithmetic on a number a row lacks reads 0 where that jq
//! failed; a median the headline cannot take still fails, as it did.

use super::board::values;
use super::cli::{first_at, flags_only, need, print, whole, Fail};
use super::kpi::{median, tot};
use super::vals::{round1, round2, s};
use crate::call::Call;
use crate::clock;
use crate::json::{self, Value};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::Path;

/// A number for arithmetic; one a row lacks reads 0.
fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

/// `round1` as jq prints it.
fn num1(x: f64) -> String {
    json::num(round1(x))
}

/// The sections' `h`: minutes as hours, one place, rounded down.
fn h(min: f64) -> f64 {
    (min / 60.0 * 10.0).floor() / 10.0
}

/// `. > x` in jq's order of values, so only a number past `x` (or a string, array or object) passes.
fn gt(v: &Value, x: f64) -> bool {
    json::cmp(v, &Value::Num(x)) == Ordering::Greater
}

/// jq's `add`: null is its identity, so none or only nulls add to null, and one number keeps its text.
fn add<'a>(vs: impl IntoIterator<Item = &'a Value>) -> Value {
    vs.into_iter()
        .fold(Value::Null, |a, v| match (a.as_f64(), v.as_f64()) {
            (_, None) => a,
            (None, Some(_)) => v.clone(),
            (Some(x), Some(y)) => Value::Num(x + y),
        })
}

/// `add // 0` on a list, as a value.
fn add_or0<'a>(vs: impl IntoIterator<Item = &'a Value>) -> Value {
    match add(vs) {
        Value::Null => Value::Num(0.0),
        v => v,
    }
}

/// `sort_by(-key)`: biggest first, ties in their order.
fn sort_desc<T>(v: &mut [T], key: impl Fn(&T) -> f64) {
    v.sort_by(|a, b| key(b).partial_cmp(&key(a)).unwrap_or(Ordering::Equal));
}

/// jq's `hm`: `-` for null, else the local weekday and time.
fn hm(v: &Value) -> String {
    match v.as_f64() {
        Some(t) => clock::local_hm(t as i64),
        None => "-".into(),
    }
}

/// `a // "-"`: a value unless it is null or false.
fn or_dash(v: &Value) -> String {
    if v.truthy() {
        v.text()
    } else {
        "-".into()
    }
}

fn lines(v: impl IntoIterator<Item = String>) -> String {
    v.into_iter().map(|l| l + "\n").collect()
}

/// cmd_headline's line: the window's sessions, ticks, waits and stalls, the ETAs scored in it and
/// the CI reds of the PRs merged in it.
fn headline(win: &str, w: &[Value], scores: &[Value], ci: &[Value]) -> Result<String, String> {
    let w: Vec<&Value> = w.iter().collect();
    let mut out = format!(
        "bench {win}h: {} sessions, {} phases ticked, {}h waiting on you, {}h stalled, ",
        w.len(),
        add_or0(w.iter().map(|r| r.at("ticked"))).text(),
        json::num(h(tot(&w, &["waiting_min"]))),
        json::num(h(tot(&w, &["stalled_min"])))
    );
    let mid = |k: &str| {
        let m = median(
            scores
                .iter()
                .map(|r| r.at(k))
                .filter(|v| v.truthy())
                .collect(),
        );
        (m.as_f64().map(round2)).ok_or_else(|| format!("no {k} to take a median of"))
    };
    if scores.is_empty() {
        out += "no ETA finished yet";
    } else {
        out += &format!(
            "{} ETAs scored, median {}x of predicted",
            scores.len(),
            json::num(mid("ratio")?)
        );
        let cal = scores.iter().filter(|r| r.at("cal_ratio").truthy()).count();
        if cal > 0 {
            out += &format!(
                " ({cal} calibrated, median {}x)",
                json::num(mid("cal_ratio")?)
            );
        }
    }
    if !ci.is_empty() {
        out += &format!(
            ", {} failed CI runs before merge in {} merged PRs",
            add(ci.iter().map(|r| r.at("ci_red"))).text(),
            ci.len()
        );
    }
    Ok(out + "\n")
}

/// session_rows: one compact object per window session, most working time first, joined to its
/// newest outcome, its spend in the window and its CI reds.
fn session_rows(w: &[Value], outcomes: &Value, spend: &Value, ci: &[Value]) -> String {
    let red: HashMap<String, Value> =
        json::group_by(ci.iter().collect(), |r| r.at("session_id").clone())
            .into_iter()
            .map(|g| {
                let reds = add(g.iter().map(|r| r.at("ci_red")));
                (g[0].at("session_id").text(), reds)
            })
            .collect();
    let mut rows: Vec<&Value> = w.iter().collect();
    sort_desc(&mut rows, |r| f(r.at("working_min")));
    rows.iter()
        .map(|r| session_row(r, outcomes, spend, &red).to_json() + "\n")
        .collect()
}

fn session_row(r: &Value, o: &Value, spend: &Value, red: &HashMap<String, Value>) -> Value {
    let id = r.at("session_id").text();
    let x = o.at(&id);
    let pass = |k: &str| r.at(k).clone();
    let hours = |k: &str| Value::Num(h(f(r.at(k))));
    let cost = x.at("cost_usd");
    let day = spend.at(&id);
    Value::obj(vec![
        ("session_id", pass("session_id")),
        ("target", pass("target")),
        ("plan", pass("plan")),
        ("phase", pass("phase")),
        ("ticked", pass("ticked")),
        ("working_h", hours("working_min")),
        ("waiting_h", hours("waiting_min")),
        ("stalled_h", hours("stalled_min")),
        ("nudges", pass("nudges")),
        (
            "peak_k",
            Value::Num((f(r.at("peak_context")) / 1000.0).floor()),
        ),
        ("prs_merged", x.at("prs_merged").clone()),
        ("ci_reds", red.get(&id).cloned().unwrap_or(Value::Null)),
        ("reverts", x.at("reverted_7d").clone()),
        (
            "cost_usd",
            match cost.truthy() {
                true => Value::Num((f(cost) * 100.0).floor() / 100.0),
                false => Value::Null,
            },
        ),
        (
            "cost_24h",
            match day.truthy() {
                true => Value::Num(round2(f(day))),
                false => Value::Null,
            },
        ),
        ("edits", x.at("edits").clone()),
        ("activity", x.at("activity").clone()),
        ("tool_errors", x.at("tool_errors").clone()),
    ])
}

/// depth_section's table: the 15 sessions the nightly has seen that spent the most tokens.
fn depth_table(rows: &[Value]) -> String {
    let mut rs: Vec<&Value> = (rows.iter())
        .filter(|r| !matches!(r.at("activity"), Value::Null))
        .collect();
    sort_desc(&mut rs, |r| f(r.at("activity").at("tokens")));
    rs.truncate(15);
    if rs.is_empty() {
        return "_No session in this window has been through the nightly yet._\n".into();
    }
    let mut out = vec![
        "| Session | Test runs | Test runs per PR | CI polls | Tool calls | Tool errors | API messages | Tokens (M) | Spent after last edit |".to_string(),
        "|---|---|---|---|---|---|---|---|---|".to_string(),
    ];
    out.extend(rs.iter().map(|r| depth_row(r)));
    lines(out)
}

fn depth_row(r: &Value) -> String {
    let a = r.at("activity");
    let prs = r.at("prs_merged");
    let calls = a.at("tool_calls");
    let tokens = f(a.at("tokens"));
    let per_pr = match gt(prs, 0.0) {
        true => num1(f(a.at("test_runs")) / f(prs)),
        false => "-".into(),
    };
    let errors = match gt(calls, 0.0) {
        true => format!(
            "{}%",
            json::num((f(r.at("tool_errors")) * 100.0 / f(calls)).round())
        ),
        false => "-".into(),
    };
    let after = a.at("tokens_after_last_edit");
    let after =
        match gt(a.at("edit_calls"), 0.0) && gt(a.at("tokens"), 0.0) && *after != Value::Null {
            true => format!("{}%", json::num((f(after) * 100.0 / tokens).round())),
            false => "-".into(),
        };
    format!(
        "| {} | {} | {per_pr} | {} | {} | {errors} | {} | {} | {after} |",
        r.at("target").text(),
        a.at("test_runs").text(),
        a.at("ci_polls").text(),
        calls.text(),
        or_dash(a.at("api_messages")),
        num1(tokens / 1_000_000.0)
    )
}

/// session_time_section's table: per project the hours whole human sessions spent on each kind of
/// work, the projects with the most hours first.
fn session_time(rows: &[Value], since: i64) -> String {
    let keep: Vec<&Value> = (rows.iter())
        .filter(|r| {
            !matches!(r.at("time_use"), Value::Null)
                && *r.at("runner") != Value::Bool(true)
                && *r.at("project") != s("_runner")
                && json::cmp(r.at("updated_epoch"), &Value::Num(since as f64)).is_ge()
        })
        .collect();
    let split = |r: &Value| match r.at("time_use") {
        Value::Obj(kv) => f(&add(kv.iter().map(|(_, v)| v))),
        _ => 0.0,
    };
    let mut groups = json::group_by(keep, |r| r.at("project").clone());
    sort_desc(&mut groups, |g| g.iter().map(|r| split(r)).sum());
    if groups.is_empty() {
        return "_No session has a time split from the nightly in this window yet._\n".into();
    }
    let mut out = vec![
        "| Project | Sessions | Work h | Gate h | Test h | Other jobs h | You h | Parked h |"
            .to_string(),
        "|---|---|---|---|---|---|---|---|".to_string(),
    ];
    for g in &groups {
        let hours = |k: &str| num1(f(&add(g.iter().map(|r| r.at("time_use").at(k)))) / 60.0);
        let cells = [
            "work_min",
            "gate_min",
            "test_min",
            "jobs_min",
            "human_min",
            "parked_min",
        ];
        let cells: Vec<String> = cells.iter().map(|k| hours(k)).collect();
        out.push(format!(
            "| {} | {} | {} |",
            g[0].at("project").text(),
            g.len(),
            cells.join(" | ")
        ));
    }
    lines(out)
}

/// windows_section's lines: each project with an open or a cut release window; an error when the
/// projects are not an array.
fn windows(pj: &Value) -> Result<String, String> {
    let Value::Arr(ps) = pj else {
        return Err("the projects are not an array".into());
    };
    let ps: Vec<&Value> = (ps.iter())
        .filter(|p| {
            !matches!(
                (p.at("window"), p.at("last_window")),
                (Value::Null, Value::Null)
            )
        })
        .collect();
    if ps.is_empty() {
        return Ok("- no project has a window snapshot yet\n".into());
    }
    Ok(lines(ps.iter().map(|p| window_line(p))))
}

fn window_line(p: &Value) -> String {
    let (w, last) = (p.at("window"), p.at("last_window"));
    let mut out = format!("- {}", p.at("name").text());
    if w.truthy() {
        let due = match w.at("due").truthy() {
            true => format!(", due {}", w.at("due").text()),
            false => String::new(),
        };
        let n = |k: &str| w.at(k).text();
        out += &format!(
            " {} open since {}{due}: committed {}, delivered {}, open {}, dropped {}, interrupted {}",
            n("version"),
            n("opened"),
            n("committed"),
            n("delivered"),
            n("open"),
            n("dropped"),
            n("interrupted")
        );
    }
    if last.truthy() {
        let sep = if w.truthy() { ";" } else { "" };
        let (v, l) = (last.at("version").text(), last.at("line").text());
        out += &format!("{sep} last cut {v}: {l}");
    }
    out
}

/// epics_section's lines: per project how its epic ETAs ran, then the epics landed in the window,
/// then the open ones behind their baseline.
fn epics(ej: &Value, t: i64, win: f64) -> String {
    let projects = ej.at("projects").items();
    let has_baseline = |p: &Value| {
        p.at("epics")
            .items()
            .iter()
            .any(|e| *e.at("baseline") != Value::Null)
    };
    let ps: Vec<&Value> = (projects.iter())
        .filter(|p| gt(p.at("accuracy").at("scored"), 0.0) || has_baseline(p))
        .collect();
    if ps.is_empty() {
        return "- no epic has a frozen ETA yet\n".into();
    }
    let mut out: Vec<String> = ps.iter().map(|p| epic_project(p)).collect();
    let each = |keep: &dyn Fn(&Value) -> bool, line: &dyn Fn(&str, &Value) -> String| {
        let rows = projects.iter().flat_map(|p| {
            let name = p.at("project").text();
            (p.at("epics").items().iter())
                .filter(|e| keep(e))
                .map(move |e| line(&name, e))
                .collect::<Vec<_>>()
        });
        rows.collect::<Vec<_>>()
    };
    let since = t as f64 - win * 3600.0;
    out.extend(each(
        &|e| {
            *e.at("score") != Value::Null
                && json::cmp(e.at("score").at("landed_epoch"), &Value::Num(since)).is_ge()
        },
        &|p, e| {
            let sc = e.at("score");
            format!(
                "  - {p} {} {}: landed {}, predicted {}, ratio {}, {}",
                e.at("id").text(),
                e.at("title").text(),
                hm(sc.at("landed_epoch")),
                hm(sc.at("pred_p50")),
                or_dash(sc.at("ratio")),
                sc.at("verdict").text()
            )
        },
    ));
    out.extend(each(&|e| *e.at("track") == s("behind"), &|p, e| {
        let eta = e.at("eta");
        format!(
            "  - {p} {} {}: behind, frozen {}, now {}",
            e.at("id").text(),
            e.at("title").text(),
            hm(e.at("baseline").at("p50")),
            hm(eta.or("cal_p50", eta.at("p50")))
        )
    }));
    lines(out)
}

fn epic_project(p: &Value) -> String {
    let acc = p.at("accuracy");
    let track = |t: &str| {
        p.at("epics")
            .items()
            .iter()
            .filter(|e| *e.at("track") == s(t))
            .count()
    };
    let mut out = format!(
        "- {}: {} scored",
        p.at("project").text(),
        acc.at("scored").text()
    );
    if gt(acc.at("scored"), 0.0) {
        out += &format!(
            ", median ratio {}, {} on time, {} within the slow end",
            or_dash(acc.at("median_ratio")),
            acc.at("on_time").text(),
            acc.at("within_slow").text()
        );
    }
    out + &format!(
        ", {} open behind, {} on track",
        track("behind"),
        track("on track")
    )
}

/// forecast_section's baseline: the label of the newest forecast frozen 1 to 48 hours before `t`.
fn forecast_label(rows: &[Value], t: i64) -> String {
    let (hi, lo) = (
        Value::Num((t - 3600) as f64),
        Value::Num((t - 172_800) as f64),
    );
    let last = (rows.iter()).rev().find(|r| {
        json::cmp(r.at("made_epoch"), &hi).is_le() && json::cmp(r.at("made_epoch"), &lo).is_ge()
    });
    match last.map(|r| r.at("label")) {
        Some(l) if l.truthy() => l.text() + "\n",
        _ => String::new(),
    }
}

/// wakes_lines: calls per passing background-task wake against the target, and per wake of any
/// kind; an error when `agent-usage wakes` gave no `.all`.
fn wakes(w: &Value, target: &Value, win: &str) -> Result<String, String> {
    let all = w.at("all");
    if !all.truthy() {
        return Err("the wakes have no .all".into());
    }
    let pass = (w.at("rows").items().iter())
        .find(|r| *r.at("trigger") == s("background-task") && *r.at("verdict") == s("pass"));
    let first = match pass {
        None => format!("- calls per passing wake ({win}): - (no passing background-task wake)"),
        Some(p) => {
            let past = json::cmp(p.at("median"), target).is_gt();
            format!(
                "- calls per passing wake ({win}): median {} over {} wakes, target {} or fewer: {}",
                p.at("median").text(),
                p.at("wakes").text(),
                target.text(),
                if past { "past" } else { "ok" }
            )
        }
    };
    let every = match *all.at("wakes") == Value::Num(0.0) {
        true => "-".to_string(),
        false => format!(
            "median {}, p90 {} over {} wakes",
            all.at("median").text(),
            all.at("p90").text(),
            all.at("wakes").text()
        ),
    };
    Ok(lines(vec![
        first,
        format!("- calls per wake, all ({win}): {every}"),
    ]))
}

/// `run_rows`: a run ledger line as {s, res, branch, repo}, `res` kept as whether it passed.
struct Run {
    s: f64,
    passed: bool,
    branch: Value,
    repo: Value,
}

fn run_rows(text: &str) -> Vec<Run> {
    let row = |l: &str| {
        let cut: Vec<&str> = l.split('\t').collect();
        let field = |i: usize| cut.get(i).map_or(Value::Null, |x| s(x));
        let n = |i: usize| {
            cut.get(i)
                .and_then(|x| x.parse::<f64>().ok())
                .unwrap_or(0.0)
        };
        Run {
            s: n(0) - n(1),
            passed: cut.get(2) == Some(&"pass"),
            branch: field(5),
            repo: field(6),
        }
    };
    text.split('\n')
        .filter(|l| !l.is_empty())
        .map(row)
        .collect()
}

fn run_hours(runs: &[&Run]) -> f64 {
    runs.iter().map(|r| r.s).sum::<f64>() / 3600.0
}

/// bottleneck_data's inputs: the scope, the pool and low-water maps (null when unreadable), each
/// pool's finished-job count and its workflow with the most wait hours, {what, h} (null when
/// unreadable), the window's session rows and the run ledger's lines.
struct Bottleneck<'a> {
    scope: &'a str,
    pool: &'a Value,
    jobs: &'a Value,
    top: &'a Value,
    low: &'a Value,
    w: Vec<&'a Value>,
    runs: Vec<Run>,
}

impl Bottleneck<'_> {
    /// `sess`: a session row with its three biggest sessions by the window's minutes `k`. A session whose
    /// unbroken run now (`now`) is longer, one that began before the window, also names that whole length,
    /// so a wait of days does not read as about the window (ar-9480).
    fn sess(&self, key: &str, what: &str, k: &str, now: &str) -> Value {
        let mut top: Vec<&Value> = self
            .w
            .iter()
            .copied()
            .filter(|r| gt(r.at(k), 0.0))
            .collect();
        sort_desc(&mut top, |r| f(r.at(k)));
        top.truncate(3);
        let longer = |r: &Value| Some(f(r.at(now))).filter(|m| *m > f(r.at(k)));
        let detail: Vec<String> = (top.iter())
            .map(|r| {
                let h = format!("{} {}h", r.at("target").text(), num1(f(r.at(k)) / 60.0));
                match longer(r) {
                    Some(m) => format!("{h} ({}h unbroken)", num1(m / 60.0)),
                    None => h,
                }
            })
            .collect();
        let top = (top.iter())
            .map(|r| {
                Value::obj(vec![
                    ("target", r.at("target").clone()),
                    ("h", Value::Num(f(r.at(k)) / 60.0)),
                    ("now_h", Value::Num(f(r.at(now)) / 60.0)),
                ])
            })
            .collect();
        Value::obj(vec![
            ("key", s(key)),
            ("what", s(what)),
            ("h", Value::Num(tot(&self.w, &[k]) / 60.0)),
            ("unit", s("session-hours")),
            ("top", Value::Arr(top)),
            ("detail", s(&detail.join(", "))),
        ])
    }

    fn row(key: &str, what: &str, h: Value, unit: &str, detail: &str) -> Value {
        Value::obj(vec![
            ("key", s(key)),
            ("what", s(what)),
            ("h", h),
            ("unit", s(unit)),
            ("detail", s(detail)),
        ])
    }

    /// A pool row's detail, the cause its trip line names: how many finished jobs its hours sum and
    /// their mean wait, then the workflow whose jobs waited the most of those hours, from the same
    /// jobs. A part whose source is unread is left off.
    fn pool_detail(&self, k: &str, h: &Value) -> String {
        let n = f(self.jobs.at(k));
        let mut d = if n > 0.0 {
            format!(
                "{} jobs in 24h waited a mean {}m",
                json::num(n.round()),
                num1(f(h) * 60.0 / n)
            )
        } else {
            "finished jobs' waits over 24h".to_string()
        };
        let top = self.top.at(k);
        if top.truthy() {
            d += &format!(
                "; most: {} {}h",
                top.at("what").text(),
                num1(f(top.at("h")))
            );
        }
        d
    }

    fn prom_rows(&self) -> Vec<Value> {
        let mut rows = Vec::new();
        match self.pool {
            Value::Null => rows.push(Self::row(
                "pools",
                "Pool queues",
                Value::Null,
                "job-hours",
                "prometheus unreadable",
            )),
            Value::Obj(kv) => rows.extend(
                kv.iter()
                    .filter(|(_, v)| json::cmp(v, &Value::Num(0.1)).is_ge())
                    .map(|(k, v)| {
                        let what = format!("Pool queue: {k}");
                        Self::row(
                            &format!("pool:{k}"),
                            &what,
                            v.clone(),
                            "job-hours",
                            &self.pool_detail(k, v),
                        )
                    }),
            ),
            _ => {}
        }
        let what = "Queue under low water";
        match self.low {
            Value::Null => rows.push(Self::row(
                "low-water",
                what,
                Value::Null,
                "hours",
                "prometheus unreadable or no dispatch series",
            )),
            Value::Obj(kv) => {
                let top = (kv.iter().map(|(_, v)| v))
                    .max_by(|a, b| json::cmp(a, b))
                    .filter(|v| v.truthy());
                let top = top.cloned().unwrap_or(Value::Num(0.0));
                if json::cmp(&top, &Value::Num(0.1)).is_ge() {
                    let detail = "runnable under DISPATCH_LOW_WATER, sampled every 10 minutes";
                    rows.push(Self::row("low-water", what, top, "hours", detail));
                }
            }
            _ => {}
        }
        rows
    }

    /// `{rows, branches}`, the rows cut to the scope.
    fn data(&self) -> Value {
        let bad: Vec<&Run> = self.runs.iter().filter(|r| !r.passed).collect();
        let all: Vec<&Run> = self.runs.iter().collect();
        let (editor, lost) = (run_hours(&all), run_hours(&bad));
        let mut branches: Vec<(Value, usize, f64)> = (json::group_by(bad, |r| r.branch.clone())
            .into_iter())
        .map(|g| (g[0].branch.clone(), g.len(), run_hours(&g)))
        .collect();
        sort_desc(&mut branches, |b| b.2);
        let mut rows = self.prom_rows();
        if lost > 0.0 {
            let detail = format!("of {}h on all local runs", num1(editor));
            rows.push(Self::row(
                "runs",
                "Local runs not passed",
                Value::Num(lost),
                "editor-hours",
                &detail,
            ));
        }
        rows.push(self.sess(
            "waiting",
            "Sessions waiting on you",
            "waiting_min",
            WAITING.0,
        ));
        rows.push(self.sess("stalled", "Sessions stalled", "stalled_min", STALLED.0));
        rows.retain(|r| {
            let key = r.at("key").text();
            match self.scope {
                "all" => true,
                "pools" => key.starts_with("pool"),
                "low-water" => key == "low-water",
                _ => false,
            }
        });
        let branches = (branches.into_iter())
            .map(|(b, n, h)| {
                Value::obj(vec![
                    ("branch", b),
                    ("not_passed", Value::Num(n as f64)),
                    ("h", Value::Num(h)),
                ])
            })
            .collect();
        Value::obj(vec![
            ("rows", Value::Arr(rows)),
            ("branches", Value::Arr(branches)),
        ])
    }
}

/// bottleneck_section's tables: the rows biggest first, an unreadable one last, then the five
/// branches with the most hours on runs not passed.
fn bottleneck_table(d: &Value) -> String {
    let mut rows: Vec<&Value> = d.at("rows").items().iter().collect();
    let hours = |r: &&Value| match r.at("h") {
        v if v.truthy() => f(v),
        _ => -1.0,
    };
    sort_desc(&mut rows, hours);
    let mut out = vec![
        "| Bottleneck | Hours | Unit | Detail |".to_string(),
        "|---|---|---|---|".to_string(),
    ];
    out.extend(rows.iter().map(|r| {
        let cell = match r.at("h") {
            v if !v.truthy() => "?".to_string(),
            v => v.as_f64().map_or_else(|| v.text(), num1),
        };
        let (what, unit, detail) = (
            r.at("what").text(),
            r.at("unit").text(),
            r.at("detail").text(),
        );
        format!("| {what} | {cell} | {unit} | {detail} |")
    }));
    let branches = d.at("branches").items();
    if !branches.is_empty() {
        out.extend(["", "Branches by editor-hours on runs not passed. A suite is one run per class, so the run count alone overstates a retry.", "", "| Branch | Runs not passed | Hours |", "|---|---|---|"].map(String::from));
        out.extend(branches.iter().take(5).map(|b| {
            let (name, n) = (b.at("branch").text(), b.at("not_passed").text());
            format!("| {name} | {n} | {} |", num1(f(b.at("h"))))
        }));
    }
    lines(out)
}

/// `bottleneck --check stalled`: the window field it checks and the words its line says.
const STALLED: (&str, &str) = ("stalled_now_min", "stalled now, unmoved");
/// `bottleneck --check waiting`: the window field it checks and the words its line says.
const WAITING: (&str, &str) = ("waiting_now_min", "waiting on you now, unanswered");

/// The now-check line over the window's session rows: each session in the newest sample whose unbroken
/// run (`STALLED` or `WAITING`'s field) is past `max` hours, the longest first, or nothing. A session gone
/// from the newest sample has closed, so its stall or wait is over (ar-8560). Why a run now and not the
/// row's hours summed over the window: a sum is a rate, so it reads every new one and keeps an ended one
/// red for a day (ar-9452).
fn bottleneck_now(w: &[Value], max: &Value, (k, words): (&str, &str)) -> String {
    let newest = (w.iter().map(|r| r.at("last_epoch")))
        .max_by(|a, b| json::cmp(a, b))
        .cloned()
        .unwrap_or(Value::Null);
    let mut past: Vec<&Value> = (w.iter())
        .filter(|r| *r.at("last_epoch") == newest && gt(r.at(k), f(max) * 60.0))
        .collect();
    if past.is_empty() {
        return String::new();
    }
    sort_desc(&mut past, |r| f(r.at(k)));
    let named: Vec<String> = (past.iter())
        .map(|r| format!("{} {}h", r.at("target").text(), num1(f(r.at(k)) / 60.0)))
        .collect();
    lines([format!(
        "{} {} past {}h: {}",
        agent_core::fmt::counted(past.len(), "session"),
        words,
        max.text(),
        named.join(", ")
    )])
}

/// bottleneck_check_pools' line: every pool past `max`, the longest first, each with its row's
/// detail (jobs, mean wait, the workflow whose finished jobs waited most), or nothing (no rows, an empty
/// finished-job list, is nothing); an error when a row has no hours (the Prometheus pool query failed).
fn bottleneck_pools(d: &Value, max: &Value, win: &str) -> Result<String, String> {
    let rows = d.at("rows").items();
    if rows.iter().any(|r| *r.at("h") == Value::Null) {
        return Err("the Prometheus pool query failed".into());
    }
    let mut past: Vec<&Value> = rows
        .iter()
        .filter(|r| json::cmp(r.at("h"), max).is_gt())
        .collect();
    if past.is_empty() {
        return Ok(String::new());
    }
    sort_desc(&mut past, |r| f(r.at("h")));
    let each: Vec<String> = (past.iter())
        .map(|r| {
            let key = r.at("key").text();
            let pool = key.strip_prefix("pool:").unwrap_or(&key).to_string();
            format!("{pool} {}h ({})", num1(f(r.at("h"))), r.at("detail").text())
        })
        .collect();
    let max = max.text();
    Ok(format!(
        "pool waits past {max} job-hours over the last {win}h: {}\n",
        each.join(", ")
    ))
}

/// bottleneck_check_low_water's line and exit: the most-under dispatch topic's hours under the low
/// water over the window against `max`, said on every pass; 0 at or inside it, 1 past it, 2 when the
/// row has no hours (Prometheus unreadable, or no dispatch series). A topic under 0.1 hours has no row, so it
/// reads 0.
fn bottleneck_low(d: &Value, max: &Value, win: &str) -> (String, i32) {
    let rows = d.at("rows").items();
    let h = match rows.iter().find(|r| r.at("key").text() == "low-water") {
        Some(r) if *r.at("h") == Value::Null => {
            let line = format!(
                "queue under low water: Prometheus is unreadable or gave no dispatch series over the last {win}h\n"
            );
            return (line, 2);
        }
        Some(r) => f(r.at("h")),
        None => 0.0,
    };
    let past = json::cmp(&Value::Num(h), max).is_gt();
    let side = if past { "past" } else { "inside" };
    let line = format!(
        "queue under low water {}h of the last {win}h, {side} the {}h bound\n",
        num1(h),
        max.text()
    );
    (line, i32::from(past))
}

/// bottleneck-low: bottleneck_low's line, and its code as the exit (startup's shape: the check's
/// verdict is the exit, so the line prints on a pass too).
pub(super) fn low_op(c: &Call) -> Result<i32, Fail> {
    flags_only(c, &["--data", "--max", "--win"])?;
    let max = arg_json(c, "--max")?;
    let (line, code) = bottleneck_low(&first_at(c, "--data")?, &max, need(c, "--win")?);
    print(&line)?;
    Ok(code)
}

/// time_section's inputs: the window, the spend per session and the hub's cost figure (null when
/// unreadable), the merges on main, the window's session rows and the run ledger's lines.
struct Time<'a> {
    since: i64,
    t: i64,
    spend: &'a Value,
    fig: &'a Value,
    merges: &'a str,
    w: Vec<&'a Value>,
    runs: Vec<Run>,
}

impl Time<'_> {
    /// `cost`: the spend of these sessions, `-` when the spend is unreadable.
    fn cost(&self, g: &[&Value]) -> String {
        if *self.spend == Value::Null {
            return "-".into();
        }
        format!("${}", json::num(round2(self.spent(g))))
    }

    fn spent(&self, g: &[&Value]) -> f64 {
        g.iter()
            .map(|r| f(self.spend.at(&r.at("session_id").text())))
            .sum()
    }

    fn spend_line(&self) -> String {
        let fig = self.fig;
        if *fig == Value::Null {
            return "Agent spend: the hub Costs figure is unreadable.".into();
        }
        let (usd, cash, burn) = (fig.at("usd"), fig.at("cash").text(), fig.at("burn").text());
        let mut out = format!(
            "Agent spend over 24h: about ${} (API cash ${cash}, subscription burn ${burn}), the hub Costs figure",
            usd.text()
        );
        if *self.spend == Value::Null {
            out.push('.');
        } else {
            let rest = (f(usd) - self.spent(&self.w)).max(0.0).round();
            out += &format!(
                "; ${} of it on sessions no sample saw, the gateway and helper calls.",
                json::num(rest)
            );
        }
        out
    }

    /// The merges' lines: the projects whose merges could not be read, and each project's merge
    /// count in the window.
    fn merged(&self) -> (Vec<&str>, HashMap<&str, usize>) {
        let (mut unread, mut merged) = (Vec::new(), HashMap::new());
        for l in self.merges.split('\n').filter(|l| !l.is_empty()) {
            let cut: Vec<&str> = l.split('\t').collect();
            if let Some(p) = cut[0].strip_prefix('!') {
                unread.push(p);
                continue;
            }
            let at = cut.get(1).and_then(|x| x.parse::<f64>().ok());
            if at.is_some_and(|x| x > self.since as f64 && x <= self.t as f64) {
                *merged.entry(cut[0]).or_insert(0) += 1;
            }
        }
        (unread, merged)
    }

    fn project_rows(&self) -> Vec<String> {
        let (unread, merged) = self.merged();
        let mut ps: Vec<Value> = (self.w.iter().map(|r| r.at("project").clone()))
            .chain(self.runs.iter().map(|r| r.repo.clone()))
            .chain(merged.keys().map(|k| s(k)))
            .collect();
        ps.sort_by(json::cmp);
        ps.dedup_by(|a, b| json::cmp(a, b).is_eq());
        let hours = |g: &[&Value], k: &str| num1(tot(g, &[k]) / 60.0);
        let ps = ps.iter().filter(|p| **p != Value::Null);
        ps.map(|p| {
            let g: Vec<&Value> = self
                .w
                .iter()
                .copied()
                .filter(|r| r.at("project") == p)
                .collect();
            let e: Vec<&Run> = self.runs.iter().filter(|r| r.repo == *p).collect();
            let bad: Vec<&Run> = e.iter().copied().filter(|r| !r.passed).collect();
            let name = p.text();
            let commits = match unread.contains(&name.as_str()) {
                true => "?".to_string(),
                false => merged.get(name.as_str()).copied().unwrap_or(0).to_string(),
            };
            format!(
                "| {name} | {} | {} | {} | {} | {} | {} | {} | {commits} |",
                g.len(),
                hours(&g, "working_min"),
                hours(&g, "waiting_min"),
                hours(&g, "stalled_min"),
                self.cost(&g),
                num1(run_hours(&e)),
                num1(run_hours(&bad))
            )
        })
        .collect()
    }

    /// The ten plans with the most working hours.
    fn plan_rows(&self) -> Vec<String> {
        let mut plans: Vec<(f64, String)> =
            (json::group_by(self.w.clone(), |r| r.at("plan").clone()).into_iter())
                .map(|g| {
                    let work = round1(tot(&g, &["working_min"]) / 60.0);
                    let plan = match g[0].at("plan") {
                        v if *v == s("") => "(no plan)".to_string(),
                        v => v.text(),
                    };
                    let ticked = add(g.iter().map(|r| r.or("ticked", &Value::Num(0.0))));
                    let line = format!(
                        "| {plan} | {} | {} | {} | {} | {} |",
                        g[0].at("project").text(),
                        g.len(),
                        json::num(work),
                        ticked.text(),
                        self.cost(&g)
                    );
                    (work, line)
                })
                .collect();
        sort_desc(&mut plans, |p| p.0);
        plans.into_iter().take(10).map(|p| p.1).collect()
    }

    fn table(&self) -> String {
        let mut out = vec![self.spend_line(), String::new()];
        out.push("| Project | Sessions | Working h | Waiting h | Stalled h | Spend | Editor h | Editor h not passed | Commits on main |".into());
        out.push("|---|---|---|---|---|---|---|---|---|".into());
        out.extend(self.project_rows());
        out.extend(
            [
                "",
                "| Plan | Project | Sessions | Working h | Phases ticked | Spend |",
                "|---|---|---|---|---|---|",
            ]
            .map(String::from),
        );
        out.extend(self.plan_rows());
        lines(out)
    }
}

/// The ops this module answers; cli dispatches each here.
pub(super) const OPS: [&str; 14] = [
    "headline",
    "session-rows",
    "depth-table",
    "session-time",
    "windows",
    "epics",
    "forecast-label",
    "wakes",
    "bottleneck-json",
    "bottleneck-table",
    "bottleneck-stalled",
    "bottleneck-waiting",
    "bottleneck-pools",
    "time-table",
];

/// Every JSON value of the file a flag names (jq's `--slurpfile`).
fn rows(c: &Call, flag: &str) -> Result<Vec<Value>, Fail> {
    values(Path::new(need(c, flag)?)).map_err(Fail::Read)
}

/// The text of the file a flag names (jq's `--rawfile`).
fn raw(c: &Call, flag: &str) -> Result<String, Fail> {
    let p = need(c, flag)?;
    super::outcomes::read(Path::new(p)).map_err(Fail::Read)
}

/// A flag's value read as one JSON value (jq's `--argjson`), keeping a number's written text.
fn arg_json(c: &Call, flag: &str) -> Result<Value, Fail> {
    json::parse(need(c, flag)?).ok_or_else(|| Fail::Usage(format!("{}: {flag} is not JSON", c.op)))
}

fn show_op(c: &Call) -> Result<String, Fail> {
    Ok(match c.op.as_str() {
        "headline" => {
            flags_only(c, &["--win", "--stats", "--scores", "--ci"])?;
            let (w, sc, ci) = (rows(c, "--stats")?, rows(c, "--scores")?, rows(c, "--ci")?);
            headline(need(c, "--win")?, &w, &sc, &ci).map_err(Fail::Read)?
        }
        "session-rows" => {
            flags_only(c, &["--stats", "--outcomes", "--spend", "--ci"])?;
            let (o, spend) = (first_at(c, "--outcomes")?, first_at(c, "--spend")?);
            session_rows(&rows(c, "--stats")?, &o, &spend, &rows(c, "--ci")?)
        }
        "depth-table" => {
            flags_only(c, &["--rows"])?;
            depth_table(&rows(c, "--rows")?)
        }
        "session-time" => {
            flags_only(c, &["--rows", "--since"])?;
            session_time(&rows(c, "--rows")?, whole(c, "--since")?)
        }
        "windows" => {
            flags_only(c, &["--data"])?;
            windows(&first_at(c, "--data")?).map_err(Fail::Read)?
        }
        "epics" => {
            flags_only(c, &["--data", "--now", "--win"])?;
            let win = f(&arg_json(c, "--win")?);
            epics(&first_at(c, "--data")?, whole(c, "--now")?, win)
        }
        "forecast-label" => {
            flags_only(c, &["--file", "--now"])?;
            forecast_label(&rows(c, "--file")?, whole(c, "--now")?)
        }
        "wakes" => {
            flags_only(c, &["--data", "--target", "--win"])?;
            let target = arg_json(c, "--target")?;
            wakes(&first_at(c, "--data")?, &target, need(c, "--win")?).map_err(Fail::Read)?
        }
        _ => return bottleneck_op(c),
    })
}

fn bottleneck_op(c: &Call) -> Result<String, Fail> {
    Ok(match c.op.as_str() {
        "bottleneck-json" => {
            flags_only(
                c,
                &[
                    "--scope", "--stats", "--runs", "--pool", "--jobs", "--top", "--low",
                ],
            )?;
            let (pool, jobs, top, low, w) = (
                first_at(c, "--pool")?,
                first_at(c, "--jobs")?,
                first_at(c, "--top")?,
                first_at(c, "--low")?,
                rows(c, "--stats")?,
            );
            let b = Bottleneck {
                scope: need(c, "--scope")?,
                pool: &pool,
                jobs: &jobs,
                top: &top,
                low: &low,
                w: w.iter().collect(),
                runs: run_rows(&raw(c, "--runs")?),
            };
            b.data().to_pretty() + "\n"
        }
        "bottleneck-table" => {
            flags_only(c, &["--data"])?;
            bottleneck_table(&first_at(c, "--data")?)
        }
        "bottleneck-stalled" | "bottleneck-waiting" => {
            flags_only(c, &["--stats", "--max"])?;
            let max = arg_json(c, "--max")?;
            let now = match c.op.as_str() {
                "bottleneck-stalled" => STALLED,
                _ => WAITING,
            };
            bottleneck_now(&rows(c, "--stats")?, &max, now)
        }
        "bottleneck-pools" => {
            flags_only(c, &["--data", "--max", "--win"])?;
            let max = arg_json(c, "--max")?;
            bottleneck_pools(&first_at(c, "--data")?, &max, need(c, "--win")?)
                .map_err(Fail::Read)?
        }
        "time-table" => return time_op(c),
        op => return Err(Fail::Usage(format!("no scorecard op {op}"))),
    })
}

fn time_op(c: &Call) -> Result<String, Fail> {
    let files = ["--spend", "--fig", "--merges", "--stats", "--runs"];
    flags_only(c, &[&files[..], &["--since", "--now"]].concat())?;
    let (spend, fig, w) = (
        first_at(c, "--spend")?,
        first_at(c, "--fig")?,
        rows(c, "--stats")?,
    );
    let merges = raw(c, "--merges")?;
    let t = Time {
        since: whole(c, "--since")?,
        t: whole(c, "--now")?,
        spend: &spend,
        fig: &fig,
        merges: &merges,
        w: w.iter().collect(),
        runs: run_rows(&raw(c, "--runs")?),
    };
    Ok(t.table())
}

/// One of `OPS`: its text, printed whole or not at all; false for an op not in `OPS`.
pub(super) fn op(c: &Call) -> Result<bool, Fail> {
    if !OPS.contains(&c.op.as_str()) {
        return Ok(false);
    }
    print(&show_op(c)?)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_op_in_ops_has_its_own_arm() {
        for op in OPS {
            let c = Call::parse(&[op.to_string()], &[]).unwrap();
            if let Err(Fail::Usage(e)) = show_op(&c) {
                assert!(!e.starts_with("no scorecard op"), "{op}: {e}");
            }
        }
    }

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    fn vs(s: &str) -> Vec<Value> {
        json::stream(s).map(|r| r.unwrap().0).collect()
    }

    const W: &str = r#"
{"session_id":"a","target":"s:1","project":"p","plan":"x","phase":"1/2","ticked":1,"working_min":90,"waiting_min":30,"stalled_min":0,"nudges":0,"peak_context":120500}
{"session_id":"b","target":"s:2","project":"q","plan":"","phase":"-/-","ticked":0,"working_min":200,"waiting_min":0,"stalled_min":75,"nudges":2,"peak_context":999}
"#;

    #[test]
    fn headline_sums_the_window_and_takes_the_medians() {
        let w = vs(W);
        let scores = vs(r#"{"ratio":1.234}{"ratio":2,"cal_ratio":1.5}{"ratio":null}"#);
        let ci = vs(r#"{"ci_red":1}{"ci_red":2}"#);
        let out = headline("24", &w, &scores, &ci).unwrap();
        assert_eq!(
            out,
            "bench 24h: 2 sessions, 1 phases ticked, 0.5h waiting on you, 1.2h stalled, 3 ETAs scored, median 1.62x of predicted (1 calibrated, median 1.5x), 3 failed CI runs before merge in 2 merged PRs\n"
        );
        let none = headline("6", &[], &[], &[]).unwrap();
        assert_eq!(none, "bench 6h: 0 sessions, 0 phases ticked, 0h waiting on you, 0h stalled, no ETA finished yet\n");
        assert!(
            headline("6", &[], &vs(r#"{"ratio":null}"#), &[]).is_err(),
            "no median, as jq failed"
        );
    }

    #[test]
    fn session_rows_join_outcomes_spend_and_reds_most_working_first() {
        let o = v(
            r#"{"a":{"prs_merged":2,"reverted_7d":0,"cost_usd":1.239,"edits":5,"activity":{"tokens":10},"tool_errors":1}}"#,
        );
        let spend = v(r#"{"a":0.555,"b":false}"#);
        let ci = vs(r#"{"session_id":"a","ci_red":1}{"session_id":"a","ci_red":null}"#);
        let out = session_rows(&vs(W), &o, &spend, &ci);
        let rows: Vec<&str> = out.lines().collect();
        assert_eq!(rows.len(), 2);
        assert!(rows[0].starts_with(r#"{"session_id":"b","target":"s:2","plan":"","phase":"-/-","ticked":0,"working_h":3.3,"#));
        assert!(rows[0].ends_with(r#""prs_merged":null,"ci_reds":null,"reverts":null,"cost_usd":null,"cost_24h":null,"edits":null,"activity":null,"tool_errors":null}"#));
        assert!(rows[1].contains(r#""working_h":1.5,"waiting_h":0.5,"stalled_h":0,"nudges":0,"peak_k":120,"prs_merged":2,"ci_reds":1,"reverts":0,"cost_usd":1.23,"cost_24h":0.56,"#));
        assert_eq!(
            session_rows(&vs(W), &Value::Null, &Value::Null, &[])
                .lines()
                .count(),
            2,
            "no outcomes"
        );
    }

    #[test]
    fn depth_table_lists_the_nightly_seen_sessions_by_tokens() {
        let rows = vs(r#"
{"target":"t1","prs_merged":2,"tool_errors":1,"activity":{"test_runs":3,"ci_polls":1,"tool_calls":4,"tokens":2500000,"edit_calls":1,"tokens_after_last_edit":500000}}
{"target":"t2","activity":null}
{"target":"t3","prs_merged":0,"activity":{"test_runs":0,"ci_polls":0,"tool_calls":0,"api_messages":7}}
"#);
        let out = depth_table(&rows);
        let l: Vec<&str> = out.lines().collect();
        assert_eq!(l.len(), 4);
        assert_eq!(l[2], "| t1 | 3 | 1.5 | 1 | 4 | 25% | - | 2.5 | 20% |");
        assert_eq!(l[3], "| t3 | 0 | - | 0 | 0 | - | 7 | 0 | - |");
        assert!(depth_table(&rows[1..2]).starts_with("_No session"));
    }

    #[test]
    fn session_time_groups_human_sessions_by_project_sort_desc() {
        let rows = vs(r#"
{"project":"p","updated_epoch":100,"time_use":{"work_min":60,"gate_min":30}}
{"project":"q","updated_epoch":100,"time_use":{"work_min":600}}
{"project":"q","updated_epoch":5,"time_use":{"work_min":600}}
{"project":"_runner","updated_epoch":100,"time_use":{"work_min":900}}
{"project":"r","runner":true,"updated_epoch":100,"time_use":{"work_min":900}}
"#);
        let out = session_time(&rows, 50);
        let l: Vec<&str> = out.lines().collect();
        assert_eq!(l[2], "| q | 1 | 10 | 0 | 0 | 0 | 0 | 0 |");
        assert_eq!(l[3], "| p | 1 | 1 | 0.5 | 0 | 0 | 0 | 0 |");
        assert_eq!(l.len(), 4);
        assert!(session_time(&rows, 1000).starts_with("_No session"));
    }

    #[test]
    fn windows_lines_and_a_non_array_fails() {
        let pj = v(
            r#"[{"name":"a","window":{"version":"v1","opened":"d1","due":"d2","committed":3,"delivered":1,"open":2,"dropped":0,"interrupted":0},"last_window":{"version":"v0","line":"ok"}},{"name":"b","window":null,"last_window":null},{"name":"c","last_window":{"version":"v9","line":"cut"}}]"#,
        );
        assert_eq!(
            windows(&pj).unwrap(),
            "- a v1 open since d1, due d2: committed 3, delivered 1, open 2, dropped 0, interrupted 0; last cut v0: ok\n- c last cut v9: cut\n"
        );
        assert_eq!(
            windows(&v("[]")).unwrap(),
            "- no project has a window snapshot yet\n"
        );
        assert!(windows(&v("{}")).is_err());
    }

    #[test]
    fn epics_lines_score_land_and_behind() {
        let ej = v(r#"{"projects":[
 {"project":"p","accuracy":{"scored":1,"median_ratio":1.2,"on_time":1,"within_slow":1},"epics":[
   {"id":"e1","title":"one","track":"behind","baseline":{"p50":null},"eta":{"p50":null}},
   {"id":"e2","title":"two","score":{"landed_epoch":null,"pred_p50":null,"ratio":null,"verdict":"late"}}]},
 {"project":"q","accuracy":{"scored":0},"epics":[]}]}"#);
        assert_eq!(
            epics(&ej, 1000, 24.0),
            "- p: 1 scored, median ratio 1.2, 1 on time, 1 within the slow end, 1 open behind, 0 on track\n  - p e1 one: behind, frozen -, now -\n"
        );
        assert_eq!(
            epics(&v(r#"{"projects":[]}"#), 0, 24.0),
            "- no epic has a frozen ETA yet\n"
        );
    }

    #[test]
    fn forecast_label_is_the_newest_in_its_hours() {
        let rows = vs(
            r#"{"made_epoch":1000,"label":"old"}{"made_epoch":90000,"label":"b"}{"made_epoch":99000,"label":"new"}"#,
        );
        assert_eq!(forecast_label(&rows, 100_000), "b\n");
        assert_eq!(forecast_label(&rows, 500_000), "");
    }

    #[test]
    fn wakes_two_lines_and_no_all_fails() {
        let w = v(
            r#"{"all":{"wakes":4,"median":3,"p90":9},"rows":[{"trigger":"background-task","verdict":"pass","median":5,"wakes":2}]}"#,
        );
        assert_eq!(
            wakes(&w, &v("4.0"), "24h").unwrap(),
            "- calls per passing wake (24h): median 5 over 2 wakes, target 4.0 or fewer: past\n- calls per wake, all (24h): median 3, p90 9 over 4 wakes\n"
        );
        let w = v(r#"{"all":{"wakes":0},"rows":[]}"#);
        assert_eq!(
            wakes(&w, &v("4"), "6h").unwrap(),
            "- calls per passing wake (6h): - (no passing background-task wake)\n- calls per wake, all (6h): -\n"
        );
        assert!(wakes(&v(r#"{"all":null}"#), &v("4"), "6h").is_err());
    }

    fn bottleneck(scope: &str, pool: &str, low: &str, runs: &str) -> Value {
        bottleneck_with(scope, pool, "null", "null", low, runs)
    }

    fn bottleneck_with(
        scope: &str,
        pool: &str,
        jobs: &str,
        top: &str,
        low: &str,
        runs: &str,
    ) -> Value {
        let (pool, jobs, top, low, w) = (v(pool), v(jobs), v(top), v(low), vs(W));
        let b = Bottleneck {
            scope,
            pool: &pool,
            jobs: &jobs,
            top: &top,
            low: &low,
            w: w.iter().collect(),
            runs: run_rows(runs),
        };
        b.data()
    }

    const RUNS: &str =
        "7200\t0\tfail\tx\ty\tbr1\tp\n3600\t0\tpass\tx\ty\tbr2\tp\n5400\t0\tfail\tx\ty\tbr2\tq\n";

    #[test]
    fn bottleneck_rows_and_tables() {
        let d = bottleneck("all", r#"{"a":0.05,"b":1.5}"#, r#"{"x":0.2,"y":3}"#, RUNS);
        let keys: Vec<String> = d
            .at("rows")
            .items()
            .iter()
            .map(|r| r.at("key").text())
            .collect();
        assert_eq!(keys, ["pool:b", "low-water", "runs", "waiting", "stalled"]);
        let table = bottleneck_table(&d);
        assert!(table.starts_with("| Bottleneck | Hours | Unit | Detail |\n|---|---|---|---|\n| Local runs not passed | 3.5 | editor-hours | of 4.5h on all local runs |\n| Queue under low water | 3 |"));
        assert!(table.ends_with("| br1 | 1 | 2 |\n| br2 | 1 | 1.5 |\n"));
        assert_eq!(d.at("rows").items()[4].at("detail").text(), "s:2 1.3h");
        // a wait that began before the window names its whole length beside the window's hours (ar-9480)
        let (null, w) = (
            v("null"),
            vs(
                r#"{"target":"s:9","waiting_min":1440,"waiting_now_min":1740}
{"target":"s:8","waiting_min":60,"waiting_now_min":60}"#,
            ),
        );
        let b = Bottleneck {
            scope: "all",
            pool: &null,
            jobs: &null,
            top: &null,
            low: &null,
            w: w.iter().collect(),
            runs: Vec::new(),
        };
        let row = b.sess(
            "waiting",
            "Sessions waiting on you",
            "waiting_min",
            WAITING.0,
        );
        assert_eq!(row.at("detail").text(), "s:9 24h (29h unbroken), s:8 1h");
        assert_eq!(row.at("top").items()[0].at("now_h").f(), 29.0);
        assert_eq!(
            f(row.at("h")),
            25.0,
            "the row's hours stay the window's sum"
        );
        let d = bottleneck("all", "null", "null", "");
        assert!(bottleneck_table(&d)
            .contains("| Pool queues | ? | job-hours | prometheus unreadable |"));
    }

    #[test]
    fn waiting_check_reads_waits_not_stalls() {
        let w = vs(
            r#"{"target":"s:1","last_epoch":9,"stalled_now_min":0,"waiting_now_min":1500}
{"target":"s:2","last_epoch":9,"stalled_now_min":900,"waiting_now_min":0}"#,
        );
        assert_eq!(
            bottleneck_now(&w, &v("24"), WAITING),
            "1 session waiting on you now, unanswered past 24h: s:1 25h\n",
            "a stall is not a wait"
        );
        assert_eq!(bottleneck_now(&w, &v("25"), WAITING), "");
    }

    #[test]
    fn bottleneck_checks_trip_past_their_bound() {
        let w = vs(r#"{"target":"s:1","last_epoch":9,"stalled_now_min":300}
{"target":"s:2","last_epoch":9,"stalled_now_min":200}
{"target":"s:3","last_epoch":9,"stalled_now_min":60}
{"target":"s:4","last_epoch":8,"stalled_now_min":900}"#);
        assert_eq!(
            bottleneck_now(&w, &v("3"), STALLED),
            "2 sessions stalled now, unmoved past 3h: s:1 5h, s:2 3.3h\n",
            "s:4 left the newest sample, so its stall is over"
        );
        assert_eq!(
            bottleneck_now(&w, &v("4"), STALLED),
            "1 session stalled now, unmoved past 4h: s:1 5h\n"
        );
        assert_eq!(
            bottleneck_now(&w, &v("5"), STALLED),
            "",
            "at the bound is inside it"
        );
        assert_eq!(bottleneck_now(&[], &v("1"), STALLED), "");
        let d = bottleneck("pools", r#"{"a":2,"b":4}"#, "null", "");
        assert_eq!(
            bottleneck_pools(&d, &v("1.5"), "24").unwrap(),
            "pool waits past 1.5 job-hours over the last 24h: b 4h (finished jobs' waits over 24h), a 2h (finished jobs' waits over 24h)\n"
        );
        assert_eq!(bottleneck_pools(&d, &v("9"), "24").unwrap(), "");
        // An empty finished-job list is no rows, so no wait and no error (ar-9658).
        let d = bottleneck("pools", "{}", "null", "");
        assert_eq!(bottleneck_pools(&d, &v("1"), "24").unwrap(), "");
        // The cause each tripped pool carries: its jobs and mean wait, and the workflow whose jobs
        // waited the most of its hours.
        let d = bottleneck_with(
            "pools",
            r#"{"a":2,"b":4}"#,
            r#"{"a":6,"b":12}"#,
            r#"{"b":{"what":".dotfiles shell tests","h":3.2}}"#,
            "null",
            "",
        );
        assert_eq!(
            bottleneck_pools(&d, &v("1.5"), "24").unwrap(),
            "pool waits past 1.5 job-hours over the last 24h: b 4h (12 jobs in 24h waited a mean 20m; most: .dotfiles shell tests 3.2h), a 2h (6 jobs in 24h waited a mean 20m)\n"
        );
        // Hours with no job count read (a count of 0 or missing) keep the hours and drop the mean.
        let d = bottleneck_with("pools", r#"{"a":2}"#, r#"{"a":0}"#, "{}", "null", "");
        assert_eq!(
            bottleneck_pools(&d, &v("1.5"), "24").unwrap(),
            "pool waits past 1.5 job-hours over the last 24h: a 2h (finished jobs' waits over 24h)\n"
        );
        let d = bottleneck("pools", "null", "null", "");
        assert!(
            bottleneck_pools(&d, &v("1"), "24").is_err(),
            "no pool series"
        );
    }

    #[test]
    fn bottleneck_low_says_its_hours_and_trips_past_its_bound() {
        let d = bottleneck("low-water", "null", r#"{"x":2,"y":13.25}"#, "");
        let keys: Vec<String> = (d.at("rows").items().iter())
            .map(|r| r.at("key").text())
            .collect();
        assert_eq!(keys, ["low-water"], "the scope reads only its own row");
        assert_eq!(
            bottleneck_low(&d, &v("12"), "24"),
            (
                "queue under low water 13.3h of the last 24h, past the 12h bound\n".into(),
                1
            )
        );
        assert_eq!(
            bottleneck_low(&d, &v("13.25"), "24"),
            (
                "queue under low water 13.3h of the last 24h, inside the 13.25h bound\n".into(),
                0
            ),
            "at the bound is inside it"
        );
        let d = bottleneck("low-water", "null", r#"{"x":0.05}"#, "");
        assert_eq!(
            bottleneck_low(&d, &v("12"), "24").1,
            0,
            "under 0.1h has no row and reads 0"
        );
        let d = bottleneck("low-water", "null", "null", "");
        assert_eq!(
            bottleneck_low(&d, &v("12"), "24").1,
            2,
            "no dispatch series"
        );
    }

    #[test]
    fn time_table_per_project_and_plan() {
        let (spend, fig, w) = (
            v(r#"{"a":1.5,"b":2}"#),
            v(r#"{"usd":10,"cash":4,"burn":6}"#),
            vs(W),
        );
        let t = Time {
            since: 100,
            t: 200,
            spend: &spend,
            fig: &fig,
            merges: "p\t150\np\t50\n!q\n",
            w: w.iter().collect(),
            runs: run_rows(RUNS),
        };
        let out = t.table();
        let l: Vec<&str> = out.lines().collect();
        assert_eq!(l[0], "Agent spend over 24h: about $10 (API cash $4, subscription burn $6), the hub Costs figure; $7 of it on sessions no sample saw, the gateway and helper calls.");
        assert_eq!(l[4], "| p | 1 | 1.5 | 0.5 | 0 | $1.5 | 3 | 2 | 1 |");
        assert_eq!(l[5], "| q | 1 | 3.3 | 0 | 1.3 | $2 | 1.5 | 1.5 | ? |");
        assert_eq!(
            l[6], "",
            "a project only the merges could not read has no row"
        );
        assert_eq!(l[9], "| (no plan) | q | 1 | 3.3 | 0 | $2 |");
        assert_eq!(l[10], "| x | p | 1 | 1.5 | 1 | $1.5 |");
        let t = Time {
            spend: &Value::Null,
            fig: &Value::Null,
            ..t
        };
        let out = t.table();
        assert!(out.starts_with("Agent spend: the hub Costs figure is unreadable.\n"));
        assert!(out.contains("| p | 1 | 1.5 | 0.5 | 0 | - |"));
    }
}
