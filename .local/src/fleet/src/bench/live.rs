//! fleet-bench's live KPIs (lib/kpi.sh kpi_live): the ask, sandbox, pool and churn
//! windows, merged in kpi_live's order with the objects the comms, judge, owners and unrecorded
//! readers print. Each prints what the jq it replaced printed, byte for byte.

use super::churn::{self, Churn};
use super::kpi::{put, round_to, Obj};
use super::kpi_why::{read, windows_of, Reads};
use crate::clock::epoch;
use crate::json::{self, Value};
use std::cmp::Ordering;
use std::path::Path;

/// The JSON values of `f` before its first text that is not one (`jq -c 'objects' f || true`
/// keeps the objects among them); none when it cannot be read.
pub(super) fn prefix(f: &Path) -> Vec<Value> {
    let Ok(text) = crate::outcomes::read(f) else {
        return Vec::new();
    };
    json::values(&text)
}

/// `{k: {"7d": w(7), "28d": w(28)}}` for each key `w` returns, in its order, a null with its why.
pub(super) fn windows(w: impl Fn(i64) -> Reads) -> Obj {
    let (a, b) = (w(7), w(28));
    a.into_iter()
        .zip(b)
        .map(|((k, x), (_, y))| (k, Value::Obj(windows_of(x, y))))
        .collect()
}

/// One ask, as ask_kpi reads an `agent-ask list --all` line.
struct Ask {
    status: Option<String>,
    by: String,
    c: Option<i64>,
    a: Option<i64>,
    x: Option<i64>,
    chat: bool,
    batched: bool,
}

fn ask(line: &str) -> Option<Ask> {
    let f: Vec<&str> = line.split('\t').collect();
    let at = |i: usize| f.get(i).copied();
    let or = |i: usize| at(i).unwrap_or("");
    let c = or(11);
    (!c.is_empty()).then(|| Ask {
        status: at(3).map(String::from),
        by: or(17).into(),
        c: epoch(c),
        a: epoch(or(8)),
        x: epoch(or(13)),
        chat: or(23).starts_with("in session") || or(14).contains("replied in session"),
        // The daily batch's own test: an approval the judge levelled is listed there and answered
        // in that sitting, so it is no one-at-a-time touch.
        batched: crate::ask::list::batched(line),
    })
}

/// ask_kpi: human_answered_per_day, the human's touches a day on the asks that reach them one at
/// a time (answered by the human or in the asking session, outside the daily Decisions batch),
/// dated by answered_at, else closed_at; ask_wait_p90_min, the p90 minutes from post to answer or
/// close over the asks posted in the window, a pending one counted to now. A cancelled ask waited
/// on no one.
fn asks(text: &str, t: i64) -> Obj {
    let r: Vec<Ask> = text
        .split('\n')
        .filter(|l| !l.is_empty())
        .filter_map(ask)
        .collect();
    windows(|d| {
        let s = t - d * 86400;
        let touch = (r.iter())
            .filter(|a| !a.batched && (a.status.as_deref() == Some("answered") || a.chat))
            .filter(|a| a.by == "human" || a.by.is_empty())
            .filter_map(|a| a.a.or(a.x))
            .filter(|&e| e > s && e <= t)
            .count();
        let mut wait: Vec<f64> = (r.iter())
            .filter(|a| a.status.as_deref() != Some("cancelled"))
            .filter_map(|a| Some((a, a.c.filter(|&c| c > s && c <= t)?)))
            .map(|(a, c)| (a.a.or(a.x).unwrap_or(t).min(t) - c) as f64 / 60.0)
            .collect();
        wait.sort_by(f64::total_cmp);
        let p90 = match wait.len() {
            0 => Value::Null,
            n => Value::Num(wait[(n as f64 * 0.9).ceil() as usize - 1].round()),
        };
        vec![
            (
                "human_answered_per_day".into(),
                Ok(round_to(touch as f64 / d as f64, 1)),
            ),
            ("ask_wait_p90_min".into(), read(p90, "no ask was posted")),
        ]
    })
}

