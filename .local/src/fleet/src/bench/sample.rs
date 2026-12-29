//! fleet-bench sample (lib/sample.sh): the readers over the session progress log the sampler and
//! every ETA reader share. `estimates` makes an estimate for each live session that has none,
//! `scores` scores each estimate whose session has since finished, `window` sums a window of
//! samples per session, and `live` joins the newest sample with each session's newest estimate.
//! The arithmetic of one ETA (`shown_eta`, `phase_s`, `basis_label`, `eta_cell`), the pace pick
//! and the calibration (`accuracy`) live here once; `eta` and `forecast` (forecast.rs) both read
//! them. Each prints what the jq it replaced printed, line for line.

use super::{board, flow};
use crate::clock;
use crate::json::{self, Value};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Every JSON value in `f`, none when it does not exist yet (an estimates or scores file the
/// sampler has not written).
pub fn rows(f: &Path) -> Result<Vec<Value>, String> {
    match std::fs::read(f) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("{}: {e}", f.display())),
        Ok(b) => board::values_in(&String::from_utf8_lossy(&b), &f.display().to_string()),
    }
}

/// jq's `median` over numbers: the middle one, or the mean of the middle two; none of none.
pub fn median(mut v: Vec<f64>) -> Option<f64> {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = v.len();
    match n {
        0 => None,
        _ if n % 2 == 1 => Some(v[(n - 1) / 2]),
        _ => Some((v[n / 2 - 1] + v[n / 2]) / 2.0),
    }
}

/// `sub(re; "")` for a regex `<lead>.*` or `.*<lead>`: jq's `.` stops at a newline, so the cut
/// stays inside one line.
fn line_cut(s: &str, at: usize, upto_line_end: bool) -> String {
    let line_start = s[..at].rfind('\n').map_or(0, |i| i + 1);
    let line_end = s[at..].find('\n').map_or(s.len(), |i| at + i);
    if upto_line_end {
        format!("{}{}", &s[..at], &s[line_end..])
    } else {
        format!("{}{}", &s[..line_start], &s[at + 1..])
    }
}

/// The JQ_LIB `kind`: a basis without its count, `sub("\\(.*"; "")` (`session-median(5)` is
/// `session-median`). A basis that is no string fails, as `sub` does.
pub fn kind(basis: &Value) -> Result<String, String> {
    let s = basis
        .as_str()
        .ok_or_else(|| format!("basis {} is no string", basis.to_json()))?;
    Ok(match s.find('(') {
        Some(i) => line_cut(s, i, true),
        None => s.to_string(),
    })
}

/// `last.plan_file // "" | sub(".*/"; "") | sub("\\.md$"; "")`: a plan's slug.
fn plan_slug(plan: &Value) -> String {
    let s = match plan {
        Value::Null | Value::Bool(false) => String::new(),
        v => v.text(),
    };
    // `.*/` takes the first line with a slash, from its start to its last slash
    let s = match s
        .split('\n')
        .scan(0, |at, l| {
            let start = *at;
            *at += l.len() + 1;
            Some((start, l))
        })
        .find_map(|(start, l)| l.rfind('/').map(|i| start + i))
    {
        Some(i) => line_cut(&s, i, false),
        None => s,
    };
    // `$` also matches before a final newline
    match (s.strip_suffix(".md"), s.strip_suffix(".md\n")) {
        (Some(r), _) => r.to_string(),
        (None, Some(r)) => format!("{r}\n"),
        _ => s,
    }
}

/// A value as `from_entries` takes it for a key: only a string; jq fails on anything else.
pub(crate) fn key(v: &Value) -> Result<&str, String> {
    v.as_str()
        .ok_or_else(|| format!("cannot use {} as an object key", v.to_json()))
}

/// `"\(a)/\(b)/..."`: values joined as jq's string interpolation shows them.
fn join_key(parts: &[&Value]) -> String {
    parts.iter().map(|v| v.text()).collect::<Vec<_>>().join("/")
}

/// The JQ_LIB `phase_minutes`: per-phase minutes for each phase whose start and end were both
/// sampled, over one plan's samples.
pub(crate) fn phase_minutes(rows: Vec<&Value>) -> Vec<f64> {
    let rows = json::sort_by(rows, |r| r.at("epoch").clone());
    let mut starts: Vec<(f64, f64, f64)> = Vec::new();
    for w in rows.windows(2) {
        let (prev, r) = (w[0].at("phases_done"), w[1].at("phases_done"));
        if *r != Value::Null && *prev != Value::Null && json::cmp(r, prev).is_gt() {
            starts.push((w[1].at("epoch").f(), prev.f(), r.f()));
        }
    }
    starts
        .windows(2)
        .map(|s| (s[1].0 - s[0].0) / 60.0 / (s[1].2 - s[1].1))
        .collect()
}

/// Every phase time measured under each key, in key order: `group_by(<key>) | map({key:
/// .[0].<id>, value: (group_by(<plan>) | map(phase_minutes) | add // [])}) | from_entries`. The
/// caller checks the keys are strings, as from_entries does.
pub(crate) fn paces(
    p: Vec<&Value>,
    by: impl Fn(&Value) -> Value,
    plan: impl Fn(&Value) -> Value + Copy,
) -> Vec<(String, Vec<f64>)> {
    json::group_by(p, |r| by(r))
        .into_iter()
        .map(|g| {
            let k = by(g[0]).text();
            let v = json::group_by(g, |r| plan(r))
                .into_iter()
                .flat_map(phase_minutes)
                .collect();
            (k, v)
        })
        .collect()
}

/// The calibration settings: `BENCH_CAL_MIN_N`, `BENCH_CAL_MIN`, `BENCH_CAL_MAX`.
pub struct Cal {
    pub min_n: f64,
    pub lo: f64,
    pub hi: f64,
}

/// The JQ_LIB `accuracy`: scores in, one object per basis kind in kind order: how far its raw
/// ETAs ran, and the calibration factor a new estimate of that kind gets (null below `min_n`
/// scores with a ratio). Scores are raw, so the factor is made from raw ratios only. A score
/// whose error_min is no number fails, as jq's fabs did.
pub fn accuracy(scores: &[Value], cal: &Cal) -> Result<Vec<Value>, String> {
    accuracy_rows(scores, cal, true)
}

/// The accuracy rows with their error medians null: all an estimate's factor reads, so a score
/// with no error_min does not stop the sampler or the forecast.
pub(crate) fn factors(scores: &[Value], cal: &Cal) -> Result<Vec<Value>, String> {
    accuracy_rows(scores, cal, false)
}

fn accuracy_rows(scores: &[Value], cal: &Cal, errors: bool) -> Result<Vec<Value>, String> {
    let mut keyed = Vec::with_capacity(scores.len());
    for s in scores {
        keyed.push((Value::Str(kind(s.at("basis"))?), s));
    }
    json::group_by(keyed, |(k, _)| k.clone())
        .into_iter()
        .map(|g| {
            let ratios: Vec<f64> = g
                .iter()
                .map(|(_, s)| s.at("ratio"))
                .filter(|r| r.truthy())
                .map(Value::f)
                .collect();
            let n = ratios.len();
            let mr = median(ratios).map(|m| (m * 100.0).round() / 100.0);
            let factor =
                (n as f64 >= cal.min_n).then(|| mr.map_or(cal.lo, |m| m.max(cal.lo)).min(cal.hi));
            let errs = g
                .iter()
                .filter(|_| errors)
                .map(|(_, s)| {
                    s.at("error_min").as_f64().ok_or_else(|| {
                        format!("error_min {} is no number", s.at("error_min").to_json())
                    })
                })
                .collect::<Result<Vec<f64>, String>>()?;
            let abs = errs.iter().map(|e| e.abs()).collect();
            let opt = |v: Option<f64>| v.map_or(Value::Null, Value::Num);
            Ok(Value::obj(vec![
                ("basis", g[0].0.clone()),
                ("n", Value::Num(g.len() as f64)),
                ("n_ratio", Value::Num(n as f64)),
                ("median_ratio", opt(mr)),
                ("median_error_min", opt(median(errs))),
                ("median_abs_error_min", opt(median(abs))),
                ("factor", opt(factor)),
            ]))
        })
        .collect()
}

