//! session-spend: a hand-started attended session that crosses `CLAUDE_SESSION_ALERT_USD` (60) of
//! spend pages the human once, and again at each doubling (2x, 4x ...). Nothing is stopped and the
//! session is never told: a human session is never stopped (ask F8z7aT, 2026-11-05), only flagged.
//! A queue session has its own item budget. Spend is the OTel cost series in Prometheus, which lags
//! a scrape and misses off-LAN sessions, fine for an alert.

use super::{prune, Stop, Verdict, DAY};
use std::fs;
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

/// The spend that pages first, in USD.
const ALERT_USD: &str = "60"; // limit(fact): about 2x the main-checkout p90 of $30 a session
/// How often the spend is read again, in seconds: a Prometheus query per Stop would be wasted.
const EVERY_S: &str = "300"; // mechanism: a read cadence, not a limit

pub(super) fn run(stop: &mut Stop) -> Verdict {
    let sid = stop.sid.clone();
    let valid = !sid.is_empty() && sid.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    let at: u64 = fleet_base::var_or("CLAUDE_SESSION_ALERT_USD", ALERT_USD)
        .parse()
        .ok()?;
    let every: u64 = fleet_base::var_or("CLAUDE_SESSION_ALERT_EVERY", EVERY_S)
        .parse()
        .unwrap_or(300);
    if !stop.item.is_empty() || !stop.attended || !valid {
        return None;
    }
    let dir = agent_core::paths::cache_home().join("agent-budget/session-spend");
    fs::create_dir_all(&dir).ok()?;
    // "<level paged>"; its mtime is the last read.
    let f = dir.join(&sid);
    let recent = SystemTime::now().checked_sub(Duration::from_secs(every));
    if fleet_base::mtime(&f)
        .zip(recent)
        .is_some_and(|(t, r)| t > r)
    {
        return None;
    }
    let had: u64 = fs::read_to_string(&f)
        .ok()
        .and_then(|t| t.trim().parse().ok())
        .unwrap_or(0);
    // lossy: only stamps the read time; one not stamped asks Prometheus again next Stop
    let _ = fs::write(&f, format!("{had}\n"));
    let q = format!("sum(increase(claude_code_cost_usage_USD_total{{session_id=\"{sid}\"}}[7d]))");
    let body = agent_core::prom::q_for(&q, None, "3").ok()?;
    let usd = fleet_base::json::parse(&body)?
        .dig(&["data", "result"])
        .items()
        .first()?
        .at("value")
        .items()
        .get(1)?
        .text()
        .parse::<f64>()
        .ok()?;
    let usd = (usd * 100.0).round() / 100.0;
    let level = level(usd, at);
    if level <= had {
        return None;
    }
    // A failure goes to the Stop log, not stderr, which reaches the session on a block.
    if let Err(e) = fs::write(&f, format!("{level}\n")) {
        stop.note(&format!("spend: cannot write {}: {e}", f.display()));
    }
    let cwd = stop.p.str_at("cwd").to_string();
    let mut c = Command::new("agent-notify");
    let base = agent_core::paths::base_name(std::path::Path::new(&cwd));
    c.args(["-p", "normal", "-t", &format!("Session spend: {base}")]);
    if let Some(r) = pane_ref() {
        c.args(["-r", &format!("tmux:{r}")]);
    }
    c.arg(format!("Session {sid} has spent ${} (alert at ${at}, this is {level}x). Nothing was stopped. cwd: {cwd}", fleet_base::json::num(usd)));
    let _ = fleet_base::output(c.stdin(Stdio::null()));
    prune(&dir, |_| true, DAY * 7);
    None
}

/// The largest k in 1, 2, 4 ... with `usd >= k * at`, 0 when under `at` (or `at` is 0).
fn level(usd: f64, at: u64) -> u64 {
    let mut l = 0;
    let mut k = 1;
    while at > 0 && usd >= (k * at) as f64 {
        l = k;
        k *= 2;
    }
    l
}

/// This pane's `<socket>/<session>:<window>`, for the page's jump link.
fn pane_ref() -> Option<String> {
    let pane = fleet_base::env_set("TMUX_PANE")?;
    let mut c = Command::new("tmux");
    c.args([
        "display-message",
        "-p",
        "-t",
        &pane,
        "#{b:socket_path}/#S:#I",
    ]);
    let o = fleet_base::output(c.stdin(Stdio::null())).ok()?;
    Some(String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|r| !r.is_empty())
}

#[cfg(test)]
mod tests {
    use super::level;

    #[test]
    fn the_level_doubles_from_the_alert_line() {
        assert_eq!(level(59.99, 60), 0);
        assert_eq!(level(60.0, 60), 1);
        assert_eq!(level(150.0, 60), 2);
        assert_eq!(level(240.0, 60), 4);
        assert_eq!(level(1000.0, 0), 0);
    }
}
