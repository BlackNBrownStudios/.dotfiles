//! fleet-bench's JSON reads in the hub's own process: `epics`, `reds`, `models`, `sections`,
//! `bottleneck` and `queue` with `--json`, which hub-core spawned the binary for. Each is the verb itself
//! (`bench::main`) with its streams kept (stream.rs), so the answer is the stdout the binary prints, Err what it
//! says on stderr.

use fleet_base::stream::{self, Errs};

/// The verbs hub-core reads.
const READS: [&str; 6] = ["epics", "reds", "models", "sections", "bottleneck", "queue"];

/// Whether `args` is a read this answers: one of [`READS`] with `--json`.
pub fn runs(args: &[String]) -> bool {
    args.iter().any(|a| a == "--json")
        && args
            .first()
            .is_some_and(|verb| READS.contains(&verb.as_str()))
}

/// That read's answer, or what it refuses with; None for any other args, which the caller spawns.
pub fn run(args: &[String]) -> Option<Result<String, String>> {
    runs(args).then(|| answer(&args[0], || super::main(args)))
}

/// What `verb`'s run `f` printed, or why it failed: its stderr, its exit code when it said nothing.
fn answer(verb: &str, f: impl FnOnce() -> i32) -> Result<String, String> {
    let ran = stream::run(b"", Errs::Kept, f);
    if ran.rc == 0 {
        return Ok(String::from_utf8_lossy(&ran.out).into_owned());
    }
    Err(match ran.err.trim() {
        "" => format!("fleet-bench {verb}: exit {}", ran.rc),
        said => said.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn only_the_json_reads_run_here() {
        for read in [
            &["epics", "--json"][..],
            &["reds", "--json"],
            &["models", "--json", "--by", "priced"],
            &["bottleneck", "--json"],
        ] {
            assert!(runs(&argv(read)), "{read:?}");
        }
        for spawned in [
            &["epics"][..],
            &["sample", "--json"],
            &["store", "models-json", "--json"],
            &["--json", "epics"],
            &[],
        ] {
            assert!(!runs(&argv(spawned)), "{spawned:?}");
            assert!(run(&argv(spawned)).is_none(), "{spawned:?}");
        }
    }

    #[test]
    fn an_answer_is_the_stdout_and_a_failure_what_it_said() {
        assert_eq!(
            answer("reds", || {
                stream::err_line("a warning");
                stream::out_text("[]\n");
                0
            }),
            Ok("[]\n".into())
        );
        assert_eq!(
            answer("reds", || {
                stream::err_line("fleet-bench: no store");
                1
            }),
            Err("fleet-bench: no store".into())
        );
        assert_eq!(answer("reds", || 3), Err("fleet-bench reds: exit 3".into()));
    }

    #[test]
    fn a_verb_refuses_through_its_kept_stderr() {
        let said = run(&argv(&["epics", "--json", "--no-such-flag"]));
        assert!(
            matches!(&said, Some(Err(e)) if e.starts_with("fleet-bench: usage: fleet-bench epics")),
            "{said:?}"
        );
    }
}