/// `accuracy | INDEX(.basis)`: each kind's row by its kind.
pub(crate) fn accuracy_index(rows: &[Value]) -> HashMap<String, &Value> {
    rows.iter().map(|r| (r.at("basis").text(), r)).collect()
}

/// The ETA accuracy lines of `fleet-bench report`, one per basis kind.
pub fn accuracy_lines(rows: &[Value]) -> Vec<String> {
    rows.iter()
        .map(|r| {
            format!(
                "  {}: {} scored, median error {} min, median |error| {} min, median ratio {}",
                r.at("basis").text(),
                r.at("n").text(),
                r.at("median_error_min").text(),
                r.at("median_abs_error_min").text(),
                r.or("median_ratio", &Value::Str("-".into())).text()
            )
        })
        .collect()
}

/// The JQ_LIB `pace_pick`: the first candidate with `min_basis` or more measured phases, else the
/// default: (minutes a phase, basis).
pub(crate) fn pace_pick(
    min_basis: f64,
    def: f64,
    cands: &[(&str, &[f64])],
) -> Result<(f64, String), String> {
    match cands.iter().find(|(_, v)| v.len() as f64 >= min_basis) {
        None => Ok((def, "default".into())),
        Some((label, v)) => median(v.to_vec())
            .map(|m| (m, format!("{label}({})", v.len())))
            .ok_or_else(|| format!("{label}: no phase measured")),
    }
}

/// The pace settings: `BENCH_DEFAULT_PHASE_MIN` and `BENCH_BASIS_MIN_N`.
pub struct Pace {
    pub default_min: f64,
    pub basis_min: f64,
}

/// One estimate of the sample row `r` at `t`, `m` minutes a phase on `basis`, calibrated when that
/// basis kind has a factor; the keys in the order the jq wrote them.
fn estimate_row(
    r: &Value,
    t: i64,
    m: f64,
    basis: String,
    acc: &HashMap<String, &Value>,
) -> Result<Value, String> {
    let (done, total) = (r.at("phases_done"), r.at("phases_total"));
    let eta = t + ((total.f() - done.f()) * m * 60.0).floor() as i64;
    let mut x = Value::obj(vec![
        ("made_epoch", Value::Num(t as f64)),
        ("made_at", Value::Str(clock::local_iso(t))),
        ("session_id", r.at("session_id").clone()),
        ("target", r.at("target").clone()),
        ("project", r.at("project").clone()),
        ("phases_done", done.clone()),
        ("phases_total", total.clone()),
        ("per_phase_min", Value::Num(m.floor())),
        ("eta_epoch", Value::Num(eta as f64)),
        ("eta", Value::Str(clock::local_iso(eta))),
        ("basis", Value::Str(basis.clone())),
    ]);
    let a = acc.get(&kind(&Value::Str(basis))?);
    if let Some((f, a)) = a.and_then(|a| a.at("factor").as_f64().map(|f| (f, a))) {
        let cal_eta = t + ((eta - t) as f64 * f).floor() as i64;
        x.put("factor", Value::Num(f));
        x.put("factor_n", a.at("n_ratio").clone());
        x.put("cal_eta_epoch", Value::Num(cal_eta as f64));
        x.put("cal_eta", Value::Str(clock::local_iso(cal_eta)));
    }
    Ok(x)
}

/// The rows of the sample at `t` due an estimate: live, unfinished, with a phase count and no
/// estimate yet at that count.
fn due<'a>(t: i64, p: &'a [Value], e: &[Value]) -> Vec<&'a Value> {
    let have: HashSet<String> = e
        .iter()
        .map(|x| {
            join_key(&[
                x.at("session_id"),
                x.at("phases_done"),
                x.at("phases_total"),
            ])
        })
        .collect();
    let now = Value::Num(t as f64);
    p.iter()
        .filter(|r| *r.at("epoch") == now)
        .filter(|r| {
            let (done, total) = (r.at("phases_done"), r.at("phases_total"));
            !r.at("finished").truthy()
                && *done != Value::Null
                && *total != Value::Null
                && !have.contains(&join_key(&[r.at("session_id"), done, total]))
        })
        .collect()
}

/// new_estimates: an estimate for every live, unfinished session of the sample at `t` with a
/// phase count and no estimate yet at that count. The raw ETA is what gets scored; the factor
/// is the median raw ratio of that basis kind's past scores, kept in its own fields.
pub fn estimates(
    t: i64,
    pace: &Pace,
    cal: &Cal,
    p: &[Value],
    e: &[Value],
    s: &[Value],
) -> Result<Vec<Value>, String> {
    let rows = factors(s, cal)?;
    let acc = accuracy_index(&rows);
    for r in p {
        key(r.at("session_id"))?;
        key(r.at("project"))?;
    }
    let due = due(t, p, e);
    if due.is_empty() {
        return Ok(Vec::new());
    }
    // the paces only of the sessions and projects due an estimate: a group's rows are the same
    let (ids, projects): (HashSet<String>, HashSet<String>) = due
        .iter()
        .map(|r| (r.at("session_id").to_json(), r.at("project").to_json()))
        .unzip();
    let of = |set: &HashSet<String>, k: &str| -> Vec<&Value> {
        p.iter()
            .filter(|r| set.contains(&r.at(k).to_json()))
            .collect()
    };
    let bys: HashMap<String, Vec<f64>> = paces(
        of(&ids, "session_id"),
        |r| r.at("session_id").clone(),
        |r| r.at("plan_file").clone(),
    )
    .into_iter()
    .collect();
    let byp: HashMap<String, Vec<f64>> = paces(
        of(&projects, "project"),
        |r| r.at("project").clone(),
        |r| Value::Arr(vec![r.at("session_id").clone(), r.at("plan_file").clone()]),
    )
    .into_iter()
    .collect();
    let none = Vec::new();
    due.into_iter()
        .map(|r| {
            let sv = bys.get(&r.at("session_id").text()).unwrap_or(&none);
            let jv = byp.get(&r.at("project").text()).unwrap_or(&none);
            let (m, basis) = pace_pick(
                pace.basis_min,
                pace.default_min,
                &[("session-median", sv), ("project-median", jv)],
            )?;
            estimate_row(r, t, m, basis, &acc)
        })
        .collect()
}

/// The JQ_LIB `shown_eta`: the ETA an estimate publishes, calibrated when a factor was
/// applied; null for no estimate.
pub fn shown_eta(est: &Value) -> Value {
    match est {
        Value::Null => Value::Null,
        v => v.or("cal_eta_epoch", v.at("eta_epoch")).clone(),
    }
}

/// The JQ_LIB `phase_s` (`raw` false) and `phase_raw_s` (`raw` true): the seconds a phase takes
/// as the estimate shows it and as measured, both read off its own ETA, so eta and the forecast
/// never rebuild it from the floored per_phase_min. With no phases left it is the whole rest.
pub fn phase_s(est: &Value, raw: bool) -> f64 {
    let eta = match raw {
        true => est.at("eta_epoch").clone(),
        false => shown_eta(est),
    };
    let left = (est.at("phases_total").f() - est.at("phases_done").f()).max(1.0);
    (eta.f() - est.at("made_epoch").f()) / left
}

