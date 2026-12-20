//! status.sh's `stats --kick` summary (kick_lag_read's two jq programs, plan P217): how long a wake
//! waited for the start it led to, over every host's kick log, and the start rounds' phase seconds.
//! The read of each host's log (this machine's and each peer's over ssh, KICK_LOGS_SH) stays bash
//! glue; this is the summary of what it read.
//!
//! Its `fleet-dispatch store` op (cli.rs routes each call to this table):
//! kick-lag --days D --rounds F --host H [UNREAD...] < "<host> <kick log line>" lines
//!                                        the stats --kick object: the lag summary, the rounds of F as round_steps (status.sh)

use super::op::Ops;
use crate::bench::lead::index;
use crate::bench::sizes::pct;
use crate::call::{emit, need, whole, Call};
use crate::clock;
use crate::json::{self, Value};

pub(super) const OPS: &Ops = &[(
    "kick-lag",
    &["--days", "--rounds", "--host"],
    usize::MAX,
    kick_lag_op,
)];

/// One kick log line, as `capture("^(?<h>\\S+) \\[(?<ts>[^\\]]+)\\] outcome=(?<o>[A-Z]+) (?<msg>.*) \\[wake (?<w>[0-9]{10}) ")` read it.
#[derive(Debug, PartialEq)]
struct Line<'a> {
    h: &'a str,
    ts: &'a str,
    o: &'a str,
    msg: &'a str,
    w: i64,
}

fn line(l: &str) -> Option<Line<'_>> {
    let h_end = l.find(char::is_whitespace).filter(|&i| i > 0)?;
    let rest = l[h_end..].strip_prefix(" [")?;
    let ts_end = rest.find(']').filter(|&i| i > 0)?;
    let (ts, rest) = (&rest[..ts_end], rest[ts_end..].strip_prefix("] outcome=")?);
    let o_end = rest
        .find(|c: char| !c.is_ascii_uppercase())
        .filter(|&i| i > 0)?;
    let (o, rest) = (&rest[..o_end], rest[o_end..].strip_prefix(' ')?);
    // `.*` is greedy: the message runs to the last ` [wake <10 digits> ` of the line
    let hits: Vec<_> = rest.match_indices(" [wake ").collect();
    let w_at = hits.into_iter().rev().find(|(i, m)| {
        let d = rest.as_bytes().get(i + m.len()..i + m.len() + 11);
        d.is_some_and(|d| d[..10].iter().all(u8::is_ascii_digit) && d[10] == b' ')
    })?;
    let d = &rest[w_at.0 + 7..w_at.0 + 17];
    Some(Line {
        h: &l[..h_end],
        ts,
        o,
        msg: &rest[..w_at.0],
        w: d.parse().ok()?,
    })
}

/// `.msg | capture(" \\[kick (?<k>[0-9]{10})\\]$") | .k | tonumber`: the kick's begin a start line names.
fn kick_begin(msg: &str) -> Option<i64> {
    let head = msg.strip_suffix(']')?;
    let digits = head.get(head.len().checked_sub(10)?..)?;
    let lead = head.get(..head.len() - 10)?;
    (lead.ends_with(" [kick ") && digits.bytes().all(|b| b.is_ascii_digit()))
        .then(|| digits.parse().ok())
        .flatten()
}

fn nums(v: &[i64]) -> Vec<Value> {
    v.iter().map(|&n| Value::Num(n as f64)).collect()
}

/// `nearest($v; $p)` over a list that is already numbers.
fn near(v: &[Value], p: f64) -> Value {
    pct(v.iter().collect(), p)
}

fn p50_90(v: &[Value]) -> Value {
    Value::obj(vec![("p50_s", near(v, 0.5)), ("p90_s", near(v, 0.9))])
}

/// One log line as the lag program reads it: its time an epoch (None when it does not read), and
/// whether it names a start.
struct Ev<'a> {
    h: &'a str,
    t: Option<i64>,
    o: &'a str,
    w: i64,
    start: bool,
    msg: &'a str,
}

