//! tailnet-key-expiry - has any tailnet node key expired, or will one within N days? Reads
//! `tailscale status --json` (tailscale run by name through PATH) for this node and every peer it
//! sees; [`HELP`] is the contract. It was the bash program `.local/bin/tailnet-key-expiry`, and keeps
//! its arguments, lines and exit codes; `$TAILNET_KEY_EXPIRY_NOW` stands in for the clock.

use fleet_base::json::{self, Value};
use std::process::{Command, Stdio};

const ME: &str = "tailnet-key-expiry";
/// mechanism: the bash default window, in days, the watch manifest's `--days 14` repeats.
const DAYS: &str = "14";
const DAY: f64 = 86400.0; // mechanism: seconds in a day, a unit
const FIX: &str = "fix: sign each node in again (tailscale up on it), turn off key expiry for it, or remove a retired node, in the Tailscale admin console";

/// `--help`: the bash header, as `sed -n '2,14p' "$0" | sed 's/^# \{0,1\}//'` printed it.
pub const HELP: &str = include_str!("tailnet_key_expiry.txt");

/// The `--days` window from the arguments; Err is the exit code (0 after `--help`).
fn days_arg(args: &[String]) -> Result<String, i32> {
    let mut days = DAYS.to_string();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--days" => match it.next().filter(|v| !v.is_empty()) {
                Some(v) => days = v.clone(),
                // bash's `${2:?--days needs a number}`: the shell's own exit 1
                None => {
                    eprintln!("{ME}: --days needs a number");
                    return Err(1);
                }
            },
            "-h" | "--help" => {
                print!("{HELP}");
                return Err(0);
            }
            other => {
                eprintln!("{ME}: unknown argument {other}");
                return Err(2);
            }
        }
    }
    if !agent_core::digits(&days) {
        eprintln!("{ME}: --days takes a whole number");
        return Err(2);
    }
    Ok(days)
}

/// The check as `.local/bin/tailnet-key-expiry` runs it: `args` after the name, the exit code.
pub fn cli(args: &[String]) -> i32 {
    let days = match days_arg(args) {
        Ok(d) => d,
        Err(code) => return code,
    };
    let host = fleet_store::hosts::host_name();
    if fleet_base::which("tailscale").is_none() {
        println!("unreadable: tailscale is not installed on {host}");
        return 1;
    }
    let (_, raw) = fleet_base::code_and_out(
        Command::new("tailscale")
            .args(["status", "--json"])
            .stderr(Stdio::null()),
    );
    let status = json::parse(&raw);
    let status = status.filter(|v| matches!(v, Value::Obj(_)) && v.at("BackendState").truthy());
    let Some(status) = status else {
        println!("unreadable: tailscale status --json gave no BackendState on {host}");
        return 1;
    };
    let now = fleet_base::env_set("TAILNET_KEY_EXPIRY_NOW")
        .unwrap_or_else(|| fleet_base::clock::now().to_string());
    let lines = match (json::number(&now), json::number(&days)) {
        (Some(n), Some(d)) => verdict(&status, n.f(), d.f()),
        _ => Err(()),
    };
    let Ok(lines) = lines else {
        println!("unreadable: tailscale status --json did not parse on {host}");
        return 1;
    };
    if !lines.is_empty() {
        crate::core_cli::print_lines(lines);
        crate::out_line(FIX);
        return 1;
    }
    crate::out_line(&format!(
        "tailnet keys: none expired or expiring within {days} days"
    ));
    0
}

/// The red lines for `status` at `now` with a `days` window; Err where the bash's jq failed (a
/// KeyExpiry that is no time, a node that is no object), which reads as `did not parse`.
fn verdict(status: &Value, now: f64, days: f64) -> Result<Vec<String>, ()> {
    let mut out = Vec::new();
    let state = status.at("BackendState");
    if *state != Value::Str("Running".into()) {
        out.push(format!(
            "this machine is {} on the tailnet: sign it in with tailscale up",
            state.text()
        ));
    }
    let mut nodes = vec![status.at("Self")];
    match status.at("Peer") {
        Value::Obj(kv) => nodes.extend(kv.iter().map(|(_, v)| v)),
        Value::Arr(a) => nodes.extend(a.iter()),
        p if !p.truthy() => {}
        _ => return Err(()),
    }
    for node in nodes {
        let expiry = json::index(node, "KeyExpiry").map_err(|_| ())?;
        if expiry.is_null() {
            continue;
        }
        // jq's `ts`: the zero time reads as null, and `null | todate` fails below
        let exp = match expiry {
            Value::Str(s) if s.starts_with("0001-") => return Err(()),
            Value::Str(s) => fleet_base::clock::jq_epoch(s).ok_or(())? as f64,
            _ => return Err(()),
        };
        let name = node.at("HostName").text();
        if *node.at("Expired") == Value::Bool(true) || exp <= now {
            out.push(format!("{name}: node key expired {}", day(exp)));
        } else if exp <= now + days * DAY {
            out.push(format!(
                "{name}: node key expires {}, in {} days",
                day(exp),
                json::num(((exp - now) / DAY).floor())
            ));
        }
    }
    Ok(out)
}

/// jq's `todate | .[0:16] | sub("T"; " ") + " UTC"`: `2026-12-16 08:00 UTC`.
fn day(t: f64) -> String {
    let z = fleet_base::clock::utc_z(t as i64);
    format!("{} UTC", z.get(..16).unwrap_or(&z).replacen('T', " ", 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: f64 = 1_797_000_000.0;

    fn status(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    #[test]
    fn a_key_inside_the_window_is_red_with_its_days_and_one_far_off_is_not() {
        let s = status(
            r#"{"BackendState":"Running","Self":{"HostName":"home","KeyExpiry":"2027-12-01T00:00:00Z"},
                "Peer":{"a":{"HostName":"box","KeyExpiry":"2026-12-12T08:01:00.1Z"},"b":{"HostName":"srv"}}}"#,
        );
        let got = verdict(&s, NOW, 14.0).unwrap();
        assert_eq!(got.len(), 1);
        assert!(got[0].starts_with("box: node key expires 2026-12-12 08:01 UTC, in "));
        assert!(verdict(&s, NOW, 0.0).unwrap().is_empty());
    }

    #[test]
    fn expired_flag_logged_out_state_and_a_bad_time_are_each_read() {
        let s = status(
            r#"{"BackendState":"NeedsLogin","Self":null,"Peer":{"a":{"HostName":"ws","Expired":true,"KeyExpiry":"2030-01-01T00:00:00Z"}}}"#,
        );
        let got = verdict(&s, NOW, 14.0).unwrap();
        assert_eq!(
            got,
            vec![
                "this machine is NeedsLogin on the tailnet: sign it in with tailscale up"
                    .to_string(),
                "ws: node key expired 2030-01-01 00:00 UTC".to_string(),
            ]
        );
        let bad = status(r#"{"BackendState":"Running","Peer":{"a":{"KeyExpiry":"soon"}}}"#);
        assert!(verdict(&bad, NOW, 14.0).is_err());
        let zero = status(
            r#"{"BackendState":"Running","Peer":{"a":{"KeyExpiry":"0001-01-01T00:00:00Z"}}}"#,
        );
        assert!(verdict(&zero, NOW, 14.0).is_err());
        let peer = status(r#"{"BackendState":"Running","Peer":"x"}"#);
        assert!(verdict(&peer, NOW, 14.0).is_err());
    }
}
