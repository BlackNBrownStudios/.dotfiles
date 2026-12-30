//! The one place Rust gets the path of a `~/.agent` store. The registry
//! `.config/agent-stores/stores.json` names every store and the file that writes it; [`dir`]
//! resolves a name against it, so a store nobody registered has no path, and [`write_dir`] (through
//! [`store_write_dir!`](crate::store_write_dir)) gives a path to write only to that writer. A
//! literal name goes through [`path`], [`env_dir`] or [`under`], which need no `Result`: the
//! registry is built in, and `agent-store-check --names` fails CI on a name passed to them that it
//! lacks. The shell side is `.local/lib/agent-store.sh`; `agent-store-check` counts the files still
//! spelling a store path by hand.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{anyhow, bail, Result};
use serde_json::Value;

/// The registry, built in: a new store needs its line there before any code can resolve it.
const REGISTRY: &str = include_str!("../../../../.config/agent-stores/stores.json");

/// The built-in registry, parsed once a process.
fn registry() -> &'static Value {
    static V: OnceLock<Value> = OnceLock::new();
    V.get_or_init(|| {
        serde_json::from_str(REGISTRY).expect("stores.json is JSON (agent-store-check)")
    })
}

/// The store: `$AGENT_STORE_DIR`, else `~/.agent`.
pub fn root() -> PathBuf {
    crate::paths::env_path("AGENT_STORE_DIR")
        .unwrap_or_else(|| crate::session::home().join(".agent"))
}

/// `<root>/<name>`, or an error for a name the registry lacks.
pub fn dir(name: &str) -> Result<PathBuf> {
    writers(registry(), name)?;
    Ok(root().join(name))
}

/// `dir(name)` for a literal `name`. CI proves each name the code passes here is registered
/// (`agent-store-check --names`), so an unknown one is a bug and panics.
pub fn path(name: &'static str) -> PathBuf {
    known(name);
    root().join(name)
}

/// What `$var` names when it is set and not empty, else `path(name)`: the env override the
/// store's writer reads (`AGENT_HOLD_DIR`), so a reader finds what the writer wrote.
pub fn env_dir(var: &str, name: &'static str) -> PathBuf {
    crate::paths::env_path(var).unwrap_or_else(|| path(name))
}

/// The dispatcher's state directory.
pub fn dispatch_dir() -> PathBuf {
    env_dir("FLEET_DISPATCH_DIR", "dispatch")
}

/// The store `name` under a given `home` (`<home>/.agent/<name>`), for a caller that holds an
/// injected home instead of this process's, as `paths::state_under` is for the state home. It does
/// not read `$AGENT_STORE_DIR`, which belongs to this process: a caller with an injected home is a
/// test fixture or reads another user's tree, and either names its own home.
pub fn under(home: &Path, name: &'static str) -> PathBuf {
    known(name);
    home.join(".agent").join(name)
}

fn known(name: &str) {
    if let Err(e) = writers(registry(), name) {
        panic!("{e}");
    }
}

/// `dir(name)` for a write from the source file asking (its crate's `manifest_dir` and its
/// `file!()`), which must be a writer the registry names for that store. Call it through
/// [`store_write_dir!`](crate::store_write_dir), which passes the caller's own.
pub fn write_dir(name: &str, manifest_dir: &str, file: &str) -> Result<PathBuf> {
    let ws = writers(registry(), name)?;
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

/// The writers of store `name` as the registry spells them: checkout-relative paths, `private:` for
/// the overlay's. A caller that runs a store's writer finds it here, not by a path of its own.
pub fn writers_of(name: &str) -> Result<Vec<String>> {
    writers(registry(), name)
}

/// The store's writers as the registry spells them, or an error for an unknown store.
fn writers(registry: &Value, name: &str) -> Result<Vec<String>> {
    let s = registry
        .get("stores")
        .and_then(|s| s.get(name))
        .ok_or_else(|| {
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

/// The caller's source file: `file!()` is relative to the dir rustc ran in, the workspace root: the
/// crate's own manifest dir when it is its own workspace, an ancestor for a workspace member (the
/// .local/src workspace, ar-10965), so the outermost ancestor that puts the file inside the crate is
/// that root; absolute for a crate built from outside the workspace.
fn caller_path(manifest_dir: &str, file: &str) -> PathBuf {
    let (m, f) = (Path::new(manifest_dir), Path::new(file));
    if f.is_absolute() {
        return f.to_path_buf();
    }
    m.ancestors()
        .map(|a| a.join(f))
        .filter(|p| p.starts_with(m))
        .last()
        .unwrap_or_else(|| m.join(f))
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
        let reg: Value = serde_json::from_str(REG).unwrap();
        assert!(writers(&reg, "nope").is_err());
        assert_eq!(
            writers(&reg, "holds").unwrap(),
            vec![".local/bin/agent-hold"]
        );
        assert!(writers(&reg, "legacy").unwrap().is_empty());
    }

    #[test]
    fn only_a_named_writer_matches() {
        let rs = caller_path("/r/.local/src/notes-cli", "src/live_plans.rs");
        assert!(writes(".local/src/notes-cli/src/live_plans.rs", &rs));
        assert!(!writes(".local/src/hub-core/src/live_plans.rs", &rs));
        assert!(!writes("skill:wind-down", &rs));
        let abs = caller_path("/x/hub-core", "/r/.local/src/notes-cli/src/live_plans.rs");
        assert!(writes(".local/src/notes-cli/src/live_plans.rs", &abs));
        // A workspace member's file!() is relative to the workspace root, not to the crate.
        let ws = caller_path("/r/.local/src/notes-cli", "notes-cli/src/live_plans.rs");
        assert!(writes(".local/src/notes-cli/src/live_plans.rs", &ws));
        // What the macro passes in this build names this very file, which exists.
        assert!(caller_path(env!("CARGO_MANIFEST_DIR"), file!()).is_file());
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
        assert!(path("holds").ends_with("holds"));
        assert_eq!(
            under(Path::new("/h"), "queue"),
            Path::new("/h/.agent/queue")
        );
    }

    #[test]
    #[should_panic(expected = "no store 'no-such-store'")]
    fn a_literal_name_the_registry_lacks_panics() {
        path("no-such-store");
    }
}
