//! The leaf ops: fleet-bench's depth-0 bash functions (bash-callgraph's band 0, plan P144), each
//! ported whole, its bash body replaced by one call to its op.
//!
//! - `epic-freeze --now EPOCH` and `epic-score --now EPOCH`: over the epics document on stdin,
//!   a compact baseline line for each epic with an ETA that has none yet (first seen: an epic is
//!   filed only on a human yes) or whose total moved since its newest (scope: a story added,
//!   dropped or resized), and a compact score line for each landed or verified epic whose newest
//!   baseline has none: actual against frozen, as `vs` scores a forecast, exact to the sample
//!   cadence that sees the landing (forecast.sh's epics_sample writes both).
//! - `baseline-pick --rows FILE --label L`: the newest frozen forecast in FILE with label L, or the
//!   newest of all for `latest`, compact; exit 1 when there is none.
//! - `canary-verdict --canary FILE -- RUN`: RUN's newest score, graded as every reader grades it
//!   (kpi.rs graded): pass, fail, not-run (its session ended outside the model) or instrument (the
//!   oracle or sandbox decided the week); exit 1, saying why, when nothing is scored or RUN has no
//!   score. fleet-dispatch canary-close reads it to close the item.
//! - `canary-matrix-text`: the canary matrix document on stdin as its text grid.
//! - `kpi-past`: a line for each KPI of the object on stdin past its threshold, and exit 1 when
//!   any is.
//! - `kv-json`: `key=value` lines on stdin as one object, as jq prints it; a value that is not a
//!   number is null.
//! - `section-cfg --map FILE`: the `sections` block of every tracker in the project map that has
//!   one, keyed by repo, compact; `{}` when FILE cannot be read.
//! - `review-start --now EPOCH --win H --max-days D --pass FILE`: where review's next window
//!   starts: H hours back, or back to the epoch on FILE's first line, but no further than D days.

use super::{
    need, print, print_lines, rows_at, stdin_value, text_of, values_of, whole, Call, Fail,
};
use crate::bench::{kpi, vals::round2};
use crate::json::{self, Value};
use std::cmp::Ordering;
use std::path::Path;

/// The leaf ops; false for an op that is not one.
pub(super) fn op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        "epic-freeze" | "epic-score" => {
            super::flags_only(c, &["--now"])?;
            let t = whole::<i64>(c, "--now")?;
            let doc = stdin_value()?;
            let out = match c.op.as_str() {
                "epic-freeze" => epic_freeze(&doc, t)?,
                _ => epic_score(&doc, t)?,
            };
            print_lines(&out)?;
        }
        "baseline-pick" => baseline_pick(c)?,
        "canary-verdict" => canary_verdict(c)?,
        "canary-matrix-text" => {
            super::flags_only(c, &[])?;
            print(&matrix_text(&stdin_value()?))?;
        }
        "kpi-past" => {
            super::flags_only(c, &[])?;
            let past = kpi_past(&stdin_value()?)?;
            print(&past)?;
            if !past.is_empty() {
                return Err(Fail::No);
            }
        }
        "kv-json" => {
            super::flags_only(c, &[])?;
            print(&(kv_json(&text_of(None)?).to_pretty() + "\n"))?;
        }
        "section-cfg" => section_cfg_cmd(c)?,
        "review-start" => review_start_cmd(c)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// baseline-pick: the newest frozen forecast with the label, or the newest of all for `latest`.
fn baseline_pick(c: &Call) -> Result<(), Fail> {
    super::flags_only(c, &["--rows", "--label"])?;
    let label = need(c, "--label")?;
    let (want, latest) = (Value::Str(label.into()), label == "latest");
    let rows = rows_at(c, "--rows")?;
    match rows
        .into_iter()
        .rev()
        .find(|r| latest || r.at("label") == &want)
    {
        Some(r) => print_lines(&[r]),
        None => Err(Fail::No),
    }
}

/// section-cfg: the bash's `[ -r ]` kept, so a map it cannot open is no sections and a map it
/// cannot parse a fault.
fn section_cfg_cmd(c: &Call) -> Result<(), Fail> {
    super::flags_only(c, &["--map"])?;
    let out = match std::fs::File::open(Path::new(need(c, "--map")?)) {
        Ok(_) => section_cfg(&super::first_at(c, "--map")?)?,
        Err(_) => Value::Obj(Vec::new()),
    };
    print_lines(&[out])
}

