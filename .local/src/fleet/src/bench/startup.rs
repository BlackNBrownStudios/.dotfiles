//! fleet-bench startup (lib/kpi.sh cmd_startup): Claude Code start times over the last
//! startup_rolling_n (20) starts, the medians of ready, process and hook ms, each hook phase and
//! each MCP server's spawn, and a status the claude-startup watch exits on. Prints what the jq it
//! replaced printed, byte for byte.

use super::kpi::{median, put, Obj};
use crate::clock;
use crate::json::{self, Value};
use std::cmp::Ordering;

/// The SessionStart rows of a process start with a ready time.
pub(super) fn starts(rows: &[Value]) -> Vec<&Value> {
    (rows.iter())
        .filter(|r| {
            r.at("source").as_str() == Some("startup") && r.at("ready_ms").as_f64().is_some()
        })
        .collect()
}

/// `p50(f)`: the median of the numbers, rounded; null with none.
fn p50<'a>(v: impl Iterator<Item = &'a Value>) -> Value {
    match median(v.filter(|x| x.as_f64().is_some()).collect()).as_f64() {
        Some(m) => Value::Num(m.round()),
        None => Value::Null,
    }
}

/// `p50by`: the p50 of each key's values, in key order; `None` for a key jq cannot make one of.
fn p50by<'a>(pairs: Vec<(&'a Value, &'a Value)>) -> Option<Value> {
    let mut keys: Vec<&Value> = pairs.iter().map(|p| p.0).collect();
    keys.sort_by(|a, b| json::cmp(a, b));
    keys.dedup_by(|a, b| json::cmp(a, b) == Ordering::Equal);
    let mut o = Obj::new();
    for k in keys {
        let vals = (pairs.iter())
            .filter(|p| json::cmp(p.0, k) == Ordering::Equal)
            .map(|p| p.1);
        put(&mut o, k.as_str()?, p50(vals));
    }
    Some(Value::Obj(o))
}

/// The `hook.phase` keys of the window's hooks, each with its ms.
fn phases(w: &[&Value]) -> Vec<(Value, Value)> {
    let mut out = Vec::new();
    for r in w {
        for h in hooks(r.at("hooks")) {
            let name = h.at("name").text();
            if let Value::Obj(kv) = h.at("phases") {
                out.extend(
                    kv.iter()
                        .map(|(k, v)| (Value::Str(format!("{name}.{k}")), v.clone())),
                );
            }
        }
    }
    out
}

/// `.[]?`: an array's items, an object's values.
fn hooks(v: &Value) -> Vec<&Value> {
    match v {
        Value::Obj(kv) => kv.iter().map(|(_, x)| x).collect(),
        v => v.items().iter().collect(),
    }
}

/// The start index of jq's `.[-$n:]` over `len` items: `floor(-n)`, from the end when negative,
/// clamped to the array.
fn last_from(len: usize, n: f64) -> usize {
    let s = (-n).floor();
    let i = if s < 0.0 { len as f64 + s } else { s };
    i.clamp(0.0, len as f64) as usize
}

/// cmd_startup's JSON over every SessionStart row; `None` where its jq failed.
pub fn report(rows: &[Value], lim: &Value, t: i64) -> Option<Value> {
    let n = lim.or("startup_rolling_n", &Value::Num(20.0)).clone();
    let stale = lim.or("startup_stale_h", &Value::Num(48.0)).clone();
    let max = lim.at("startup_ready_ms_p50_max").clone();
    let all = starts(rows);
    let w = &all[last_from(all.len(), n.as_f64()?)..];
    let ready = p50(w.iter().map(|r| r.at("ready_ms")));
    let newest = rows.last().map_or(Value::Null, |r| r.at("epoch").clone());
    let ph = phases(w);
    let mcp: Vec<(&Value, &Value)> = (w.iter())
        .flat_map(|r| hooks(r.at("mcp")))
        .map(|m| (m.at("name"), m.at("spawn_ms")))
        .collect();
    let cutoff = Value::Num(t as f64 - stale.as_f64()? * 3600.0);
    let last_start = rows
        .iter()
        .rev()
        .find(|r| r.at("source").as_str() == Some("startup"));
    let status = if newest == Value::Null || json::cmp(&newest, &cutoff) == Ordering::Less {
        "stale"
    } else if last_start.and_then(|r| r.at("ready_ms").as_f64()).is_none() {
        "blind"
    } else if max != Value::Null && json::cmp(&ready, &max) == Ordering::Greater {
        "past"
    } else {
        "ok"
    };
    Some(Value::Obj(vec![
        ("starts".into(), Value::Num(w.len() as f64)),
        ("newest_epoch".into(), newest),
        ("ready_ms_p50".into(), ready),
        (
            "process_ms_p50".into(),
            p50(w.iter().map(|r| r.at("process_ms"))),
        ),
        ("hook_ms_p50".into(), p50(w.iter().map(|r| r.at("hook_ms")))),
        (
            "phases_p50".into(),
            p50by(ph.iter().map(|(k, v)| (k, v)).collect())?,
        ),
        ("mcp_spawn_ms_p50".into(), p50by(mcp)?),
        ("threshold".into(), max),
        ("window".into(), n),
        ("stale_h".into(), stale),
        ("status".into(), Value::Str(status.into())),
    ]))
}

/// `s`: ms as seconds to 2 places, `-` for none.
fn secs(v: &Value) -> String {
    match v.as_f64() {
        Some(ms) => format!("{}s", json::num((ms / 1000.0 * 100.0).round() / 100.0)),
        None => "-".into(),
    }
}

