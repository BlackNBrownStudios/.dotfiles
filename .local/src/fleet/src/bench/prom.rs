//! fleet-bench's Prometheus textfiles (lib/sample.sh publish_window): fleet_bench.prom (the
//! scorecard window, the KPIs and the work chain), fleet_projects.prom (hub's project cards) and
//! fleet_after_merge.prom (the hosts each after-merge apply item owns). Each prints what the
//! prom-textfile.sh `gauge` jq printed: HELP, TYPE, then one line per series, a null value
//! dropping its series and a boolean written 1 or 0.

use super::board;
use crate::json::{self, Value};

/// One series: its labels in order and its value.
type Series = (Vec<(&'static str, Value)>, Value);

/// prom-textfile.sh `lbl`: a label value as the exposition format escapes it.
fn lbl(v: &Value) -> String {
    v.text()
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

/// prom-textfile.sh `gauge($name; $help; series)`.
fn gauge(out: &mut String, name: &str, help: &str, series: Vec<Series>) {
    out.push_str(&format!("# HELP {name} {help}\n# TYPE {name} gauge\n"));
    for (labels, v) in series {
        let v = match v {
            Value::Null => continue,
            Value::Bool(b) => (b as u8).to_string(),
            v => v.text(),
        };
        let l: Vec<String> = labels
            .iter()
            .map(|(k, x)| format!("{k}=\"{}\"", lbl(x)))
            .collect();
        match l.is_empty() {
            true => out.push_str(&format!("{name} {v}\n")),
            false => out.push_str(&format!("{name}{{{}}} {v}\n", l.join(","))),
        }
    }
}

/// `.[]` on a value: an array's items or an object's values; anything else fails, as jq does.
fn each<'a>(v: &'a Value, what: &str) -> Result<Vec<&'a Value>, String> {
    match v {
        Value::Arr(a) => Ok(a.iter().collect()),
        Value::Obj(o) => Ok(o.iter().map(|(_, v)| v).collect()),
        v => Err(format!("cannot iterate over {what} {}", v.to_json())),
    }
}

/// `.[$k]` on a value: null of null, a field of an object; anything else fails, as jq does.
fn field(v: &Value, k: &str) -> Result<Value, String> {
    match v {
        Value::Null | Value::Obj(_) => Ok(v.at(k).clone()),
        v => Err(format!("cannot index {} with {k}", v.to_json())),
    }
}

/// `vitals($v)` (BENCH_VITALS): each `question=kpi[,kpi]` word as one {question, kpi} per KPI, in
/// order; a word without exactly one `=` between two names is skipped.
pub fn vitals(spec: &str) -> Value {
    let mut out = Vec::new();
    for w in spec.split_whitespace() {
        let Some((q, k)) = w.split_once('=') else {
            continue;
        };
        if q.is_empty() || k.is_empty() || k.contains('=') {
            continue;
        }
        for kpi in k.split(',') {
            out.push(Value::obj(vec![
                ("question", Value::Str(q.into())),
                ("kpi", Value::Str(kpi.into())),
            ]));
        }
    }
    Value::Arr(out)
}

/// The fleet_bench.prom inputs: the pipeline rollup, `kpi_now`, the window, the oldest requested
/// row and the prio-default origins, each as fleet-bench wrote it.
pub struct Bench<'a> {
    pub window_h: &'a str,
    pub vitals: &'a str,
    pub pipeline: &'a Value,
    pub kpis: &'a Value,
    pub windows: &'a [Value],
    pub requested: &'a [Value],
    pub prio: &'a [Value],
}

fn hours(m: f64) -> Value {
    Value::Num((m / 60.0 * 100.0).round() / 100.0)
}

/// The per-project hours of one window field (`waiting_min`, `stalled_min`).
fn project_hours(w: &[Value], key: &str) -> Vec<Series> {
    json::group_by(w.iter().collect(), |r| r.at("project").clone())
        .into_iter()
        .map(|g| {
            let m = g.iter().map(|r| r.at(key).f()).sum();
            (vec![("project", g[0].at("project").clone())], hours(m))
        })
        .collect()
}

