//! `--free`: the input is public, so when the local model is down or busy the one call is tried
//! once on route gateway-free, paced by a ledger of ask-local's own calls.
//!
//! The route's Groq free-plan limits are 30 rpm, 8K tokens a minute and 200K tokens a day per
//! model (home-config apps/litellm/config.yaml, read 2026-11-19). The gateway route holds rpm 14
//! and tpm 8000 for every caller on the key and is what stops a shared overrun. The ledger sees
//! only ask-local's own calls: it keeps them inside the route's minute window and under half the
//! day, so fleet trials keep the rest of the day.

use std::fs::{self, File, OpenOptions};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use super::request::{agentctl_run, Request};
use super::{die, done};
use crate::json::Value;

const FREE_ROUTE: &str = "gateway-free";
// mechanism: mirrors the gateway-free route's rpm (home-config apps/litellm/config.yaml), which is the setting
const FREE_RPM: u64 = 14; // limit(cost): the gateway route's rpm for the shared free key
                          // mechanism: kept under the gateway-free route's tpm, which is the setting
const FREE_TPM: u64 = 7000; // limit(cost): under the route's 8000 tokens a minute
                            // mechanism: ask-local's half of the free plan's 200K-token day, a share of a provider fact
const FREE_DAY_TOKENS: u64 = 100_000; // limit(cost): half the free plan's day, the rest for fleet trials
const MINUTE: u64 = 60; // mechanism: seconds in a minute

/// A failed local call the free route may take: no answer at all, a 429 or a 5xx. A refusal
/// (401, 403), a bad request or an empty answer would fail the same way there, so those stay
/// failures.
pub fn down(status: &str) -> bool {
    status == "000" || status == "429" || (status.len() == 3 && status.starts_with('5'))
}

fn ledger() -> PathBuf {
    agent_core::paths::state_dir("ASK_LOCAL_FREE_LEDGER", "ask-local/free-ledger")
}

/// The one call again on the free route, as public input, once the route resolves and the
/// ledger has room for it.
pub fn fallback(call: &Request, messages: &[Value], max_tokens: u64, raw: bool) -> i32 {
    // Resolve the route first (no tokens): a missing overlay or key must not spend a ledger slot.
    let bin = agentctl_run();
    let explain = crate::output(
        Command::new(&bin)
            .args(["--explain", "--role", "observe", "--route", FREE_ROUTE])
            .args(["--data-class", "public", "--harness", "raw", "-p"])
            .stdin(Stdio::null())
            .stdout(Stdio::null()),
    );
    match explain {
        Ok(o) if o.status.success() => {}
        Ok(o) => return die(&String::from_utf8_lossy(&o.stderr).replace('\n', " ")),
        Err(e) => return die(&format!("cannot run {bin}: {e}")),
    }
    // Prose runs three or four bytes to a token, dense JSON or code about two, so bytes/2 plus the
    // reply cap over-estimates prose and holds for most input; the gateway route still refuses a
    // real overrun.
    let need = Value::Arr(messages.to_vec()).to_json().len() as u64 / 2 + max_tokens;
    if let Err(why) = admit(&ledger(), need, agent_core::now() as u64) {
        eprintln!("ask-local: --free skipped, {why}");
        return 1;
    }
    eprintln!("ask-local: the local model did not answer, trying {FREE_ROUTE} (--free: the input is public)");
    done(call.ask(messages, FREE_ROUTE, Some("public"), raw))
}

