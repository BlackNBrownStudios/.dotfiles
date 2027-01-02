//! `agent-core store <verb>`: where a bash or Python caller gets the path of a `~/.agent` store, over
//! [`agent_core::store`], so neither spells one by hand.
//!
//! - `root`: the store (`$AGENT_STORE_DIR`, else `~/.agent`)
//! - `dir NAME`: that store's directory; exit 1, said, for a name the registry lacks
//! - `dir NAME --write FILE`: the same for a caller that writes, FILE its own path (`"$0"`), which
//!   must be a writer the registry names

use super::usage;
use agent_core::store;
use std::path::PathBuf;

/// The directory of `name`, for `writer` to write when one is given; a link names the file it is.
fn dir(name: &str, writer: Option<&str>) -> Result<PathBuf, String> {
    let found = match writer {
        None => store::dir(name),
        Some(file) => {
            let real = std::fs::canonicalize(file).map_err(|e| format!("{file}: {e}"))?;
            store::write_dir(name, "", &real.to_string_lossy())
        }
    };
    found.map_err(|e| e.to_string())
}

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let found = match a.as_slice() {
        ["root"] => Ok(store::root()),
        ["dir", name] => dir(name, None),
        ["dir", name, "--write", file] => dir(name, Some(*file)),
        [verb, ..] => return usage(&format!("store: bad verb or arguments: {verb}")),
        [] => return usage("store: no verb"),
    };
    match found {
        Ok(p) => {
            println!("{}", p.display());
            0
        }
        Err(why) => {
            eprintln!("store: {why}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dir_to_write_is_only_the_writers() {
        assert!(dir("holds", None).is_ok());
        assert!(dir("no-such-store", None).unwrap_err().contains("no store"));
        let me = concat!(env!("CARGO_MANIFEST_DIR"), "/src/core_cli/store.rs");
        assert!(dir("holds", Some(me))
            .unwrap_err()
            .contains("does not write"));
        assert!(dir("holds", Some("/no/such/file")).is_err());
    }
}