impl<'a> Ev<'a> {
    fn of(l: Line<'a>) -> Ev<'a> {
        Ev {
            h: l.h,
            t: clock::epoch(l.ts),
            o: l.o,
            w: l.w,
            start: l.msg.starts_with("kick: started queue item "),
            msg: l.msg,
        }
    }
}

/// kick_split: the starts whose line names its kick's begin, counted, and each one's lag split in
/// two, sorted: before the kick began (its begin minus the wake) and inside it (the line's time
/// minus the later of the two), each clamped at 0.
fn kick_split(st: &[&Ev]) -> (usize, Vec<i64>, Vec<i64>) {
    let split: Vec<(i64, &Ev)> = st
        .iter()
        .filter_map(|e| Some((kick_begin(e.msg)?, *e)))
        .collect();
    let mut before: Vec<i64> = split.iter().map(|(k, e)| (k - e.w).max(0)).collect();
    let mut inside: Vec<i64> = split
        .iter()
        .map(|(k, e)| (e.t.unwrap_or(0) - k.max(&e.w)).max(0))
        .collect();
    before.sort_unstable();
    inside.sort_unstable();
    (split.len(), before, inside)
}

/// The lag program: the joined log lines on stdin (`<host> [<ts>] outcome=... [wake <epoch> ...]`)
/// as the summary of the starts inside the last `days` days at `now`; `unread` names each host whose
/// logs did not read whole.
fn lag(log: &str, now: i64, days: i64, unread: &[String]) -> Value {
    let all: Vec<Ev> = log.split('\n').filter_map(line).map(Ev::of).collect();
    let from = now - days * 86400;
    // null >= $from is false in jq: a line whose time does not read is in no window
    let ev: Vec<&Ev> = all
        .iter()
        .filter(|e| e.t.is_some_and(|t| t >= from))
        .collect();
    let st: Vec<&Ev> = ev
        .iter()
        .copied()
        .filter(|e| e.o == "WORKED" && e.start)
        .collect();
    let mut lags: Vec<i64> = st.iter().map(|e| e.t.unwrap_or(0) - e.w).collect();
    lags.sort_unstable();
    let lag = nums(&lags);
    let mut wakes: Vec<i64> = ev.iter().map(|e| e.w).collect();
    wakes.sort_unstable();
    wakes.dedup();
    let covered = match all.iter().map(|e| e.w).min() {
        None => 0.0,
        Some(w) => ((now - w) as f64 / 86400.0 * 10.0).floor() / 10.0,
    };
    let mut hosts: Vec<(String, Value)> = Vec::new();
    for g in json::group_by(st.clone(), |e| Value::Str(e.h.to_string())) {
        hosts.push((g[0].h.to_string(), Value::Num(g.len() as f64)));
    }
    let (split, before, inside) = kick_split(&st);
    let full = covered >= days as f64 && unread.is_empty();
    Value::obj(vec![
        ("days", Value::Num(days as f64)),
        ("starts", Value::Num(lag.len() as f64)),
        ("p50_s", near(&lag, 0.5)),
        ("p90_s", near(&lag, 0.9)),
        ("p95_s", near(&lag, 0.95)),
        ("max_s", lag.last().cloned().unwrap_or(Value::Null)),
        (
            "over_60s",
            Value::Num(lags.iter().filter(|&&l| l > 60).count() as f64),
        ),
        ("wakes", Value::Num(wakes.len() as f64)),
        ("covered_days", Value::Num(covered)),
        ("hosts", Value::Obj(hosts)),
        (
            "unread",
            Value::Arr(unread.iter().map(|h| Value::Str(h.clone())).collect()),
        ),
        ("split_starts", Value::Num(split as f64)),
        ("before_kick", p50_90(&nums(&before))),
        ("in_kick", p50_90(&nums(&inside))),
        ("full_window", Value::Bool(full)),
    ])
}

/// `pct($v)`: the count and the nearest-rank p50 and p90 of the values, in jq's order.
fn pct_of(v: Vec<&Value>) -> Value {
    Value::obj(vec![
        ("n", Value::Num(v.len() as f64)),
        ("p50_s", pct(v.clone(), 0.5)),
        ("p90_s", pct(v, 0.9)),
    ])
}

/// `keys` of an object; any other value fails the program (null has no keys).
fn keys(v: &Value) -> Result<Vec<String>, String> {
    match v {
        Value::Obj(kv) => Ok(kv.iter().map(|(k, _)| k.clone()).collect()),
        _ => Err(format!("{} has no keys", v.to_json())),
    }
}

const PHASES: [&str; 6] = [
    "pick",
    "push_before",
    "launches",
    "finish",
    "push_after",
    "pull",
];

/// The rounds program over ROUND_STEPS_LOG's lines: the rounds of 2 or more starts in the last
/// `days` days at `now`; an Err is a line jq could not read through, which the bash answered with
/// `{"rounds": 0}`.
fn rounds(text: &str, now: i64, days: i64) -> Result<Value, String> {
    let from = now - days * 86400;
    let two = Value::Num(2.0);
    let mut r: Vec<Value> = Vec::new();
    for l in text.lines() {
        let Some(v) = json::parse(l) else { continue };
        let Value::Obj(_) = v else { continue };
        let t = match v.at("ts") {
            Value::Null => None,
            Value::Str(s) => clock::epoch(s),
            other => return Err(format!("{} is no time", other.to_json())),
        };
        if t.is_some_and(|t| t >= from) && json::cmp(v.at("starts"), &two).is_ge() {
            r.push(v);
        }
    }
    let outer: Vec<&Value> = r.iter().filter(|v| !v.at("nested").truthy()).collect();
    let mut phases = Vec::new();
    for p in PHASES {
        let vals = outer
            .iter()
            .map(|v| index(v.at("phases"), p))
            .collect::<Result<Vec<_>, _>>()?;
        phases.push((p.to_string(), pct_of(vals)));
    }
    let mut names: Vec<String> = Vec::new();
    for v in &r {
        names.extend(keys(v.at("launch"))?);
        names.extend(keys(v.at("pull"))?);
    }
    names.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
    names.dedup();
    let side = |h: &str, k: &str| -> Result<Value, String> {
        let mut vals = Vec::new();
        for v in &r {
            let x = index(v.at(k), h)?;
            if !matches!(x, Value::Null) {
                vals.push(x);
            }
        }
        Ok(pct_of(vals))
    };
    let mut hosts = Vec::new();
    for h in names {
        let entry = Value::obj(vec![
            ("launch", side(&h, "launch")?),
            ("pull", side(&h, "pull")?),
        ]);
        hosts.push((h, entry));
    }
    Ok(Value::obj(vec![
        ("rounds", Value::Num(outer.len() as f64)),
        (
            "total",
            pct_of(outer.iter().map(|v| v.at("secs")).collect()),
        ),
        ("phases", Value::Obj(phases)),
        ("hosts", Value::Obj(hosts)),
    ]))
}

/// The whole stats --kick object: the lag summary plus `round_steps`, the rounds of the log at
/// `rounds_log` (`{"rounds": 0}` when it is missing or does not read) and the host that wrote it.
fn summary(
    log: &str,
    rounds_log: Option<&str>,
    host: &str,
    now: i64,
    days: i64,
    unread: &[String],
) -> Value {
    let mut out = lag(log, now, days, unread);
    let mut steps = rounds_log
        .and_then(|t| rounds(t, now, days).ok())
        .unwrap_or_else(|| Value::obj(vec![("rounds", Value::Num(0.0))]));
    steps.put("host", Value::Str(host.to_string()));
    out.put("round_steps", steps);
    out
}

fn kick_lag_op(c: &Call) -> Result<i32, String> {
    let days: i64 = whole(c, "--days")?;
    let host = need(c, "--host")?;
    let rounds_log = std::fs::read(need(c, "--rounds")?)
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned());
    let log = String::from_utf8_lossy(&c.stdin_bytes()?).into_owned();
    let out = summary(
        &log,
        rounds_log.as_deref(),
        host,
        clock::now(),
        days,
        &c.words,
    );
    emit(out.to_json());
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_766_000_000;