/// The JQ_LIB `basis_label`: an estimate's basis, with its factor and that factor's count when
/// it was calibrated; null for no estimate.
pub fn basis_label(est: &Value) -> Value {
    if *est == Value::Null {
        return Value::Null;
    }
    let mut s = est.at("basis").as_str().unwrap_or_default().to_string();
    if *est.at("factor") != Value::Null {
        s += &format!(
            " x{} (n={})",
            est.at("factor").text(),
            est.at("factor_n").text()
        );
    }
    Value::Str(s)
}

/// The JQ_LIB `eta_cell`, the ETA column of a live row: the time, or how late it is once that
/// time has passed.
pub fn eta_cell(r: &Value) -> String {
    match r.at("late_min") {
        Value::Null => flow::hm(&shown_eta(r.at("eta"))),
        late => format!("late {}", agent_core::fmt::tenth_hours(late.f() * 60.0)),
    }
}

/// A live row's ETA cell as `eta` and `report` show it: finished, else eta_cell.
fn eta_shown(r: &Value) -> String {
    match r.at("finished").truthy() {
        true => "finished".into(),
        false => eta_cell(r),
    }
}

/// `fleet-bench eta` (`bucket` false) and the live table of `report` (`bucket` true): one line a
/// live row, the columns padded as `awk printf "%-42s %-6s [%-8s] %-10s %s"` pads them (by
/// codepoint, gawk in a UTF-8 locale), each cell escaped as @tsv escapes it.
pub fn eta_line(r: &Value, bucket: bool) -> String {
    let dash = Value::Str("-".into());
    let phase = format!(
        "{}/{}",
        r.or("phases_done", &dash).text(),
        r.or("phases_total", &dash).text()
    );
    let basis = match basis_label(r.at("eta")) {
        Value::Null => "-".to_string(),
        b => b.text(),
    };
    let (target, phase, eta, basis) = (
        json::tsv_escape(&json::join_cell(r.at("target"))),
        json::tsv_escape(&phase),
        json::tsv_escape(&eta_shown(r)),
        json::tsv_escape(&basis),
    );
    match bucket {
        true => format!(
            "{target:<42} {phase:<6} {:<8} {eta:<10} {basis}",
            json::tsv_escape(&json::join_cell(r.at("bucket")))
        ),
        false => format!("{target:<42} {phase:<6} {eta:<10} {basis}"),
    }
}

/// `fleet-bench eta --json`: one object a live row.
pub fn eta_json(r: &Value) -> Value {
    let est = r.at("eta");
    let or_null = |k: &str| est.or(k, &Value::Null).clone();
    let phase_min = match est {
        Value::Null => Value::Null,
        e if json::cmp(e.at("phases_total"), e.at("phases_done")).is_gt() => {
            Value::Num((phase_s(e, false).round() / 60.0).floor())
        }
        e => e.at("per_phase_min").clone(),
    };
    let eta = match est.at("cal_eta") {
        v if v.truthy() => v.clone(),
        _ => or_null("eta"),
    };
    Value::obj(vec![
        ("target", r.at("target").clone()),
        ("session_id", r.at("session_id").clone()),
        ("phases_done", r.at("phases_done").clone()),
        ("phases_total", r.at("phases_total").clone()),
        ("finished", r.at("finished").clone()),
        ("eta", eta),
        ("eta_epoch", shown_eta(est)),
        ("raw_eta_epoch", or_null("eta_epoch")),
        ("factor", or_null("factor")),
        ("late_min", r.at("late_min").clone()),
        ("phase_since_epoch", r.at("phase_since_epoch").clone()),
        ("phase_active_base", r.at("phase_active_base").clone()),
        ("phase_min", phase_min),
        ("basis", basis_label(est)),
    ])
}

/// The ETA cell of each live session with an estimate or a finish, by target (kpi's etas):
/// `map(select(.eta != null or .finished) | {key: .target, value: ...}) | from_entries`.
pub fn eta_cells(rows: &[Value]) -> Result<Value, String> {
    let mut out = Value::Obj(Vec::new());
    for r in rows {
        if *r.at("eta") != Value::Null || r.at("finished").truthy() {
            out.put(key(r.at("target"))?, Value::Str(eta_shown(r)));
        }
    }
    Ok(out)
}

/// `(a - b) / c * 100 | floor) / 100`: a ratio to 2 places, rounded down.
fn ratio2(done: f64, made: &Value, eta: &Value) -> Value {
    if json::cmp(eta, made).is_gt() {
        Value::Num(((done - made.f()) / (eta.f() - made.f()) * 100.0).floor() / 100.0)
    } else {
        Value::Null
    }
}

/// Per session: its first sample's epoch and its first finished sample's (null when none).
fn finishes(p: &[Value]) -> Result<HashMap<String, (Value, Value)>, String> {
    let mut fin: HashMap<String, (Value, Value)> = HashMap::new();
    let less = |a: &Value, b: &Value| json::cmp(a, b).is_lt();
    for r in p {
        let ep = r.at("epoch");
        let (first, done) = fin
            .entry(key(r.at("session_id"))?.to_string())
            .or_insert_with(|| (ep.clone(), Value::Null));
        if less(ep, first) {
            *first = ep.clone();
        }
        if r.at("finished").truthy() && (*done == Value::Null || less(ep, done)) {
            *done = ep.clone();
        }
    }
    Ok(fin)
}

/// new_scores: a score for every estimate whose session has since finished. The finish is the
/// first sample that read finished; when that was the session's first sample at all, the real
/// finish was earlier and done_bound says "upper".
pub fn scores(p: &[Value], e: &[Value], s: &[Value]) -> Result<Vec<Value>, String> {
    if e.is_empty() {
        return Ok(Vec::new());
    }
    let fin = finishes(p)?;
    let have: HashSet<String> = s
        .iter()
        .map(|x| join_key(&[x.at("session_id"), x.at("made_epoch")]))
        .collect();
    let mut out = Vec::new();
    for x in e {
        let Some((first, done)) = fin.get(&x.at("session_id").text()) else {
            continue;
        };
        let made = x.at("made_epoch");
        if *done == Value::Null || !json::cmp(done, made).is_gt() {
            continue;
        }
        if have.contains(&join_key(&[x.at("session_id"), made])) {
            continue;
        }
        let (d, eta) = (done.f(), x.at("eta_epoch"));
        let mut sc = Value::obj(vec![
            ("session_id", x.at("session_id").clone()),
            ("target", x.at("target").clone()),
            ("project", x.at("project").clone()),
            ("basis", x.at("basis").clone()),
            ("made_epoch", made.clone()),
            ("eta_epoch", eta.clone()),
            ("done_epoch", done.clone()),
            (
                "done_bound",
                Value::Str(if done == first { "upper" } else { "sampled" }.into()),
            ),
            (
                "horizon_min",
                Value::Num(((eta.f() - made.f()) / 60.0).floor()),
            ),
            ("error_min", Value::Num(((d - eta.f()) / 60.0).floor())),
            ("ratio", ratio2(d, made, eta)),
        ]);
        let cal = x.at("cal_eta_epoch");
        if *cal != Value::Null {
            sc.put("factor", x.at("factor").clone());
            sc.put("cal_eta_epoch", cal.clone());
            sc.put("cal_error_min", Value::Num(((d - cal.f()) / 60.0).floor()));
            sc.put("cal_ratio", ratio2(d, made, cal));
        }
        out.push(sc);
    }
    Ok(out)
}

