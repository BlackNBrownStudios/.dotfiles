//! fleet-bench churn (native/verbs.rs): agent-runtime's churn a local day from the chain event log's
//! row events (inflow_events) and the dotfiles merge dates, as the
//! churn KPIs (kpi, kpi --trend) and the churn verb's table. Each prints what the jq it replaced
//! printed, byte for byte.
//!
//! filed: a row's first added or filed event, counted once; followups: those a session left as
//! its own, read by the line's session (events.rs `session`: the outbox line's writer, never the
//! triage that filed it, ar-10530), with no origin (field or `#origin/` tag: a plan phase or an
//! agent-queue step is no follow-up); closed: done, or settled with a PR, once per close (a row
//! closed by a PR logs both; only a reopen lets it close again, ar-11581); dropped: dropped or
//! dup, kept apart so one board cut never reads as work closed.

use super::events::origin_tag;
use super::kpi::{ratio, round_to, Obj};
use super::kpi_why::{read, values, Reads};
use super::live::windows;
use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

/// The record: its first day, whether the merges were read, and each day's counts.
pub struct Churn {
    began: String,
    merges_known: bool,
    days: BTreeMap<String, BTreeMap<String, Value>>,
}

/// The KPIs churn_kpis returns, in its order.
const KPIS: [&str; 4] = [
    "churn_merges_per_day",
    "churn_filed_per_closed",
    "churn_reopens_per_day",
    "churn_followups_per_pr",
];

/// `.ts[0:10]`: a string's first 10 codepoints, null's null; `Err` where jq fails (a number).
pub(super) fn day(ev: &Value) -> Result<Option<String>, ()> {
    match ev.at("ts") {
        Value::Str(s) => Ok(Some(s.chars().take(10).collect())),
        Value::Null => Ok(None),
        _ => Err(()),
    }
}

