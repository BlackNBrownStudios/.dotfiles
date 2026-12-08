//! fleet-bench churn (lib/kpi.sh): agent-runtime's churn a local day from the chain event log's
//! row events (inflow_events), the dotfiles merge dates and the board's daily cap counts, as the
//! churn KPIs (kpi, kpi --trend) and the churn verb's table. Each prints what the jq it replaced
//! printed, byte for byte.
//!
//! filed: a row's first added or filed event, counted once; followups: those no runner or hand
//! wrote, a session's own (its 8-hex id is the writer and no origin); closed: done, or settled
//! with a PR; dropped: dropped or dup, kept apart so one board cut never reads as work closed;
//! admitted and refused: the new agent rows the board's daily cap (intake.daily_cap) let in and
//! turned away, as `notes ingest cap` counts them.

use super::kpi::{ratio, Obj};
use crate::clock;
use crate::json::{self, Value};
use std::cmp::Ordering;
use std::collections::BTreeMap;

/// The record: its first day, whether the merges and the cap were read, and each day's counts.
pub struct Churn {
    began: String,
    merges_known: bool,
    cap_known: bool,
    days: BTreeMap<String, BTreeMap<String, Value>>,
}

/// The KPIs churn_kpis returns, in its order.
const KPIS: [&str; 6] = [
    "churn_merges_per_day",
    "churn_filed_per_closed",
    "churn_reopens_per_day",
    "churn_followups_per_pr",
    "churn_admitted_per_day",
    "churn_refused_per_day",
];

/// `.ts[0:10]`: a string's first 10 codepoints, null's null; `Err` where jq fails (a number).
fn day(ev: &Value) -> Result<Option<String>, ()> {
    match ev.at("ts") {
        Value::Str(s) => Ok(Some(s.chars().take(10).collect())),
        Value::Null => Ok(None),
        _ => Err(()),
    }
}

/// `test("^[0-9a-f]{8}$")`: a session's id.
fn session_id(s: &str) -> bool {
    s.len() == 8 && s.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

/// `. != ""` on `(.k // "")`: set to anything but null, false or "".
fn set(v: &Value) -> bool {
    v.truthy() && v.as_str() != Some("")
}

/// Each added or filed row's first event (`group_by(.id) | map(min_by(.ts))`), in id order.
fn arrivals(ev: &[Value]) -> Vec<&Value> {
    let mut a: Vec<&Value> = (ev.iter())
        .filter(|e| matches!(e.at("action").as_str(), Some("added" | "filed")))
        .collect();
    a.sort_by(|x, y| json::cmp(x.at("id"), y.at("id")));
    let mut out: Vec<&Value> = Vec::new();
    for e in a {
        match out.last_mut() {
            Some(m) if m.at("id") == e.at("id") => {
                if json::cmp(e.at("ts"), m.at("ts")) == Ordering::Less {
                    *m = e;
                }
            }
            _ => out.push(e),
        }
    }
    out
}

/// The (day, kind) of every count the day rows key; `None` where the jq failed (a counted event
/// with no ts, which from_entries cannot key, or a ts that is not a string).
fn counted<'a>(
    ev: &'a [Value],
    merges: Option<&'a [String]>,
) -> Option<Vec<(String, &'static str)>> {
    let mut out = Vec::new();
    let mut add = |e: &Value, k: &'static str| -> Option<()> {
        out.push((day(e).ok()??, k));
        Some(())
    };
    let arr = arrivals(ev);
    for e in &arr {
        add(e, "filed")?;
    }
    for e in &arr {
        let by = e.at("by").as_str().unwrap_or("");
        if !set(e.at("origin")) && session_id(by) {
            add(e, "followups")?;
        }
    }
    for (kinds, k) in [
        (&["done", "settled"][..], "closed"),
        (&["dropped", "dup"], "dropped"),
        (&["reopened"], "reopened"),
    ] {
        for e in ev {
            let a = e.at("action").as_str().unwrap_or("");
            if kinds.contains(&a) && (a != "settled" || set(e.at("pr"))) {
                add(e, k)?;
            }
        }
    }
    out.extend(merges.unwrap_or(&[]).iter().map(|d| (d.clone(), "merges")));
    Some(out)
}

