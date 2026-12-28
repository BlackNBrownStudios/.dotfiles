//! The context a verb runs on, read once at its start: the environment defaults (defaults.conf,
//! each with its why), the pass debounce (a line of the shepherd's runner conf), the
//! stores, and the pass's tmux place. The env wins over a default whenever it is set and not
//! empty, as the bash entry's `: "${KEY:=default}"` had it, so a test or a hand run sets any of them.

use super::ledger;
use super::Ctx;
use crate::defaults::{whole, Defaults};
use crate::env_set;
use std::path::PathBuf;

const ENV_DEFAULTS: Defaults = Defaults(include_str!("defaults.conf"));

/// The pass debounce's line in the shepherd's runner conf (shepherd.conf), its one home.
pub const DEBOUNCE: &str = "FLEET_SHEPHERD_DEBOUNCE_MIN";

/// `key` from the env when set and not empty, else from defaults.conf.
pub fn value(key: &str) -> String {
    ENV_DEFAULTS.value(key)
}

/// The debounce, the FLEET_SHEPHERD_DEBOUNCE_MIN line of the shepherd's runner conf, and the idle
/// close minutes, read in process (agent_core::settings): the env's FLEET_IDLE_CLOSE_MIN wins over
/// the setting session.FLEET_IDLE_CLOSE_MIN, for a test. Err is the exit code once it has said why
/// on stderr.
fn settings(local: &std::path::Path) -> Result<(String, String), i32> {
    use agent_core::settings::{say, Settings};
    let fail = |e: String| {
        say("fleet-shepherd", &e);
        1
    };
    let debounce = agent_core::conf::runner_value("shepherd", DEBOUNCE).map_err(fail)?;
    let s = Settings::from_env(&agent_core::settings::checkout(local)).map_err(fail)?;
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
        let local = crate::front::local().map_err(|e| ledger::die(&e))?;
        let bin = local.join("bin");
        let (debounce, idle) = settings(&local)?;
        let idle_close_min = idle_min(&idle)?;
        let debounce_min = debounce.parse().map_err(|_| {
            ledger::die(&format!(
                "{DEBOUNCE} in the shepherd's conf is {debounce:?}, not whole minutes"
            ))
        })?;
        let w = |k: &str| whole(k, &value(k)).map_err(|e| ledger::die(&e));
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
            .0
            .lines()
            .filter(|l| !l.starts_with('#') && !l.is_empty())
            .map(|l| l.split_once('=').expect("KEY=value").0)
            .collect();
        assert!(keys.len() >= 18, "{keys:?}");
        for k in keys
            .iter()
            .filter(|k| k.ends_with("_MIN") || k.ends_with("_WAIT"))
        {
            assert!(ENV_DEFAULTS.of(k).unwrap().parse::<i64>().is_ok(), "{k}");
        }
        assert!(ENV_DEFAULTS
            .of("FLEET_SHEPHERD_QUARANTINE")
            .unwrap()
            .ends_with("/ci/quarantine.json"));
        assert!(!ENV_DEFAULTS
            .of("FLEET_SHEPHERD_QUARANTINE")
            .unwrap()
            .contains('{'));
        assert_eq!(
            ENV_DEFAULTS.of("FLEET_SHEPHERD_WINDOW").as_deref(),
            Some("shepherd")
        );
        assert_eq!(ENV_DEFAULTS.of("NOPE"), None);
    }
}
