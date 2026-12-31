//! What a pass samples outside the sessions: the cluster and the Sentinel trips the shepherd hears
//! (`.infra`), and the processes stuck on I/O (`.blocked`), each read by its due line.

use super::rows::{s, tostring};
use super::{sys, Ctx};
use agent_core::prom;
use fleet_base::json::{values, Value};
use fleet_store::board_keys::{key_watch, WATCH_KEY_ERE};
use std::collections::HashSet;

/// A line when the cluster itself is red or cannot be read: `nodes` at 1 or more (its rule reports
/// 1 for any NotReady node and never 2), or any other k3s component but `watches` at 2. Unreadable
/// counts: Prometheus ran on the node that filled, so silence here is what the outage looked like.
/// The watches component is left out: a watch alone (trivy criticals, a failing cluster-janitor)
/// turned the domain red and held cluster work while every node answered (ar-1608). A k3s watch
/// trip is owned by its red item (fix-red); a high or urgent one reaches the shepherd as its own
/// `watch:` line (infra_sample).
pub(crate) fn infra_now() -> Option<String> {
    let json = match prom::q(r#"cc:component_status{domain="k3s"}"#, None) {
        Ok(j) => j,
        Err(prom::Unread::NoEndpoint) => {
            return Some("infra: no Prometheus endpoint (CC_PROM_URL)".into())
        }
        Err(prom::Unread::Failed) => return Some("infra: Prometheus not answering".into()),
    };
    let unreadable = Some("infra: Prometheus answer unreadable".into());
    let Some(doc) = fleet_base::json::parse(&json) else {
        return unreadable;
    };
    let series: Vec<&Value> = match doc.at("data").at("result") {
        Value::Null => Vec::new(),
        Value::Arr(a) => a
            .iter()
            .filter(|r| s(r.at("metric").at("component")) != "watches")
            .collect(),
        _ => return unreadable,
    };
    if series.is_empty() {
        return Some("infra: no k3s component series".into());
    }
    let mut red: Vec<String> = series
        .iter()
        .filter_map(|r| {
            let c = match r.at("metric").at("component") {
                Value::Null | Value::Bool(false) => "unnamed".to_string(),
                v => tostring(v),
            };
            let v = match &r.at("value").items().get(1) {
                Some(Value::Str(t)) => t.parse::<f64>().unwrap_or(2.0),
                Some(v) => v.as_f64().unwrap_or(2.0),
                None => 2.0,
            };
            (v >= if c == "nodes" { 1.0 } else { 2.0 }).then_some(c)
        })
        .collect();
    red.sort();
    red.dedup();
    (!red.is_empty()).then(|| format!("infra: k3s {} red", red.join(", ")))
}

/// `fleet-shepherd infra`: the cluster line, exit 1 when there is none.
pub fn infra_op() -> i32 {
    match infra_now() {
        Some(l) => {
            println!("{l}");
            0
        }
        None => 1,
    }
}

/// This pass's cluster state and the Sentinel trips the shepherd hears: the high and urgent TRIP
/// ones of `watch-companion-loop tripped` (ERROR is a probe that could not run: triage files its
/// own `errored since` row past its patience, whose red item owns it, ar-3570, ar-11580). Every other trip is owned by its red item or the human sheet. A watch whose red
/// item is running or queued unheld has an owner, so it raises no line; a held one does not, as no
/// dispatch pass starts a held item. A watch with an unexpired quarantine is owned by the ask or row
/// it names until the quarantine ends (ar-4585); that call is bounded, as it asks Alertmanager too.
pub fn infra_sample(ctx: &Ctx) -> i32 {
    let mut lines: Vec<String> = infra_now().into_iter().collect();
    let tripped = sys::run(sys::cmd(&["watch-companion-loop", "tripped"]));
    let heard: Vec<(&str, &str)> = tripped
        .out
        .lines()
        .filter_map(|row| {
            let f: Vec<&str> = row.split('\t').collect();
            let at = |i: usize| f.get(i).copied().unwrap_or("");
            (at(2) != "ERROR" && matches!(at(1), "high" | "urgent")).then(|| (at(0), at(1)))
        })
        .collect();
    if !heard.is_empty() {
        let owned = owned_watches();
        for (watch, sev) in heard.into_iter().filter(|(w, _)| !owned.contains(*w)) {
            lines.push(format!("watch: {watch} tripped ({sev})"));
        }
    }
    let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
    if let Err(e) = sys::replace(&ctx.ledger.join(".infra"), &body) {
        eprintln!(
            "fleet-shepherd: cannot write {}: {e}",
            ctx.ledger.join(".infra").display()
        );
    }
    0
}

/// The watches a live red item or an unexpired quarantine owns.
fn owned_watches() -> HashSet<String> {
    let ere = fleet_base::ere::Ere::new(WATCH_KEY_ERE);
    let queue = sys::tool(fleet_store::queue::TOOL.call(&["list", "--json"]));
    let mut owned: HashSet<String> = values(&queue.out)
        .iter()
        .filter(|i| format!(" {} ", s(i.at("tags"))).contains(" red "))
        .filter(|i| s(i.at("state")) != "queued" || s(i.at("hold")).is_empty())
        .filter_map(|i| key_watch(&ere, &tostring(i.at("task"))))
        .collect();
    let q = sys::run(sys::cmd(&[
        "timeout",
        "20",
        "watch-companion-loop",
        "quarantined",
    ]));
    owned.extend(
        q.out
            .lines()
            .map(|l| l.split('\t').next().unwrap_or("").to_string()),
    );
    owned
}

/// The sampled infra lines. Like every due line, one stays due until a pass answers it (a fix, or
/// `skip` with the why), so a standing red is answered once, not by every pass.
pub fn infra_due(ctx: &Ctx) -> Vec<String> {
    sys::slurp(&ctx.ledger.join(".infra"))
        .lines()
        .map(str::to_string)
        .collect()
}

/// This pass's `fleet-assess --blocked` rows in `.blocked`, the last pass's in `.blocked.prev` (a
/// rename keeps the older mtime, which blocked_due reads as the gap).
#[allow(
    clippy::disallowed_methods,
    reason = "moves the sample aside as .prev, keeping its mtime"
)]
pub fn blocked_sample(ctx: &Ctx) -> i32 {
    let (now, prev) = (
        ctx.ledger.join(".blocked"),
        ctx.ledger.join(".blocked.prev"),
    );
    if now.exists() {
        let _ = std::fs::rename(&now, &prev);
    }
    let out = sys::run(sys::cmd(&["fleet-assess", "--blocked"])).out;
    let body = if out.is_empty() { out } else { out + "\n" };
    if let Err(e) = sys::replace(&now, &body) {
        eprintln!("fleet-shepherd: cannot write {}: {e}", now.display());
    }
    0
}
