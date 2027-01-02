//! `agent-core factory <verb>`: the factory definition ([`agent_core::factory`]), behind `kblab factory`.
//!
//! - `show [PROJECT] [--json]`: the definition PROJECT runs on, the base with none, each value with the
//!   file that set it
//! - `diff PROJECT [--json]`: what PROJECT changes from the base
//! - `check [--json]`: load the base and every project file; a line per fault, exit 1 when there is one
//!
//! A definition that does not load is said on stderr, exit 1.

use super::usage;
use crate::print_lines;
use agent_core::factory::{dir, view};

pub fn run(args: &[String]) -> i32 {
    let as_json = args.iter().any(|a| a == "--json");
    let words: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|a| *a != "--json")
        .collect();
    let said = match words.as_slice() {
        [_, w, ..] if w.starts_with('-') => return usage(&format!("factory: unknown flag {w}")),
        ["show"] => view::show(&dir(), None, as_json),
        ["show", p] => known(p).and_then(|p| view::show(&dir(), Some(&p), as_json)),
        ["diff", p] => known(p).and_then(|p| view::changes(&dir(), &p, as_json)),
        ["check"] => {
            let (ok, lines) = view::check(&dir(), known, as_json);
            return print_lines(lines).max(i32::from(!ok));
        }
        _ => return usage("factory: show [PROJECT], diff PROJECT, or check"),
    };
    match said {
        Ok(lines) => print_lines(lines),
        Err(e) => {
            eprintln!("agent-core: {e}");
            1
        }
    }
}

/// The project PROJECT's work runs as, whose file governs it: its canonical name, or the `owner` its tracker names
/// (dotfiles -> agent-runtime). One the project map does not know is refused, not read as the base.
fn known(name: &str) -> Result<String, String> {
    let map = project_map::cached()
        .ok_or_else(|| format!("no project map at {}", project_map::map_path().display()))?;
    let mut project = map.canonical(name);
    let owner = map.tracker(&project).and_then(|t| t.get("owner")?.as_str());
    if let Some(owner) = owner.filter(|o| !o.is_empty()) {
        project = map.canonical(owner);
    }
    if map.known(&project) {
        Ok(project)
    } else {
        Err(format!("no project {name:?} in the project map"))
    }
}

#[cfg(test)]
mod tests {
    fn code(a: &[&str]) -> i32 {
        super::run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_bad_call_is_the_usage_error_before_any_read() {
        for a in [
            &[][..],
            &["bogus"],
            &["diff"],
            &["show", "a", "b"],
            &["show", "--jsn"],
            &["check", "x"],
        ] {
            assert_eq!(code(a), fleet_base::EX_USAGE, "{a:?}");
        }
    }
}