    fn kline(h: &str, t: i64, o: &str, msg: &str, w: i64) -> String {
        format!(
            "{h} [{}] outcome={o} {msg} [wake {w} item-added x]",
            clock::utc_iso(t)
        )
    }

    fn pick(v: &Value, keys: &[&str]) -> String {
        let mut out = Vec::new();
        for k in keys {
            let mut x = v;
            for part in k.split('.') {
                x = x.at(part);
            }
            out.push(x.to_json());
        }
        out.join(",")
    }

    #[test]
    fn a_line_is_read_as_the_capture_reads_it() {
        let l = "ws [2026-12-20T10:00:00Z] outcome=WORKED kick: started queue item q [kick 1766000000] [wake 1765999000 why] [wake 1765999500 again]";
        let got = line(l).unwrap();
        assert_eq!(got.h, "ws");
        assert_eq!(got.o, "WORKED");
        // greedy: the last wake of the line is the one named
        assert_eq!(got.w, 1_765_999_500);
        assert!(got.msg.ends_with("[wake 1765999000 why]"));
        // NEGATIVE CONTROL: no wake, a 9-digit wake, no space after it, a lower-case outcome, no host
        assert_eq!(
            line("ws [t] outcome=WORKED started queue item nowake"),
            None
        );
        assert_eq!(line("ws [t] outcome=WORKED m [wake 176599900 x]"), None);
        assert_eq!(line("ws [t] outcome=WORKED m [wake 1765999000]"), None);
        assert_eq!(line("ws [t] outcome=worked m [wake 1765999000 x]"), None);
        assert_eq!(line(" [t] outcome=WORKED m [wake 1765999000 x]"), None);
    }