/// agent_bench_kpi, _kpi_limit and _kpi_past from `kpi_now`.
fn kpi_gauges(out: &mut String, k: &Value) -> Result<(), String> {
    let Value::Obj(k) = k else {
        return Err(format!("the KPIs are no object: {}", k.to_json()));
    };
    let mut by_window = Vec::new();
    for (n, v) in k {
        for d in ["7d", "28d"] {
            by_window.push((
                vec![
                    ("kpi", Value::Str(n.clone())),
                    ("window", Value::Str(d.into())),
                ],
                field(v, d)?,
            ));
        }
    }
    gauge(
        out,
        "agent_bench_kpi",
        "The KPIs `fleet-bench kpi` prints, by window.",
        by_window,
    );
    let mut limit = Vec::new();
    let mut past = Vec::new();
    for (n, v) in k {
        limit.push((vec![("kpi", Value::Str(n.clone()))], field(v, "threshold")?));
        let st = field(v, "status")?;
        if st != Value::Str("-".into()) {
            let on = Value::Num(if st == Value::Str("past".into()) {
                1.0
            } else {
                0.0
            });
            past.push((vec![("kpi", Value::Str(n.clone()))], on));
        }
    }
    gauge(
        out,
        "agent_bench_kpi_limit",
        "Each KPI's threshold from kpi-thresholds.",
        limit,
    );
    gauge(
        out,
        "agent_bench_kpi_past",
        "1 when a KPI is past its threshold, as fleet-bench judged it.",
        past,
    );
    Ok(())
}

/// agent_bench_kpi_subject: the oldest requested row, then each prio default's first recorded origin.
fn subjects(b: &Bench) -> Result<Vec<Series>, String> {
    let one = || Value::Num(1.0);
    let mut s: Vec<Series> = b
        .requested
        .iter()
        .map(|r| {
            let at = format!("{}:{}", r.at("project").text(), r.at("id").text());
            (
                vec![
                    ("kpi", Value::Str("requested_unstarted_h".into())),
                    ("subject", Value::Str(at)),
                ],
                one(),
            )
        })
        .collect();
    for p in b.prio {
        let origins = each(&field(p, "origins")?, "origins")?
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        let o = origins
            .iter()
            .find(|o| *o.at("origin") != Value::Str("unrecorded".into()));
        if let Some(o) = o.filter(|o| **o != Value::Null) {
            s.push((
                vec![
                    ("kpi", Value::Str("prio_default".into())),
                    ("subject", o.at("origin").clone()),
                ],
                one(),
            ));
        }
    }
    Ok(s)
}

/// `$pl.<key>[]` (or `[]?` when `soft`): the steps or stages of the pipeline rollup.
fn chain<'a>(pl: &'a Value, key: &str, soft: bool) -> Result<Vec<&'a Value>, String> {
    let v = match pl {
        Value::Null | Value::Obj(_) => pl.at(key),
        _ if soft => return Ok(Vec::new()),
        v => return Err(format!("cannot index {} with {key}", v.to_json())),
    };
    match each(v, key) {
        Err(_) if soft => Ok(Vec::new()),
        r => r,
    }
}

/// `[{<label>}, .<key>]` over the rows: one series a row, labelled by its `label` field.
fn by(rows: &[&Value], label: &'static str, key: &str) -> Vec<Series> {
    rows.iter()
        .map(|r| (vec![(label, r.at(label).clone())], r.at(key).clone()))
        .collect()
}

