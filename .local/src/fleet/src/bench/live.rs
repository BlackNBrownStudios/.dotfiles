//! fleet-bench's live KPIs (lib/kpi.sh kpi_live): the ask, startup, sandbox, pool and churn
//! windows, merged in kpi_live's order with the objects the comms, judge, owners and parity
//! readers print. Each prints what the jq it replaced printed, byte for byte.

use super::churn::{self, Churn};
use super::kpi::{in_win, median, put, round_to, Obj};
use super::outcomes;
use super::startup::starts;
use crate::clock;
use crate::json::{self, Value};
use std::cmp::Ordering;
use std::path::Path;

/// fmt.sh JQ_EPOCH's `epoch` on a string: `fromdateiso8601` of its first 19 characters and a `Z`,
/// less the first `+hh:mm` or `-hhmm` offset after them; `None` for "" or a head that does not
/// parse. jq_epoch cuts a `.digits`, which `epoch` does not, so a head holding one is `None`.
pub(super) fn epoch(s: &str) -> Option<i64> {
    if s.is_empty() {
        return None;
    }
    let head: String = s.chars().take(19).chain(['Z']).collect();
    let b = head.as_bytes();
    if b.windows(2).any(|w| w[0] == b'.' && w[1].is_ascii_digit()) {
        return None;
    }
    let rest: Vec<char> = s.chars().skip(19).collect();
    Some(clock::jq_epoch(&head)? - offset(&rest))
}

/// `capture("(?<s>[+-])(?<h>[0-9]{2}):?(?<m>[0-9]{2})")` on `r`, as seconds east; 0 with no match.
fn offset(r: &[char]) -> i64 {
    let dig = |i: usize| r.get(i).and_then(|c| c.to_digit(10)).map(i64::from);
    let two = |i: usize| Some(dig(i)? * 10 + dig(i + 1)?);
    for (i, c) in r.iter().enumerate() {
        let sign = match c {
            '+' => 1,
            '-' => -1,
            _ => continue,
        };
        let Some(h) = two(i + 1) else { continue };
        let m = (r.get(i + 3) == Some(&':'))
            .then(|| two(i + 4))
            .flatten()
            .or_else(|| two(i + 3));
        if let Some(m) = m {
            return sign * (h * 3600 + m * 60);
        }
    }
    0
}

/// The JSON values of `f` before its first text that is not one (`jq -c 'objects' f || true`
/// keeps the objects among them); none when it cannot be read.
pub(super) fn prefix(f: &Path) -> Vec<Value> {
    let Ok(text) = outcomes::read(f) else {
        return Vec::new();
    };
    json::stream(&text)
        .map_while(Result::ok)
        .map(|(v, _)| v)
        .collect()
}

/// `{k: {"7d": w(7), "28d": w(28)}}` for each key `w` returns, in its order.
pub(super) fn windows(w: impl Fn(i64) -> Obj) -> Obj {
    let (a, b) = (w(7), w(28));
    a.into_iter()
        .zip(b)
        .map(|((k, x), (_, y))| (k, Value::Obj(vec![("7d".into(), x), ("28d".into(), y)])))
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
                round_to(touch as f64 / d as f64, 1),
            ),
            ("ask_wait_p90_min".into(), p90),
        ]
    })
}

/// startup_kpi: the median ms from a process start to the turn-1 context over the starts in the
/// window, all sessions (a headless start is as slow as a human one).
fn startup(rows: &[Value], t: i64) -> Obj {
    let st = starts(rows);
    windows(|d| {
        let w = (st.iter())
            .filter(|r| in_win(r.at("epoch"), t - d * 86400, t))
            .map(|r| r.at("ready_ms"))
            .collect();
        vec![("startup_ready_ms_p50".into(), median(w))]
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
        vec![("sandboxed_lane_pct".into(), pct)]
    })
}

/// pool_kpi's value: the 7d then the 28d VictoriaMetrics answer's `-` series to 3 places, null
/// when it is not a number; none with no answers (no pool knob) or one jq could not index.
fn pool(reads: &[Value]) -> Obj {
    if reads.is_empty()
        || reads
            .iter()
            .any(|v| !matches!(v, Value::Obj(_) | Value::Null))
    {
        return Vec::new();
    }
    let v = |i: usize| match reads.get(i).and_then(|r| r.at("-").as_f64()) {
        Some(x) if x.is_finite() => round_to(x, 3),
        _ => Value::Null,
    };
    vec![(
        "pool_busy_share".into(),
        Value::Obj(vec![("7d".into(), v(0)), ("28d".into(), v(1))]),
    )]
}

/// What kpi_live reads: each input already gathered, `None` for one that could not be read.
pub struct Inputs {
    pub comms: Vec<Value>,
    pub judge: Vec<Value>,
    pub asks: Option<String>,
    pub starts: Vec<Value>,
    pub calls: Option<Vec<Value>>,
    pub pool: Option<Vec<Value>>,
    pub close: Vec<Value>,
    pub churn: Option<Churn>,
    pub owners: Vec<Value>,
    pub parity: Vec<Value>,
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

/// kpi_live: the comms, judge, ask, startup, sandbox, pool, churn, owners and parity KPIs as one
/// object. owners keeps its number values (owner_debt, unowned), counted now.
pub fn report(i: &Inputs, t: i64) -> Value {
    let mut o = Obj::new();
    merge(&mut o, &i.comms, false);
    merge(&mut o, &i.judge, false);
    let parts = [
        i.asks.as_deref().map(|a| asks(a, t)).unwrap_or_default(),
        startup(&i.starts, t),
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
    merge(&mut o, &i.parity, false);
    Value::Obj(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_reads_an_offset_as_jq_epoch_does() {
        for (s, want) in [
            ("2026-12-08T14:52:07Z", Some(1_796_741_527)),
            ("2026-12-08T14:52:07+00:00", Some(1_796_741_527)),
            ("2026-12-08T06:52:07-08:00", Some(1_796_741_527)),
            ("2026-12-08T06:52:07-0800", Some(1_796_741_527)),
            ("2026-12-08T06:52:07.123-08:00", Some(1_796_741_527)),
            ("2026-12-08T14:52:07", Some(1_796_741_527)),
            ("2026-12-08", None),
            ("", None),
            ("nope", None),
        ] {
            assert_eq!(epoch(s), want, "{s:?}");
        }
    }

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
            r#"{"7d":null,"28d":null}"#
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
        let i = Inputs {
            comms: vec![obj(r#"{"comms_x":1}"#), obj("5")],
            judge: vec![],
            asks: None,
            starts: vec![],
            calls: None,
            pool: Some(vec![obj(r#"{"-":0.12345}"#), obj("{}")]),
            close: Vec::new(),
            churn: None,
            owners: vec![obj(r#"{"owner_debt":2,"note":"x"}"#)],
            parity: vec![obj(r#"{"comms_x":3}"#)],
        };
        assert_eq!(
            report(&i, 0).to_json(),
            r#"{"comms_x":3,"startup_ready_ms_p50":{"7d":null,"28d":null},"pool_busy_share":{"7d":0.123,"28d":null},"owner_debt":2}"#
        );
    }
}
