//! fleet-bench's Prometheus textfiles (lib/sample.sh publish_window): fleet_bench.prom (the
//! scorecard window, the KPIs and the work chain), fleet_projects.prom (hub's project cards) and
//! fleet_after_merge.prom (the hosts each after-merge apply item owns). Each prints what the
//! prom-textfile.sh `gauge` jq printed: HELP, TYPE, then one line per series, a null value
//! dropping its series and a boolean written 1 or 0.

use super::vals::items;
use crate::clock;
use crate::json::{self, Value};

/// One series: its labels in order and its value.
pub(crate) type Series = (Vec<(&'static str, Value)>, Value);

/// prom-textfile.sh `lbl`: a label value as the exposition format escapes it.
fn lbl(v: &Value) -> String {
    v.text()
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

/// prom-textfile.sh `gauge($name; $help; series)`.
pub(crate) fn gauge(out: &mut String, name: &str, help: &str, series: Vec<Series>) {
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

/// `vals::each` with the error naming what was iterated.
fn each_of<'a>(v: &'a Value, what: &str) -> Result<Vec<&'a Value>, String> {
    items(v).ok_or_else(|| format!("cannot iterate over {what} {}", v.to_json()))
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

/// vitals_json's rows: each BENCH_VITALS row with its KPI's values from `k` (kpi_json) over the
/// no-value defaults, so a KPI kpi_json does not carry still reads as a row with no value.
pub fn vital_rows(spec: &str, k: &Value) -> Result<Value, String> {
    let vit = vitals(spec);
    let rows = vit.items().iter().map(|r| {
        let mut row = Value::obj(vec![
            ("7d", Value::Null),
            ("28d", Value::Null),
            ("threshold", Value::Null),
            ("bound", Value::Null),
            ("status", Value::Str("-".into())),
            ("now", Value::Bool(false)),
        ]);
        let vals = match field(k, r.at("kpi").as_str().unwrap_or(""))? {
            Value::Null | Value::Bool(false) => Value::Obj(Vec::new()),
            v => v,
        };
        let Value::Obj(kv) = vals else {
            return Err(format!("the KPI {} is no object", r.at("kpi").text()));
        };
        for (key, v) in kv.into_iter().chain([
            ("question".to_string(), r.at("question").clone()),
            ("kpi".to_string(), r.at("kpi").clone()),
        ]) {
            row.put(&key, v);
        }
        Ok(row)
    });
    Ok(Value::Arr(rows.collect::<Result<_, _>>()?))
}

/// The front page (lib/kpi.sh vitals_table): the vital rows as the scorecard's first table.
pub fn vitals_table(rows: &Value) -> String {
    let mut out = String::from(
        "| Question | KPI | 7d | 28d | threshold | status |\n|---|---|---|---|---|---|\n",
    );
    for r in rows.items() {
        let now = if r.at("now").truthy() { " (now)" } else { "" };
        let bound = match r.at("bound") {
            b if b.truthy() => format!("{} {}", b.text(), r.at("threshold").text()),
            _ => "-".into(),
        };
        out += &format!(
            "| {} | {}{now} | {} | {} | {bound} | {} |\n",
            r.at("question").text(),
            r.at("kpi").text(),
            json::or_dash(r.at("7d")),
            json::or_dash(r.at("28d")),
            r.at("status").text()
        );
    }
    out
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
        let origins = each_of(&field(p, "origins")?, "origins")?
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
    match each_of(v, key) {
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
        Value::Str(t) => clock::from_utc_iso(t),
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

/// `.value[1] | tonumber`: a sample's value as jq reads it.
fn sample_value(r: &Value) -> Result<Value, String> {
    let v = match field(r, "value")? {
        Value::Arr(a) => a.get(1).cloned().unwrap_or(Value::Null),
        Value::Null => Value::Null,
        v => return Err(format!("cannot index {} with number", v.to_json())),
    };
    match &v {
        Value::Num(_) | Value::Lit(..) => Ok(v),
        Value::Str(s) => json::tonumber(s).ok_or_else(|| format!("cannot parse {s:?} as a number")),
        v => Err(format!("{} cannot be parsed as a number", v.to_json())),
    }
}

/// prom_rows' read of a query answer (plan P148), one tab-separated row per series: `<name> <host,
/// else pool, else -> <value>`, or with `waiting` `cc:pool_waiting_repo <pool>/<repo> <value>` for
/// each series that names both.
pub fn result_rows(ans: &Value, waiting: bool) -> Result<String, String> {
    let mut out = String::new();
    for r in each_of(&field(&field(ans, "data")?, "result")?, "result")? {
        let m = field(r, "metric")?;
        let (pool, repo) = (field(&m, "pool")?, field(&m, "repo")?);
        let cells = if waiting {
            if !(pool.truthy() && repo.truthy()) {
                continue;
            }
            [
                Value::Str("cc:pool_waiting_repo".into()),
                Value::Str(format!("{}/{}", pool.text(), repo.text())),
                sample_value(r)?,
            ]
        } else {
            let host = field(&m, "host")?;
            let at = [host, pool].into_iter().find(Value::truthy);
            [
                field(&m, "__name__")?,
                at.unwrap_or_else(|| Value::Str("-".into())),
                sample_value(r)?,
            ]
        };
        let row = cells
            .iter()
            .map(json::tsv_cell)
            .collect::<Result<Vec<_>, _>>()?;
        out += &(row.join("\t") + "\n");
    }
    Ok(out)
}

/// `reduce ... (.; .[a][b] = v)` over (a, b, v) rows: `{a: {b: v}}`, each key in its first place
/// and holding its last value.
pub(crate) fn nest(rows: impl IntoIterator<Item = (String, String, Value)>) -> Value {
    let mut t: Vec<(String, Vec<(String, Value)>)> = Vec::new();
    for (a, b, v) in rows {
        let i = match t.iter().position(|(k, _)| *k == a) {
            Some(i) => i,
            None => {
                t.push((a, Vec::new()));
                t.len() - 1
            }
        };
        let row = &mut t[i].1;
        match row.iter_mut().find(|(k, _)| *k == b) {
            Some(slot) => slot.1 = v,
            None => row.push((b, v)),
        }
    }
    Value::Obj(t.into_iter().map(|(k, r)| (k, Value::Obj(r))).collect())
}

/// `store prom-snapshot`'s document: prom_rows' `metric, label, value` lines as `{metric: {label: value}}`.
/// A line with fewer than three fields, or a value that reads as no number, fails it whole, as
/// the jq's error did.
pub fn snapshot(rows: &str) -> Result<Value, String> {
    let rows = rows.strip_suffix('\n').unwrap_or(rows);
    let mut out = Vec::new();
    for line in rows.split('\n') {
        let f: Vec<&str> = line.split('\t').collect();
        let [a, b, v, ..] = f[..] else {
            return Err(format!("prom row {line:?} has no value"));
        };
        let n = json::tonumber(v).ok_or_else(|| format!("{v:?} cannot be parsed as a number"))?;
        out.push((a.to_string(), b.to_string(), n));
    }
    Ok(nest(out))
}

/// A field as awk compares a strnum: its number when the whole field reads as one (blanks around
/// it allowed); none otherwise, a row this read leaves out.
fn awk_num(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok().filter(|n| n.is_finite())
}

/// prom_rows' read of BENCH_PROM_TSV (`<name> <label> <epoch> <value>`): each name and label's last
/// value sampled in the `old` seconds up to `t`, in the order each was first seen.
pub fn tsv_window(text: &str, t: f64, old: f64) -> String {
    let mut seen: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        let at = f.get(2).and_then(|s| awk_num(s));
        if !at.is_some_and(|e| e <= t && e > t - old) {
            continue;
        }
        let k = format!("{}\t{}", f[0], f.get(1).copied().unwrap_or(""));
        let v = f.get(3).copied().unwrap_or("").to_string();
        match seen.iter_mut().find(|(sk, _)| *sk == k) {
            Some(slot) => slot.1 = v,
            None => seen.push((k, v)),
        }
    }
    seen.into_iter()
        .map(|(k, v)| format!("{k}\t{v}\n"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_nests_rows_and_fails_on_a_short_one() {
        let s = snapshot("cc:a\tx\t1\ncc:b\ty\t0.50\ncc:a\tz\t2\ncc:a\tx\t3\n").unwrap();
        assert_eq!(s.to_json(), r#"{"cc:a":{"x":3,"z":2},"cc:b":{"y":0.50}}"#);
        assert!(snapshot("cc:a\tx\n").is_err());
        assert!(snapshot("cc:a\tx\tmany\n").is_err());
        assert!(snapshot("").is_err());
    }

    #[test]
    fn vitals_table_reads_as_the_jq_did() {
        let rows = json::parse(concat!(
            r#"[{"question":"you","kpi":"a","7d":1.5,"28d":null,"threshold":2,"bound":"max","status":"ok","now":false},"#,
            r#"{"question":"fleet","kpi":"b","7d":false,"28d":"12m","threshold":null,"bound":null,"status":"-","now":true},"#,
            r#"{"question":"q","kpi":"c","7d":0,"28d":3,"threshold":0.25,"bound":"min","status":"past","now":null}]"#
        ))
        .unwrap();
        let head =
            "| Question | KPI | 7d | 28d | threshold | status |\n|---|---|---|---|---|---|\n";
        assert_eq!(
            vitals_table(&rows),
            format!(
                "{head}| you | a | 1.5 | - | max 2 | ok |\n| fleet | b (now) | - | 12m | - | - |\n| q | c | 0 | 3 | min 0.25 | past |\n"
            )
        );
        assert_eq!(vitals_table(&Value::Arr(vec![])), head);
    }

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
    #[test]
    fn result_rows_follow_prom_rows_jq() {
        let ans = json::parse(r#"{"data":{"result":[{"metric":{"__name__":"up","host":"h1"},"value":[1,"1"]},{"metric":{"__name__":"cc:w","pool":"p"},"value":[1,"2.50"]},{"metric":{"__name__":"x"},"value":[1,"0"]},{"metric":{"pool":"p","repo":"o/r"},"value":[1,"3"]}]}}"#).unwrap();
        assert_eq!(
            result_rows(&ans, false).unwrap(),
            "up\th1\t1\ncc:w\tp\t2.50\nx\t-\t0\n\tp\t3\n"
        );
        assert_eq!(
            result_rows(&ans, true).unwrap(),
            "cc:pool_waiting_repo\tp/o/r\t3\n"
        );
        let bad = json::parse(r#"{"data":{"result":[{"metric":{},"value":[1,"x"]}]}}"#).unwrap();
        assert!(result_rows(&bad, false).is_err());
    }

    #[test]
    fn tsv_window_keeps_each_series_last_value_in_the_window() {
        let tsv = "a\th\t90\t1\na\th\t100\t2\nb\t-\t50\t9\nc\t-\t101\t7\nb\t-\t95\t3\n";
        assert_eq!(tsv_window(tsv, 100.0, 20.0), "a\th\t2\nb\t-\t3\n");
    }
}