/// review-start over its settings and the pass file, which may not exist yet.
fn review_start_cmd(c: &Call) -> Result<(), Fail> {
    super::flags_only(c, &["--now", "--win", "--max-days", "--pass"])?;
    let (t, win) = (whole::<i64>(c, "--now")?, whole::<i64>(c, "--win")?);
    let days = whole::<i64>(c, "--max-days")?;
    let pass = std::fs::read_to_string(need(c, "--pass")?).unwrap_or_default();
    print(&format!("{}\n", review_start(t, win, days, &pass)))
}

/// jq's `.[]` over an array field; anything else fails, as jq does on it.
fn arr<'a>(v: &'a Value, key: &str) -> Result<&'a [Value], Fail> {
    match v.at(key) {
        Value::Arr(a) => Ok(a),
        other => Err(Fail::Read(format!(
            "cannot iterate over .{key}: {}",
            other.to_json()
        ))),
    }
}

/// jq's `a + b` on numbers, where null is nothing added.
fn add(a: &Value, b: &Value) -> Value {
    match (a, b) {
        (Value::Null, x) | (x, Value::Null) => x.clone(),
        _ => Value::Num(a.f() + b.f()),
    }
}

/// Each epic of each project, with its project.
fn epics(doc: &Value) -> Result<Vec<(&Value, &Value)>, Fail> {
    let mut out = Vec::new();
    for p in arr(doc, "projects")? {
        for e in arr(p, "epics")? {
            out.push((p.at("project"), e));
        }
    }
    Ok(out)
}

