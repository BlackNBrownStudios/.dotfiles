//! The settings a tool hands to the programs it starts and to its own readers, held here and not in the process
//! environment: `std::env::set_var` is unsound beside another thread (and unsafe in edition 2024), so an entry that
//! "exports" a value sets it once here. [`crate::var`] reads it before the environment, and [`crate::output`],
//! [`crate::status`] and [`crate::spawn`] add it to each child's environment unless that command sets the name itself.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::sync::{Mutex, MutexGuard, OnceLock};

type Held = HashMap<String, Option<OsString>>;

fn held() -> MutexGuard<'static, Held> {
    static HELD: OnceLock<Mutex<Held>> = OnceLock::new();
    HELD.get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|p| p.into_inner())
}

/// What is exported now, for a call that runs a verb in this process and puts the settings back after it.
#[derive(Clone)]
pub struct Snapshot(Held);

pub fn snapshot() -> Snapshot {
    Snapshot(held().clone())
}

/// Puts back what [`snapshot`] took: a setting the verb exported goes, one it unset returns.
pub fn restore(s: Snapshot) {
    *held() = s.0;
}

/// `k` is `v` for this process's readers and its children from now on.
pub fn set(k: &str, v: impl AsRef<OsStr>) {
    held().insert(k.into(), Some(v.as_ref().to_os_string()));
}

/// `k` is unset for this process's readers and its children, whatever the environment it started with holds.
pub fn unset(k: &str) {
    held().insert(k.into(), None);
}

/// `k` is `v` unless it is already set, here or in the environment the process started with.
pub fn default(k: &str, v: impl AsRef<OsStr>) {
    if var_os(k).is_none() {
        set(k, v);
    }
}

/// What `k` is: the exported value, else the process environment's.
pub fn var_os(k: &str) -> Option<OsString> {
    match held().get(k) {
        Some(v) => v.clone(),
        None => std::env::var_os(k),
    }
}

/// Adds every exported setting `cmd` does not set itself to its environment.
pub(crate) fn apply(cmd: &mut std::process::Command) {
    let held = held();
    if held.is_empty() {
        return;
    }
    let own: Vec<OsString> = cmd.get_envs().map(|(k, _)| k.to_os_string()).collect();
    for (k, v) in held.iter() {
        if own.iter().any(|o| o == OsStr::new(k)) {
            continue;
        }
        match v {
            Some(v) => cmd.env(k, v),
            None => cmd.env_remove(k),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_exported_value_reaches_a_reader_and_a_child_unless_the_child_sets_it() {
        set("FLEET_BASE_EXPORTED_T1", "a");
        assert_eq!(var_os("FLEET_BASE_EXPORTED_T1").unwrap(), "a");
        let mut cmd = std::process::Command::new("sh");
        cmd.args(["-c", "printf %s \"$FLEET_BASE_EXPORTED_T1\""]);
        let out = crate::output(&mut cmd).unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "a");
        let mut own = std::process::Command::new("sh");
        own.args(["-c", "printf %s \"$FLEET_BASE_EXPORTED_T1\""])
            .env("FLEET_BASE_EXPORTED_T1", "b");
        let out = crate::output(&mut own).unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "b");
    }

    #[test]
    fn unset_hides_the_environment_and_default_keeps_a_set_value() {
        unset("FLEET_BASE_EXPORTED_T2");
        assert_eq!(var_os("FLEET_BASE_EXPORTED_T2"), None);
        default("FLEET_BASE_EXPORTED_T2", "x");
        assert_eq!(var_os("FLEET_BASE_EXPORTED_T2").unwrap(), "x");
        default("FLEET_BASE_EXPORTED_T2", "y");
        assert_eq!(var_os("FLEET_BASE_EXPORTED_T2").unwrap(), "x");
    }
}
