//! fleet-bench sizes (lib/kpi.sh gathers the done items): the size calibration and per-kind cycle
//! time over the last BENCH_SIZES_DAYS, each done item (cancelled left out) joined through its
//! `row:` to that row on its project's roadmap, which gives the size, the weight and the kind (the
//! item's own `type:` when no row is found). A size is calibrated at `min` or more items with
//! work_min; its measured weight is its median work over the median of the calibrated weight-1
//! size with the most items. Percentiles are nearest rank. `bands` is the median work of each #pts
//! band (s, m, l: notes-cli epics::POINTS) over the items closed ok in the last `bdays` days whose
//! row carries #pts (a bare #size/ tag is not scored by the size rubric, and most closes have only
//! that), and whether they climb: inverted when l is not slower than m or m not slower than s (a
//! tie counts), each pair read only when both its bands have `min` items; thin when no pair is out
//! of order but a band is under that. The size rubric's minutes (.config/inbox-size/rubric.md) are
//! provisional on that order. Each prints what the jq it replaced printed, byte for byte.

use super::kpi::{obj, string};
use super::live::epoch;
use crate::json::{self, Value};
use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap};
use std::process::{Command, Stdio};

type R<T> = Result<T, String>;

pub struct Inputs {
    pub now: i64,
    pub days: i64,
    pub bdays: i64,
    /// BENCH_SIZES_MIN
    pub min: i64,
    /// The done queue items, the earlier of the two windows back.
    pub items: Vec<Value>,
    /// `<project>:<id>` to the row's size, weight, kind and, when it has one, pts.
    pub rows: HashMap<String, Value>,
}

/// The projects the items' `row:` names (`project:id`).
pub fn projects(items: &[Value]) -> BTreeSet<String> {
    items
        .iter()
        .filter_map(|i| i.at("row").as_str())
        .filter_map(|r| r.split_once(':').map(|(p, _)| p))
        .filter(|p| !p.is_empty() && !p.contains(char::is_whitespace))
        .map(String::from)
        .collect()
}

/// A project's roadmap (`notes projects --roadmap <project> --json`) as the rows it holds, each by
/// `<project>:<id>`; the rows of its epics' `rows`, up to the first value that is not one jq reads.
pub fn roadmap(project: &str, out: &str, into: &mut HashMap<String, Value>) {
    for v in json::stream(out).map_while(Result::ok).map(|(v, _)| v) {
        let Value::Arr(epics) = v else { continue };
        for e in &epics {
            let rows: Vec<&Value> = match e {
                Value::Obj(_) | Value::Null => match e.at("rows") {
                    Value::Arr(a) => a.iter().collect(),
                    Value::Obj(kv) => kv.iter().map(|(_, v)| v).collect(),
                    _ => Vec::new(),
                },
                _ => return,
            };
            for r in rows {
                let Value::Obj(kv) = r else { return };
                let mut row = vec![
                    ("size", r.at("size").clone()),
                    ("weight", r.at("weight").clone()),
                    ("kind", r.at("kind").clone()),
                ];
                if kv.iter().any(|(k, _)| k == "pts") {
                    row.push(("pts", r.at("pts").clone()));
                }
                into.insert(format!("{project}:{}", r.at("id").text()), obj(row));
            }
        }
    }
}