/// The minutes of each bucket a session's samples cover: each sample owns the gap to the next,
/// capped at `cap` seconds; a STALLED sample the human held open is HELD, one a failed source fed is BLIND (held first). Keys in jq's order.
fn bucket_minutes(r: &[&Value], cap: f64) -> Result<Vec<(String, Value)>, String> {
    let gaps: Vec<(Value, f64)> = r
        .windows(2)
        .map(|w| {
            let (bucket, yes) = (w[0].at("bucket"), Value::Bool(true));
            let b = if *bucket != Value::Str("STALLED".into()) {
                bucket.clone()
            } else if *w[0].at("held") == yes {
                Value::Str("HELD".into())
            } else if *w[0].at("blind") == yes {
                Value::Str("BLIND".into())
            } else {
                bucket.clone()
            };
            (
                b,
                (w[1].at("epoch").f() - w[0].at("epoch").f()).min(cap) / 60.0,
            )
        })
        .collect();
    let mut out: Vec<(String, Value)> = Vec::new();
    for g in json::group_by(gaps, |(b, _)| b.clone()) {
        let key = key(&g[0].0)?.to_string();
        let m = Value::Num(g.iter().map(|(_, m)| m).sum::<f64>().floor());
        match out.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = m,
            None => out.push((key, m)),
        }
    }
    Ok(out)
}

/// How a sample stands in an unbroken run of `bucket` now (`unbroken_now`): `Some(true)` a plain one,
/// nobody else's: not held open by the human, not fed by a failed source, and for a stall not paged to the
/// human after a failed takeover (a page hands a stall to the human; a wait is the human's already, so a paged
/// wait still counts); `Some(false)` a blind one, whose bucket rests on a failed read, so it neither ends the
/// run nor adds to it; `None` anything else, which ends it.
fn now_kind(r: &Value, bucket: &str) -> Option<bool> {
    let on = |k: &str| *r.at(k) == Value::Bool(true);
    let paged = bucket == "STALLED" && on("paged");
    if *r.at("bucket") != Value::Str(bucket.into()) || on("held") || paged {
        None
    } else {
        Some(!on("blind"))
    }
}

/// The stall run the fleet-bottleneck watch reads (stalled_now_min, ar-8560): its bucket, and the field each
/// sample carries the run's seconds in across windows (`carry`).
const STALL_RUN: (&str, &str) = ("STALLED", "stalled_run_s");
/// The wait run the fleet-waiting watch reads (waiting_now_min, ar-9452), as `STALL_RUN`.
const WAIT_RUN: (&str, &str) = ("NEEDS", "waiting_run_s");

/// The minutes a session has sat in one unbroken plain run of `bucket` up to its newest sample, each plain
/// sample owning the gap to the next (capped at `cap`), and 0 when the newest seen sample is not one, so a
/// run that ended leaves nothing behind (ar-8560). A run that reaches back to the first sample in `r` began
/// before the window: that sample's `carried` field holds the seconds it had sat by then, so a run longer
/// than the window reads its whole length, not about the window (ar-9480). Trailing blind samples are
/// skipped, not read as clear: a one-tick source failure must not flap a watch.
fn unbroken_now(r: &[&Value], cap: f64, (bucket, carried): (&str, &str)) -> f64 {
    let kind = |x: &Value| now_kind(x, bucket);
    let seen = r.iter().rposition(|x| kind(x) != Some(false));
    if seen.and_then(|i| kind(r[i])) != Some(true) {
        return 0.0;
    }
    let from = (r.iter().rposition(|x| kind(x).is_none())).map_or(0, |i| i + 1);
    let before = if from == 0 { r[0].at(carried).f() } else { 0.0 };
    let inside: f64 = (r[from..].windows(2))
        .filter(|w| kind(w[0]) == Some(true))
        .map(|w| (w[1].at("epoch").f() - w[0].at("epoch").f()).min(cap))
        .sum();
    ((before + inside) / 60.0).floor()
}

/// run-carry: each new sample row with, for each now-check run it is in (`STALL_RUN`, `WAIT_RUN`), the
/// seconds that run had sat before it, which `unbroken_now` reads at a window's first sample. The carry is
/// the session's newest row in `prev` since `since`: its own carry, plus its gap to this row (capped at `cap`,
/// as window_stats counts a sampler outage) when it was a plain sample of the run; 0, and no field, when that
/// row was in no such run or the session has none since `since`, so its run starts here (ar-9480).
pub fn carry(since: f64, cap: f64, prev: &[Value], rows: &[Value]) -> Vec<Value> {
    let mut last: HashMap<String, &Value> = HashMap::new();
    for p in prev.iter().filter(|p| p.at("epoch").f() >= since) {
        let k = p.at("session_id").text();
        if last
            .get(&k)
            .is_none_or(|q| json::cmp(q.at("epoch"), p.at("epoch")).is_le())
        {
            last.insert(k, p);
        }
    }
    (rows.iter())
        .map(|r| {
            let mut out = r.clone();
            let Some(p) = last.get(&r.at("session_id").text()) else {
                return out;
            };
            for (bucket, field) in [STALL_RUN, WAIT_RUN] {
                if now_kind(r, bucket).is_none() {
                    continue;
                }
                let gap = (r.at("epoch").f() - p.at("epoch").f()).clamp(0.0, cap);
                let s = match now_kind(p, bucket) {
                    None => 0.0,
                    Some(plain) => p.at(field).f() + if plain { gap } else { 0.0 },
                };
                if s > 0.0 {
                    out.put(field, Value::Num(s));
                }
            }
            out
        })
        .collect()
}

/// Flags turning on across a session's samples (`nudged`, `escalated`).
fn turned_on(r: &[&Value], flag: &str) -> usize {
    let on = |v: &Value| *v.at(flag) == Value::Bool(true);
    r.windows(2).filter(|w| on(w[1]) && !on(w[0])).count()
}

/// window_stats: one object per session seen since `since`: phases ticked, minutes per bucket,
/// nudges and escalations (a flag turning on), peak context, first and last sample.
pub fn window(since: f64, cap: f64, p: &[Value]) -> Result<Vec<Value>, String> {
    let since = Value::Num(since);
    let inside: Vec<&Value> = p
        .iter()
        .filter(|r| !json::cmp(r.at("epoch"), &since).is_lt())
        .collect();
    json::group_by(inside, |r| r.at("session_id").clone())
        .into_iter()
        .map(|g| session_window(json::sort_by(g, |r| r.at("epoch").clone()), cap))
        .collect()
}

/// Phases ticked over a session's samples: per plan, its last phases_done less its least.
fn ticked(r: &[&Value]) -> f64 {
    let zero = Value::Num(0.0);
    json::group_by(r.to_vec(), |x| x.at("plan_file").clone())
        .iter()
        .map(|g| {
            let low = g
                .iter()
                .map(|x| x.or("phases_done", &zero))
                .min_by(|a, b| json::cmp(a, b));
            g[g.len() - 1].or("phases_done", &zero).f() - low.map_or(0.0, Value::f)
        })
        .sum()
}

