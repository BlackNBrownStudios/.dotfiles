//! `fleet-bench throughput`'s report (forecast.sh's `cmd_throughput`): the window, the local runs,
//! merges per hour by repo, each CI pool's waiting and running jobs with the exporter's 24h wait
//! quantiles, and the hosts' load per core. The reads (the snapshot, the merge rows, the run
//! ledger, the queue-wait answer) stay bash; this keeps the jq that joined them.

use super::flow::hm;
use super::prom::nest;
use super::scorecard::run_rows;
use super::vals::round1;
use crate::json::{self, cmp, num, Value};
use std::cmp::Ordering;

/// What the report reads: the window's ends (epoch seconds), whether `--to` set its end, the
/// snapshot (null unread), the merge rows, the run ledger's rows in the window (none when the
/// ledger is missing), and the exporter's queue-wait answer.
pub struct Reads<'a> {
    pub from: f64,
    pub to: f64,
    pub live: bool,
    pub snap: &'a Value,
    pub merges: &'a str,
    pub runs: Option<&'a str>,
    pub queue: &'a Value,
}

/// JQ_LIB's `dur`: seconds as hours past an hour, else minutes.
fn dur(v: &Value) -> String {
    let x = v.f();
    if x >= 3600.0 {
        format!("{}h", num(round1(x / 3600.0)))
    } else {
        format!("{}m", num((x / 60.0).round()))
    }
}

fn gt0(v: &Value) -> bool {
    cmp(v, &Value::Num(0.0)) == Ordering::Greater
}

/// `.data.result[] | [.metric.pool, .metric.quantile, .value[1]] | @tsv`, read back as
/// `{pool: {quantile: value}}`. A row the answer cannot give ends the rows, as jq's error ended
/// its output; a value that reads as no number fails the report, as its `tonumber` did.
pub fn waits(ans: &Value) -> Result<Value, String> {
    let mut out = Vec::new();
    let Value::Arr(rows) = ans.at("data").at("result") else {
        return Ok(nest(out));
    };
    for r in rows {
        let m = r.at("metric");
        let v = match r.at("value") {
            Value::Arr(a) => a.get(1).cloned().unwrap_or(Value::Null),
            Value::Null => Value::Null,
            _ => break,
        };
        let cells: Result<Vec<String>, String> = [m.at("pool"), m.at("quantile"), &v]
            .into_iter()
            .map(json::tsv_cell)
            .collect();
        let Ok(cells) = cells else { break };
        let n = json::tonumber(&cells[2])
            .ok_or_else(|| format!("{:?} cannot be parsed as a number", cells[2]))?;
        let [a, b, _]: [String; 3] = cells
            .try_into()
            .map_err(|_| "a row has three cells".to_string())?;
        out.push((a, b, n));
    }
    Ok(nest(out))
}

/// The keys of an object with a value past 0.
fn live_keys(v: &Value) -> Vec<String> {
    match v {
        Value::Obj(kv) => kv
            .iter()
            .filter(|(_, x)| gt0(x))
            .map(|(k, _)| k.clone())
            .collect(),
        _ => Vec::new(),
    }
}

fn runs_line(runs: Option<&str>, h: f64) -> String {
    let Some(text) = runs else {
        return "local runs unread: the run ledger is missing on this host".into();
    };
    let runs = run_rows(text);
    if runs.is_empty() {
        return "local runs: none recorded".into();
    }
    let n = runs.len() as f64;
    let bad: Vec<_> = runs.iter().filter(|r| !r.passed).collect();
    let all_s: f64 = runs.iter().map(|r| r.s).sum();
    let bad_s: f64 = bad.iter().map(|r| r.s).sum();
    format!(
        "local runs: {}/h, {}% not passed, editor {}h, of which on runs not passed {}h",
        num(round1(n / h)),
        num((bad.len() as f64 * 100.0 / n).round()),
        num(round1(all_s / 3600.0)),
        num(round1(bad_s / 3600.0))
    )
}

