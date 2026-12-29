//! release-state's JSON reads in the hub's own process: `show --json [project]` and `changelog
//! --json <project> [tag]`, which hub-core's releases tab and graph spawned the binary for. Each is
//! the verb's own reader (view::snapshot, verbs::changelog_of), so no second copy of the snapshot or
//! tag rules exists; the answer is the stdout the binary prints, Err the line it dies with on stderr.

use super::{verbs, view};

/// Whether `args` is a read this answers: `show` or `changelog` with `--json`.
pub fn runs(args: &[String]) -> bool {
    args.iter().any(|a| a == "--json")
        && matches!(args.first().map(String::as_str), Some("show" | "changelog"))
}

/// That read's answer, or the refusal it dies with; None for any other args, which the caller
/// spawns.
pub fn run(args: &[String]) -> Option<Result<String, String>> {
    if !runs(args) {
        return None;
    }
    let (verb, rest) = args.split_first()?;
    let words: Vec<&str> = rest
        .iter()
        .map(String::as_str)
        .filter(|a| *a != "--json")
        .collect();
    if let Some(o) = words.iter().find(|a| a.starts_with('-')) {
        return Some(Err(format!("release-state: unknown option: {o}")));
    }
    let read = match (verb.as_str(), words.as_slice()) {
        ("show", [] | [_]) => {
            view::snapshot(words.first().copied().unwrap_or("")).map(|s| s.to_pretty())
        }
        ("changelog", [proj] | [proj, _]) => {
            verbs::changelog_of(proj, words.get(1).copied().unwrap_or(""), true)
        }
        ("changelog", []) => Err("changelog needs a project".into()),
        _ => Err("too many arguments".into()),
    };
    Some(read.map_err(|msg| format!("release-state: {msg}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn only_the_json_reads_run_here() {
        assert!(runs(&argv(&["show", "--json"])));
        assert!(runs(&argv(&["changelog", "--json", "binks"])));
        assert!(!runs(&argv(&["show"])));
        assert!(!runs(&argv(&["refresh", "--json"])));
        assert!(run(&argv(&["check"])).is_none());
    }

    #[test]
    fn a_stray_option_or_argument_is_refused() {
        assert_eq!(
            run(&argv(&["show", "--json", "-x"])),
            Some(Err("release-state: unknown option: -x".into()))
        );
        assert_eq!(
            run(&argv(&["show", "--json", "a", "b"])),
            Some(Err("release-state: too many arguments".into()))
        );
        assert_eq!(
            run(&argv(&["changelog", "--json"])),
            Some(Err("release-state: changelog needs a project".into()))
        );
    }
}