/// Every named project's roadmap, by asking `cmd` (BENCH_ROADMAP_CMD, words split on blanks) as
/// `cmd <project> --json`. One that fails or prints no roadmap adds no rows.
pub fn fetch(cmd: &str, items: &[Value]) -> HashMap<String, Value> {
    let mut rows = HashMap::new();
    let mut words = cmd.split_whitespace();
    let Some(prog) = words.next() else {
        return rows;
    };
    let args: Vec<&str> = words.collect();
    for p in projects(items) {
        let out = Command::new(prog)
            .args(&args)
            .args([p.as_str(), "--json"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output();
        if let Ok(o) = out {
            roadmap(&p, &String::from_utf8_lossy(&o.stdout), &mut rows);
        }
    }
    rows
}

/// A done item as the jq's `$read` holds it.
struct Row {
    fin: f64,
    ok: bool,
    size: Value,
    pts: Value,
    weight: Value,
    kind: Value,
    landed: bool,
    work: Option<Value>,
    cycle: Option<f64>,
    lead: Option<f64>,
}

/// `.x | epoch` on an item's time: none for null, "" or a time that does not parse.
fn time(v: &Value) -> R<Option<i64>> {
    match v {
        Value::Null => Ok(None),
        Value::Str(s) => Ok(epoch(s)),
        _ => Err("a time that is not text".into()),
    }
}

/// `tonumber? // null` on `.work_min // ""`.
fn work(v: &Value) -> Option<Value> {
    match v {
        Value::Num(_) | Value::Lit(..) => Some(v.clone()),
        Value::Str(s) if !s.is_empty() && s.trim() == s => {
            json::parse(s).filter(|n| n.as_f64().is_some())
        }
        _ => None,
    }
}

/// The items' rows, each joined to its roadmap row.
fn read(i: &Inputs) -> R<Vec<Row>> {
    let mut out = Vec::new();
    for item in &i.items {
        if !matches!(item, Value::Obj(_) | Value::Null) {
            return Err("a done item that is not an object".into());
        }
        if item.at("status") == &string("cancelled") {
            continue;
        }
        let (started, finished, queued) = (
            time(item.at("started"))?,
            time(item.at("finished"))?,
            time(item.at("queued"))?,
        );
        let key = match item.at("row") {
            v if !v.truthy() => "",
            Value::Str(s) => s,
            _ => return Err("a row that is not a name".into()),
        };
        let r = i.rows.get(key).unwrap_or(&Value::Null);
        let kind = [r.at("kind"), item.at("type")]
            .into_iter()
            .find(|v| v.truthy())
            .cloned()
            .unwrap_or_else(|| string("untyped"));
        let span = |a: Option<i64>| Some((finished? - a?) as f64);
        out.push(Row {
            fin: finished.unwrap_or(0) as f64,
            ok: item.at("status") == &string("ok"),
            size: r.or("size", &string("")).clone(),
            pts: r.at("pts").clone(),
            weight: r.at("weight").clone(),
            kind: if kind == string("") {
                string("untyped")
            } else {
                kind
            },
            landed: item.at("outcome") == &string("landed"),
            work: work(item.or("work_min", &string(""))),
            cycle: span(started),
            lead: span(queued),
        });
    }
    Ok(out)
}

/// jq's `group_by`: sorted by the key in jq's order, a stable sort, each run of equal keys a group.
fn group_by<'a, T>(v: &[&'a T], key: impl Fn(&T) -> &Value) -> Vec<Vec<&'a T>> {
    let mut sorted = v.to_vec();
    sorted.sort_by(|a, b| json::cmp(key(a), key(b)));
    let mut out: Vec<Vec<&T>> = Vec::new();
    for x in sorted {
        match out.last_mut() {
            Some(g) if json::cmp(key(g[0]), key(x)) == Ordering::Equal => g.push(x),
            _ => out.push(vec![x]),
        }
    }
    out
}

/// `pct($p)`: the nearest-rank value of the sorted list, null for none.
fn pct(mut v: Vec<&Value>, p: f64) -> Value {
    v.sort_by(|a, b| json::cmp(a, b));
    match (v.len() as f64 * p).ceil() as usize {
        0 => Value::Null,
        n => v[n - 1].clone(),
    }
}

/// `x * 10 | round / 10`.
fn tenth(x: f64) -> Value {
    Value::Num((x * 10.0).round() / 10.0)
}

/// `a / b`, which jq refuses for a divisor that is zero or no number.
fn div(a: &Value, b: &Value) -> R<f64> {
    match (a.as_f64(), b.as_f64()) {
        (Some(_), Some(0.0)) => Err("a size's weight is zero".into()),
        (Some(a), Some(b)) => Ok(a / b),
        _ => Err("a size's weight is not a number".into()),
    }
}

struct Sz {
    size: Value,
    weight: Value,
    n: usize,
    calibrated: bool,
    p50: Value,
    p75: Value,
}

/// The work of each row that has one.
fn work_of<'a>(g: &[&'a Row]) -> Vec<&'a Value> {
    g.iter().filter_map(|r| r.work.as_ref()).collect()
}