/// startup's line; `None` where its jq failed (a phase with no p50, which `sort_by(-.value)`
/// cannot negate).
pub fn text(j: &Value) -> Option<String> {
    let line = match j.at("status").as_str() {
        Some("stale") => match j.at("newest_epoch").as_f64() {
            None => "startup: no Claude Code start recorded, is startup-telemetry.sh deployed?".into(),
            Some(e) => format!(
                "startup: no Claude Code start recorded in {}h (newest {})",
                j.at("stale_h").text(),
                clock::utc_z(e as i64)
            ),
        },
        Some("blind") => {
            "startup: rows are written but the newest start has no ready time: is its claude process found?".into()
        }
        _ => ok_line(j)?,
    };
    Some(line + "\n")
}

fn ok_line(j: &Value) -> Option<String> {
    let th = j.at("threshold");
    let mut s = format!(
        "startup: ready p50 {} over the last {} starts",
        secs(j.at("ready_ms_p50")),
        j.at("starts").text()
    );
    s += &match (th, j.at("status").as_str()) {
        (Value::Null, _) => ", no startup_ready_ms_p50_max".into(),
        (_, Some("past")) => format!(", past startup_ready_ms_p50_max {}", secs(th)),
        _ => format!(" (max {})", secs(th)),
    };
    s += &format!(
        ": process {}, hooks {}",
        secs(j.at("process_ms_p50")),
        secs(j.at("hook_ms_p50"))
    );
    let mut ph: Vec<&(String, Value)> = match j.at("phases_p50") {
        Value::Obj(kv) => kv.iter().collect(),
        _ => Vec::new(),
    };
    if ph.iter().any(|(_, v)| v.as_f64().is_none()) {
        return None;
    }
    ph.sort_by(|a, b| {
        let neg = |v: &Value| -v.as_f64().unwrap_or(0.0);
        neg(&a.1).total_cmp(&neg(&b.1))
    });
    let top: Vec<String> = ph
        .iter()
        .take(3)
        .map(|(k, v)| format!("{k} {}", secs(v)))
        .collect();
    if !top.is_empty() {
        s += &format!(" ({})", top.join(", "));
    }
    if let Value::Obj(kv) = j.at("mcp_spawn_ms_p50") {
        let m: Vec<String> = kv.iter().map(|(k, v)| format!("{k} {}", secs(v))).collect();
        if !m.is_empty() {
            s += &format!(", mcp spawn {}", m.join(", "));
        }
    }
    Some(s)
}

/// `--check`'s exit: 0 ok, 1 past the threshold, 2 stale or blind.
pub fn code(j: &Value) -> i32 {
    match j.at("status").as_str() {
        Some("ok") => 0,
        Some("past") => 1,
        _ => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(lines: &[&str]) -> Vec<Value> {
        lines.iter().filter_map(|s| json::parse(s)).collect()
    }

    #[test]
    fn a_report_reads_the_window_and_its_status() {
        let t = 1_796_741_527;
        let r = rows(&[
            r#"{"source":"startup","epoch":1796741000,"ready_ms":4000,"process_ms":1000,"hook_ms":2000,"hooks":[{"name":"pre","phases":{"a":1500,"b":10}}],"mcp":[{"name":"x","spawn_ms":300}]}"#,
            r#"{"source":"startup","epoch":1796741100,"ready_ms":6000,"process_ms":1200,"hook_ms":2200}"#,
        ]);
        let lim = json::parse(r#"{"startup_ready_ms_p50_max":4500}"#).unwrap();
        let j = report(&r, &lim, t).unwrap();
        assert_eq!(
            j.to_json(),
            r#"{"starts":2,"newest_epoch":1796741100,"ready_ms_p50":5000,"process_ms_p50":1100,"hook_ms_p50":2100,"phases_p50":{"pre.a":1500,"pre.b":10},"mcp_spawn_ms_p50":{"x":300},"threshold":4500,"window":20,"stale_h":48,"status":"past"}"#
        );
        assert_eq!(code(&j), 1);
        assert_eq!(
            text(&j).unwrap(),
            "startup: ready p50 5s over the last 2 starts, past startup_ready_ms_p50_max 4.5s: process 1.1s, hooks 2.1s (pre.a 1.5s, pre.b 0.01s), mcp spawn x 0.3s\n"
        );
    }

    #[test]
    fn the_window_slices_as_jqs_last_n_does() {
        // jq -nc '[1,2,3,4,5,6,7] | .[-$n:]' for each n
        for (n, from) in [
            (2.0, 5),
            (0.0, 0),
            (-5.0, 5),
            (2.5, 4),
            (-2.5, 2),
            (9.0, 0),
            (-9.0, 7),
        ] {
            assert_eq!(last_from(7, n), from, "n={n}");
        }
    }

    #[test]
    fn no_row_is_stale_and_a_start_with_no_ready_time_is_blind() {
        let j = report(&[], &Value::Obj(vec![]), 100).unwrap();
        assert_eq!(code(&j), 2);
        assert_eq!(
            text(&j).unwrap(),
            "startup: no Claude Code start recorded, is startup-telemetry.sh deployed?\n"
        );
        let r = rows(&[r#"{"source":"startup","epoch":100}"#]);
        let j = report(&r, &Value::Obj(vec![]), 100).unwrap();
        assert_eq!(j.at("status").as_str(), Some("blind"));
    }

    #[test]
    fn a_phase_with_no_p50_prints_no_line_as_its_jq_did() {
        let r = rows(&[
            r#"{"source":"startup","epoch":100,"ready_ms":4000,"hooks":[{"name":"pre","phases":{"a":"x"}}]}"#,
        ]);
        let j = report(&r, &Value::Obj(vec![]), 100).unwrap();
        assert_eq!(j.at("phases_p50").to_json(), r#"{"pre.a":null}"#);
        assert_eq!(text(&j), None);
        assert_eq!(code(&j), 0);
    }
}
