//! Window spend needs a cost-series baseline, not merely a nonempty Prometheus history.

use super::check;
use fleet_base::json::Value;

const COST: &str = "claude_code_cost_usage_USD_total";

// Subtract only series that ran in the window; a series born in it counts in full.
fn baseline(window: &str) -> String {
    format!("last_over_time({COST}[1d] offset {window}) and max_over_time({COST}[{window}])")
}

fn unsigned_decimal(s: &str) -> bool {
    let mut parts = s.split('.');
    let digits = |p: &str| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit());
    digits(parts.next().unwrap_or_default())
        && parts.next().is_none_or(digits)
        && parts.next().is_none()
}

fn amount(rows: &[Value]) -> Option<f64> {
    let Some(row) = rows.first() else {
        return Some(0.0);
    };
    let text = row.at("value").items().get(1)?.text();
    let (mantissa, exponent) = text.split_once(['e', 'E']).unwrap_or((&text, "0"));
    let exponent = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
    if !unsigned_decimal(mantissa)
        || exponent.is_empty()
        || !exponent.bytes().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    text.parse::<f64>().ok()
}

fn window_ok(window: &str) -> bool {
    let Some((unit, digits)) = window.as_bytes().split_last() else {
        return false;
    };
    b"smhdw".contains(unit) && !digits.is_empty() && digits.iter().all(u8::is_ascii_digit)
}

fn spent(prom: &check::Prom, window: &str) -> Result<f64, String> {
    let base = baseline(window);
    let guard = format!("count(max_over_time({COST}[{window}])) unless count({base})");
    if !prom.vector(&guard, "cost baseline")?.is_empty() {
        return Err(format!("{COST} ran in the last {window} but no series has a sample in the day before it, so no baseline for a {window} window (a Prometheus gap or a fresh TSDB)"));
    }
    let query = format!("sum(max_over_time({COST}[{window}])) - (sum({base}) or vector(0))");
    prom.vector(&query, "spend")
        .ok()
        .and_then(|rows| amount(&rows))
        .ok_or_else(|| "Prometheus spend (no answer, or not a number)".into())
}

pub fn run(args: &[String]) -> i32 {
    let verb = args.first().map(String::as_str).unwrap_or_default();
    let window = args.get(1).map(String::as_str).unwrap_or_default();
    let max = args.get(2).map(String::as_str).unwrap_or_default();
    if verb != "check" || !window_ok(window) || !unsigned_decimal(max) {
        eprintln!("usage: agent-usage spend check <window e.g. 1h> <max-usd>");
        return 64;
    }
    match check::setup().and_then(|prom| spent(&prom, window)) {
        Ok(value) => {
            let rc = super::put(&format!("last {window}: ${value:.1} (alert at ${max})\n"));
            if rc != 0 {
                rc
            } else {
                i32::from(value > max.parse::<f64>().unwrap_or(f64::INFINITY))
            }
        }
        Err(e) => check::unread(&e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json;

    #[test]
    fn window_and_ceiling_are_prometheus_literals() {
        for w in ["1h", "24h", "08h", "0m", "7d", "2w", "30s"] {
            assert!(window_ok(w));
        }
        for w in ["hour", "h", "-1h", "1h])", "1.5h"] {
            assert!(!window_ok(w));
        }
        for n in ["0", "150", "0.5", "08.00"] {
            assert!(unsigned_decimal(n));
        }
        for n in ["", "1.", ".5", "-1", "NaN", "1e2", "1.2.3"] {
            assert!(!unsigned_decimal(n));
        }
    }

    #[test]
    fn empty_is_zero_but_bad_series_are_not_zero() {
        assert_eq!(amount(&[]), Some(0.0));
        for (text, want) in [
            ("88.4", Some(88.4)),
            ("1.5e+2", Some(150.0)),
            ("-1", None),
            ("NaN", None),
            ("+1", None),
            ("1e999", Some(f64::INFINITY)),
        ] {
            let row = json::parse(&format!(r#"{{"value":[0,"{text}"]}}"#)).unwrap();
            assert_eq!(amount(&[row]), want);
        }
        assert_eq!(amount(&[Value::Null]), None);
        let numeric = json::parse(r#"{"value":[0,88.4]}"#).unwrap();
        assert_eq!(amount(&[numeric]), Some(88.4));
    }
}