/// Why a call of `need` tokens at `now` does not fit the ledger's `lines` ("epoch tokens"), or
/// None when it does.
fn refusal(lines: &str, need: u64, now: u64) -> Option<String> {
    let (mut day, mut calls, mut minute) = (0, 0, 0);
    for (at, tokens) in lines.lines().filter_map(entry) {
        let age = now.saturating_sub(at);
        if age < (crate::outcome_rows::DAY as u64) {
            day += tokens;
        }
        if age < MINUTE {
            calls += 1;
            minute += tokens;
        }
    }
    if need > FREE_TPM {
        Some(format!(
            "the call is about {need} tokens, over the {FREE_TPM} a minute the route takes"
        ))
    } else if calls + 1 > FREE_RPM {
        Some(format!(
            "{calls} calls in the last minute, the limit is {FREE_RPM}"
        ))
    } else if minute + need > FREE_TPM {
        Some(format!(
            "{minute} tokens went in the last minute, with this call over {FREE_TPM}"
        ))
    } else if day + need > FREE_DAY_TOKENS {
        Some(format!(
            "{day} tokens went in the last day, with this call over {FREE_DAY_TOKENS}"
        ))
    } else {
        None
    }
}

fn entry(line: &str) -> Option<(u64, u64)> {
    let mut f = line.split_whitespace();
    Some((f.next()?.parse().ok()?, f.next()?.parse().ok()?))
}

/// Books one call of `need` tokens, or says why it may not go and books nothing. The check and
/// the booking share one lock, so two runs cannot both take the last slot; a refused call is
/// never waited out. Entries older than a day drop out as it writes.
fn admit(path: &PathBuf, need: u64, now: u64) -> Result<(), String> {
    let io = |e: std::io::Error| format!("the ledger {}: {e}", path.display());
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(io)?;
    }
    let mut lock = path.as_os_str().to_owned();
    lock.push(".lock");
    let lock: File = OpenOptions::new()
        .create(true)
        .append(true)
        .open(lock)
        .map_err(io)?;
    lock.lock().map_err(io)?;
    let lines = fs::read_to_string(path).unwrap_or_default();
    if let Some(why) = refusal(&lines, need, now) {
        return Err(why);
    }
    let mut kept: String = lines
        .lines()
        .filter(|l| {
            entry(l)
                .is_some_and(|(at, _)| now.saturating_sub(at) < (crate::outcome_rows::DAY as u64))
        })
        .map(|l| format!("{l}\n"))
        .collect();
    kept.push_str(&format!("{now} {need}\n"));
    let mut new = path.as_os_str().to_owned();
    new.push(".new");
    fs::write(&new, kept)
        .and_then(|()| fs::rename(&new, path))
        .map_err(io)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn down_is_no_answer_a_429_or_a_5xx() {
        for s in ["000", "429", "500", "503"] {
            assert!(down(s), "{s}");
        }
        for s in ["", "200", "401", "403", "400", "5000"] {
            assert!(!down(s), "{s}");
        }
    }

    #[test]
    fn each_window_refuses_in_order() {
        let now = 1_000_000;
        assert!(refusal("", 7001, now)
            .unwrap()
            .starts_with("the call is about 7001 tokens"));
        let full: String = (0..14).map(|_| format!("{now} 10\n")).collect();
        assert_eq!(
            refusal(&full, 10, now).unwrap(),
            "14 calls in the last minute, the limit is 14"
        );
        assert!(refusal(&format!("{now} 6500\n"), 1000, now)
            .unwrap()
            .starts_with("6500 tokens went in the last minute"));
        let day = format!("{} 99500\n{} 50000\n", now - 3600, now - 90_000);
        assert!(refusal(&day, 1000, now)
            .unwrap()
            .starts_with("99500 tokens went in the last day"));
        assert_eq!(
            refusal(&format!("{} 50000\n", now - 90_000), 1000, now),
            None
        );
    }

    #[test]
    fn a_booking_drops_day_old_entries_and_a_refusal_books_nothing() {
        let dir = std::env::temp_dir().join(format!("ask-local-test.{}", std::process::id()));
        let path = dir.join("free-ledger");
        let now = 1_000_000;
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, format!("{} 50000\n", now - 90_000)).unwrap();
        admit(&path, 100, now).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), format!("{now} 100\n"));
        assert!(admit(&path, 7001, now).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), format!("{now} 100\n"));
        fs::remove_dir_all(&dir).unwrap();
    }
}