fn merge_lines(text: &str, a: f64, b: f64, h: f64, out: &mut Vec<String>) -> Result<(), String> {
    let rows: Vec<Vec<&str>> = text
        .split('\n')
        .filter(|l| !l.is_empty())
        .map(|l| l.split('\t').collect())
        .collect();
    let mut unread: Vec<String> = rows
        .iter()
        .filter_map(|r| r[0].strip_prefix('!').map(String::from))
        .collect();
    unread.sort();
    unread.dedup();
    let mut seen: Vec<(&str, usize)> = Vec::new();
    for r in rows.iter().filter(|r| !r[0].starts_with('!')) {
        let at = r
            .get(1)
            .and_then(|x| json::tonumber(x))
            .and_then(|x| x.as_f64())
            .ok_or_else(|| format!("merge row {:?} has no epoch", r.join("\t")))?;
        if at > a && at <= b {
            match seen.iter_mut().find(|(k, _)| *k == r[0]) {
                Some(s) => s.1 += 1,
                None => seen.push((r[0], 1)),
            }
        }
    }
    seen.sort_by(|x, y| x.0.as_bytes().cmp(y.0.as_bytes()));
    out.push(if !seen.is_empty() {
        let each = seen
            .iter()
            .map(|(k, n)| format!("{k} {}", num(round1(*n as f64 / h))));
        format!("merges/h: {}", each.collect::<Vec<_>>().join(", "))
    } else if !unread.is_empty() {
        "merges: none in the repos read".into()
    } else {
        "merges: none".into()
    });
    if unread == ["project-map"] {
        out.push("merges unread: the project map is unreadable".into());
    } else if !unread.is_empty() {
        out.push(format!(
            "merges unread (no mapped repo, or no clone here that fetches): {}",
            unread.join(", ")
        ));
    }
    Ok(())
}

/// Both 24h quantiles of a pool's wait, when the exporter has them.
fn quantiles(wait: &Value, p: &str) -> Option<String> {
    let w = wait.at(p);
    let (a, b) = (w.at("0.5"), w.at("0.9"));
    (!matches!(a, Value::Null) && !matches!(b, Value::Null))
        .then(|| format!("finished jobs waited p50 {}, p90 {} (24h)", dur(a), dur(b)))
}

fn pool_lines(s: &Value, at: &str, wait: &Value, pools: &[String], out: &mut Vec<String>) {
    let zero = Value::Num(0.0);
    let m = |k: &str| s.at(k);
    for p in pools {
        let mut l = format!(
            "pool {p}: {at} {} waiting",
            m("cc:pool_waiting").or(p, &zero).text()
        );
        let busy = m("cc:pool_busy");
        if gt0(m("cc:pool_slots").or(p, &zero)) || busy.get(p).is_some() {
            l += &format!(", {} running", busy.or(p, &zero).text());
        }
        let old = m("cc:pool_oldest_wait_seconds").at(p);
        if old.truthy() {
            l += &format!(", oldest {}", dur(old));
        }
        if let Some(q) = quantiles(wait, p) {
            l += &format!("; {q}");
        }
        out.push(l);
    }
    let cores = m("cc:host_cores");
    let mut load: Vec<(&str, f64)> = match m("cc:host_load1") {
        Value::Obj(kv) => kv
            .iter()
            .filter(|(k, _)| gt0(cores.or(k, &zero)))
            .map(|(k, v)| (k.as_str(), v.f() / cores.at(k).f()))
            .filter(|(_, v)| *v >= 0.5)
            .collect(),
        _ => Vec::new(),
    };
    load.sort_by(|x, y| y.1.partial_cmp(&x.1).unwrap_or(Ordering::Equal));
    out.push(format!(
        "hosts, load per core: {}",
        if load.is_empty() {
            "all under 0.5x".to_string()
        } else {
            let each = load
                .iter()
                .map(|(k, v)| format!("{k} {}x", num(round1(*v))));
            each.collect::<Vec<_>>().join(", ")
        }
    ));
}