/// The cap a day as `$BENCH_INTAKE_CMD` prints it, agent-runtime's lines as `{date: {admitted,
/// refused}}`; `None` (cap unknown) for none, a text that is not JSON, or a date jq cannot key.
pub fn cap(text: &str) -> Option<BTreeMap<String, Value>> {
    let vals: Vec<Value> = json::stream(text)
        .map(|r| r.map(|(v, _)| v))
        .collect::<Result<_, _>>()
        .ok()?;
    let mine = vals.iter().filter(|v| {
        matches!(v, Value::Obj(_)) && v.at("project").as_str() == Some("agent-runtime")
    });
    let mut out = BTreeMap::new();
    for v in mine {
        let o = vec![
            ("admitted".into(), v.at("admitted").clone()),
            ("refused".into(), v.at("refused").clone()),
        ];
        out.insert(v.at("date").as_str()?.to_string(), Value::Obj(o));
    }
    (!out.is_empty()).then_some(out)
}

/// The merge dates `$BENCH_CHURN_MERGES_CMD` printed, its `YYYY-MM-DD` lines; `None` for none.
pub fn merges(text: &str) -> Option<Vec<String>> {
    let date = |l: &&str| {
        let b = l.as_bytes();
        b.len() == 10
            && (0..10).all(|i| {
                if i == 4 || i == 7 {
                    b[i] == b'-'
                } else {
                    b[i].is_ascii_digit()
                }
            })
    };
    let out: Vec<String> = text.split('\n').filter(date).map(String::from).collect();
    (!out.is_empty()).then_some(out)
}

/// The day rows over the events; `None` where the jq this replaced failed.
pub fn rows(
    ev: &[Value],
    merges: Option<Vec<String>>,
    cap: Option<BTreeMap<String, Value>>,
) -> Option<Churn> {
    let mut began: Option<String> = None;
    let mut any_null = ev.is_empty();
    for e in ev {
        match day(e).ok()? {
            Some(d) => began = Some(began.map_or(d.clone(), |b| b.min(d))),
            None => any_null = true,
        }
    }
    let mut days: BTreeMap<String, BTreeMap<String, Value>> = BTreeMap::new();
    for (d, k) in counted(ev, merges.as_deref())? {
        let slot = days
            .entry(d)
            .or_default()
            .entry(k.into())
            .or_insert(Value::Num(0.0));
        *slot = Value::Num(slot.as_f64().unwrap_or(0.0) + 1.0);
    }
    for (d, c) in cap.iter().flatten() {
        let slot = days.entry(d.clone()).or_default();
        if let Value::Obj(kv) = c {
            for (k, v) in kv {
                slot.insert(k.clone(), v.clone());
            }
        }
    }
    Some(Churn {
        began: if any_null {
            String::new()
        } else {
            began.unwrap_or_default()
        },
        merges_known: merges.is_some(),
        cap_known: cap.is_some(),
        days,
    })
}

/// The UTC epoch of local noon on `t`'s day (`strflocaltime("%Y-%m-%d") + "T12:00:00Z" |
/// fromdateiso8601`), the day the churn dates count back from.
fn noon(t: i64) -> i64 {
    clock::iso_epoch(&format!("{}T12:00:00Z", clock::local_day(t))).unwrap_or(t)
}

/// `strftime("%Y-%m-%d")` of `t`.
fn utc_day(t: i64) -> String {
    clock::utc_iso(t)[..10].to_string()
}

fn round3(x: f64) -> Value {
    Value::Num((x * 1000.0).round() / 1000.0)
}

/// CHURN_JQ's churn_kpis: the `d` complete days before the day of `at` (a rate is never read from
/// a part day), clipped to the record's first day; every KPI null with no record.
pub fn kpis(ch: Option<&Churn>, at: i64, d: i64) -> Obj {
    let Some(ch) = ch else {
        return KPIS.iter().map(|k| (k.to_string(), Value::Null)).collect();
    };
    let n0 = noon(at);
    let ds: Vec<String> = (1..=d)
        .map(|k| utc_day(n0 - k * 86400))
        .filter(|s| s.as_str() >= ch.began.as_str())
        .collect();
    let n = ds.len() as f64;
    let sum = |k: &str| {
        (ds.iter())
            .filter_map(|s| ch.days.get(s)?.get(k)?.as_f64())
            .fold(0.0, |a, b| a + b)
    };
    let per_day = |known: bool, k: &str| {
        if known && n > 0.0 {
            round3(sum(k) / n)
        } else {
            Value::Null
        }
    };
    let vals = [
        per_day(ch.merges_known, "merges"),
        ratio(sum("filed"), sum("closed")),
        per_day(true, "reopened"),
        if ch.merges_known {
            ratio(sum("followups"), sum("merges"))
        } else {
            Value::Null
        },
        per_day(ch.cap_known, "admitted"),
        per_day(ch.cap_known, "refused"),
    ];
    KPIS.iter().map(|k| k.to_string()).zip(vals).collect()
}

