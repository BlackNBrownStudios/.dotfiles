//! The context a verb runs on, read once at its start: the environment defaults (defaults.conf,
//! each with its why), the pass debounce (a setting, runner.shepherd.*), the
//! stores, and the pass's tmux place. The env wins over a default whenever it is set and not
//! empty, as the bash entry's `: "${KEY:=default}"` had it, so a test or a hand run sets any of them.

use super::ledger;
use super::Ctx;
use crate::acct::accounts::env_set;
use std::path::PathBuf;

const ENV_DEFAULTS: &str = include_str!("defaults.conf");

/// defaults.conf's value of `key` with `{state}` filled in; None for a key it does not carry.
fn default_of(key: &str) -> Option<String> {
    ENV_DEFAULTS
        .lines()
        .filter(|l| !l.starts_with('#'))
        .find_map(|l| l.split_once('=').filter(|(k, _)| *k == key))
        .map(|(_, v)| {
            let state = agent_core::paths::state_home();
            v.replace("{state}", &state.to_string_lossy())
        })
}

/// `key` from the env when set and not empty, else from defaults.conf.
pub fn value(key: &str) -> String {
    env_set(key).unwrap_or_else(|| default_of(key).unwrap_or_default())
}

/// `key` as a whole number (minutes, seconds or a count); Err names the key and what it read.
pub fn whole(key: &str) -> Result<i64, String> {
    let v = value(key);
    v.parse()
        .ok()
        .filter(|n: &i64| *n >= 0)
        .ok_or(format!("{key} is not a whole number: {v:?}"))
}

/// The debounce setting and the idle close minutes, read in process (agent_core::settings): the
/// env's FLEET_IDLE_CLOSE_MIN wins over the setting session.FLEET_IDLE_CLOSE_MIN, for a test. Err is
/// the exit code once the settings layer has said why on stderr.
fn settings(local: &std::path::Path) -> Result<(String, String), i32> {
    use agent_core::settings::{say, Settings};
    let fail = |e: String| {
        say("fleet-shepherd", &e);
        1
    };
    let s = Settings::from_env(&agent_core::settings::checkout(local)).map_err(fail)?;
    let debounce = s
        .require("runner.shepherd.FLEET_SHEPHERD_DEBOUNCE_MIN")
        .map_err(fail)?;
    let idle = env_set("FLEET_IDLE_CLOSE_MIN").unwrap_or_else(|| {
        s.get("session.FLEET_IDLE_CLOSE_MIN").unwrap_or_else(|e| {
            say("fleet-shepherd", &e);
            String::new()
        })
    });
    Ok((debounce, idle))
}

/// The tmux server the pass session lives on: FLEET_SHEPHERD_SERVER, else the one tmux-world
/// names for the session; empty when no world declares it (run refuses then).
pub(super) fn server(session: &str) -> String {
    env_set("FLEET_SHEPHERD_SERVER").unwrap_or_else(|| {
        super::sys::run(super::sys::cmd(&["tmux-world", "session", session])).out
    })
}

/// session.FLEET_IDLE_CLOSE_MIN as whole minutes, else 1 having said why.
fn idle_min(idle: &str) -> Result<i64, i32> {
    idle.parse().ok().filter(|_| idle.bytes().all(|b| b.is_ascii_digit())).ok_or_else(|| {
        eprintln!("fleet-shepherd: FLEET_IDLE_CLOSE_MIN is not a whole number (the session.FLEET_IDLE_CLOSE_MIN setting, else the env)");
        1
    })
}

/// The directory the pass pane starts in: FLEET_SHEPHERD_CWD, else the dotfiles checkout.
fn pass_cwd() -> PathBuf {
    env_set("FLEET_SHEPHERD_CWD")
        .or_else(|| env_set("DOTFILES"))
        .map_or_else(
            || agent_core::session::home().join(".dotfiles"),
            PathBuf::from,
        )
}

