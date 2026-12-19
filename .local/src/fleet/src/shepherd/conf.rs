//! The context a verb runs on, read once at its start: the environment defaults (defaults.conf,
//! each with its why), the pass timing and session budgets (settings runner.shepherd.*), the
//! stores, and the pass's tmux place. The env wins over a default whenever it is set and not
//! empty, as the bash entry's `: "${KEY:=default}"` had it, so a test or a hand run sets any of them.

use super::ledger;
use super::Ctx;
use crate::acct::accounts::env_set;
use std::path::PathBuf;

const ENV_DEFAULTS: &str = include_str!("defaults.conf");

/// The settings every verb reads (runner.shepherd.FLEET_SHEPHERD_<key>), in the order the loader
/// prints them; STUCK_MIN is read by `stuck` itself, but a broken one stops every verb, as it did.
const SETTINGS: [&str; 8] = [
    "DEBOUNCE_MIN",
    "UNHANDLED_MIN",
    "NUDGE_GAP_MIN",
    "STUCK_MIN",
    "BUDGET_S",
    "BUDGET_M",
    "BUDGET_L",
    "BUDGET_USD",
];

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

/// `body` run by bash after it sourced lib/settings.sh, the one settings reader, with `args` as
/// its `$@` and `name` as `$0`: its stdout, or None when bash could not run or it exited non-zero
/// (settings.sh said why on stderr). The one place the fleet crate crosses into settings.sh.
pub(crate) fn settings_bash(
    name: &str,
    lib: &std::path::Path,
    body: &str,
    args: &[&str],
) -> Option<String> {
    let mut c = std::process::Command::new("bash");
    c.args(["-c", &format!(". \"$1\" || exit 1\nshift\n{body}"), name])
        .arg(lib.join("settings.sh"))
        .args(args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::inherit());
    let o = crate::output(&mut c).ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// The eight settings and the idle close minutes, in one bash over settings.sh: the env's
/// FLEET_IDLE_CLOSE_MIN wins over the setting session.FLEET_IDLE_CLOSE_MIN, for a test. Err is the
/// exit code; settings.sh has said why on stderr.
fn settings(lib: &std::path::Path) -> Result<(Vec<String>, String), i32> {
    const SCRIPT: &str = r#"for k in "$@"; do v=$(settings_require "runner.shepherd.FLEET_SHEPHERD_$k") || exit 1; printf '%s\0' "$v"; done
: "${FLEET_IDLE_CLOSE_MIN:=$(settings_get session.FLEET_IDLE_CLOSE_MIN)}"
printf '%s\0' "$FLEET_IDLE_CLOSE_MIN""#;
    let out = settings_bash("fleet-shepherd", lib, SCRIPT, &SETTINGS).ok_or(1)?;
    let mut v: Vec<String> = out.split('\0').map(str::to_string).collect();
    v.truncate(SETTINGS.len() + 1);
    let idle = v.pop().filter(|_| v.len() == SETTINGS.len()).ok_or(1)?;
    Ok((v, idle))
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
    /// The context, or the exit code once it has said why: 1 for a setting it cannot read (as the
    /// bash entry's settings_require), 2 for a number that is not one.
    pub fn load() -> Result<Ctx, i32> {
        let local = crate::front::local().map_err(|e| ledger::die(&e))?;
        let bin = local.join("bin");
        let (s, idle) = settings(&local.join("lib"))?;
        let idle_close_min = idle_min(&idle)?;
        let set = |k: &str| s[SETTINGS.iter().position(|x| *x == k).unwrap_or(0)].clone();
        let mins = |k: &str| -> Result<i64, i32> {
            let v = set(k);
            v.parse().map_err(|_| {
                ledger::die(&format!(
                    "runner.shepherd.FLEET_SHEPHERD_{k} is {v:?}, not whole minutes"
                ))
            })
        };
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
            budget_s: set("BUDGET_S"),
            budget_m: set("BUDGET_M"),
            budget_l: set("BUDGET_L"),
            budget_usd: set("BUDGET_USD"),
            budget_extend: w("FLEET_SHEPHERD_BUDGET_EXTEND")?,
            quarantine: PathBuf::from(value("FLEET_SHEPHERD_QUARANTINE")),
            shared_project: value("FLEET_SHARED_RED_PROJECT"),
            server: server(&session),
            window: value("FLEET_SHEPHERD_WINDOW"),
            needs_nudge_min: w("FLEET_SHEPHERD_NEEDS_NUDGE_MIN")?,
            nudge_gap_min: mins("NUDGE_GAP_MIN")?,
            limit_idle: w("FLEET_SHEPHERD_LIMIT_IDLE")?,
            landing_wait_min: w("FLEET_SHEPHERD_LANDING_WAIT_MIN")?,
            critical_min: w("FLEET_SHEPHERD_CRITICAL_MIN")?,
            ghost_age_h: w("FLEET_SHEPHERD_GHOST_AGE_H")?,
            parked_dir: agent_core::store::env_dir("CLAUDE_ACCT_PARKED_DIR", "parked"),
            unhandled_min: mins("UNHANDLED_MIN")?,
            debounce_min: mins("DEBOUNCE_MIN")?,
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
            hosts: Default::default(),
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