    #[test]
    fn kick_begin_reads_only_a_trailing_kick_field() {
        assert_eq!(
            kick_begin("kick: started queue item q1 [kick 1766000000]"),
            Some(1_766_000_000)
        );
        // NEGATIVE CONTROL: not at the end, short digits
        assert_eq!(kick_begin("kick: [kick 1766000000] started"), None);
        assert_eq!(kick_begin("kick: [kick 176600000]"), None);
    }

    #[test]
    fn the_lag_counts_starts_in_the_window_and_their_wakes() {
        // ten starts that waited 10..100 s, a NOOP, a start older than the window, a line with no wake
        let w = NOW - 3600;
        let mut log: Vec<String> = (1..=10)
            .map(|i| {
                kline(
                    "ws",
                    w + i * 10,
                    "WORKED",
                    &format!("kick: started queue item q{i}"),
                    w,
                )
            })
            .collect();
        log.push(kline(
            "ws",
            NOW - 3000,
            "NOOP",
            "kick: at the pace target",
            NOW - 3500,
        ));
        log.push(kline(
            "ws",
            NOW - 9 * 86400,
            "WORKED",
            "kick: started queue item old",
            NOW - 9 * 86400 - 400,
        ));
        log.push(format!(
            "ws [{}] outcome=WORKED started queue item nowake",
            clock::utc_iso(NOW - 100)
        ));
        let text = log.join("\n") + "\n";
        let v = lag(&text, NOW, 7, &[]);
        assert_eq!(
            pick(
                &v,
                &[
                    "starts",
                    "p50_s",
                    "p95_s",
                    "max_s",
                    "over_60s",
                    "wakes",
                    "covered_days",
                    "full_window",
                    "hosts"
                ]
            ),
            r#"10,50,100,100,4,2,9,true,{"ws":10}"#
        );
        let v = lag(&text, NOW, 30, &[]);
        assert_eq!(pick(&v, &["starts", "full_window"]), "11,false");
        // NEGATIVE CONTROL: an unread host keeps the window short however long it reaches
        let v = lag(&text, NOW, 7, &["peer".to_string()]);
        assert_eq!(pick(&v, &["full_window", "unread"]), r#"false,["peer"]"#);
    }

    #[test]
    fn no_log_is_no_starts_and_no_window() {
        let v = lag("", NOW, 7, &[]);
        assert_eq!(
            pick(&v, &["starts", "p50_s", "max_s", "covered_days"]),
            "0,null,null,0"
        );
    }

    #[test]
    fn the_split_is_cut_at_the_kicks_begin() {
        let (w, k) = (NOW - 3600, NOW - 3300);
        let text = [
            kline(
                "ws",
                k + 40,
                "WORKED",
                &format!("kick: started queue item q1 [kick {k}]"),
                w,
            ),
            kline("ws", w + 100, "WORKED", "kick: started queue item q0", w),
            kline(
                "ws",
                k + 5,
                "NOOP",
                &format!("kick: at the pace target [kick {k}]"),
                w,
            ),
        ]
        .join("\n");
        let v = lag(&text, NOW, 7, &[]);
        assert_eq!(
            pick(
                &v,
                &[
                    "starts",
                    "split_starts",
                    "before_kick.p50_s",
                    "in_kick.p90_s",
                    "max_s"
                ]
            ),
            "2,1,300,40,340"
        );
        // a wake inside the kick waited for no begin: all of its lag is in_kick
        let text = kline(
            "ws",
            k + 90,
            "WORKED",
            &format!("kick: started queue item q2 [kick {k}]"),
            k + 60,
        );
        let v = lag(&text, NOW, 7, &[]);
        assert_eq!(
            pick(&v, &["split_starts", "before_kick.p50_s", "in_kick.p50_s"]),
            "1,0,30"
        );
    }

    #[test]
    fn rounds_keep_two_start_rounds_and_leave_nested_ones_out_of_the_phases() {
        let ts = clock::utc_iso(NOW - 60);
        let log = [
            format!(r#"{{"ts":"{ts}","starts":2,"secs":10,"phases":{{"pick":1,"pull":3}},"launch":{{"b":4,"a":2}},"pull":{{"a":1}}}}"#),
            format!(r#"{{"ts":"{ts}","starts":3,"secs":30,"nested":true,"phases":{{"pick":9}},"launch":{{"a":6}},"pull":{{}}}}"#),
            format!(r#"{{"ts":"{ts}","starts":1,"secs":99,"phases":{{}},"launch":{{}},"pull":{{}}}}"#),
            r#"{"ts":"2020-01-01T00:00:00Z","starts":5,"secs":99,"launch":{},"pull":{}}"#.to_string(),
            "not json".to_string(),
        ]
        .join("\n");
        let v = rounds(&log, NOW, 1).unwrap();
        assert_eq!(
            pick(
                &v,
                &["rounds", "total", "phases.pick", "phases.finish.n", "hosts"]
            ),
            r#"1,{"n":1,"p50_s":10,"p90_s":10},{"n":1,"p50_s":1,"p90_s":1},1,{"a":{"launch":{"n":2,"p50_s":2,"p90_s":6},"pull":{"n":1,"p50_s":1,"p90_s":1}},"b":{"launch":{"n":1,"p50_s":4,"p90_s":4},"pull":{"n":0,"p50_s":null,"p90_s":null}}}"#
        );
        // NEGATIVE CONTROL: a round with no launch object fails the program, as `keys` of null did
        let bad = format!(r#"{{"ts":"{ts}","starts":2,"secs":1,"pull":{{}}}}"#);
        assert!(rounds(&bad, NOW, 1).is_err());
        let s = summary("", Some(&bad), "ws", NOW, 1, &[]);
        assert_eq!(s.at("round_steps").to_json(), r#"{"rounds":0,"host":"ws"}"#);
        let s = summary("", None, "ws", NOW, 1, &[]);
        assert_eq!(s.at("round_steps").to_json(), r#"{"rounds":0,"host":"ws"}"#);
    }
}
