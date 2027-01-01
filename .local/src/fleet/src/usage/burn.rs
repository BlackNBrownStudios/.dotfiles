//! The burn command: where the window's tokens went, priced by fleet-cost from this scan.

use fleet_base::{clock, json::Value};

struct Options {
    start: f64,
    end: f64,
    top: usize,
    sort: String,
    json: bool,
    transcripts: bool,
    scan: bool,
}

fn options(args: &[String]) -> Result<Options, String> {
    let expanded: Vec<String> = args
        .iter()
        .flat_map(
            |arg| match arg.split_once('=').filter(|_| arg.starts_with("--")) {
                Some((key, value)) => vec![key.into(), value.into()],
                None => vec![arg.clone()],
            },
        )
        .collect();
    let args = &expanded;
    for (i, flag) in args.iter().enumerate() {
        if ["--days", "--since", "--before", "--top", "--sort"].contains(&flag.as_str())
            && args.get(i + 1).is_none_or(|v| v.starts_with("--"))
        {
            return Err(format!("{flag} requires a value"));
        }
    }
    let a = super::args(
        args,
        &["--days", "--since", "--before", "--top", "--sort"],
        &["--json", "--transcripts-json", "--scan-json"],
    )
    .map_err(|_| "invalid arguments".to_string())?;
    if !a.what.is_empty() {
        return Err(format!("unexpected argument {}", a.what));
    }
    let (start, end) = window(&a, "7")?;
    let sort = a.value("--sort", "cost");
    if !["cost", "turns", "context"].contains(&sort) {
        return Err("bad --sort".into());
    }
    Ok(Options {
        start,
        end,
        top: a.value("--top", "15").parse().map_err(|_| "bad --top")?,
        sort: sort.into(),
        json: a.has("--json"),
        transcripts: a.has("--transcripts-json"),
        scan: a.has("--scan-json"),
    })
}

/// The window `--days` (`default_days` unless given), `--since` and `--before` name, as (start, end).
pub(super) fn window(a: &super::Args, default_days: &str) -> Result<(f64, f64), String> {
    let now = clock::now_f64();
    let end = if a.has("--before") {
        super::burn_scan::timestamp(a.value("--before", "")).ok_or("bad --before")?
    } else {
        now
    };
    let days: f64 = a
        .value("--days", default_days)
        .parse()
        .map_err(|_| "bad --days")?;
    if !days.is_finite() {
        return Err("bad --days".into());
    }
    let start = if a.has("--since") {
        let s = a.value("--since", "");
        let relative = s.len().checked_sub(1).and_then(|i| {
            let n = s.get(..i)?.parse::<u64>().ok()? as f64;
            let unit = match s.get(i..)? {
                "m" => 60.,
                "h" => 3600.,
                "d" => 86400.,
                _ => return None,
            };
            Some(now - n * unit)
        });
        relative
            .or_else(|| super::burn_scan::timestamp(s))
            .filter(|n| *n < end)
            .ok_or("bad --since")?
    } else {
        end - days * 86400.
    };
    Ok((start, end))
}

fn execute(o: Options) -> Result<String, String> {
    let root = super::projects_root();
    let peers = if o.transcripts {
        None
    } else {
        Some(super::burn_peers::start(o.start, o.end))
    };
    let mut acc = super::burn_scan::scan(&root, o.start, o.end)?;
    if let Some(peers) = peers {
        peers.finish(&mut acc);
    }
    if o.transcripts || o.scan {
        return Ok(acc.to_json() + "\n");
    }
    let (cost, error) = match super::fleet_cost::price(&acc, o.start, o.end) {
        Ok(c) => (c, None),
        Err(e) => (Value::Null, Some(e)),
    };
    let report = super::burn_report::report(o.start, o.end, &acc, &cost, error.as_deref(), &o.sort);
    Ok(if o.json {
        report.to_json() + "\n"
    } else {
        super::burn_report::render(&report, o.top, &o.sort)
    })
}

pub fn run(args: &[String]) -> i32 {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        return super::put("usage: agent-usage burn [--days 7|--since DATE|90m|12h|2d] [--before DATE] [--top 15] [--sort cost|turns|context] [--json] [--transcripts-json]\n");
    }
    let o = match options(args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("agent-usage burn: {e}");
            return 2;
        }
    };
    match execute(o) {
        Ok(s) => super::put(&s),
        Err(e) => {
            eprintln!("agent-usage burn: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn window_overrides_days_and_rejects_inversion() {
        let args = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
        let o = options(&args(
            "--days 30 --since 2026-01-01T02:00:00Z --before 2026-01-02T00:00:00Z",
        ))
        .unwrap();
        assert_eq!(o.end - o.start, 22. * 3600.);
        for s in [
            "--since soon",
            "--sort bytes",
            "--since 2026-01-03 --before 2026-01-02",
            "--days nan",
        ] {
            assert!(options(&args(s)).is_err(), "{s}");
        }
    }
}