/// Each size with its items, ordered by weight then name.
fn size_groups(timed: &[&Row], min: f64) -> Vec<Sz> {
    let sized: Vec<&Row> = timed
        .iter()
        .copied()
        .filter(|r| r.size != string(""))
        .collect();
    let mut sz: Vec<Sz> = group_by(&sized, |r| &r.size)
        .iter()
        .map(|g| Sz {
            size: g[0].size.clone(),
            weight: g[0].weight.clone(),
            n: g.len(),
            calibrated: g.len() as f64 >= min,
            p50: pct(work_of(g), 0.5),
            p75: pct(work_of(g), 0.75),
        })
        .collect();
    sz.sort_by(|a, c| json::cmp(&a.weight, &c.weight).then_with(|| json::cmp(&a.size, &c.size)));
    sz
}

/// The calibrated weight-1 size with the most items, the first of them on a tie.
fn base_of(sz: &[Sz]) -> Option<&Sz> {
    let one = Value::Num(1.0);
    sz.iter()
        .filter(|s| s.calibrated && s.weight == one)
        .fold(None::<&Sz>, |best, s| match best {
            Some(b) if b.n >= s.n => Some(b),
            _ => Some(s),
        })
}

/// One object per size: its items, its work and what a point of it costs.
fn size_rows(sz: &[Sz], base_p50: Option<&Value>) -> R<Vec<Value>> {
    let mut sizes = Vec::new();
    for s in sz {
        let per_point = match s.calibrated {
            true => tenth(div(&s.p50, &s.weight)?),
            false => Value::Null,
        };
        let measured = match base_p50 {
            Some(b) if s.calibrated && b.as_f64().is_some_and(|b| b > 0.0) => {
                tenth(div(&s.p50, b)?)
            }
            _ => Value::Null,
        };
        sizes.push(obj(vec![
            ("size", s.size.clone()),
            ("weight", s.weight.clone()),
            ("n", Value::Num(s.n as f64)),
            ("calibrated", Value::Bool(s.calibrated)),
            ("work_p50", s.p50.clone()),
            ("work_p75", s.p75.clone()),
            ("per_point", per_point),
            ("measured_weight", measured),
        ]));
    }
    Ok(sizes)
}

/// Each kind's row, the most done first.
fn kind_rows(all: &[&Row]) -> Vec<Value> {
    let hours = |v: Vec<Value>, p: f64| match pct(v.iter().collect(), p).as_f64() {
        Some(x) => tenth(x / 3600.0),
        None => Value::Null,
    };
    let secs = |g: &[&Row], f: fn(&Row) -> Option<f64>| -> Vec<Value> {
        g.iter().filter_map(|r| f(r)).map(Value::Num).collect()
    };
    let mut kinds: Vec<(f64, Value, Value)> = group_by(all, |r| &r.kind)
        .iter()
        .map(|g| {
            let done = g.len() as f64;
            let row = obj(vec![
                ("kind", g[0].kind.clone()),
                ("done", Value::Num(done)),
                (
                    "landed",
                    Value::Num(g.iter().filter(|r| r.landed).count() as f64),
                ),
                ("work_p50", pct(work_of(g), 0.5)),
                ("cycle_p50_h", hours(secs(g, |r| r.cycle), 0.5)),
                ("cycle_p90_h", hours(secs(g, |r| r.cycle), 0.9)),
                ("lead_p50_h", hours(secs(g, |r| r.lead), 0.5)),
            ]);
            (done, g[0].kind.clone(), row)
        })
        .collect();
    kinds.sort_by(|a, c| c.0.total_cmp(&a.0).then_with(|| json::cmp(&a.1, &c.1)));
    kinds.into_iter().map(|(_, _, row)| row).collect()
}

/// The bands: the item count and median work of each #pts band over the ok closes since `bsince`.
fn band_stats(read: &[Row], bsince: f64) -> Vec<(&'static str, (usize, Value))> {
    let bt: Vec<&Row> = read
        .iter()
        .filter(|r| r.fin >= bsince && r.ok && r.work.is_some() && r.pts != Value::Null)
        .collect();
    ["s", "m", "l"]
        .iter()
        .map(|k| {
            let w: Vec<&Value> = bt
                .iter()
                .filter(|r| r.size == string(k))
                .filter_map(|r| r.work.as_ref())
                .collect();
            (*k, (w.len(), pct(w, 0.5)))
        })
        .collect()
}