/// sandbox_kpi: of the named lanes that ran claude or codex in the window (calls.jsonl), the
/// percent whose newest call ran under a lane sandbox profile; none when the calls cannot be read.
fn sandbox(calls: &[Value], t: i64) -> Obj {
    let c: Vec<(&Value, bool, i64)> = (calls.iter())
        .filter(|r| matches!(r, Value::Obj(_)) && churn::set(r.at("agent")))
        .filter(|r| matches!(r.at("harness").as_str(), Some("claude" | "codex")))
        .filter_map(|r| {
            Some((
                r.at("agent"),
                churn::set(r.at("sandbox")),
                epoch(r.at("at").as_str()?)?,
            ))
        })
        .collect();
    windows(|d| {
        let mut w: Vec<&(&Value, bool, i64)> = c
            .iter()
            .filter(|x| x.2 > t - d * 86400 && x.2 <= t)
            .collect();
        w.sort_by(|x, y| json::cmp(x.0, y.0));
        let mut newest: Vec<(&Value, i64, bool)> = Vec::new();
        for &&(agent, sb, e) in &w {
            match newest.last_mut() {
                Some(n) if json::cmp(n.0, agent) == Ordering::Equal => {
                    if e >= n.1 {
                        *n = (agent, e, sb);
                    }
                }
                _ => newest.push((agent, e, sb)),
            }
        }
        let on = newest.iter().filter(|n| n.2).count();
        let pct = match newest.len() {
            0 => Value::Null,
            n => round_to(on as f64 * 100.0 / n as f64, 1),
        };
        let none = "no named lane ran claude or codex";
        vec![("sandboxed_lane_pct".into(), read(pct, none))]
    })
}

/// pool_kpi's value: the 7d then the 28d VictoriaMetrics answer's `-` series to 3 places, null
/// when it is not a number or there are no answers (no pool knob). A string in their place names the
/// file the knob is in, which did not read; none with any other answer that is no object.
fn pool(reads: &[Value]) -> Obj {
    if let Some(Value::Str(file)) = reads.first() {
        let lost = || Err(format!("unread: {file}, which names the idle pools"));
        let row = Value::Obj(windows_of(lost(), lost()));
        return vec![("pool_busy_share".into(), row)];
    }
    let odd = |v: &Value| !matches!(v, Value::Obj(_) | Value::Null);
    if reads.iter().any(odd) {
        return Vec::new();
    }
    let v = |i: usize| match reads.get(i).map(|r| r.at("-").as_f64()) {
        Some(Some(x)) if x.is_finite() => Ok(round_to(x, 3)),
        Some(_) => Err("unread: VictoriaMetrics gave no cc:pool_busy average".into()),
        None => Err("no idle pool is configured".into()),
    };
    vec![("pool_busy_share".into(), Value::Obj(windows_of(v(0), v(1))))]
}

/// What kpi_live reads: each input already gathered, `None` for one that could not be read.
pub struct Inputs {
    pub comms: Vec<Value>,
    pub judge: Vec<Value>,
    pub asks: Option<String>,
    pub calls: Option<Vec<Value>>,
    pub pool: Option<Vec<Value>>,
    pub close: Vec<Value>,
    pub churn: Option<Churn>,
    pub owners: Vec<Value>,
    pub unrecorded: Vec<Value>,
}

/// `jq -sc add` over a reader's objects: each key at its first place with its last value.
fn merge(o: &mut Obj, vals: &[Value], numbers_only: bool) {
    for v in vals {
        let Value::Obj(kv) = v else { continue };
        for (k, x) in kv {
            if !numbers_only || x.as_f64().is_some() {
                put(o, k, x.clone());
            }
        }
    }
}