/// The agent_chain_* gauges from the pipeline rollup (`fleet-bench pipeline`).
fn chain_gauges(out: &mut String, pl: &Value) -> Result<(), String> {
    let (steps, stages) = (chain(pl, "steps", false)?, chain(pl, "stages", true)?);
    let both = |key: &str| [by(&steps, "step", key), by(&stages, "stage", key)].concat();
    gauge(out, "agent_chain_wip", "Items at each step (a stage-registry state) of the work chain now, from the state files, and at each stage that counts one: dispatch what could start.", both("wip"));
    gauge(
        out,
        "agent_chain_age_ratio",
        "Each step's age p90 over its bound in kpi-thresholds; past 1 is a bottleneck.",
        by(&steps, "step", "ratio"),
    );
    gauge(out, "agent_chain_score", "Each step's or stage's measure over its bound (fleet-bench pipeline): a step's age p90 or the minutes dispatch has been held; 1 or more is over.", both("score"));
    let moves = steps
        .iter()
        .flat_map(|r| {
            [("in", "in_1h"), ("out", "out_1h")].map(|(d, k)| {
                (
                    vec![
                        ("step", r.at("step").clone()),
                        ("dir", Value::Str(d.into())),
                    ],
                    r.at(k).clone(),
                )
            })
        })
        .collect();
    gauge(
        out,
        "agent_chain_moves",
        "Items each step took in and let out over the last hour, from the record.",
        moves,
    );
    let drift = field(pl, "drift")?;
    gauge(
        out,
        "agent_chain_drift",
        "Queue items the record and the queue folders place at different steps.",
        vec![(vec![], drift)],
    );
    let inbox = field(pl, "inbox_drift")?;
    gauge(out, "agent_chain_inbox_drift", "Lines the record holds in the inbox step against the lines the outbox and every ## Inbox hold, apart.", vec![(vec![], inbox)]);
    Ok(())
}

/// bench_prom: the fleet_bench.prom lines. Fails, printing nothing, where the jq failed (the KPIs
/// no object, the rollup's steps not iterable).
pub fn bench(b: &Bench) -> Result<String, String> {
    let mut out = String::new();
    let win = b.window_h;
    gauge(
        &mut out,
        "agent_bench_waiting_hours",
        &format!("Hours sessions sat in NEEDS over the last {win}h."),
        project_hours(b.windows, "waiting_min"),
    );
    gauge(
        &mut out,
        "agent_bench_stalled_hours",
        &format!("Hours sessions sat in STALLED over the last {win}h."),
        project_hours(b.windows, "stalled_min"),
    );
    kpi_gauges(&mut out, b.kpis)?;
    gauge(
        &mut out,
        "agent_bench_kpi_subject",
        "The row behind a KPI that names one, as project:id; the value is always 1.",
        subjects(b)?,
    );
    let vital = vitals(b.vitals)
        .items()
        .iter()
        .enumerate()
        .map(|(i, v)| {
            (
                vec![
                    ("question", v.at("question").clone()),
                    ("kpi", v.at("kpi").clone()),
                ],
                Value::Num(i as f64),
            )
        })
        .collect();
    gauge(&mut out, "agent_bench_vital", "The front-page KPIs from BENCH_VITALS, by the question each answers; the value is its row. Read each one from agent_bench_kpi.", vital);
    chain_gauges(&mut out, b.pipeline)?;
    Ok(out)
}

/// Each open window's row counts by kind, one series a project and kind.
fn window_rows(open: &[&Value]) -> Vec<Series> {
    open.iter()
        .flat_map(|c| {
            let w = c.at("window");
            [
                ("committed", "committed"),
                ("delivered", "delivered"),
                ("carried", "open"),
                ("dropped", "dropped"),
                ("interrupted", "interrupted"),
            ]
            .map(|(kind, k)| {
                let l = vec![
                    ("project", c.at("name").clone()),
                    ("version", w.at("version").clone()),
                    ("kind", Value::Str(kind.into())),
                ];
                (l, w.at(k).clone())
            })
        })
        .collect()
}

