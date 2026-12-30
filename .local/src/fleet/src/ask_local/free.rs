//! The --free ledger: ask-local's own calls to the free route, one "epoch tokens" line each.
//!
//! The Groq free-plan limits (30 rpm, 8K tokens/min, 200K tokens/day per model; home-config
//! apps/litellm/config.yaml, read 2026-11-19). The gateway route holds rpm 14 and tpm 8000 for
//! every caller on the key and is what stops a shared overrun. This ledger sees only ask-local's
//! own calls: it keeps them inside the route's minute window and under half the day, so fleet
//! trials keep the rest of the day.

use fleet_base::var;
use std::path::{Path, PathBuf};

pub const ROUTE: &str = "gateway-free";
const RPM: usize = 14; // mechanism: the gateway route's own rpm, not an operator choice
const TPM: u64 = 7000; // mechanism: the route's 8000 tpm less headroom
const DAY_TOKENS: u64 = 100_000; // mechanism: half the route's 200K a day, so fleet trials keep the rest
const DAY_S: i64 = 86_400; // mechanism: the route's day window
const MINUTE_S: i64 = 60; // mechanism: the route's rate window is one minute

/// `ASK_LOCAL_FREE_LEDGER`, else `${XDG_STATE_HOME:-~/.local/state}/ask-local/free-ledger`.
pub fn ledger_path() -> PathBuf {
    let set = var("ASK_LOCAL_FREE_LEDGER");
    if !set.is_empty() {
        return PathBuf::from(set);
    }
    let state = var("XDG_STATE_HOME");
    let base = if state.is_empty() {
        agent_core::session::home().join(".local/state")
    } else {
        PathBuf::from(state)
    };
    base.join("ask-local/free-ledger")
}

/// Why one more call of about `need` tokens may not go at `now`, given the booked `(epoch, tokens)`
/// calls; `None` when it may.
pub fn refusal(booked: &[(i64, u64)], now: i64, need: u64) -> Option<String> {
    let day: u64 = booked
        .iter()
        .filter(|b| now - b.0 < DAY_S)
        .map(|b| b.1)
        .sum();
    let minute: Vec<u64> = booked
        .iter()
        .filter(|b| now - b.0 < MINUTE_S)
        .map(|b| b.1)
        .collect();
    let (n, m) = (minute.len(), minute.iter().sum::<u64>());
    if need > TPM {
        Some(format!(
            "the call is about {need} tokens, over the {TPM} a minute the route takes"
        ))
    } else if n + 1 > RPM {
        Some(format!("{n} calls in the last minute, the limit is {RPM}"))
    } else if m + need > TPM {
        Some(format!(
            "{m} tokens went in the last minute, with this call over {TPM}"
        ))
    } else if day + need > DAY_TOKENS {
        Some(format!(
            "{day} tokens went in the last day, with this call over {DAY_TOKENS}"
        ))
    } else {
        None
    }
}

fn read(path: &Path) -> Vec<(i64, u64)> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            Some((f.next()?.parse().ok()?, f.next()?.parse().ok()?))
        })
        .collect()
}

/// Books one call of `need` tokens at `now`, dropping what is a day old, or says why not and books
/// nothing. The check and the booking share one lock, so two runs cannot both take the last slot.
/// A refused call is never waited out: the caller gets the local failure.
pub fn admit(ledger: &Path, now: i64, need: u64) -> Result<(), String> {
    let io = |e: std::io::Error| format!("cannot keep the ledger {}: {e}", ledger.display());
    if let Some(dir) = ledger.parent() {
        std::fs::create_dir_all(dir).map_err(io)?;
    }
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(format!("{}.lock", ledger.display()))
        .map_err(io)?;
    lock.lock().map_err(io)?;
    let mut booked = read(ledger);
    if let Some(why) = refusal(&booked, now, need) {
        return Err(why);
    }
    booked.retain(|b| now - b.0 < DAY_S);
    booked.push((now, need));
    let text: String = booked.iter().map(|(t, n)| format!("{t} {n}\n")).collect();
    let new = format!("{}.new", ledger.display());
    std::fs::write(&new, text).map_err(io)?;
    std::fs::rename(&new, ledger).map_err(io)
}
