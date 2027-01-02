//! The queue-cost-export watch: live queue sessions must export cost, or a heartbeat with no call.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use super::check;
use fleet_base::json::{self, Value};

#[derive(Debug)]
struct QueueSession {
    pid: u32,
    sid: String,
    started: i64,
    item: String,
    account: PathBuf,
}

fn age_seconds(age: &str) -> Option<i64> {
    let (n, unit) = age.split_at_checked(age.len().checked_sub(1)?)?;
    if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let scale = match unit {
        "m" => 60,
        "h" => 3600,
        "d" => 86400,
        _ => return None,
    };
    n.parse::<i64>().ok()?.checked_mul(scale)
}

fn queue_session(
    row: agent_core::live::Row,
    proc: &Path,
    secs: i64,
    now: i64,
) -> Option<QueueSession> {
    let data = json::parse(&std::fs::read_to_string(&row.file).ok()?)?;
    let pid = data.at("pid").as_f64()?;
    if pid < 0.0 || pid.fract() != 0.0 || pid > u32::MAX as f64 {
        return None;
    }
    let sid = data.at("sessionId").as_str()?;
    if sid.is_empty()
        || !sid
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b) || b == b'-')
    {
        return None;
    }
    let started = (data.at("startedAt").as_f64()? / 1000.0).floor() as i64;
    if started <= 0 || now.saturating_sub(started) < secs {
        return None;
    }
    let item = agent_core::account::env_of(proc, pid as u32, "AGENT_QUEUE_ITEM");
    if item.is_empty() {
        return None;
    }
    Some(QueueSession {
        pid: pid as u32,
        sid: sid.into(),
        started,
        item,
        account: row.file.parent()?.parent()?.into(),
    })
}

fn queue_sessions(
    home: &Path,
    proc: &Path,
    secs: i64,
    now: i64,
) -> Result<Vec<QueueSession>, String> {
    agent_core::live::rows_in(home, proc)
        .map(|rows| {
            rows.into_iter()
                .filter_map(|r| queue_session(r, proc, secs, now))
                .collect()
        })
        .map_err(|e| format!("live session read failed ({e}), so the running sessions are unknown"))
}

/// Preserve the old last-record rule, including a malformed last assistant record reading as zero.
fn last_turn(file: &Path) -> Option<i64> {
    let file = std::fs::File::open(file).ok()?;
    let mut last = None;
    for line in BufReader::new(file).lines().map_while(Result::ok) {
        if !line.contains("\"type\":\"assistant\"") {
            continue;
        }
        last = Some(
            json::parse(&line)
                .and_then(|v| fleet_base::clock::jq_epoch(v.at("timestamp").as_str()?))
                .unwrap_or(0),
        );
    }
    last
}

fn called_since_start(session: &QueueSession) -> bool {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(session.account.join("projects"))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    dirs.sort();
    dirs.into_iter()
        .filter_map(|d| last_turn(&d.join(format!("{}.jsonl", session.sid))))
        .next_back()
        .unwrap_or(0)
        >= session.started
}

#[derive(Debug, PartialEq)]
enum Exported {
    Cost,
    Idle,
    Dark,
    LostCost,
}

fn classify(cost: bool, heartbeat: bool, called: impl FnOnce() -> bool) -> Exported {
    match (cost, heartbeat) {
        (true, _) => Exported::Cost,
        (false, false) => Exported::Dark,
        (false, true) if called() => Exported::LostCost,
        _ => Exported::Idle,
    }
}

fn has_series(series: &[Value], sid: &str, metric: &str) -> bool {
    series.iter().any(|s| {
        s.at("metric").at("session_id").as_str() == Some(sid)
            && s.at("metric").at("__name__").as_str() == Some(metric)
    })
}

fn report_sessions(live: &[QueueSession], series: &[Value], age: &str) -> (i32, usize) {
    let (mut rc, mut idle) = (0, 0);
    for session in live {
        let state = classify(
            has_series(series, &session.sid, "claude_code_cost_usage_USD_total"),
            has_series(series, &session.sid, "claude_code_session_count_total"),
            || called_since_start(session),
        );
        let text = match state {
            Exported::Cost => continue,
            Exported::Idle => {
                idle += 1;
                "exporting, no spend yet (no API call since it started)".to_string()
            }
            Exported::Dark => {
                rc = 1;
                format!("no telemetry exported in the last {age}")
            }
            Exported::LostCost => {
                rc = 1;
                format!("no cost exported in the last {age} though it made an API call since it started")
            }
        };
        super::put(&format!(
            "{text}: {} (session {}, pid {})\n",
            session.item, session.sid, session.pid
        ));
    }
    (rc, idle)
}

fn runner_present(series: &[Value]) -> bool {
    series
        .iter()
        .any(|s| s.at("metric").at("agentctl_runner").as_str() == Some("fleet-dispatch"))
}

