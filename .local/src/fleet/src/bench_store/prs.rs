//! The open-PR report, `<bench dir>/prs.json`: what `fleet-bench prs` last read, written by every good
//! read of it (the Sentinel watches pr-stranded and pr-blocked run one hourly and half-hourly on the
//! machine that holds the fleet lease) and read by dispatch's adopt-prs.

use fleet_base::json::{self, Value};
use std::path::Path;

const FILE: &str = "prs.json";

/// How old a report may be and still be acted on.
/// mechanism: two rounds of pr-stranded, the slowest watch that writes it (hourly), so one missed round is not a stale report
const FRESH_S: i64 = 2 * 3600;

/// Replace the report with `report`, `fleet-bench prs --json`'s object.
pub fn write(report: &Value) -> Result<(), String> {
    write_in(&super::bench_write_dir()?, report)
}

fn write_in(dir: &Path, report: &Value) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    agent_core::files::replace(&dir.join(FILE), &(report.to_json() + "\n"))
        .map_err(|e| format!("{FILE}: {e}"))
}

/// The report; Err says why there is none to act on: missing, not JSON, or older than FRESH_S.
pub fn read() -> Result<Value, String> {
    read_in(&super::bench_dir(), super::now()?)
}

fn read_in(dir: &Path, t: i64) -> Result<Value, String> {
    let text = std::fs::read_to_string(dir.join(FILE)).map_err(|e| format!("{FILE}: {e}"))?;
    let report = json::parse(&text).ok_or(format!("{FILE}: not JSON"))?;
    let as_of = report.at("as_of").as_f64();
    let as_of = as_of.ok_or(format!("{FILE}: no as_of"))? as i64;
    if t - as_of > FRESH_S {
        return Err(format!(
            "{FILE}: last written {} ago",
            agent_core::fmt::tenth_hours((t - as_of) as f64)
        ));
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_reads_back_until_it_is_two_hours_old() {
        let s = fleet_base::test_util::Scratch::new("bench-store-prs");
        let d = &s.0;
        assert!(read_in(d, 9000).is_err(), "no report yet");
        let r = json::parse(r#"{"as_of":9000,"prs":[{"ref":"o/a#1"}]}"#).unwrap();
        write_in(d, &r).unwrap();
        assert_eq!(read_in(d, 9000 + FRESH_S).unwrap(), r);
        let e = read_in(d, 9001 + FRESH_S).unwrap_err();
        assert!(e.starts_with("prs.json: last written"), "{e}");
        std::fs::write(d.join(FILE), "{").unwrap();
        assert!(read_in(d, 9000).is_err(), "not JSON");
        std::fs::write(d.join(FILE), "{}").unwrap();
        assert!(read_in(d, 9000).is_err(), "no as_of");
    }
}