/// `test("^[0-9a-f]{8}$")`: a session's id.
pub(super) fn session_id(s: &str) -> bool {
    s.len() == 8 && s.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

/// `. != ""` on `(.k // "")`: set to anything but null, false or "".
pub(super) fn set(v: &Value) -> bool {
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
        if set(e.at("session")) && !set(e.at("origin")) && !origin_tag(e) {
            add(e, "followups")?;
        }
    }
    for (kinds, k) in [
        (&["done", "settled"][..], "closed"),
        (&["dropped", "dup"], "dropped"),
        (&["reopened"], "reopened"),
    ] {
        // A row already closed and not reopened since closes no second time (ar-11581).
        let mut shut = BTreeSet::new();
        for e in ev {
            let a = e.at("action").as_str().unwrap_or("");
            if k == "closed" && a == "reopened" {
                shut.remove(&e.at("id").text());
            }
            if kinds.contains(&a) && (a != "settled" || set(e.at("pr"))) {
                if k == "closed" && !shut.insert(e.at("id").text()) {
                    continue;
                }
                add(e, k)?;
            }
        }
    }
    out.extend(merges.unwrap_or(&[]).iter().map(|d| (d.clone(), "merges")));
    Some(out)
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
pub fn rows(ev: &[Value], merges: Option<Vec<String>>) -> Option<Churn> {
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
    Some(Churn {
        began: if any_null {
            String::new()
        } else {
            began.unwrap_or_default()
        },
        merges_known: merges.is_some(),
        days,
    })
}

/// The UTC epoch of local noon on `t`'s day (`strflocaltime("%Y-%m-%d") + "T12:00:00Z" |
/// fromdateiso8601`), the day the churn dates count back from.
fn noon(t: i64) -> i64 {
    clock::jq_epoch(&format!("{}T12:00:00Z", clock::local_day(t))).unwrap_or(t)
}

/// `strftime("%Y-%m-%d")` of `t`.
fn utc_day(t: i64) -> String {
    clock::utc_iso(t)[..10].to_string()
}

/// CHURN_JQ's churn_kpis: the `d` complete days before the day of `at` (a rate is never read from
/// a part day); every KPI null with no record, or when the window starts before the record's first
/// day, so a 28d column over a 7-day record reads `-`, never the 7d mean again (ar-10435).
pub fn kpis(ch: Option<&Churn>, at: i64, d: i64) -> Obj {
    match ch {
        Some(ch) => values(reads(ch, at, d)),
        None => KPIS.iter().map(|k| (k.to_string(), Value::Null)).collect(),
    }
}

/// `kpis` over a record, each null as its reason.
fn reads(ch: &Churn, at: i64, d: i64) -> Reads {
    let n0 = noon(at);
    let ds: Vec<String> = (1..=d).map(|k| utc_day(n0 - k * 86400)).collect();
    if ds
        .last()
        .is_some_and(|first| first.as_str() < ch.began.as_str())
    {
        let why = format!(
            "the record is shorter than the window, it starts {}",
            ch.began
        );
        return (KPIS.iter().map(|k| (k.to_string(), Err(why.clone())))).collect();
    }
    let n = ds.len() as f64;
    let sum = |k: &str| {
        (ds.iter())
            .filter_map(|s| ch.days.get(s)?.get(k)?.as_f64())
            .fold(0.0, |a, b| a + b)
    };
    let merges = |v: Value| match ch.merges_known {
        true => read(v, "no merge to dotfiles"),
        false => Err("unread: the dotfiles merge log".into()),
    };
    let vals = [
        merges(round_to(sum("merges") / n, 3)),
        read(ratio(sum("filed"), sum("closed")), "no row closed"),
        Ok(round_to(sum("reopened") / n, 3)),
        merges(ratio(sum("followups"), sum("merges"))),
    ];
    KPIS.iter().map(|k| k.to_string()).zip(vals).collect()
}

/// churn_kpi: the KPIs as `{k: {"7d", "28d"}}`; none with no record.
pub fn live(ch: Option<&Churn>, t: i64) -> Obj {
    ch.map_or_else(Obj::new, |ch| windows(|d| reads(ch, t, d)))
}

/// `churn`'s rows (native/verbs.rs): `n` complete days and today so far, oldest first.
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
        "| date | merges | filed | closed | dropped | reopened | followups |\n|---|---|---|---|---|---|---|\n",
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
            "| {}{so_far} | {} | {} |\n",
            r.at("date").text(),
            dash(r.at("merges")),
            mid.join(" | "),
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A record that began `began` complete days before `at`, filed 3 and closed 2 on the day before.
    fn record(at: i64, began: i64) -> Churn {
        let day = |k: i64| utc_day(noon(at) - k * 86400);
        let counts = [("filed", 3.0), ("closed", 2.0)];
        let row = counts
            .iter()
            .map(|(k, n)| (k.to_string(), Value::Num(*n)))
            .collect();
        Churn {
            began: day(began),
            merges_known: false,
            days: BTreeMap::from([(day(1), row)]),
        }
    }

    /// churn_filed_per_closed over the `d` days before `at`.
    fn filed(ch: &Churn, at: i64, d: i64) -> Value {
        let mut kv = kpis(Some(ch), at, d).into_iter();
        kv.find(|(k, _)| k == "churn_filed_per_closed").unwrap().1
    }

    /// churn's followups over an ingest log: the outbox line's session counts, not the row's writer.
    #[test]
    fn a_followup_is_the_outbox_lines_session_even_when_triage_files_it() {
        let ev = |j: &str| j.replace("TS", r#""ts":"2026-12-17T10:00:00-08:00""#);
        let log = [
            // An item session's line, which inbox-triage files: one follow-up (ar-10530).
            ev(r##"{TS,"action":"added","from":"outbox","to":"","lane":"","text":"#agent #p:agent-runtime #from/ar-7 fix(x): one","key":"fix x one","by":"ar-7","session_id":"aaaa"}"##),
            ev(r##"{TS,"action":"filed","from":"outbox","to":"agent-runtime","lane":"agent","id":"ar-1","text":"#agent #p:agent-runtime #from/ar-7 fix(x): one","by":"inbox-triage"}"##),
            // A hand session triaging a runner's line: none, though its writer is 8-hex.
            ev(r##"{TS,"action":"added","from":"outbox","to":"","lane":"","text":"#agent #p:agent-runtime #from/fleet-bench fix(x): two","key":"fix x two","by":"fleet-bench"}"##),
            ev(r##"{TS,"action":"filed","from":"outbox","to":"agent-runtime","lane":"agent","id":"ar-2","text":"#agent #p:agent-runtime #from/fleet-bench fix(x): two","by":"c4f3ea78","session_id":"c4f3ea78-0"}"##),
            // A session's plan phase, filed with its origin: none.
            ev(r##"{TS,"action":"added","from":"outbox","to":"","lane":"","text":"#agent #p:agent-runtime #from/ar-7 #origin/plan P2 three","key":"p2 three","by":"ar-7","session_id":"aaaa"}"##),
            ev(r##"{TS,"action":"filed","from":"outbox","to":"agent-runtime","lane":"agent","id":"ar-3","origin":"plan","text":"#agent #p:agent-runtime #from/ar-7 #origin/plan P2 three","by":"inbox-triage"}"##),
            // An agent-queue step still in the outbox: none; a session's line still there: one.
            ev(r##"{TS,"action":"added","from":"outbox","to":"","lane":"","text":"#agent #p:agent-runtime #from/ar-7 #origin/agent-queue check(x): four","key":"check x four","by":"ar-7","session_id":"aaaa"}"##),
            ev(r##"{TS,"action":"added","from":"outbox","to":"","lane":"","text":"#agent #p:agent-runtime #from/ar-8 fix(x): five","key":"fix x five","by":"ar-8","session_id":"bbbb"}"##),
        ]
        .join("\n");
        let evs = super::super::events::parse(&log, "agent-runtime");
        let kinds = counted(&evs, None).unwrap();
        let n = |k: &str| kinds.iter().filter(|(_, x)| *x == k).count();
        assert_eq!(n("filed"), 5);
        assert_eq!(n("followups"), 2, "ar-1 and the line ar-8 left");
    }

    /// A row closed by a PR logs done and settled: closed counts it once, even across midnight,
    /// and again only after a reopen (ar-11581).
    #[test]
    fn a_row_done_and_settled_is_closed_once() {
        let ev = |a: &str, id: &str, ts: &str, pr: &str| {
            json::parse(&format!(
                r#"{{"action":"{a}","id":"{id}","ts":"{ts}"{pr}}}"#
            ))
            .unwrap()
        };
        let pr = r#","pr":"o/r#3""#;
        let evs = [
            ev("done", "ar-1", "2026-12-22T10:00:00-08:00", ""),
            ev("settled", "ar-1", "2026-12-22T10:01:00-08:00", pr),
            ev("done", "ar-2", "2026-12-22T23:50:00-08:00", ""),
            ev("settled", "ar-2", "2026-12-23T00:10:00-08:00", pr),
            // NEGATIVE CONTROL: a reopen lets the row close again.
            ev("reopened", "ar-1", "2026-12-23T09:00:00-08:00", ""),
            ev("done", "ar-1", "2026-12-23T10:00:00-08:00", ""),
        ];
        let kinds = counted(&evs, None).unwrap();
        let on = |d: &str| {
            (kinds.iter())
                .filter(|(x, k)| *k == "closed" && x == d)
                .count()
        };
        assert_eq!(on("2026-12-22"), 2, "ar-1 once, ar-2 once");
        assert_eq!(
            on("2026-12-23"),
            1,
            "ar-1 after its reopen, not ar-2's settle"
        );
    }

    #[test]
    fn a_window_longer_than_the_record_reads_null() {
        let at = 1_800_000_000;
        let ch = record(at, 10);
        assert_eq!(filed(&ch, at, 7).as_f64(), Some(1.5));
        assert!(
            matches!(filed(&ch, at, 28), Value::Null),
            "28d over a 10-day record"
        );
        // NEGATIVE CONTROL: a record as long as the window reads it.
        assert_eq!(filed(&record(at, 28), at, 28).as_f64(), Some(1.5));
    }
}