/// One session's window object over its samples `r`, oldest first.
fn session_window(r: Vec<&Value>, cap: f64) -> Result<Value, String> {
    let (zero, dash) = (Value::Num(0.0), Value::Str("-".into()));
    let last = r[r.len() - 1];
    let minutes = bucket_minutes(&r, cap)?;
    let m = |k: &str| {
        minutes
            .iter()
            .find(|(b, _)| b == k)
            .map_or(zero.clone(), |(_, v)| v.clone())
    };
    let peak = r
        .iter()
        .map(|x| x.or("context_tokens", &zero))
        .max_by(|a, b| json::cmp(a, b))
        .cloned()
        .unwrap_or(Value::Null);
    let phase = format!(
        "{}/{}",
        last.or("phases_done", &dash).text(),
        last.or("phases_total", &dash).text()
    );
    Ok(Value::obj(vec![
        ("session_id", r[0].at("session_id").clone()),
        ("target", last.at("target").clone()),
        ("project", last.at("project").clone()),
        ("plan", Value::Str(plan_slug(last.at("plan_file")))),
        ("phase", Value::Str(phase)),
        ("ticked", Value::Num(ticked(&r))),
        ("working_min", m("WORKING")),
        ("waiting_min", m("NEEDS")),
        ("stalled_min", m("STALLED")),
        (
            "stalled_now_min",
            Value::Num(unbroken_now(&r, cap, STALL_RUN)),
        ),
        (
            "waiting_now_min",
            Value::Num(unbroken_now(&r, cap, WAIT_RUN)),
        ),
        ("minutes", Value::Obj(minutes)),
        ("nudges", Value::Num(turned_on(&r, "nudged") as f64)),
        ("escalations", Value::Num(turned_on(&r, "escalated") as f64)),
        ("peak_context", peak),
        ("first_epoch", r[0].at("epoch").clone()),
        ("last_epoch", last.at("epoch").clone()),
    ]))
}

/// When a session's open phase started (the first sample at its current phases_done, as near as
/// the cadence says) and its active_min then, which fleet-sessions' overdue rule subtracts so a
/// phase ages by work, not wall clock: `(phase_since_epoch, phase_active_base)`.
fn phase_start(r: &Value, hist: &[&Value]) -> (Value, Value) {
    let pd = r.at("phases_done");
    let moved = hist
        .iter()
        .filter(|h| h.at("phases_done") != pd)
        .map(|h| h.at("epoch"))
        .max_by(|a, b| json::cmp(a, b))
        .filter(|m| **m != Value::Null);
    let phase: Vec<&Value> = hist
        .iter()
        .copied()
        .filter(|h| moved.is_none_or(|m| json::cmp(h.at("epoch"), m).is_gt()))
        .collect();
    let since = phase
        .iter()
        .map(|h| h.at("epoch"))
        .min_by(|a, b| json::cmp(a, b))
        .cloned()
        .unwrap_or(Value::Null);
    let with: Vec<&Value> = phase
        .into_iter()
        .filter(|h| *h.at("active_min") != Value::Null)
        .collect();
    let base = with
        .iter()
        .min_by(|a, b| json::cmp(a.at("epoch"), b.at("epoch")))
        .map_or(Value::Null, |h| h.or("active_min", &Value::Null).clone());
    (since, base)
}

/// Each session's newest estimate, the later one on a tie as jq's max_by takes it.
fn newest_estimates(e: &[Value]) -> Result<HashMap<String, &Value>, String> {
    let mut eta: HashMap<String, &Value> = HashMap::new();
    for x in e {
        let held = eta.entry(key(x.at("session_id"))?.to_string()).or_insert(x);
        if !json::cmp(x.at("made_epoch"), held.at("made_epoch")).is_lt() {
            *held = x;
        }
    }
    Ok(eta)
}

/// latest_live (`phases`) and live_now: the newest sample's rows, each with its session's newest
/// estimate as `eta` (none once finished) and `late_min` when the ETA it shows is already behind
/// that sample; with `phases`, also when its open phase started (phase_start). Estimates are not
/// redone: one is scored as it was made.
pub fn live(p: &[Value], e: &[Value], phases: bool) -> Result<Vec<Value>, String> {
    let Some(last) = p
        .iter()
        .map(|r| r.at("epoch"))
        .max_by(|a, b| json::cmp(a, b))
        .cloned()
    else {
        return Ok(Vec::new());
    };
    let eta = newest_estimates(e)?;
    let now: Vec<&Value> = p.iter().filter(|r| *r.at("epoch") == last).collect();
    let mut hist: HashMap<String, Vec<&Value>> = HashMap::new();
    if phases {
        for r in &now {
            hist.insert(key(r.at("session_id"))?.to_string(), Vec::new());
        }
        for r in p {
            if let Some(h) = hist.get_mut(&r.at("session_id").text()) {
                h.push(r);
            }
        }
    }
    Ok(now
        .into_iter()
        .map(|r| {
            let mut x = r.clone();
            if phases {
                let h = hist
                    .get(&r.at("session_id").text())
                    .map_or(&[][..], Vec::as_slice);
                let (since, base) = phase_start(r, h);
                x.put("phase_since_epoch", since);
                x.put("phase_active_base", base);
            }
            let est = match r.at("finished").truthy() {
                true => Value::Null,
                false => eta
                    .get(&r.at("session_id").text())
                    .map_or(Value::Null, |v| (*v).clone()),
            };
            let shown = shown_eta(&est);
            x.put("eta", est);
            let late = match shown {
                Value::Null => Value::Null,
                s if json::cmp(&s, &last).is_lt() => {
                    Value::Num(((last.f() - s.f()) / 60.0).floor())
                }
                _ => Value::Null,
            };
            x.put("late_min", late);
            x
        })
        .collect())
}

/// The session fields a state row names it by, as a progress line and the forecast copy them.
pub(super) const SESSION_KEYS: [&str; 6] = [
    "session_id",
    "target",
    "project",
    "bucket",
    "phases_done",
    "phases_total",
];

/// The fields a live session row keeps in its progress line after epoch, at and SESSION_KEYS.
const PROGRESS_KEYS: [&str; 10] = [
    "next_phase",
    "finished",
    "idle_min",
    "active_min",
    "context_tokens",
    "nudged",
    "escalated",
    "pr",
    "plan_file",
    "held",
];