/// kpi_live: the comms, judge, ask, sandbox, pool, churn, owners and unrecorded KPIs as one
/// object. owners keeps its number values (owner_debt, unowned), counted now.
pub fn report(i: &Inputs, t: i64) -> Value {
    let mut o = Obj::new();
    merge(&mut o, &i.comms, false);
    merge(&mut o, &i.judge, false);
    let parts = [
        i.asks.as_deref().map(|a| asks(a, t)).unwrap_or_default(),
        i.calls
            .as_deref()
            .map(|c| sandbox(c, t))
            .unwrap_or_default(),
        i.pool.as_deref().map(pool).unwrap_or_default(),
    ];
    for (k, v) in parts.into_iter().flatten() {
        put(&mut o, &k, v);
    }
    merge(&mut o, &i.close, false);
    for (k, v) in churn::live(i.churn.as_ref(), t) {
        put(&mut o, &k, v);
    }
    merge(&mut o, &i.owners, true);
    merge(&mut o, &i.unrecorded, false);
    Value::Obj(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_count_the_human_touches_and_the_wait() {
        let t = 1_796_741_527;
        let row = |status: &str, c: &str, a: &str, by: &str| {
            let mut f = vec![""; 34];
            (f[3], f[11], f[8], f[17], f[4]) = (status, c, a, by, "question");
            f.join("\t")
        };
        let text = [
            row(
                "answered",
                "2026-12-08T13:52:07Z",
                "2026-12-08T14:22:07Z",
                "human",
            ),
            row("pending", "2026-12-08T12:52:07Z", "", ""),
            row("cancelled", "2026-12-08T12:52:07Z", "", ""),
        ]
        .join("\n");
        let o = Value::Obj(asks(&text, t));
        assert_eq!(
            o.to_json(),
            r#"{"human_answered_per_day":{"7d":0.1,"28d":0},"ask_wait_p90_min":{"7d":120,"28d":120}}"#
        );
        assert_eq!(
            Value::Obj(asks("", t)).at("ask_wait_p90_min").to_json(),
            r#"{"7d":null,"28d":null,"why":{"7d":"no ask was posted","28d":"no ask was posted"}}"#
        );
    }

    #[test]
    fn asks_leave_a_levelled_approval_to_the_batch() {
        // ar-9620: the daily batch lists an approval the judge levelled below critical and the
        // human answers it there by name, so it is no touch; unlevelled or an audit, it is one.
        let t = 1_796_741_527;
        let row = |kind: &str, level: &str, audit: &str| {
            let mut f = vec![""; 34];
            (f[3], f[11], f[8], f[17], f[4]) = (
                "answered",
                "2026-12-08T13:52:07Z",
                "2026-12-08T14:22:07Z",
                "human",
                kind,
            );
            (f[32], f[33]) = (audit, level);
            f.join("\t")
        };
        let touches = |rows: &[String]| {
            Value::Obj(asks(&rows.join("\n"), t))
                .at("human_answered_per_day")
                .to_json()
        };
        let none = r#"{"7d":0,"28d":0}"#;
        assert_eq!(touches(&[row("approval", "repo", "")]), none);
        assert_eq!(touches(&[row("approval", "fleet", "")]), none);
        assert_eq!(touches(&[row("question", "self", "")]), none);
        // negative controls: the same answer is a touch when the batch does not carry its ask
        let one = r#"{"7d":0.1,"28d":0}"#;
        assert_eq!(touches(&[row("approval", "", "")]), one);
        assert_eq!(touches(&[row("approval", "critical", "")]), one);
        assert_eq!(touches(&[row("approval", "repo", "j1")]), one);
    }

    #[test]
    fn sandbox_reads_each_lanes_newest_call() {
        let t = 1_796_741_527;
        let calls: Vec<Value> = [
            r#"{"agent":"a","harness":"claude","at":"2026-12-08T10:00:00Z","sandbox":"lane"}"#,
            r#"{"agent":"a","harness":"claude","at":"2026-12-08T11:00:00Z"}"#,
            r#"{"agent":"b","harness":"codex","at":"2026-12-08T11:00:00Z","sandbox":"lane"}"#,
            r#"{"agent":"c","harness":"gemini","at":"2026-12-08T11:00:00Z"}"#,
        ]
        .iter()
        .filter_map(|s| json::parse(s))
        .collect();
        let o = Value::Obj(sandbox(&calls, t));
        assert_eq!(o.to_json(), r#"{"sandboxed_lane_pct":{"7d":50,"28d":50}}"#);
    }

    #[test]
    fn a_report_merges_in_kpi_live_order() {
        let obj = |s: &str| json::parse(s).unwrap();
        let mut i = Inputs {
            comms: vec![obj(r#"{"comms_x":1}"#), obj("5")],
            judge: vec![],
            asks: None,
            calls: None,
            pool: Some(vec![obj(r#"{"-":0.12345}"#), obj("{}")]),
            close: Vec::new(),
            churn: None,
            owners: vec![obj(r#"{"owner_debt":2,"note":"x"}"#)],
            unrecorded: vec![obj(r#"{"comms_x":3}"#)],
        };
        assert_eq!(
            report(&i, 0).to_json(),
            r#"{"comms_x":3,"pool_busy_share":{"7d":0.123,"28d":null,"why":{"28d":"unread: VictoriaMetrics gave no cc:pool_busy average"}},"owner_debt":2}"#
        );
        i.pool = Some(vec![obj(r#""classes.json""#)]);
        assert_eq!(
            report(&i, 0).at("pool_busy_share").to_json(),
            r#"{"7d":null,"28d":null,"why":{"7d":"unread: classes.json, which names the idle pools","28d":"unread: classes.json, which names the idle pools"}}"#
        );
    }
}
