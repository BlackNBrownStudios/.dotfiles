//! The one place Rust gets the path of a `~/.agent` store. The registry
//! `.config/agent-stores/stores.json` names every store and the file that writes it; [`dir`]
//! resolves a name against it, so a store nobody registered has no path, and [`write_dir`] (through
//! [`store_write_dir!`](crate::store_write_dir)) gives a path to write only to that writer. The
//! shell side is `.local/lib/agent-store.sh`; `agent-store-check` counts the files still spelling a
//! store path by hand.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Result};
use serde_json::Value;

/// The registry, built in: a new store needs its line there before any code can resolve it.
const REGISTRY: &str = include_str!("../../../../.config/agent-stores/stores.json");

/// The store: `$AGENT_STORE_DIR`, else `~/.agent`.
pub fn root() -> PathBuf {
    crate::paths::env_path("AGENT_STORE_DIR")
        .unwrap_or_else(|| crate::session::home().join(".agent"))
}

/// `<root>/<name>`, or an error for a name the registry lacks.
pub fn dir(name: &str) -> Result<PathBuf> {
    writers(REGISTRY, name)?;
    Ok(root().join(name))
}

/// `dir(name)` for a write from the source file asking (its crate's `manifest_dir` and its
/// `file!()`), which must be a writer the registry names for that store. Call it through
/// [`store_write_dir!`](crate::store_write_dir), which passes the caller's own.
pub fn write_dir(name: &str, manifest_dir: &str, file: &str) -> Result<PathBuf> {
    let ws = writers(REGISTRY, name)?;
    let caller = caller_path(manifest_dir, file);
    if !ws.iter().any(|w| writes(w, &caller)) {
        bail!(
            "{} does not write the store '{name}'; its writer is {} (.config/agent-stores/stores.json)",
            caller.display(),
            if ws.is_empty() { "none".to_string() } else { ws.join(", ") }
        );
    }
    Ok(root().join(name))
}

/// The path of a store this source file writes: `agent_core::store_write_dir!("holds")`.
#[macro_export]
macro_rules! store_write_dir {
    ($name:expr) => {
        $crate::store::write_dir($name, env!("CARGO_MANIFEST_DIR"), file!())
    };
}

/// The store's writers as the registry spells them, or an error for an unknown store.
fn writers(registry: &str, name: &str) -> Result<Vec<String>> {
    let v: Value = serde_json::from_str(registry)?;
    let s = v.get("stores").and_then(|s| s.get(name)).ok_or_else(|| {
        anyhow!("no store '{name}' in .config/agent-stores/stores.json: add it there first")
    })?;
    let list = match s.get("writers") {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|w| w.as_str().map(String::from))
            .collect(),
        _ => s
            .get("writer")
            .and_then(Value::as_str)
            .map(String::from)
            .into_iter()
            .collect(),
    };
    Ok(list)
}

/// The caller's source file: `file!()` is relative to its crate's manifest dir, or absolute for a
/// crate built as a path dependency.
fn caller_path(manifest_dir: &str, file: &str) -> PathBuf {
    let f = Path::new(file);
    if f.is_absolute() {
        f.to_path_buf()
    } else {
        Path::new(manifest_dir).join(f)
    }
}

/// Whether the registry writer `w` (a repo path, `private:<path>`, or `skill:<name>`, which no
/// code is) names the source file `caller`.
fn writes(w: &str, caller: &Path) -> bool {
    if w.starts_with("skill:") {
        return false;
    }
    caller.ends_with(w.trim_start_matches("private:"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const REG: &str = r#"{"stores": {
        "holds": {"writer": ".local/bin/agent-hold", "holds": "x"},
        "plans": {"writers": [".local/src/notes-cli/src/live_plans.rs", "skill:wind-down"], "holds": "y"},
        "legacy": {"writers": [], "holds": "z"}}}"#;

    #[test]
    fn an_unknown_store_has_no_path() {
        assert!(writers(REG, "nope").is_err());
        assert_eq!(
            writers(REG, "holds").unwrap(),
            vec![".local/bin/agent-hold"]
        );
        assert!(writers(REG, "legacy").unwrap().is_empty());
    }

    #[test]
    fn only_a_named_writer_matches() {
        let rs = caller_path("/r/.local/src/notes-cli", "src/live_plans.rs");
        assert!(writes(".local/src/notes-cli/src/live_plans.rs", &rs));
        assert!(!writes(".local/src/hub-core/src/live_plans.rs", &rs));
        assert!(!writes("skill:wind-down", &rs));
        let abs = caller_path("/x/hub-core", "/r/.local/src/notes-cli/src/live_plans.rs");
        assert!(writes(".local/src/notes-cli/src/live_plans.rs", &abs));
        // A component match, never a substring one.
        assert!(!writes(
            "src/live_plans.rs",
            &caller_path("/r/x", "notsrc/live_plans.rs")
        ));
    }

    #[test]
    fn the_built_in_registry_parses_and_names_holds() {
        assert!(dir("holds").is_ok());
        assert!(dir("no-such-store").is_err());
        assert!(write_dir("holds", env!("CARGO_MANIFEST_DIR"), file!()).is_err());
    }
}
