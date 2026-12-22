//! The human's requests as a rundown carries them: the queue's items, the sessions and the ETAs the
//! last fleet-sessions tick wrote into the state document, shaped by queue::requests as
//! `fleet-bench requests` prints them.

use super::Ctx;
use crate::clock;
use crate::json::{self, Value};
use crate::queue::{self, requests};

/// Where the requests start with no rundown before this one.
/// mechanism: a first rundown covers its own day
const FIRST_S: i64 = 24 * 3600;

/// The requests since the last rundown, at `now`; Err says what could not be read.
pub(super) fn text(ctx: &Ctx, now: i64) -> Result<String, String> {
    let since = requests::last_rundown(&ctx.ledger).unwrap_or(now - FIRST_S);
    let mut items = listed(&["--state", "active"])?;
    // Done items go back to the oldest live chain as well: an earlier phase holds its report.
    let first = clock::local_day(requests::done_from(&items, since)?);
    items.extend(listed(&["--state", "done", "--brief", "--since", &first])?);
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

fn listed(cut: &[&str]) -> Result<Vec<Value>, String> {
    let r = queue::TOOL
        .call(&[&["list", "--json", "--cached"], cut].concat())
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

/// The ETA cell of each target the state document has an estimate for: its time, or how late it is.
fn etas(sessions: &[Value], now: i64) -> Value {
    let mut out = Value::Obj(Vec::new());
    for r in sessions {
        let (Some(target), Some(at)) = (r.at("target").as_str(), r.at("eta_epoch").as_f64()) else {
            continue;
        };
        let cell = if at as i64 >= now {
            clock::local_hm(at as i64)
        } else {
            format!("late {}", agent_core::fmt::tenth_hours(now as f64 - at))
        };
        out.put(target, Value::Str(cell));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_eta_is_its_time_until_it_passes_then_how_late_it_is() {
        let rows = json::parse(
            r#"[{"target":"a","eta_epoch":9000},{"target":"b","eta_epoch":3600},{"target":"c"}]"#,
        )
        .unwrap();
        let got = etas(rows.items(), 9000);
        assert_eq!(got.at("a").as_str(), Some(clock::local_hm(9000).as_str()));
        assert_eq!(got.at("b").as_str(), Some("late 1.5h"));
        assert_eq!(got.get("c"), None);
    }
}