/// projects_prom: the fleet_projects.prom lines from hub's project cards.
pub fn projects(cards: &[Value]) -> String {
    let mut out = String::new();
    let state = cards
        .iter()
        .filter(|c| {
            !matches!(c.at("state"), Value::Null | Value::Bool(false))
                && *c.at("state") != Value::Str(String::new())
        })
        .map(|c| {
            (
                vec![
                    ("project", c.at("name").clone()),
                    ("state", c.at("state").clone()),
                ],
                Value::Num(1.0),
            )
        })
        .collect();
    gauge(&mut out, "agent_project_state", "Each project's state from hub_core::projects::state (stages.md, Project state); the value is always 1.", state);
    let open: Vec<&Value> = cards
        .iter()
        .filter(|c| *c.at("window") != Value::Null)
        .collect();
    let rows = window_rows(&open);
    gauge(&mut out, "agent_project_window_rows", "Rows of each project's open release window by kind: committed at open, delivered, carried (committed and still open), dropped, interrupted.", rows);
    let left = open
        .iter()
        .map(|c| {
            let w = c.at("window");
            (
                vec![
                    ("project", c.at("name").clone()),
                    ("version", w.at("version").clone()),
                ],
                w.at("days_left").clone(),
            )
        })
        .collect();
    gauge(&mut out, "agent_project_window_days_left", "Days until the open window's due day; negative once it has passed, no series when it has no due day.", left);
    out
}

/// jq's `fromdateiso8601`: `%Y-%m-%dT%H:%M:%SZ` (glibc strptime: 1 to 2 digits a field, 4 for the
/// year) as UTC seconds; anything else fails.
fn from_iso(s: &str) -> Result<i64, String> {
    let bad = || format!("date \"{s}\" does not match format \"%Y-%m-%dT%H:%M:%SZ\"");
    let (date, time) = s
        .strip_suffix('Z')
        .and_then(|r| r.split_once('T'))
        .ok_or_else(bad)?;
    let part = |p: &str, max: usize| -> Option<i64> {
        (!p.is_empty() && p.len() <= max && p.bytes().all(|c| c.is_ascii_digit()))
            .then(|| p.parse().ok())?
    };
    let d: Vec<&str> = date.split('-').collect();
    let t: Vec<&str> = time.split(':').collect();
    let [y, mo, dd] = d[..] else {
        return Err(bad());
    };
    let [h, mi, se] = t[..] else {
        return Err(bad());
    };
    let (y, mo, dd) = (
        part(y, 4).ok_or_else(bad)?,
        part(mo, 2).ok_or_else(bad)?,
        part(dd, 2).ok_or_else(bad)?,
    );
    let (h, mi, se) = (
        part(h, 2).ok_or_else(bad)?,
        part(mi, 2).ok_or_else(bad)?,
        part(se, 2).ok_or_else(bad)?,
    );
    if h > 23 || mi > 59 || se > 61 {
        return Err(bad());
    }
    let day = board::day_num(&format!("{y:04}-{mo:02}-{dd:02}")).ok_or_else(bad)?;
    Ok(day * 86400 + h * 3600 + mi * 60 + se)
}

/// `test("(?m)^Roles: ")` on an item's task: any line opens with `Roles: `.
fn applies(item: &Value) -> Result<bool, String> {
    let t = match item.at("task") {
        Value::Null | Value::Bool(false) => return Ok(false),
        Value::Str(t) => t,
        v => {
            return Err(format!(
                "task {} cannot be matched, as it is not a string",
                v.to_json()
            ))
        }
    };
    Ok(t.split('\n').any(|l| l.starts_with("Roles: ")))
}

/// The hosts an apply item owns: its first `Command: ` line's `--limit` split on commas, or `all`.
fn limit_hosts(item: &Value) -> Vec<String> {
    let task = item.at("task").as_str().unwrap_or("");
    let cmd = task
        .split('\n')
        .find(|l| l.starts_with("Command: "))
        .unwrap_or("");
    let mut from = 0;
    while let Some(i) = cmd[from..].find("--limit ") {
        let rest = &cmd[from + i + "--limit ".len()..];
        let h = rest.split(' ').next().unwrap_or("");
        if !h.is_empty() {
            return h.split(',').map(str::to_string).collect();
        }
        from += i + 1;
    }
    vec!["all".into()]
}

/// One series per host an item owns at epoch `v`.
fn per_host(item: &Value, v: i64) -> Vec<Series> {
    limit_hosts(item)
        .into_iter()
        .map(|h| {
            let l = vec![
                ("project", item.at("project").clone()),
                ("item", item.at("slug").clone()),
                ("inventory_host", Value::Str(h)),
            ];
            (l, Value::Num(v as f64))
        })
        .collect()
}

