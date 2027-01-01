//! The spend and export watches share the Prometheus vector and unreadable contract.

use fleet_base::json::{self, Value};

/// The Prometheus a watch reads, and the bound on an unreachable endpoint.
pub(super) struct Prom {
    base: String,
}

/// The watch's existing bound on an unreachable endpoint, in seconds.
const TIMEOUT_SECS: &str = "20"; // mechanism: the bound the watches always carried

pub(super) fn setup() -> Result<Prom, String> {
    // prom.sh sourced this file before the check: its assignment wins over the environment.
    let home = fleet_base::var("HOME");
    let text =
        std::fs::read_to_string(format!("{home}/.config/command-center/env")).unwrap_or_default();
    let base = agent_core::conf::kv(&text, &["CC_PROM_URL"], &home)
        .get("CC_PROM_URL")
        .cloned()
        .or_else(|| agent_core::prom::config("CC_PROM_URL"))
        .ok_or("no CC_PROM_URL (set it in ~/.config/command-center/env)")?;
    Ok(Prom { base })
}

impl Prom {
    pub(super) fn vector(&self, query: &str, label: &str) -> Result<Vec<Value>, String> {
        let answer =
            agent_core::prom::api_within(&self.base, "query", &[("query", query)], TIMEOUT_SECS)
                .ok();
        let value = answer.as_deref().and_then(json::parse);
        match value.as_ref().map(|v| v.at("data").at("result")) {
            Some(Value::Arr(rows)) => Ok(rows.clone()),
            _ => Err(format!("Prometheus {label} (no answer, or not a vector)")),
        }
    }
}

pub(super) fn unread(reason: &str) -> i32 {
    eprintln!("unreadable: {reason}");
    2
}