impl Ctx {
    /// The context, or the exit code once it has said why: 1 for a setting it cannot read (as
    /// `agent-core settings require`), 2 for a number that is not one.
    pub fn load() -> Result<Ctx, i32> {
        let local = fleet_base::checkout::local().map_err(|e| ledger::die(&e))?;
        let bin = local.join("bin");
        let (debounce, idle) = settings(&local)?;
        let idle_close_min = idle_min(&idle)?;
        let debounce_min = debounce.parse().map_err(|_| {
            ledger::die(&format!(
                "runner.shepherd.FLEET_SHEPHERD_DEBOUNCE_MIN is {debounce:?}, not whole minutes"
            ))
        })?;
        let w = |k: &str| whole(k).map_err(|e| ledger::die(&e));
        let session = value("FLEET_SHEPHERD_SESSION");
        Ok(Ctx {
            name: env_set("AGENTCTL_NAME").unwrap_or_else(|| "shepherd".into()),
            ledger: agent_core::store::env_dir("FLEET_SHEPHERD_DIR", "shepherd"),
            state: agent_core::vocab::fleet_state_file(),
            lease_min: w("FLEET_SHEPHERD_LEASE_MIN")?,
            idle_close_min,
            takeover_min: w("FLEET_SHEPHERD_TAKEOVER_MIN")?,
            takeover_tries: w("FLEET_SHEPHERD_TAKEOVER_TRIES")?,
            budget_extend: w("FLEET_SHEPHERD_BUDGET_EXTEND")?,
            quarantine: PathBuf::from(value("FLEET_SHEPHERD_QUARANTINE")),
            shared_project: value("FLEET_SHARED_RED_PROJECT"),
            server: server(&session),
            window: value("FLEET_SHEPHERD_WINDOW"),
            needs_nudge_min: w("FLEET_SHEPHERD_NEEDS_NUDGE_MIN")?,
            limit_idle: w("FLEET_SHEPHERD_LIMIT_IDLE")?,
            landing_wait_min: w("FLEET_SHEPHERD_LANDING_WAIT_MIN")?,
            critical_min: w("FLEET_SHEPHERD_CRITICAL_MIN")?,
            ghost_age_h: w("FLEET_SHEPHERD_GHOST_AGE_H")?,
            parked_dir: agent_core::store::env_dir("CLAUDE_ACCT_PARKED_DIR", "parked"),
            debounce_min,
            tick_slack_min: w("FLEET_SHEPHERD_TICK_SLACK_MIN")?,
            skip_max_min: w("FLEET_SHEPHERD_SKIP_MAX_MIN")?,
            functions: env_set("FLEET_LEAD_FUNCTIONS")
                .map(PathBuf::from)
                .unwrap_or_else(|| local.join("../.config/fleet-lead/functions.tsv")),
            pass_max_min: w("FLEET_SHEPHERD_PASS_MAX_MIN")?,
            check_wait: w("FLEET_SHEPHERD_CHECK_WAIT")?,
            usage_wait: w("FLEET_SHEPHERD_USAGE_WAIT")?,
            pass_cwd: pass_cwd(),
            session,
            bin,
        })
    }

    /// The line that attaches the human to the pass window.
    pub fn attach(&self) -> String {
        format!(
            "tmux -L {} attach -t {}:{}",
            self.server, self.session, self.window
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_default_parses_and_the_numbers_are_whole() {
        let keys: Vec<&str> = ENV_DEFAULTS
            .lines()
            .filter(|l| !l.starts_with('#') && !l.is_empty())
            .map(|l| l.split_once('=').expect("KEY=value").0)
            .collect();
        assert!(keys.len() >= 18, "{keys:?}");
        for k in keys
            .iter()
            .filter(|k| k.ends_with("_MIN") || k.ends_with("_WAIT"))
        {
            assert!(default_of(k).unwrap().parse::<i64>().is_ok(), "{k}");
        }
        assert!(default_of("FLEET_SHEPHERD_QUARANTINE")
            .unwrap()
            .ends_with("/ci/quarantine.json"));
        assert!(!default_of("FLEET_SHEPHERD_QUARANTINE")
            .unwrap()
            .contains('{'));
        assert_eq!(
            default_of("FLEET_SHEPHERD_WINDOW").as_deref(),
            Some("shepherd")
        );
        assert_eq!(default_of("NOPE"), None);
    }
}