/// after_merge_prom: the fleet_after_merge.prom lines from the queue's items since `since`.
pub fn after_merge(items: &[Value], since: i64) -> Result<String, String> {
    let mut am = Vec::new();
    for it in items {
        if applies(it)? {
            am.push(it);
        }
    }
    let s = |v: &Value| v.as_str().map(str::to_string);
    let iso = |v: &Value| match v {
        Value::Str(t) => from_iso(t),
        v => Err(format!("fromdateiso8601 of {}", v.to_json())),
    };
    let done = |it: &Value| s(it.at("state")).as_deref() == Some("done");
    let mut open = Vec::new();
    for it in am
        .iter()
        .filter(|it| !done(it) && *it.at("queued") != Value::Null)
    {
        open.extend(per_host(it, iso(it.at("queued"))?));
    }
    let mut applied = Vec::new();
    for it in am.iter().filter(|it| {
        done(it) && s(it.at("status")).as_deref() == Some("ok") && *it.at("finished") != Value::Null
    }) {
        let v = iso(it.at("finished"))?;
        if v >= since {
            applied.extend(per_host(it, v));
        }
    }
    let mut out = String::new();
    gauge(&mut out, "agent_after_merge_open_since_seconds", "Epoch an open after-merge apply item was queued, per host its --limit names (all: every host); the drift it will apply is not ConvergenceDrift.", open);
    gauge(&mut out, "agent_after_merge_applied_seconds", "Epoch an after-merge apply item closed ok, per host its --limit names (all: every host); a dry run older than it read the host before the apply.", applied);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vitals_keep_each_question_kpi_word_in_order() {
        let v = vitals(" q1=a,b  bad q2=c=d q3= =x q4=e, ");
        let got: Vec<String> = v
            .items()
            .iter()
            .map(|x| format!("{}:{}", x.at("question").text(), x.at("kpi").text()))
            .collect();
        assert_eq!(got, ["q1:a", "q1:b", "q4:e", "q4:"]);
    }

    #[test]
    fn a_gauge_drops_null_writes_booleans_as_bits_and_escapes_labels() {
        let mut out = String::new();
        let s: Vec<Series> = vec![
            (
                vec![("a", Value::Str("x\"y\\\nz".into()))],
                Value::Bool(true),
            ),
            (vec![("a", Value::Num(2.0))], Value::Null),
            (vec![], Value::Num(1.5)),
        ];
        gauge(&mut out, "g", "Help.", s);
        assert_eq!(
            out,
            "# HELP g Help.\n# TYPE g gauge\ng{a=\"x\\\"y\\\\\\nz\"} 1\ng 1.5\n"
        );
    }

    #[test]
    fn from_iso_reads_what_fromdateiso8601_reads() {
        assert_eq!(from_iso("2026-12-02T16:37:58Z"), Ok(1796229478));
        assert_eq!(from_iso("2026-1-2T6:37:58Z"), Ok(1767335878));
        assert!(from_iso("2026-12-02T16:37:58.5Z").is_err());
        assert!(from_iso("2026-12-02 16:37:58").is_err());
    }

    #[test]
    fn an_apply_item_owns_its_limit_hosts_or_all() {
        let it = |t: &str| Value::obj(vec![("task", Value::Str(t.into()))]);
        assert_eq!(
            limit_hosts(&it("x\nCommand: ap --limit a,b -v\nCommand: --limit c")),
            ["a", "b"]
        );
        assert_eq!(limit_hosts(&it("Command: ap --limit  --limit z")), ["z"]);
        assert_eq!(limit_hosts(&it("Command: ap")), ["all"]);
        assert_eq!(applies(&it("x\nRoles: r")), Ok(true));
        assert_eq!(applies(&it("x Roles: r")), Ok(false));
        assert!(applies(&Value::obj(vec![("task", Value::Num(1.0))])).is_err());
    }
}
