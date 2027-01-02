//! One call's environment: what the run sets and removes, over the one this process started with.
//! The process's own is never written, since another thread may be reading it; a child of the
//! call gets these through [`CallEnv::command`], and the run's own code reads them through
//! [`CallEnv::get`].

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::process::Command;

#[derive(Default)]
pub(crate) struct CallEnv {
    /// Each name the run gave a value, or None for one it removed.
    over: BTreeMap<String, Option<String>>,
}

impl CallEnv {
    pub fn set(&mut self, k: &str, v: &str) {
        self.over.insert(k.into(), Some(v.into()));
    }

    /// [`CallEnv::set`], leaving `k` as it is when `v` is empty.
    pub fn set_some(&mut self, k: &str, v: &str) {
        if !v.is_empty() {
            self.set(k, v);
        }
    }

    pub fn unset(&mut self, k: &str) {
        self.over.insert(k.into(), None);
    }

    /// `$k` as a child of the call reads it, None when unset; an empty value is set.
    pub fn var(&self, k: &str) -> Option<String> {
        match self.over.get(k) {
            Some(v) => v.clone(),
            None => Some(fleet_base::var(k))
                .filter(|v| !v.is_empty() || fleet_base::exported::var_os(k).is_some()),
        }
    }

    /// [`CallEnv::var`], empty when unset.
    pub fn get(&self, k: &str) -> String {
        self.var(k).unwrap_or_default()
    }

    /// [`CallEnv::get`], an empty value read as unset.
    pub fn filled(&self, k: &str) -> Option<String> {
        Some(self.get(k)).filter(|v| !v.is_empty())
    }

    /// [`CallEnv::get`], `default` when unset or empty.
    pub fn get_or(&self, k: &str, default: &str) -> String {
        self.filled(k).unwrap_or_else(|| default.into())
    }

    /// The name the call is recorded and budgeted under, empty for a hand run.
    pub fn name(&self) -> String {
        crate::calls::name(|k| self.get(k))
    }

    /// The caps the call runs on.
    pub fn caps(&self) -> crate::budget::Caps {
        crate::budget::Caps::read(|k| self.get(k))
    }

    /// What the call's outcome is filed under.
    pub fn proof(&self) -> crate::proof::Env {
        crate::proof::Env::read(|k| self.get(k))
    }

    /// `program`, to run with this environment.
    pub fn command(&self, program: impl AsRef<OsStr>) -> Command {
        let mut c = Command::new(program);
        for (k, v) in &self.over {
            match v {
                Some(v) => c.env(k, v),
                None => c.env_remove(k),
            };
        }
        c
    }
}

/// What `cmd` sets (Some) or removes (None) for `k` itself; the outer None: it inherits `k`.
#[cfg(test)]
pub(crate) fn given(cmd: &Command, k: &str) -> Option<Option<String>> {
    cmd.get_envs()
        .find(|(n, _)| *n == k)
        .map(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::calls::Script;

    #[test]
    fn a_value_wins_over_the_process_s_and_reaches_only_the_child() {
        let t = Script::new();
        t.env("RUN_ENV_A", "ambient").env("RUN_ENV_B", "ambient");
        let mut env = CallEnv::default();
        assert_eq!(env.get("RUN_ENV_A"), "ambient");
        env.set("RUN_ENV_A", "mine");
        env.unset("RUN_ENV_B");
        env.set_some("RUN_ENV_C", "");
        env.set("RUN_ENV_D", "");
        assert_eq!(env.get("RUN_ENV_A"), "mine");
        assert_eq!(env.filled("RUN_ENV_B"), None);
        assert_eq!(env.var("RUN_ENV_B"), None);
        assert_eq!(env.var("RUN_ENV_C"), None);
        assert_eq!(env.var("RUN_ENV_D"), Some(String::new()));
        let cmd = env.command("x");
        assert_eq!(given(&cmd, "RUN_ENV_A"), Some(Some("mine".into())));
        assert_eq!(given(&cmd, "RUN_ENV_B"), Some(None));
        assert_eq!(given(&cmd, "RUN_ENV_C"), None);
        assert_eq!(given(&cmd, "RUN_ENV_D"), Some(Some(String::new())));
        assert!(std::env::var_os("RUN_ENV_A").is_none());
    }

    #[test]
    fn a_call_is_named_and_capped_from_its_own_values() {
        let mut env = CallEnv::default();
        env.set("AGENTCTL_AGENT", "judge");
        env.set("BUDGET_CALL_USD", "0.5");
        assert_eq!(env.name(), "judge");
        assert_eq!(crate::budget::call_usd(&env.caps()), "0.5");
        env.unset("AGENTCTL_AGENT");
        env.unset("AGENTCTL_NAME");
        assert_eq!(crate::budget::call_usd(&env.caps()), "");
    }
}