/// The report, newline-ended.
pub fn text(r: &Reads) -> Result<String, String> {
    let h = (r.to - r.from) / 3600.0;
    let at = if r.live {
        "now".to_string()
    } else {
        format!("at {}", hm(&Value::Num(r.to)))
    };
    let wait = waits(r.queue)?;
    let s = r.snap;
    let mut pools: Vec<String> = [
        "cc:pool_slots",
        "cc:pool_waiting",
        "cc:pool_busy",
        "cc:pool_done_24h",
    ]
    .iter()
    .flat_map(|k| live_keys(s.at(k)))
    .collect();
    pools.sort_by(|x, y| x.as_bytes().cmp(y.as_bytes()));
    pools.dedup();
    let mut out = vec![
        format!(
            "window: {} -> {} ({}h)",
            hm(&Value::Num(r.from)),
            hm(&Value::Num(r.to)),
            num(round1(h))
        ),
        runs_line(r.runs, h),
    ];
    merge_lines(r.merges, r.from, r.to, h, &mut out)?;
    if matches!(s, Value::Null) {
        out.push("pool and hosts: prometheus unreadable".into());
    } else {
        pool_lines(s, &at, &wait, &pools, &mut out);
    }
    if let Value::Obj(kv) = &wait {
        let mut keys: Vec<&String> = kv.iter().map(|(k, _)| k).collect();
        keys.sort_by(|x, y| x.as_bytes().cmp(y.as_bytes()));
        keys.dedup();
        for p in keys.into_iter().filter(|p| !pools.contains(p)) {
            if let Some(q) = quantiles(&wait, p) {
                out.push(format!("wait {p}: {q}"));
            }
        }
    }
    Ok(out.join("\n") + "\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;

    fn v(s: &str) -> Value {
        parse(s).unwrap()
    }

    #[test]
    fn report_joins_its_reads() {
        let snap = v(
            r#"{"cc:pool_slots":{"lin":4,"mac":0},"cc:pool_waiting":{"lin":2,"hosted":3},"cc:pool_busy":{"lin":1},
            "cc:pool_oldest_wait_seconds":{"lin":5400},"cc:host_load1":{"a":4,"b":1,"c":9},"cc:host_cores":{"a":4,"b":8,"c":6}}"#,
        );
        let queue = v(
            r#"{"data":{"result":[{"metric":{"pool":"lin","quantile":"0.5"},"value":[1,"120"]},
            {"metric":{"pool":"lin","quantile":"0.9"},"value":[1,"7200"]},{"metric":{"pool":"gate","quantile":"0.5"},"value":[1,"60"]},
            {"metric":{"pool":"gate","quantile":"0.9"},"value":[1,"90"]}]}}"#,
        );
        let merges = "!ghost\t0\nrepo-b\t150\nrepo-a\t200\nrepo-b\t7300\nrepo-a\t99999";
        let runs = "100\t40\tpass\t\t\tmain\tr\n200\t20\tfail\t\t\tmain\tr\n";
        let r = Reads {
            from: 100.0,
            to: 7300.0,
            live: true,
            snap: &snap,
            merges,
            runs: Some(runs),
            queue: &queue,
        };
        let t = text(&r).unwrap();
        let body: Vec<&str> = t.lines().skip(1).collect();
        assert_eq!(
            body,
            [
                "local runs: 1/h, 50% not passed, editor 0.1h, of which on runs not passed 0.1h",
                "merges/h: repo-a 0.5, repo-b 1",
                "merges unread (no mapped repo, or no clone here that fetches): ghost",
                "pool hosted: now 3 waiting",
                "pool lin: now 2 waiting, 1 running, oldest 1.5h; finished jobs waited p50 2m, p90 2h (24h)",
                "hosts, load per core: c 1.5x, a 1x",
                "wait gate: finished jobs waited p50 1m, p90 2m (24h)",
            ]
        );
    }

    #[test]
    fn unread_sources_say_so() {
        let r = Reads {
            from: 0.0,
            to: 3600.0,
            live: false,
            snap: &Value::Null,
            merges: "!project-map\t0",
            runs: None,
            queue: &Value::Null,
        };
        let t = text(&r).unwrap();
        assert!(t.ends_with("local runs unread: the run ledger is missing on this host\nmerges: none in the repos read\nmerges unread: the project map is unreadable\npool and hosts: prometheus unreadable\n"));
        let bad = v(
            r#"{"data":{"result":[{"metric":{"pool":"x","quantile":"0.5"},"value":[1,"many"]}]}}"#,
        );
        assert!(waits(&bad).is_err());
    }
}
