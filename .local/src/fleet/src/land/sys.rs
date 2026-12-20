//! What adopt-prs and validate reach outside the crate, each the way their bash reached it: the
//! dispatch journal (logline), the queue (`agent-queue show`), the forge reads of the shared
//! forge-pr.sh through the `forge-pr` program over dispatch's project map, and dispatch's state dir.

use crate::ask::sys::{run, Opt, Ran};
use crate::json::{self, Value};
use std::path::PathBuf;

pub const TOOL: &str = "fleet-dispatch";

/// logline: one journal line under fleet-dispatch's tag; a logger that fails drops it, as the
/// bash's `|| :` did.
pub fn logline(msg: &str) {
    run(&["logger", "-t", TOOL, "--", msg], &Opt::silent());
}

/// `agent-queue show <slug> --json`: the item, None when the queue has none or answers no JSON.
pub fn show(slug: &str) -> Option<Value> {
    let r = run(&["agent-queue", "show", slug, "--json"], &Opt::quiet());
    if !r.ok() {
        return None;
    }
    json::parse(r.out.trim())
}

/// item_state: the item's state, empty when the queue has no such item.
pub fn item_state(slug: &str) -> String {
    show(slug)
        .map(|it| crate::dispatch::key_text(&it, "state"))
        .unwrap_or_default()
}

/// The last line a failed child printed, as `${out##*$'\n'}` reads its `2>&1`: stderr's when it
/// said anything there, else stdout's.
pub fn last_line(r: &Ran) -> String {
    let text = if r.err.trim().is_empty() { &r.out } else { &r.err };
    let text = text.trim_end_matches('\n');
    text.rsplit('\n').next().unwrap_or("").to_string()
}

/// The project map dispatch reads (the entry's DISPATCH_PROJECT_MAP): `$DISPATCH_PROJECT_MAP`,
/// else project_map_file's `$PROJECT_MAP_FILE`, else the stowed one.
pub fn map_path() -> PathBuf {
    let set = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    set("DISPATCH_PROJECT_MAP")
        .or_else(|| set("PROJECT_MAP_FILE"))
        .unwrap_or_else(|| {
            agent_core::session::home().join(".config/shared-hooks/project-map.json")
        })
}

/// `forge-pr <words>`: one function of the shared forge-pr.sh, read over dispatch's map, as the
/// entry's `PROJECT_MAP_FILE=$DISPATCH_PROJECT_MAP` made every registry lookup read it.
/// `loud` keeps its stderr, which only the files read passed through in the bash.
pub fn forge_pr(words: &[&str], loud: bool) -> Ran {
    let map = map_path();
    let map = map.to_string_lossy();
    let mut w = vec!["forge-pr"];
    w.extend_from_slice(words);
    let env = [("PROJECT_MAP_FILE", map.as_ref())];
    run(
        &w,
        &Opt {
            quiet: !loud,
            env: &env,
            ..Opt::default()
        },
    )
}

/// so_pr_dir: the checkout a PR's repo has here, nothing for none.
pub fn pr_dir(pr: &str, project: &str) -> String {
    let r = forge_pr(&["dir", pr, project], false);
    r.out.trim_end_matches('\n').to_string()
}

/// so_ref_forgejo's answer: HOST/OWNER/REPO when it exits 0, else None (GitHub, or a forge it
/// could not read), and what it printed either way.
pub fn ref_forge(pr: &str, dir: &str) -> (Option<String>, String) {
    let r = forge_pr(&["ref-forge", pr, dir], false);
    let out = r.out.trim_end_matches('\n').to_string();
    (r.ok().then(|| out.clone()), out)
}

/// The dispatch state dir: `$FLEET_DISPATCH_DIR`, else the agent store's `dispatch` dir.
pub fn state_dir() -> Result<PathBuf, String> {
    match std::env::var("FLEET_DISPATCH_DIR")
        .ok()
        .filter(|d| !d.is_empty())
    {
        Some(d) => Ok(PathBuf::from(d)),
        None => agent_core::store::dir("dispatch").map_err(|e| e.to_string()),
    }
}

/// `${s%<c>*}`: the text before the last `c`, all of it for none.
pub fn before_last(s: &str, c: char) -> &str {
    s.rsplit_once(c).map_or(s, |(a, _)| a)
}

/// `${s##*<c>}`: the text after the last `c`, all of it for none.
pub fn after_last(s: &str, c: char) -> &str {
    s.rsplit_once(c).map_or(s, |(_, b)| b)
}

/// Whether `s` has the shape `*/*#*`: a `/`, then a `#` after it.
pub fn is_repo_ref(s: &str) -> bool {
    s.split_once('/').is_some_and(|(_, rest)| rest.contains('#'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cuts_read_as_their_parameter_expansions() {
        assert_eq!(before_last("o/r#12", '#'), "o/r");
        assert_eq!(after_last("o/r#12", '#'), "12");
        assert_eq!(after_last("o/r#12", '/'), "r#12");
        assert_eq!(before_last("12", '#'), "12");
        assert!(is_repo_ref("o/r#1"));
        assert!(!is_repo_ref("o#1/r"));
        assert!(!is_repo_ref("12"));
    }

    #[test]
    fn a_failed_childs_last_line_is_its_stderrs_when_it_said_one() {
        let r = |out: &str, err: &str| Ran {
            code: 1,
            out: out.into(),
            err: err.into(),
        };
        assert_eq!(last_line(&r("a\nb\n", "")), "b");
        assert_eq!(last_line(&r("a\n", "x\nboard refused\n")), "board refused");
        assert_eq!(last_line(&r("", "")), "");
    }
}