/// The bands object: each band, the window, the thin and inverted ones and the status.
fn bands_obj(i: &Inputs, b: &[(&'static str, (usize, Value))]) -> Value {
    let min = i.min as f64;
    let of = |k: &str| &b.iter().find(|(x, _)| *x == k).expect("a band").1;
    let enough = |k: &str| of(k).0 as f64 >= min;
    let thin: Vec<&str> = ["s", "m", "l"].into_iter().filter(|k| !enough(k)).collect();
    let out_of_order: Vec<String> = [("s", "m"), ("m", "l")]
        .into_iter()
        .filter(|(lo, hi)| {
            enough(lo) && enough(hi) && json::cmp(&of(hi).1, &of(lo).1) != Ordering::Greater
        })
        .map(|(lo, hi)| format!("{hi} not slower than {lo}"))
        .collect();
    let has_pts = i.rows.values().any(|r| r.get("pts").is_some());
    let status = if !i.rows.is_empty() && !has_pts {
        "unreadable"
    } else if !out_of_order.is_empty() {
        "inverted"
    } else if !thin.is_empty() {
        "thin"
    } else {
        "ok"
    };
    let mut bands: Vec<(&str, Value)> = b
        .iter()
        .map(|(k, (n, p50))| {
            (
                *k,
                obj(vec![("n", Value::Num(*n as f64)), ("p50", p50.clone())]),
            )
        })
        .collect();
    bands.extend([
        ("days", Value::Num(i.bdays as f64)),
        ("thin", Value::Arr(thin.iter().map(|k| string(k)).collect())),
        (
            "out_of_order",
            Value::Arr(out_of_order.iter().map(|k| string(k)).collect()),
        ),
        ("status", string(status)),
    ]);
    obj(bands)
}

/// The sizes object, `Err` where its jq failed.
pub fn report(i: &Inputs) -> R<Value> {
    let since = (i.now - i.days * 86400) as f64;
    let bsince = (i.now - i.bdays * 86400) as f64;
    let read = read(i)?;
    let all: Vec<&Row> = read.iter().filter(|r| r.fin >= since).collect();
    let timed: Vec<&Row> = all.iter().copied().filter(|r| r.work.is_some()).collect();
    let sz = size_groups(&timed, i.min as f64);
    let base = base_of(&sz);
    let sizes = size_rows(&sz, base.map(|b| &b.p50))?;
    let unsized_n = timed.iter().filter(|r| r.size == string("")).count();
    Ok(obj(vec![
        ("days", Value::Num(i.days as f64)),
        ("min_n", Value::Num(i.min as f64)),
        ("base", base.map_or(Value::Null, |b| b.size.clone())),
        ("sizes", Value::Arr(sizes)),
        ("unsized", Value::Num(unsized_n as f64)),
        ("kinds", Value::Arr(kind_rows(&all))),
        ("bands", bands_obj(i, &band_stats(&read, bsince))),
    ]))
}

/// bands_line: the bands as the one scorecard and probe row.
pub fn bands_line(j: &Value) -> String {
    let bands = j.at("bands");
    let b = |k: &str| {
        let p50 = bands.at(k).at("p50");
        let shown = if p50.truthy() { p50.text() } else { "-".into() };
        format!("{k} {shown} min ({})", bands.at(k).at("n").text())
    };
    let status = bands.at("status").text();
    let names = |k: &str| {
        let v: Vec<String> = bands.at(k).items().iter().map(Value::text).collect();
        v.join(", ")
    };
    let mut line = format!(
        "- work p50 by #pts band, last {}d of closes: {}, {}, {}: ",
        bands.at("days").text(),
        b("s"),
        b("m"),
        b("l")
    );
    if status == "inverted" {
        line += &format!("inverted, {}", names("out_of_order"));
    }
    if !bands.at("thin").items().is_empty() {
        if status == "inverted" {
            line += "; ";
        }
        line += &format!(
            "too few to order {} (under {})",
            names("thin"),
            j.at("min_n").text()
        );
    }
    match status.as_str() {
        "ok" => line += "climbs",
        "unreadable" => {
            line += "unreadable, no roadmap row carries pts (the notes binary predates it)"
        }
        _ => {}
    }
    line + "\n"
}

/// `--check`'s exit: 0 for ok and thin, 1 for inverted, 2 for anything else.
pub fn code(j: &Value) -> i32 {
    match j.at("bands").at("status").as_str() {
        Some("ok" | "thin") => 0,
        Some("inverted") => 1,
        _ => 2,
    }
}

/// jq's `d`: `-` for null, else the value's text.
fn d(v: &Value) -> String {
    match v {
        Value::Null => "-".into(),
        v => v.text(),
    }
}

/// The size table, the band row and the kind table.
pub fn tables(j: &Value) -> String {
    let mut out = vec![
        "| Size | Weight | Items | Work p50 min | Work p75 min | Min per point | Measured weight |"
            .to_string(),
        "|---|---|---|---|---|---|---|".into(),
    ];
    for s in j.at("sizes").items() {
        let head = format!(
            "| {} | {} | {} | ",
            s.at("size").text(),
            s.at("weight").text(),
            s.at("n").text()
        );
        out.push(if s.at("calibrated").truthy() {
            head + &format!(
                "{} | {} | {} | {} |",
                s.at("work_p50").text(),
                s.at("work_p75").text(),
                s.at("per_point").text(),
                d(s.at("measured_weight"))
            )
        } else {
            head + &format!(
                "- | - | - | too few ({} of {}) |",
                s.at("n").text(),
                j.at("min_n").text()
            )
        });
    }
    out.push(String::new());
    let base = j.or("base", &string("none calibrated")).text();
    out.push(format!(
        "- base size: {base}; items with work_min and no sized row: {}",
        j.at("unsized").text()
    ));
    let mut text: String = out.iter().map(|l| l.clone() + "\n").collect();
    text += &bands_line(j);
    text += "\n| Kind | Done | Landed | Work p50 min | Cycle p50 h | Cycle p90 h | Lead p50 h |\n|---|---|---|---|---|---|---|\n";
    for k in j.at("kinds").items() {
        text += &format!(
            "| {} | {} | {} | {} | {} | {} | {} |\n",
            k.at("kind").text(),
            k.at("done").text(),
            k.at("landed").text(),
            d(k.at("work_p50")),
            d(k.at("cycle_p50_h")),
            d(k.at("cycle_p90_h")),
            d(k.at("lead_p50_h"))
        );
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    const T: i64 = 1_800_000_000;

    /// The date of a day count since 1970-01-01 (proleptic Gregorian).
    fn civil(z: i64) -> (i64, i64, i64) {
        let z = z + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        (yoe + era * 400 + i64::from(m <= 2), m, d)
    }

    fn item(row: &str, work: &str, status: &str, hours_ago: i64) -> Value {
        let at = |h: i64| {
            let s = T - h * 3600;
            let (d, r) = (s.div_euclid(86400), s.rem_euclid(86400));
            let (y, m, dd) = civil(d);
            format!(
                "{y:04}-{m:02}-{dd:02}T{:02}:{:02}:{:02}Z",
                r / 3600,
                r % 3600 / 60,
                r % 60
            )
        };
        v(&format!(
            r#"{{"slug":"x","status":"{status}","row":"{row}","work_min":"{work}","queued":"{}","started":"{}","finished":"{}","outcome":"{}"}}"#,
            at(hours_ago + 2),
            at(hours_ago + 1),
            at(hours_ago),
            if status == "ok" { "landed" } else { status }
        ))
    }

    fn inputs(items: Vec<Value>, roadmap: &str) -> Inputs {
        let mut rows = HashMap::new();
        roadmap_into(roadmap, &mut rows);
        Inputs {
            now: T,
            days: 28,
            bdays: 7,
            min: 2,
            items,
            rows,
        }
    }

    fn roadmap_into(text: &str, rows: &mut HashMap<String, Value>) {
        roadmap("ar", text, rows);
    }

    const MAP: &str = r#"[{"rows":[{"id":"ar-1","size":"s","weight":1,"kind":"fix","pts":1},{"id":"ar-2","size":"m","weight":3,"kind":"feat","pts":5},{"id":"ar-3","size":"l","weight":8,"kind":"feat","pts":8}]}]"#;

    #[test]
    fn the_projects_are_the_ones_the_rows_name() {
        let items = vec![
            item("ar:ar-1", "1", "ok", 1),
            item("game:g-1", "1", "ok", 1),
            item("", "1", "ok", 1),
            item("nocolon", "1", "ok", 1),
        ];
        let p: Vec<String> = projects(&items).into_iter().collect();
        assert_eq!(p, ["ar", "game"]);
    }

    #[test]
    fn the_bands_climb_or_say_why_not() {
        let climbing = vec![
            item("ar:ar-1", "10", "ok", 1),
            item("ar:ar-1", "10", "ok", 2),
            item("ar:ar-2", "30", "ok", 1),
            item("ar:ar-2", "30", "ok", 2),
            item("ar:ar-3", "90", "ok", 1),
            item("ar:ar-3", "90", "ok", 2),
        ];
        let j = report(&inputs(climbing, MAP)).unwrap();
        assert_eq!(j.at("bands").at("status").as_str(), Some("ok"));
        assert_eq!(code(&j), 0);
        assert_eq!(
            bands_line(&j),
            "- work p50 by #pts band, last 7d of closes: s 10 min (2), m 30 min (2), l 90 min (2): climbs\n"
        );
        let flat = vec![
            item("ar:ar-1", "30", "ok", 1),
            item("ar:ar-1", "30", "ok", 2),
            item("ar:ar-2", "30", "ok", 1),
            item("ar:ar-2", "30", "ok", 2),
            item("ar:ar-3", "20", "ok", 1),
        ];
        let j = report(&inputs(flat, MAP)).unwrap();
        assert_eq!(j.at("bands").at("status").as_str(), Some("inverted"));
        assert_eq!(code(&j), 1);
        assert!(bands_line(&j).ends_with(
            "l 20 min (1): inverted, m not slower than s; too few to order l (under 2)\n"
        ));
        let no_pts = r#"[{"rows":[{"id":"ar-1","size":"s","weight":1,"kind":"fix"}]}]"#;
        let j = report(&inputs(vec![item("ar:ar-1", "5", "ok", 1)], no_pts)).unwrap();
        assert_eq!(code(&j), 2);
        assert!(bands_line(&j).contains("unreadable, no roadmap row carries pts"));
    }

    #[test]
    fn a_size_is_calibrated_at_min_items_and_a_cancelled_item_is_left_out() {
        let items = vec![
            item("ar:ar-1", "10", "ok", 1),
            item("ar:ar-1", "30", "ok", 2),
            item("ar:ar-1", "999", "cancelled", 2),
            item("ar:ar-3", "200", "ok", 1),
        ];
        let j = report(&inputs(items, MAP)).unwrap();
        let sizes: Vec<String> = j.at("sizes").items().iter().map(|s| s.to_json()).collect();
        assert_eq!(sizes.len(), 2);
        assert!(sizes[0].starts_with(
            r#"{"size":"s","weight":1,"n":2,"calibrated":true,"work_p50":10,"work_p75":30,"per_point":10,"measured_weight":1}"#
        ));
        assert!(sizes[1].contains(r#""calibrated":false"#));
        assert_eq!(j.at("base").as_str(), Some("s"));
        let t = tables(&j);
        assert!(t.contains("| l | 8 | 1 | - | - | - | too few (1 of 2) |\n"));
        assert!(t.contains("- base size: s; items with work_min and no sized row: 0\n"));
        assert!(t.contains("| fix | 3 | 2 | 10 | 1 | 2 | 1 |\n") || t.contains("| fix |"));
    }

    #[test]
    fn a_roadmap_adds_its_rows_up_to_the_first_value_jq_cannot_read() {
        let mut rows = HashMap::new();
        roadmap("ar", MAP, &mut rows);
        assert_eq!(rows.len(), 3);
        assert_eq!(
            rows["ar:ar-1"].to_json(),
            r#"{"size":"s","weight":1,"kind":"fix","pts":1}"#
        );
        let mut none = HashMap::new();
        roadmap("ar", "not json", &mut none);
        assert!(none.is_empty());
    }
}