/// lib/sample.sh sample_rows: the fleet-sessions rows at epoch `t` as progress lines. NIGHTLY,
/// CHECKOUT and SHARED rows and rows with no session are dropped; a row the human keeps
/// (shepherd `kept`) or parked on a hold in `holds` (session id -> resource) is held, and a row a
/// failed source fed or one paged after a failed takeover says so.
pub fn session_rows(t: i64, holds: &Value, doc: &[Value]) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    for r in doc {
        let sid = r.at("session_id");
        let live = matches!(r, Value::Obj(_))
            && sid.truthy()
            && !matches!(sid, Value::Str(x) if x.is_empty())
            && !matches!(
                r.at("bucket").as_str(),
                Some("NIGHTLY" | "CHECKOUT" | "SHARED")
            );
        if !live {
            continue;
        }
        let Some(id) = sid.as_str() else {
            return Err(format!("a session id {} is no string", sid.to_json()));
        };
        let hold = holds.at(id);
        let mut row = Value::obj(vec![
            ("epoch", Value::Num(t as f64)),
            ("at", Value::Str(clock::local_iso(t))),
        ]);
        for &k in SESSION_KEYS.iter().chain(&PROGRESS_KEYS) {
            let v = match k {
                "finished" => r.or(k, &Value::Bool(false)).clone(),
                "held" => Value::Bool(crate::shepherd::kept(r) || !matches!(hold, Value::Null)),
                _ => r.at(k).clone(),
            };
            row.put(k, v);
        }
        if hold.truthy() {
            row.put("hold", hold.clone());
        }
        for (k, out_k) in [("blind", "blind"), ("takeover_paged", "paged")] {
            if matches!(r.at(k), Value::Bool(true)) {
                row.put(out_k, Value::Bool(true));
            }
        }
        out.push(row);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vals(s: &str) -> Vec<Value> {
        json::stream(s).map(|r| r.unwrap().0).collect()
    }

    #[test]
    fn session_rows_sample_as_the_jq_did() {
        let doc = vals(concat!(
            r#"{"session_id":"s1","target":"t:1","project":"p","bucket":"WORKING","idle_min":3,"labels":["stay"]}"#,
            r#"{"session_id":"","bucket":"WORKING"}{"session_id":"s2","bucket":"NIGHTLY"}{"bucket":"STALLED"}"#,
            r##"{"session_id":"s3","bucket":"STALLED","finished":true,"blind":true,"takeover_paged":true,"pr":"#5"}"##,
            r#"{"session_id":"s4","bucket":"DONE","in_manual_mode":true,"blind":"yes"}[1,2]"#,
            r#"{"session_id":"s5","bucket":"WAITING"}"#
        ));
        let holds = json::parse(r#"{"s3":"forgejo","s4":false}"#).unwrap();
        let t = 1797720803;
        let lead = format!(
            r#"{{"epoch":{t},"at":"{}","session_id":"#,
            clock::local_iso(t)
        );
        let nulls = r#""phases_done":null,"phases_total":null,"next_phase":null"#;
        let quiet = r#""active_min":null,"context_tokens":null,"nudged":null,"escalated":null"#;
        let got: Vec<String> = session_rows(t, &holds, &doc)
            .unwrap()
            .iter()
            .map(Value::to_json)
            .collect();
        assert_eq!(
            got,
            [
                format!(
                    r#"{lead}"s1","target":"t:1","project":"p","bucket":"WORKING",{nulls},"finished":false,"idle_min":3,{quiet},"pr":null,"plan_file":null,"held":true}}"#
                ),
                format!(
                    r##"{lead}"s3","target":null,"project":null,"bucket":"STALLED",{nulls},"finished":true,"idle_min":null,{quiet},"pr":"#5","plan_file":null,"held":true,"hold":"forgejo","blind":true,"paged":true}}"##
                ),
                format!(
                    r#"{lead}"s4","target":null,"project":null,"bucket":"DONE",{nulls},"finished":false,"idle_min":null,{quiet},"pr":null,"plan_file":null,"held":true}}"#
                ),
                format!(
                    r#"{lead}"s5","target":null,"project":null,"bucket":"WAITING",{nulls},"finished":false,"idle_min":null,{quiet},"pr":null,"plan_file":null,"held":false}}"#
                ),
            ]
        );
        let bad = vals(r#"{"session_id":7,"bucket":"WORKING"}"#);
        assert!(session_rows(t, &holds, &bad).is_err());
    }

    #[test]
    fn kind_and_slug_cut_inside_one_line_as_jq_does() {
        assert_eq!(
            kind(&Value::Str("session-median(5)".into())).unwrap(),
            "session-median"
        );
        assert_eq!(kind(&Value::Str("a(1\nb(2)".into())).unwrap(), "a\nb(2)");
        assert!(kind(&Value::Null).is_err(), "sub on null fails");
        assert_eq!(plan_slug(&Value::Str("/p/q/x-p49.md".into())), "x-p49");
        assert_eq!(plan_slug(&Value::Null), "");
        assert_eq!(plan_slug(&Value::Str("ab\nc/d.md".into())), "ab\nd");
        assert_eq!(plan_slug(&Value::Str("/p/x.md\n".into())), "x\n");
    }

    #[test]
    fn median_and_pace_pick_follow_jq_lib() {
        assert_eq!(median(vec![3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(vec![4.0, 1.0]), Some(2.5));
        assert_eq!(median(vec![]), None);
        let (s, j) = (vec![10.0], vec![20.0, 40.0]);
        let c = [("session-median", &s[..]), ("project-median", &j[..])];
        assert_eq!(
            pace_pick(2.0, 60.0, &c).unwrap(),
            (30.0, "project-median(2)".into())
        );
        assert_eq!(pace_pick(3.0, 60.0, &c).unwrap(), (60.0, "default".into()));
    }

    #[test]
    fn eta_and_forecast_read_one_pace_off_the_estimate() {
        let e = json::parse(
            r#"{"made_epoch":1000,"eta_epoch":4600,"cal_eta_epoch":8200,"phases_done":1,"phases_total":3,"basis":"session-median(4)","factor":2,"factor_n":5}"#,
        )
        .unwrap();
        assert_eq!(phase_s(&e, false), 3600.0, "shown: the calibrated ETA");
        assert_eq!(phase_s(&e, true), 1800.0, "raw: the measured ETA");
        assert_eq!(
            basis_label(&e),
            Value::Str("session-median(4) x2 (n=5)".into())
        );
        assert_eq!(basis_label(&Value::Null), Value::Null);
        let done = json::parse(r#"{"made_epoch":1000,"eta_epoch":1600,"phases_done":3,"phases_total":3,"basis":"default"}"#).unwrap();
        assert_eq!(
            phase_s(&done, false),
            600.0,
            "no phases left: the whole rest"
        );
        assert_eq!(basis_label(&done), Value::Str("default".into()));
    }

    #[test]
    fn accuracy_groups_by_kind_and_clamps_the_factor() {
        let s = vals(
            r#"{"basis":"session-median(3)","ratio":4,"error_min":-30}
{"basis":"session-median(5)","ratio":5,"error_min":10}
{"basis":"default","ratio":null,"error_min":2}"#,
        );
        let cal = Cal {
            min_n: 2.0,
            lo: 0.5,
            hi: 3.0,
        };
        let a = accuracy(&s, &cal).unwrap();
        let txt: Vec<String> = a.iter().map(Value::to_json).collect();
        assert_eq!(
            txt,
            [
                r#"{"basis":"default","n":1,"n_ratio":0,"median_ratio":null,"median_error_min":2,"median_abs_error_min":2,"factor":null}"#,
                r#"{"basis":"session-median","n":2,"n_ratio":2,"median_ratio":4.5,"median_error_min":-10,"median_abs_error_min":20,"factor":3}"#,
            ]
        );
        assert_eq!(
            accuracy_lines(&a)[0],
            "  default: 1 scored, median error 2 min, median |error| 2 min, median ratio -"
        );
        let bad = vals(r#"{"basis":"default","error_min":null}"#);
        assert!(accuracy(&bad, &cal).is_err(), "jq's fabs fails on null");
    }

    #[test]
    fn the_eta_outputs_share_one_cell() {
        let r = json::parse(
            r#"{"target":"lab/s1:2","session_id":"s1","bucket":"WORKING","phases_done":1,"phases_total":3,"finished":false,"late_min":90,"eta":{"made_epoch":1000,"eta_epoch":4600,"phases_done":1,"phases_total":3,"basis":"default","per_phase_min":30}}"#,
        )
        .unwrap();
        assert_eq!(eta_cell(&r), "late 1.5h");
        assert_eq!(
            eta_line(&r, true),
            format!("{:<42} 1/3    WORKING  late 1.5h  default", "lab/s1:2")
        );
        let j = eta_json(&r);
        assert_eq!(j.at("phase_min"), &Value::Num(30.0));
        assert_eq!(j.at("eta_epoch"), &Value::Num(4600.0));
        assert_eq!(
            eta_cells(&[r]).unwrap().to_json(),
            r#"{"lab/s1:2":"late 1.5h"}"#
        );
        let odd = json::parse(r#"{"target":3,"finished":true}"#).unwrap();
        assert!(
            eta_cells(&[odd]).is_err(),
            "jq's from_entries fails on a number key"
        );
    }

    #[test]
    fn an_estimate_is_made_once_per_phase_count_and_calibrated_from_its_kind() {
        let p = vals(
            r#"{"epoch":0,"session_id":"s","project":"x","plan_file":"a","phases_done":0,"phases_total":4}
{"epoch":600,"session_id":"s","project":"x","plan_file":"a","phases_done":1,"phases_total":4}
{"epoch":1800,"session_id":"s","project":"x","plan_file":"a","phases_done":2,"phases_total":4,"target":"t"}"#,
        );
        let s = vals(r#"{"basis":"session-median(3)","ratio":1.5,"error_min":4}"#);
        let pace = Pace {
            default_min: 60.0,
            basis_min: 1.0,
        };
        let cal = Cal {
            min_n: 1.0,
            lo: 0.5,
            hi: 3.0,
        };
        let e = estimates(1800, &pace, &cal, &p, &[], &s).unwrap();
        assert_eq!(e.len(), 1);
        let x = &e[0];
        assert_eq!(x.at("basis").text(), "session-median(1)");
        assert_eq!(x.at("per_phase_min").f(), 20.0);
        assert_eq!(x.at("eta_epoch").f(), 1800.0 + 2.0 * 20.0 * 60.0);
        assert_eq!(x.at("factor").f(), 1.5);
        assert_eq!(x.at("cal_eta_epoch").f(), 1800.0 + 3600.0);
        let keys: Vec<&str> = match x {
            Value::Obj(o) => o.iter().map(|(k, _)| k.as_str()).collect(),
            _ => vec![],
        };
        assert_eq!(keys[..3], ["made_epoch", "made_at", "session_id"]);
        assert_eq!(keys.last(), Some(&"cal_eta"));
        assert!(
            estimates(1800, &pace, &cal, &p, &e, &s).unwrap().is_empty(),
            "one per phase count"
        );
    }

    #[test]
    fn a_finish_on_the_first_sample_scores_as_an_upper_bound() {
        let p = vals(r#"{"epoch":100,"session_id":"s","finished":true}"#);
        let e = vals(r#"{"session_id":"s","made_epoch":40,"eta_epoch":70,"basis":"default"}"#);
        let sc = scores(&p, &e, &[]).unwrap();
        assert_eq!(sc.len(), 1);
        assert_eq!(sc[0].at("done_bound").text(), "upper");
        assert_eq!(sc[0].at("ratio").f(), 2.0);
        assert!(scores(&p, &e, &sc).unwrap().is_empty(), "scored once");
        let odd = vals(r#"{"epoch":1,"session_id":7}"#);
        assert!(
            scores(&odd, &e, &[]).is_err(),
            "from_entries takes only string keys"
        );
        assert_eq!(
            scores(&odd, &[], &[]),
            Ok(Vec::new()),
            "no estimates, nothing keyed"
        );
    }

    #[test]
    fn a_finish_after_the_first_sample_scores_error_and_ratio_against_the_sampled_finish() {
        let e = vals(r#"{"session_id":"s","made_epoch":0,"eta_epoch":7200,"basis":"default"}"#);
        let late = vals(
            r#"{"epoch":0,"session_id":"s","finished":false}
{"epoch":10800,"session_id":"s","finished":true}
{"epoch":11400,"session_id":"s","finished":true}"#,
        );
        let sc = scores(&late, &e, &[]).unwrap();
        assert_eq!(sc.len(), 1, "scored once, off the first finished sample");
        assert_eq!(sc[0].at("done_bound").text(), "sampled");
        assert_eq!(sc[0].at("horizon_min").f(), 120.0);
        assert_eq!(sc[0].at("error_min").f(), 60.0);
        assert_eq!(sc[0].at("ratio").f(), 1.5);
        let right = vals(
            r#"{"epoch":0,"session_id":"s","finished":false}
{"epoch":7200,"session_id":"s","finished":true}"#,
        );
        let sc = scores(&right, &e, &[]).unwrap();
        assert_eq!(sc[0].at("error_min").f(), 0.0, "an ETA that was right");
        assert_eq!(sc[0].at("ratio").f(), 1.0);
    }

    #[test]
    fn the_window_caps_gaps_and_counts_a_held_stall_as_held() {
        let p = vals(
            r#"{"epoch":0,"session_id":"s","bucket":"STALLED","held":true,"nudged":true}
{"epoch":600,"session_id":"s","bucket":"WORKING","nudged":false}
{"epoch":99999,"session_id":"s","bucket":"WORKING","nudged":true,"phases_done":1}"#,
        );
        let w = window(0.0, 1200.0, &p).unwrap();
        assert_eq!(w[0].at("stalled_min").f(), 0.0);
        assert_eq!(w[0].at("minutes").to_json(), r#"{"HELD":10,"WORKING":20}"#);
        assert_eq!(w[0].at("nudges").f(), 1.0);
        assert_eq!(w[0].at("ticked").f(), 1.0);
        assert_eq!(w[0].at("phase").text(), "1/-");
        let blind = vals(
            r#"{"epoch":0,"session_id":"s","bucket":"STALLED","blind":true}
{"epoch":60,"session_id":"s","bucket":"STALLED","held":true,"blind":true}
{"epoch":120,"session_id":"s","bucket":"WORKING","blind":true}
{"epoch":180,"session_id":"s","bucket":"STALLED"}
{"epoch":240,"session_id":"s","bucket":"WORKING"}"#,
        );
        let w = window(0.0, 1200.0, &blind).unwrap();
        assert_eq!(
            w[0].at("minutes").to_json(),
            r#"{"BLIND":1,"HELD":1,"STALLED":1,"WORKING":1}"#,
            "held wins over blind, blind marks only a stall"
        );
        assert_eq!(w[0].at("stalled_min").f(), 1.0);
        assert_eq!(w[0].at("stalled_now_min").f(), 0.0, "the stall ended");
        let odd = vals("{\"epoch\":0,\"session_id\":\"s\"}\n{\"epoch\":9,\"session_id\":\"s\"}");
        assert!(
            window(0.0, 1200.0, &odd).is_err(),
            "a null bucket is no key"
        );
    }

    #[test]
    fn stalled_now_is_the_unbroken_plain_stall_up_to_the_newest_sample() {
        let now = |rows: &str| {
            let w = window(0.0, 1200.0, &vals(rows)).unwrap();
            w[0].at("stalled_now_min").f()
        };
        // an earlier stall a WORKING sample ended is not this one; a blind sample neither ends nor adds,
        // and a gap past the cap counts the cap
        assert_eq!(
            now(r#"{"epoch":0,"session_id":"s","bucket":"STALLED"}
{"epoch":600,"session_id":"s","bucket":"WORKING"}
{"epoch":1200,"session_id":"s","bucket":"STALLED"}
{"epoch":1800,"session_id":"s","bucket":"STALLED","blind":true}
{"epoch":2400,"session_id":"s","bucket":"STALLED"}
{"epoch":9000,"session_id":"s","bucket":"STALLED"}"#),
            30.0
        );
        // a fixed stall clears: the newest sample is not a stall
        assert_eq!(
            now(r#"{"epoch":0,"session_id":"s","bucket":"STALLED"}
{"epoch":600,"session_id":"s","bucket":"WORKING"}"#),
            0.0
        );
        // held or paged now is nobody's plain stall, a blind newest sample keeps the stall it cannot see,
        // and a page in the middle starts it again
        for (k, want) in [("held", 0.0), ("paged", 0.0), ("blind", 10.0)] {
            let rows = format!(
                "{{\"epoch\":0,\"session_id\":\"s\",\"bucket\":\"STALLED\"}}\n{{\"epoch\":600,\"session_id\":\"s\",\"bucket\":\"STALLED\",\"{k}\":true}}"
            );
            assert_eq!(now(&rows), want, "{k}");
        }
        assert_eq!(
            now(r#"{"epoch":0,"session_id":"s","bucket":"STALLED"}
{"epoch":600,"session_id":"s","bucket":"STALLED","paged":true}
{"epoch":1200,"session_id":"s","bucket":"STALLED"}
{"epoch":1800,"session_id":"s","bucket":"STALLED"}"#),
            10.0
        );
    }

    /// Sessions w (NEEDS) and s (STALLED) sampled once an hour for 30h, WORKING at 0h, each row stamped
    /// by run-carry from the log before it, as the sampler appends them.
    fn hourly_log() -> Vec<Value> {
        let mut log: Vec<Value> = Vec::new();
        for h in 0..=30 {
            let (w, s) = if h == 0 {
                ("WORKING", "WORKING")
            } else {
                ("NEEDS", "STALLED")
            };
            let row = vals(&format!(
                r#"{{"epoch":{e},"session_id":"w","bucket":"{w}"}}
{{"epoch":{e},"session_id":"s","bucket":"{s}"}}"#,
                e = h * 3600
            ));
            let new = carry(0.0, 3600.0, &log, &row);
            log.extend(new);
        }
        log
    }

    /// The carry `field` run-carry stamps on `row` after the one `prev` row, read since `since`.
    fn carried(since: f64, prev: &str, row: &str, field: &str) -> Option<f64> {
        carry(since, 3600.0, &vals(prev), &vals(row))[0]
            .get(field)
            .map(Value::f)
    }

    #[test]
    fn a_run_longer_than_the_window_reads_its_whole_length_from_the_carry() {
        let log = hourly_log();
        assert_eq!(log[0].get("waiting_run_s"), None, "a row in no run");
        assert_eq!(log[2].get("waiting_run_s"), None, "a run's first sample");
        assert_eq!(
            log[4].at("waiting_run_s").f(),
            3600.0,
            "the run began at 1h"
        );
        // the window is the last 24h: the runs began 29h before the newest sample
        let w = window(6.0 * 3600.0, 3600.0, &log).unwrap();
        let by = |id: &str| w.iter().find(|x| x.at("session_id").text() == id).unwrap();
        assert_eq!(by("w").at("waiting_now_min").f(), 29.0 * 60.0);
        assert_eq!(by("s").at("stalled_now_min").f(), 29.0 * 60.0);
        let sum = by("w").at("waiting_min").f();
        assert_eq!(sum, 24.0 * 60.0, "the window's sum stays a rate");
    }

    #[test]
    fn a_run_that_ended_inside_the_window_takes_no_carry_from_before_it() {
        let log = hourly_log();
        let mut tail = log.clone();
        let next = |at: &[Value], row: &str| carry(0.0, 3600.0, at, &vals(row));
        tail.extend(next(
            &log,
            r#"{"epoch":111600,"session_id":"w","bucket":"WORKING"}"#,
        ));
        tail.extend(next(
            &tail,
            r#"{"epoch":115200,"session_id":"w","bucket":"NEEDS"}"#,
        ));
        let now_of = |rows: &[Value]| {
            let w = window(6.0 * 3600.0, 3600.0, rows).unwrap();
            let w = w.iter().find(|x| x.at("session_id").text() == "w");
            w.unwrap().at("waiting_now_min").f()
        };
        assert_eq!(now_of(&tail), 0.0, "the newest sample starts a fresh wait");
        assert_eq!(now_of(&tail[..tail.len() - 1]), 0.0, "answered");
    }

    #[test]
    fn a_carry_ends_on_a_held_row_or_an_unseen_session_and_skips_a_blind_one() {
        let row = |b: &str| format!(r#"{{"epoch":600,"session_id":"s","bucket":"{b}"}}"#);
        let held =
            r#"{"epoch":0,"session_id":"s","bucket":"NEEDS","held":true,"waiting_run_s":900}"#;
        assert_eq!(carried(0.0, held, &row("NEEDS"), "waiting_run_s"), None);
        // a blind row neither adds nor ends: the run goes on past it with only the plain gaps
        let blind =
            r#"{"epoch":0,"session_id":"s","bucket":"STALLED","blind":true,"stalled_run_s":900}"#;
        assert_eq!(
            carried(0.0, blind, &row("STALLED"), "stalled_run_s"),
            Some(900.0)
        );
        // a session unseen since `since` starts its run again
        let seen = r#"{"epoch":0,"session_id":"s","bucket":"STALLED","stalled_run_s":900}"#;
        assert_eq!(
            carried(0.0, seen, &row("STALLED"), "stalled_run_s"),
            Some(1500.0)
        );
        assert_eq!(carried(300.0, seen, &row("STALLED"), "stalled_run_s"), None);
    }

    #[test]
    fn waiting_now_is_the_unbroken_wait_on_the_human_up_to_the_newest_sample() {
        let at = |rows: &str| {
            let w = window(0.0, 1200.0, &vals(rows)).unwrap();
            (
                w[0].at("waiting_now_min").f(),
                w[0].at("stalled_now_min").f(),
            )
        };
        // an answered wait (WORKING between) is not this one; a stall does not count as a wait
        assert_eq!(
            at(r#"{"epoch":0,"session_id":"s","bucket":"NEEDS"}
{"epoch":600,"session_id":"s","bucket":"WORKING"}
{"epoch":1200,"session_id":"s","bucket":"NEEDS"}
{"epoch":1800,"session_id":"s","bucket":"NEEDS"}
{"epoch":2400,"session_id":"s","bucket":"NEEDS"}"#),
            (20.0, 0.0)
        );
        // a session the human holds open waits on nobody's fix; a paged wait is still a wait
        assert_eq!(
            at(r#"{"epoch":0,"session_id":"s","bucket":"NEEDS","held":true}
{"epoch":600,"session_id":"s","bucket":"NEEDS","held":true}"#),
            (0.0, 0.0)
        );
        assert_eq!(
            at(
                r#"{"epoch":0,"session_id":"s","bucket":"NEEDS","paged":true}
{"epoch":600,"session_id":"s","bucket":"NEEDS","paged":true}
{"epoch":1200,"session_id":"s","bucket":"NEEDS","paged":true}"#
            ),
            (20.0, 0.0)
        );
        assert_eq!(
            at(r#"{"epoch":0,"session_id":"s","bucket":"NEEDS"}
{"epoch":600,"session_id":"s","bucket":"WORKING"}"#),
            (0.0, 0.0),
            "an answered wait clears"
        );
    }

    #[test]
    fn live_shows_the_newest_estimate_and_how_late_it_runs() {
        let p = vals(
            r#"{"epoch":0,"session_id":"s","phases_done":1,"active_min":5}
{"epoch":600,"session_id":"s","phases_done":2}
{"epoch":1200,"session_id":"s","phases_done":2,"active_min":9}"#,
        );
        let e = vals(
            r#"{"session_id":"s","made_epoch":0,"eta_epoch":9000}
{"session_id":"s","made_epoch":10,"eta_epoch":500,"cal_eta_epoch":540}"#,
        );
        let l = live(&p, &e, true).unwrap();
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].at("eta").at("made_epoch").f(), 10.0);
        assert_eq!(l[0].at("late_min").f(), 11.0);
        assert_eq!(l[0].at("phase_since_epoch").f(), 600.0);
        assert_eq!(l[0].at("phase_active_base").f(), 9.0);
        assert_eq!(
            live(&p, &e, false).unwrap()[0].get("phase_since_epoch"),
            None
        );
    }
}
