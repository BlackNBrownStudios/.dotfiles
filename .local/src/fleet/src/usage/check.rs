//! The spend and export watches share the Prometheus vector and unreadable contract.

use fleet_base::json::{self, Value};

pub(super) fn setup() -> Result<(), String> {
    // prom.sh sourced this file before the check: its assignment wins over the environment.
    let home = fleet_base::var("HOME");
    let text =
        std::fs::read_to_string(format!("{home}/.config/command-center/env")).unwrap_or_default();
    if let Some(url) = agent_core::conf::kv(&text, &["CC_PROM_URL"], &home).get("CC_PROM_URL") {
        std::env::set_var("CC_PROM_URL", url);
    }
    if agent_core::prom::config("CC_PROM_URL").is_none() {
        return Err("no CC_PROM_URL (set it in ~/.config/command-center/env)".into());
    }
    // The watch's existing bound on an unreachable endpoint.
    std::env::set_var("PROM_TIMEOUT", "20");
    Ok(())
}

pub(super) fn vector(query: &str, label: &str) -> Result<Vec<Value>, String> {
    let answer = agent_core::prom::q(query, None).ok();
    let value = answer.as_deref().and_then(json::parse);
    match value.as_ref().map(|v| v.at("data").at("result")) {
        Some(Value::Arr(rows)) => Ok(rows.clone()),
        _ => Err(format!("Prometheus {label} (no answer, or not a vector)")),
    }
}

pub(super) fn unread(reason: &str) -> i32 {
    eprintln!("unreadable: {reason}");
    2
}