/// epic_freeze: a baseline for each epic with an ETA that has none, or whose scope (its total or
/// total weight) moved since its last.
fn epic_freeze(doc: &Value, t: i64) -> Result<Vec<Value>, Fail> {
    let mut out = Vec::new();
    for (p, e) in epics(doc)? {
        let (b, eta) = (e.at("baseline"), e.at("eta"));
        let total = add(e.at("open"), e.at("done"));
        let weight = add(e.at("open_weight"), e.at("done_weight"));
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

/// epic_score: a score for each landed or verified epic whose newest baseline has none: how far
/// its landing fell from the baseline's p50, as a ratio of the time it gave and in minutes.
fn epic_score(doc: &Value, t: i64) -> Result<Vec<Value>, Fail> {
    let mut out = Vec::new();
    let tv = Value::Num(t as f64);
    for (p, e) in epics(doc)? {
        let (b, step, score) = (e.at("baseline"), e.at("step").as_str(), e.at("score"));
        let owed = score == &Value::Null || score.at("made_epoch") != b.at("made_epoch");
        if b == &Value::Null || !matches!(step, Some("landed" | "verified")) || !owed {
            continue;
        }
        let (made, p50) = (b.at("made_epoch"), b.at("p50"));
        let p50n = p50.as_f64().ok_or_else(|| {
            Fail::Read(format!(
                "epic {}: its baseline has no p50",
                e.at("id").text()
            ))
        })?;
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

/// canary verdict <run>: the word, or why there is none.
fn canary_verdict(c: &Call) -> Result<(), Fail> {
    super::known_flags(c, &["--canary"])?;
    let run = match c.words.as_slice() {
        [r] if !r.is_empty() => r,
        _ => {
            return Err(Fail::Usage(
                "usage: fleet-bench canary verdict <run>".into(),
            ))
        }
    };
    let file = need(c, "--canary")?;
    if std::fs::metadata(file).map_or(true, |m| m.len() == 0) {
        eprintln!("fleet-bench: canary verdict: no run is scored yet");
        return Err(Fail::No);
    }
    let rows = values_of(c, "--canary").ok();
    match rows.and_then(|k| kpi::canary_verdict(k, run)) {
        Some(v) => print(&format!("{v}\n")),
        None => {
            eprintln!("fleet-bench: canary verdict: {run} has no score");
            Err(Fail::No)
        }
    }
}

/// MATRIX_FMT_JQ's `mark`: a cell's status letter, and its passes of runs when it ran.
fn mark(c: &Value) -> String {
    let letter = match c.at("status").as_str() {
        Some("proven") => "P",
        Some("failing") => "F",
        Some("excluded") => "X",
        Some("no work") => "-",
        Some("empty") => ".",
        _ => "",
    };
    let runs = add(c.at("pass"), c.at("fail"));
    match json::cmp(&runs, &Value::Num(0.0)) {
        Ordering::Greater => format!("{letter} {}/{}", c.at("pass").text(), runs.text()),
        _ => letter.to_string(),
    }
}

/// canary_matrix_text: the matrix as a grid (P proven, F failing, X excluded, - no work, . empty)
/// with the modes and the exclusions beneath.
fn matrix_text(m: &Value) -> String {
    let mut out = vec![format!(
        "{} since {}: P proven, F failing, X excluded, - no work, . empty; n/m is passes of runs",
        m.at("harness").text(),
        m.at("since").text()
    )];
    let stacks = m.at("stacks").items().iter().map(Value::text);
    out.push(
        std::iter::once("kind".to_string())
            .chain(stacks)
            .collect::<Vec<_>>()
            .join("\t"),
    );
    let cells = m.at("cells").items();
    for k in m.at("kinds").items() {
        let marks = cells.iter().filter(|c| c.at("kind") == k).map(mark);
        out.push(
            std::iter::once(k.text())
                .chain(marks)
                .collect::<Vec<_>>()
                .join("\t"),
        );
    }
    out.push(String::new());
    let modes = m.at("modes").items();
    for d in modes {
        let tail = |key: &str| match d.at(key) {
            v if v.truthy() => format!("\t{}", v.text()),
            _ => String::new(),
        };
        out.push(format!(
            "mode {}\t{}\t{} pass {} fail{}{}",
            d.at("mode").text(),
            d.at("status").text(),
            d.at("pass").text(),
            d.at("fail").text(),
            tail("evidence"),
            tail("why")
        ));
    }
    for x in m.at("excluded").items() {
        let name = x.or("kind", x.or("mode", x.at("stack")));
        out.push(format!("excluded {}\t{}", name.text(), x.at("why").text()));
    }
    let empty = Value::Str("empty".into());
    let empties = cells
        .iter()
        .chain(modes)
        .filter(|v| v.at("status") == &empty)
        .count();
    out.push(format!("empty: {empties}"));
    out.iter().map(|l| l.clone() + "\n").collect()
}

/// kpi_past: `<kpi> <7d> (<bound> <threshold>)` for each KPI past its threshold.
fn kpi_past(kpis: &Value) -> Result<String, Fail> {
    let Value::Obj(kv) = kpis else {
        return Err(Fail::Read(format!(
            "kpi-past: no KPI object: {}",
            kpis.to_json()
        )));
    };
    let past = Value::Str("past".into());
    Ok(kv
        .iter()
        .filter(|(_, v)| v.at("status") == &past)
        .map(|(k, v)| {
            format!(
                "{k} {} ({} {})\n",
                v.at("7d").text(),
                v.at("bound").text(),
                v.at("threshold").text()
            )
        })
        .collect())
}

/// kv_json: jq's `from_entries` over the `key=value` lines, the text after a second `=` dropped;
/// a value jq's `tonumber` refuses is null, and a repeated key keeps its place and takes the last.
fn kv_json(text: &str) -> Value {
    let mut out = Value::Obj(Vec::new());
    for line in text.split('\n').filter(|l| !l.is_empty()) {
        let mut f = line.split('=');
        let key = f.next().unwrap_or_default();
        let v = f.next().and_then(json::tonumber).unwrap_or(Value::Null);
        out.put(key, v);
    }
    out
}

/// section_cfg: `[.trackers[] | objects | .sections // empty] | INDEX(.repo)`.
fn section_cfg(map: &Value) -> Result<Value, Fail> {
    let trackers: Vec<&Value> = match map.at("trackers") {
        Value::Arr(a) => a.iter().collect(),
        Value::Obj(kv) => kv.iter().map(|(_, v)| v).collect(),
        other => {
            return Err(Fail::Read(format!(
                "project map: cannot iterate over .trackers: {}",
                other.to_json()
            )))
        }
    };
    let mut out = Value::Obj(Vec::new());
    for s in trackers.into_iter().filter(|t| matches!(t, Value::Obj(_))) {
        let s = s.at("sections");
        if s.truthy() {
            out.put(&s.at("repo").text(), s.clone());
        }
    }
    Ok(out)
}

/// review_start: `win` hours back from `t`, or the epoch on the pass file's first line when that
/// is earlier, but never more than `days` back.
fn review_start(t: i64, win: i64, days: i64, pass: &str) -> i64 {
    let (s, floor) = (t - win * 3600, t - days * 86400);
    let first = pass.split('\n').next().unwrap_or_default();
    let c = (!first.is_empty() && first.bytes().all(|b| b.is_ascii_digit()))
        .then(|| first.parse::<i64>().ok())
        .flatten();
    c.map_or(s, |c| c.max(floor).min(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    fn lines(vs: &[Value]) -> Vec<String> {
        vs.iter().map(Value::to_json).collect()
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
    fn matrix_text_matches_jq() {
        let m = v(
            r#"{"harness":"claude","since":"2026-12-01","stacks":["rust","bash"],"kinds":["fix","feat"],
            "cells":[{"kind":"fix","stack":"rust","status":"proven","pass":2,"fail":1},{"kind":"fix","stack":"bash","status":"empty","pass":0,"fail":0},
                     {"kind":"feat","stack":"rust","status":"no work"},{"kind":"feat","stack":"bash","status":"excluded","pass":0,"fail":2}],
            "modes":[{"mode":"plan","status":"failing","pass":0,"fail":3,"evidence":"r1"},{"mode":"go","status":"empty","pass":0,"fail":0,"why":"none"}],
            "excluded":[{"stack":"bash","why":"no oracle"},{"kind":"docs","mode":"x","why":"n/a"}]}"#,
        );
        assert_eq!(
            matrix_text(&m),
            "claude since 2026-12-01: P proven, F failing, X excluded, - no work, . empty; n/m is passes of runs\n\
             kind\trust\tbash\n\
             fix\tP 2/3\t.\n\
             feat\t-\tX 0/2\n\
             \n\
             mode plan\tfailing\t0 pass 3 fail\tr1\n\
             mode go\tempty\t0 pass 0 fail\tnone\n\
             excluded bash\tno oracle\n\
             excluded docs\tn/a\n\
             empty: 2\n"
        );
    }

    #[test]
    fn kpi_past_names_each_past_kpi() {
        let k = v(
            r#"{"a":{"status":"past","7d":0.5,"bound":"max","threshold":0.2},"b":{"status":"ok"},"c":{"status":"past","7d":null}}"#,
        );
        assert_eq!(
            kpi_past(&k).ok().as_deref(),
            Some("a 0.5 (max 0.2)\nc null (null null)\n")
        );
        assert_eq!(
            kpi_past(&v(r#"{"b":{"status":"ok"}}"#)).ok().as_deref(),
            Some("")
        );
        assert!(kpi_past(&v("[]")).is_err());
    }

    #[test]
    fn kv_json_matches_jq() {
        let got = kv_json("a=1\n\nb=x\nc\na=2.50\nd=3=4\ne=\n");
        assert_eq!(
            got.to_pretty(),
            "{\n  \"a\": 2.50,\n  \"b\": null,\n  \"c\": null,\n  \"d\": 3,\n  \"e\": null\n}"
        );
        assert_eq!(kv_json("").to_pretty(), "{}");
    }

    #[test]
    fn section_cfg_indexes_sections_by_repo() {
        let m = v(
            r#"{"trackers":{"x":{"sections":{"repo":"o/a","gate":"g"}},"y":"skip","z":{"sections":null},"w":{"sections":{"repo":"o/a","gate":"h"}}}}"#,
        );
        assert_eq!(
            section_cfg(&m).ok().map(|v| v.to_json()).as_deref(),
            Some(r#"{"o/a":{"repo":"o/a","gate":"h"}}"#)
        );
        assert!(section_cfg(&v("{}")).is_err());
    }

    #[test]
    fn review_start_clamps_the_pass() {
        let (t, win, days) = (1_000_000, 24, 7);
        assert_eq!(review_start(t, win, days, ""), t - 86400);
        assert_eq!(review_start(t, win, days, "900000\n"), 900000);
        assert_eq!(review_start(t, win, days, "1\n"), t - 7 * 86400);
        assert_eq!(review_start(t, win, days, "999999\n"), t - 86400);
        assert_eq!(review_start(t, win, days, "9x\n900000\n"), t - 86400);
    }
}
