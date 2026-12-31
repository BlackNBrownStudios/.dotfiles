//! A tool's defaults.conf, one KEY=value a line, each with its why, under the env: how fleet-shepherd
//! (shepherd/conf.rs), fleet-sessions (sessions/conf.rs) and fleet-triage (triage/asks.rs) read theirs.

use agent_core::paths;
use fleet_base::env_set;
use std::path::PathBuf;

/// The close timer both close readers share, fleet-sessions' close verdict (sessions/close.rs) and the
/// shepherd's close pass, so it sits below both tools: a session quiet this many minutes with nothing to
/// land closes; the human asked for 60m on everything but a chat (2026-11-18). The env wins.
pub const IDLE_CLOSE: Defaults = Defaults("FLEET_IDLE_CLOSE_MIN=60\n");

/// The text of a defaults.conf, `include_str!`ed by the tool that owns it.
pub struct Defaults(pub &'static str);

impl Defaults {
    /// The default of `key`, `{home}`, `{state}` and `{cache}` (the XDG state and cache homes) filled in; None for a key
    /// the file does not carry.
    pub fn of(&self, key: &str) -> Option<String> {
        let line = |l: &'static str| l.split_once('=').filter(|(k, _)| *k == key);
        let mut set = self.0.lines().filter(|l| !l.starts_with('#'));
        let (_, v) = set.find_map(line)?;
        let fill =
            |v: String, (name, dir): (&str, PathBuf)| v.replace(name, &dir.to_string_lossy());
        let dirs = [
            ("{home}", agent_core::session::home()),
            ("{state}", paths::state_home()),
            ("{cache}", paths::cache_home()),
        ];
        Some(dirs.into_iter().fold(v.to_string(), fill))
    }

    /// `key` from the env when set and not empty, else its default.
    pub fn value(&self, key: &str) -> String {
        env_set(key).unwrap_or_else(|| self.of(key).unwrap_or_default())
    }

    /// `key` from the env when set, empty included (which turns it off), else its default.
    pub fn switch(&self, key: &str) -> String {
        std::env::var(key).unwrap_or_else(|_| self.of(key).unwrap_or_default())
    }
}

/// `v`, the value of `key`, as a whole number, 0 or more; Err names the key and what it read.
pub fn whole(key: &str, v: &str) -> Result<i64, String> {
    v.parse()
        .ok()
        .filter(|n| *n >= 0)
        .ok_or_else(|| format!("{key} is not a whole number: {v:?}"))
}