fn rule_present(prom: &check::Prom, runners: &[Value], age: &str, rc: i32) -> Result<bool, String> {
    if !runners.is_empty() {
        return Ok(runner_present(runners));
    }
    let query = format!("count(last_over_time(cc:claude_code_cost_24h_usd:by_runner{{agentctl_runner=\"fleet-dispatch\"}}[{age}]))");
    let history = prom.vector(&query, "by_runner rule history")?;
    if !history.is_empty() && rc == 0 {
        return Err(format!("Prometheus by_runner rule (no series now, a fleet-dispatch one within {age}: its evaluations missed)"));
    }
    Ok(!history.is_empty())
}

fn inspect(live: &[QueueSession], age: &str) -> Result<i32, String> {
    let prom = check::setup()?;
    let ids = live
        .iter()
        .map(|s| s.sid.as_str())
        .collect::<Vec<_>>()
        .join("|");
    let query = format!("count by (session_id, __name__) (last_over_time({{__name__=~\"claude_code_cost_usage_USD_total|claude_code_session_count_total\", session_id=~\"{ids}\"}}[{age}]))");
    let series = prom.vector(&query, "session series")?;
    let runners = prom.vector(
        "count by (agentctl_runner) (cc:claude_code_cost_24h_usd:by_runner)",
        "by_runner rule",
    )?;
    let (mut rc, idle) = report_sessions(live, &series, age);
    if !rule_present(&prom, &runners, age, rc)? {
        super::put("no agentctl_runner=\"fleet-dispatch\" series in cc:claude_code_cost_24h_usd:by_runner\n");
        rc = 1;
    }
    if rc == 0 {
        super::put(&format!("{} queue sessions past {age}, each exporting ({} with cost, {idle} not spent yet); the by_runner rule has a fleet-dispatch series\n", live.len(), live.len() - idle));
    }
    Ok(rc)
}

pub fn run(args: &[String]) -> i32 {
    let age = args
        .get(1)
        .map(String::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("1h");
    let check = args.first().is_some_and(|a| a == "check");
    let Some(secs) = age_seconds(age).filter(|_| check) else {
        eprintln!("usage: agent-usage export check [<age e.g. 1h>]");
        return 64;
    };
    let proc =
        agent_core::paths::env_path("AGENT_USAGE_PROC").unwrap_or_else(|| PathBuf::from("/proc"));
    let live = match queue_sessions(
        &agent_core::session::home(),
        &proc,
        secs,
        fleet_base::clock::now(),
    ) {
        Ok(rows) => rows,
        Err(e) => return check::unread(&e),
    };
    if live.is_empty() {
        return super::put(&format!("no queue session has run {age}\n"));
    }
    inspect(&live, age).unwrap_or_else(|e| check::unread(&e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn age_accepts_only_whole_minutes_hours_and_days() {
        assert_eq!(age_seconds("08h"), Some(28800));
        assert_eq!(age_seconds("0m"), Some(0));
        assert_eq!(age_seconds("2d"), Some(172800));
        for invalid in [
            "",
            "h",
            "1s",
            "-1h",
            "1.5h",
            "1hour",
            "999999999999999999d",
            "\u{00e9}",
        ] {
            assert_eq!(age_seconds(invalid), None, "{invalid}");
        }
    }

    #[test]
    fn heartbeat_only_passes_when_no_call_has_been_made() {
        assert_eq!(
            classify(true, false, || panic!("cost needs no transcript")),
            Exported::Cost
        );
        assert_eq!(
            classify(false, false, || panic!("dark needs no transcript")),
            Exported::Dark
        );
        assert_eq!(classify(false, true, || false), Exported::Idle);
        assert_eq!(classify(false, true, || true), Exported::LostCost);
    }

    #[test]
    fn a_different_session_or_runner_does_not_cover_the_queue() {
        let sample = json::parse(r#"[{"metric":{"session_id":"aaa","__name__":"claude_code_session_count_total","agentctl_runner":"hand"}}]"#).unwrap();
        assert!(has_series(
            sample.items(),
            "aaa",
            "claude_code_session_count_total"
        ));
        assert!(!has_series(
            sample.items(),
            "bbb",
            "claude_code_session_count_total"
        ));
        assert!(!has_series(
            sample.items(),
            "aaa",
            "claude_code_cost_usage_USD_total"
        ));
        assert!(!runner_present(sample.items()));
    }

    #[test]
    fn transcript_reads_the_last_assistant_record_and_ignores_user_turns() {
        let dir = std::env::temp_dir().join(format!("usage-export-turns-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("turns.jsonl");
        let text = concat!(
            "{\"type\":\"assistant\",\"timestamp\":\"2026-12-21T01:00:00.123Z\"}\n",
            "{\"type\":\"user\",\"timestamp\":\"2026-12-21T02:00:00Z\"}\n"
        );
        std::fs::write(&file, text).unwrap();
        assert_eq!(
            last_turn(&file),
            fleet_base::clock::jq_epoch("2026-12-21T01:00:00Z")
        );
        std::fs::write(
            &file,
            format!("{text}{{\"type\":\"assistant\",\"timestamp\":\"bad\"}}\n"),
        )
        .unwrap();
        assert_eq!(last_turn(&file), Some(0));
        assert_eq!(last_turn(&dir.join("missing")), None);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
