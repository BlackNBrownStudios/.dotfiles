//! The human's requests as a rundown carries them: the queue's items, the sessions and the ETAs the
//! last fleet-sessions tick wrote into the state document, shaped by queue::requests as
//! `fleet-bench requests` prints them.

use super::Ctx;
use fleet_base::clock;
use fleet_base::json::{self, Value};
use fleet_store::queue::{self, requests};

/// The requests since the last rundown, at `now`; Err says what could not be read.
pub(super) fn text(ctx: &Ctx, now: i64) -> Result<String, String> {
    let since = match requests::last_rundown(&ctx.ledger) {
        Some(t) => t,
        None => now - requests::WINDOW_H * 3600,
    };
    let mut items = listed(requests::active_cut!(), &[])?;
    // Done items go back to the oldest live chain as well: an earlier phase holds its report.
    let first = clock::local_day(requests::done_from(&items, since)?);
    items.extend(listed(requests::done_cut!(), &["--since", &first])?);
    let sessions = match std::fs::read_to_string(&ctx.state) {
        Err(_) => Some(Vec::new()),
        Ok(t) => json::parse(&t).and_then(|d| requests::sessions_of(&d)),
    };
    let report = requests::report(&requests::Reads {
        items: &items,
        etas: &etas(sessions.as_deref().unwrap_or(&[]), now),
        sessions: sessions.as_deref(),
        since,
    })?;
    requests::text(&report)
}

/// The queue's items in `cut` (a requests listing cut, queue::requests) with `more` flags after it.
fn listed(cut: &str, more: &[&str]) -> Result<Vec<Value>, String> {
    let cut: Vec<&str> = cut.split(' ').collect();
    let r = queue::TOOL
        .call(&[&["list", "--json", "--cached"], &cut[..], more].concat())
        .run();
    if r.rc != 0 {
        return Err(format!(
            "the agent queue is unreadable: {}",
            r.err.trim_end()
        ));
    }
    json::stream(&r.out)
        .map(|v| v.map(|(v, _)| v))
        .collect::<Result<_, _>>()
        .map_err(|_| "the agent queue is unreadable: its listing is not JSON".into())
}

/// The ETA cell of each target the state document has an estimate for, as `fleet-bench requests`
/// shows it: finished, else its time, or how late it is. The document's eta_epoch is the shown
/// estimate (calibrated when it was, bench::sample::eta_json), so no second calibration is made here.
fn etas(sessions: &[Value], now: i64) -> Value {
    let mut out = Value::Obj(Vec::new());
    for r in sessions {
        let Some(target) = r.at("target").as_str() else {
            continue;
        };
        let cell = match r.at("eta_epoch").as_f64() {
            _ if r.at("finished").truthy() => "finished".to_string(),
            None => continue,
            Some(at) if at as i64 >= now => clock::local_hm(at as i64),
            Some(at) => format!("late {}", agent_core::fmt::tenth_hours(now as f64 - at)),
        };
        out.put(target, Value::Str(cell));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_eta_is_its_time_until_it_passes_then_how_late_it_is_and_a_finished_one_says_so() {
        let rows = json::parse(
            r#"[{"target":"a","eta_epoch":9000},{"target":"b","eta_epoch":3600},{"target":"c"},{"target":"d","eta_epoch":3600,"finished":true}]"#,
        )
        .unwrap();
        let got = etas(rows.items(), 9000);
        assert_eq!(got.at("a").as_str(), Some(clock::local_hm(9000).as_str()));
        assert_eq!(got.at("b").as_str(), Some("late 1.5h"));
        assert_eq!(got.get("c"), None);
        assert_eq!(got.at("d").as_str(), Some("finished"));
    }
}