/// churn_kpi: the KPIs as `{k: {"7d", "28d"}}`; none with no record.
pub fn live(ch: Option<&Churn>, t: i64) -> Obj {
    if ch.is_none() {
        return Vec::new();
    }
    let (a, b) = (kpis(ch, t, 7), kpis(ch, t, 28));
    a.into_iter()
        .zip(b)
        .map(|((k, x), (_, y))| (k, Value::Obj(vec![("7d".into(), x), ("28d".into(), y)])))
        .collect()
}

/// cmd_churn's rows: `n` complete days and today so far, oldest first.
pub fn table_rows(ch: &Churn, t: i64, n: i64) -> Vec<Value> {
    let today = clock::local_day(t);
    let n0 = noon(t);
    (0..=n)
        .rev()
        .map(|k| {
            let d = utc_day(n0 - k * 86400);
            let none = BTreeMap::new();
            let r = ch.days.get(&d).unwrap_or(&none);
            let get = |k: &str| match r.get(k) {
                Some(v) if v.truthy() => v.clone(),
                _ => Value::Num(0.0),
            };
            let known = |yes: bool, k: &str| if yes { get(k) } else { Value::Null };
            Value::Obj(vec![
                ("date".into(), Value::Str(d.clone())),
                ("complete".into(), Value::Bool(d != today)),
                ("merges".into(), known(ch.merges_known, "merges")),
                ("filed".into(), get("filed")),
                ("closed".into(), get("closed")),
                ("dropped".into(), get("dropped")),
                ("reopened".into(), get("reopened")),
                ("followups".into(), get("followups")),
                ("admitted".into(), known(ch.cap_known, "admitted")),
                ("refused".into(), known(ch.cap_known, "refused")),
            ])
        })
        .collect()
}

/// churn --check: `None` when it holds (fewer than `k` complete days, or one of the last `k` with
/// filed at most closed), else the lines that say which days tripped it.
pub fn check(rows: &[Value], k: usize) -> Option<String> {
    let done: Vec<&Value> = rows.iter().filter(|r| r.at("complete").truthy()).collect();
    let last = if k == 0 {
        &done[..]
    } else {
        &done[done.len().saturating_sub(k)..]
    };
    let le = |r: &&Value| json::cmp(r.at("filed"), r.at("closed")) != Ordering::Greater;
    if last.len() < k || last.iter().any(le) {
        return None;
    }
    let mut out: String = (last.iter())
        .map(|r| {
            format!(
                "churn {}: filed {}, closed {}\n",
                r.at("date").text(),
                r.at("filed").text(),
                r.at("closed").text()
            )
        })
        .collect();
    out.push_str(&format!("churn: filed exceeded closed {k} days running\n"));
    Some(out)
}

/// churn's table.
pub fn table(rows: &[Value]) -> String {
    let dash = |v: &Value| if v.truthy() { v.text() } else { "-".into() };
    let mut out = String::from(
        "| date | merges | filed | closed | dropped | reopened | followups | admitted | refused |\n|---|---|---|---|---|---|---|---|---|\n",
    );
    for r in rows {
        let so_far = if r.at("complete").truthy() {
            ""
        } else {
            " (so far)"
        };
        let mid: Vec<String> = ["filed", "closed", "dropped", "reopened", "followups"]
            .iter()
            .map(|k| r.at(k).text())
            .collect();
        out.push_str(&format!(
            "| {}{so_far} | {} | {} | {} | {} |\n",
            r.at("date").text(),
            dash(r.at("merges")),
            mid.join(" | "),
            dash(r.at("admitted")),
            dash(r.at("refused")),
        ));
    }
    out
}
