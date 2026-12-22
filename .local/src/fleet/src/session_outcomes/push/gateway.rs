//! What each gateway item really cost: every item in the band on another harness than claude gets
//! `gateway_cost_usd` from the spend tagged `queue:<slug>`. It runs when nothing is due too, so an item's
//! cost never waits on an unrelated session, and with its own `agent-queue set`, so a failure cannot take
//! `cost_usd` with it. The endpoint needs both dates, in UTC, and lags calls by a minute or so. A failed
//! read, or a tag with no requests yet, leaves the field as it is: empty means unknown, and $0 would be a
//! claim.

use super::Tally;
use crate::ask::sys::{run, Opt};
use crate::dispatch::sys::{harnesses, var};
use crate::json::{self, Value};
use crate::session_outcomes::env::{day, Env};

pub fn push(env: &Env, items: Option<&[Value]>) -> String {
    let map = var("SO_HARNESSES").unwrap_or_else(harnesses);
    let Some(map) = std::fs::read_to_string(map)
        .ok()
        .and_then(|t| json::parse(&t))
    else {
        return "gateway skipped, no harness map".into();
    };
    let Some(items) = items else {
        return "gateway ledger unreadable".into();
    };
    let tagged: Vec<&Value> = items.iter().filter(|i| on_gateway(i)).collect();
    if tagged.is_empty() {
        return "gateway 0 item(s)".into();
    }
    let gateway = map.at("gateway");
    let file = super::langfuse::home_path(&gateway.at("reader_key_file").text());
    let Ok(key) = std::fs::read_to_string(file) else {
        return "gateway reader key unreadable".into();
    };
    let url = gateway.at("url").text();
    let to = day(env.now);
    let mut tally = Tally::default();
    for item in tagged {
        let slug = item.at("slug").text();
        let started = item.at("started").text();
        let from = json::head(&started, 10);
        let url =
            format!("{url}/tag/daily/activity?tags=queue:{slug}&start_date={from}&end_date={to}");
        match spend(&url, key.trim_end_matches('\n')) {
            None => tally.bad += 1,
            Some(Some(usd)) if item.at("gateway_cost_usd").as_str() != Some(usd.as_str()) => {
                tally.set(&slug, &[format!("gateway_cost_usd={usd}")]);
            }
            Some(_) => {}
        }
    }
    tally.phrase("gateway")
}

fn on_gateway(item: &Value) -> bool {
    let agent = item.at("agent");
    item.at("started").truthy() && agent.truthy() && agent.as_str() != Some("claude")
}

/// The spend the endpoint answers, to four decimals: `Some(None)` when the tag has no request yet, none
/// when it was not read. The key goes in on stdin, off the process list.
fn spend(url: &str, key: &str) -> Option<Option<String>> {
    let curl = var("SO_CURL").unwrap_or_else(|| "curl".into());
    let head = format!("header = \"Authorization: Bearer {key}\"\n");
    let got = run(
        &[&curl, "-fsS", "-m", "20", "-K", "-", url],
        &Opt {
            stdin: Some(&head),
            ..Opt::quiet()
        },
    );
    let body = json::parse(&got.out).filter(|_| got.ok())?;
    let meta = body.at("metadata");
    if meta.at("total_api_requests").f() <= 0.0 {
        return Some(None);
    }
    let usd = meta.at("total_spend").as_f64()?;
    Some(Some(json::num((usd * 10_000.0).round() / 10_000.0)))
}
