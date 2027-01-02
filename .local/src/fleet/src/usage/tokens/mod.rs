//! The daily token snapshot and its read-only health checks.

mod allocation;
mod checks;
mod cost;
mod snapshot;
mod transport;
use transport::run_json;

use fleet_base::{
    clock,
    json::{self, Value},
};
use std::path::{Path, PathBuf};

pub fn run(argv: &[String]) -> i32 {
    match dispatch(argv) {
        Ok(rc) => rc,
        Err(why) => {
            eprintln!("agent-usage tokens: {why}");
            2
        }
    }
}

fn dispatch(argv: &[String]) -> Result<i32, String> {
    let Some(verb) = argv.first() else {
        return Err("expected snapshot, line, json or check".into());
    };
    if matches!(verb.as_str(), "-h" | "--help")
        || (matches!(verb.as_str(), "snapshot" | "line" | "json" | "check")
            && argv[1..]
                .iter()
                .any(|a| matches!(a.as_str(), "-h" | "--help")))
    {
        println!("usage: agent-usage tokens {{snapshot,line,json,check}} [--date YYYY-MM-DD]\ncheck [--drift] [--langfuse] [--gateway-errors]");
        return Ok(0);
    }
    let dir = match fleet_base::var("TOKENS_DIR") {
        s if s.is_empty() => agent_core::store::path("token-usage"),
        s => PathBuf::from(s),
    };
    if verb == "check" {
        return checks::run(&dir, &argv[1..]);
    }
    if !matches!(verb.as_str(), "snapshot" | "line" | "json") {
        return Err(format!("unknown verb '{verb}'"));
    }
    let date = parse_date(&argv[1..])?;
    if verb == "snapshot" {
        let today = today()?;
        let day = date.unwrap_or_else(|| civil_day(today - 1));
        if day >= civil_day(today) {
            return Err(format!(
                "{day} is not over yet; a snapshot is of a finished day"
            ));
        }
        return Ok(snapshot::run(&day, &dir));
    }
    if verb == "json" && date.is_none() {
        return Err("json requires --date".into());
    }
    Ok(read(&dir, date.as_deref(), verb == "json"))
}

fn parse_date(args: &[String]) -> Result<Option<String>, String> {
    let mut out = None;
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        let day = if flag == "--date" {
            args.next().ok_or("--date requires a date")?.as_str()
        } else if let Some(day) = flag.strip_prefix("--date=") {
            day
        } else {
            return Err(format!("unknown argument '{flag}'"));
        };
        if valid_day(day).is_none() {
            return Err(format!("invalid date '{day}'"));
        }
        out = Some(day.into());
    }
    Ok(out)
}

fn read(dir: &Path, day: Option<&str>, json: bool) -> i32 {
    let path = day
        .map(|d| dir.join(format!("{d}.json")))
        .or_else(|| snapshots(dir).pop());
    let data = path.as_deref().and_then(load).filter(nonempty);
    let output = data.as_ref().and_then(|v| {
        if json {
            Some(v.to_json())
        } else {
            v.at("line")
                .as_str()
                .filter(|s| !s.is_empty())
                .map(String::from)
        }
    });
    if let Some(out) = output {
        return super::put(&format!("{out}\n"));
    }
    let suffix = day.map(|d| format!(" for {d}")).unwrap_or_default();
    eprintln!(
        "agent-usage tokens: no snapshot{suffix} in {}",
        dir.display()
    );
    1
}

pub(super) fn load(path: &Path) -> Option<Value> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| json::parse(&s))
        .filter(|v| !matches!(v, Value::Null))
}

pub(super) fn nonempty(v: &Value) -> bool {
    match v {
        Value::Null | Value::Bool(false) => false,
        Value::Obj(v) => !v.is_empty(),
        Value::Arr(v) => !v.is_empty(),
        Value::Str(s) => !s.is_empty(),
        _ => v.as_f64() != Some(0.0),
    }
}

pub(super) fn snapshots(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            e.file_name().to_str().is_some_and(|n| {
                n.len() == 15
                    && n.ends_with(".json")
                    && n.as_bytes()[4] == b'-'
                    && n.as_bytes()[7] == b'-'
            })
        })
        .map(|e| e.path())
        .collect();
    files.sort();
    files
}

/// Today's day number, or that of `TOKENS_TODAY`.
pub(super) fn today() -> Result<i64, String> {
    let mut day = fleet_base::var("TOKENS_TODAY");
    if day.is_empty() {
        day = clock::local_day(clock::now());
    }
    valid_day(&day).ok_or_else(|| format!("invalid TOKENS_TODAY '{day}'"))
}

pub(super) fn civil_day(day: i64) -> String {
    clock::utc_iso(day * 86_400)[..10].to_string()
}

pub(super) fn valid_day(day: &str) -> Option<i64> {
    let n = clock::day_num(day)?;
    if day.starts_with("0000-") {
        return None;
    }
    (civil_day(n) == day).then_some(n)
}

pub(super) fn day_window(day: &str) -> Option<(i64, i64)> {
    let next = civil_day(valid_day(day)? + 1);
    Some((
        clock::local_epoch(&format!("{day}T00:00:00"))?,
        clock::local_epoch(&format!("{next}T00:00:00"))?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn date_validation_rejects_normalized_invalid_dates() {
        assert!(valid_day("2026-02-30").is_none());
        assert!(valid_day("2024-02-29").is_some());
        assert!(valid_day("2026-2-01").is_none());
        assert_eq!(
            civil_day(valid_day("2026-01-01").unwrap() - 1),
            "2025-12-31"
        );
    }
    #[test]
    fn date_options_require_values_and_reject_extra_positionals() {
        assert!(parse_date(&["--date".into()]).is_err());
        assert!(parse_date(&["extra".into()]).is_err());
        assert_eq!(
            parse_date(&["--date=2026-01-01".into()]).unwrap(),
            Some("2026-01-01".into())
        );
    }
}
