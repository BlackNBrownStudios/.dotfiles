//! `agent-core pr-ci <verb>`: a reading of the PR JSON on stdin (gh's fields, `statusCheckRollup`
//! among them), for a program that asks whether a PR is red. The rule is [`crate::pr_ci`].
//!
//! - `ci`: NONE, PENDING, FAIL or PASS
//! - `red`: the red checks' job ids; `red-runs`: their run ids; `-` for none
//! - `red-list`: the red checks as JSON, `[{name, workflow, completedAt, link, bucket}]`
//! - `live`: `live` for checks with no red one among them, else `merge` (agent-land's head_checks_live)
//! - `infra`: exit 0 when the red is the runners' and not the code's, 1 when it is not
//! - `line`: `<state> <merge oid> <head oid> <ci or INFRA> <mergeable> <red runs> <red jobs>`
//! - `list`: stdin is a list of PRs; each with its `ci` added, as JSON
//!
//! Exit 2, printing nothing, when stdin is not that JSON: no verdict, never a red or a green.
//!
//! Two more read GitHub beside the rollup ([`crate::pr_ci::jobs`]); `<owner/repo>` may be gh's
//! `{owner}/{repo}`, read in the cwd's checkout:
//!
//! - `steps <owner/repo>`: the PR JSON on stdin with each failed Actions job given `stepCount` and
//!   `pullCut`, for `infra`; exit 2, printing nothing, when a read fails or decides the verdict
//! - `regate <owner/repo> <red job ids>`: exit 0 when every red is the merge gate's re-gate, 1 a
//!   code red, 2 no verdict

use super::usage;
use crate::json;
use crate::pr_ci::{jobs, list_with_ci, state_line, Checks, Settings};

const VERBS: [&str; 8] = [
    "ci", "red", "red-runs", "red-list", "live", "infra", "line", "list",
];

pub fn run(args: &[String]) -> i32 {
    let verb = match args {
        [v] if VERBS.contains(&v.as_str()) => v.as_str(),
        [v, repo] if v == "steps" => return steps(repo, &crate::stdin()),
        [v, repo, ids] if v == "regate" => {
            return match jobs::regate("", repo, ids, &Settings::from_env()) {
                Some(true) => 0,
                Some(false) => 1,
                None => 2,
            }
        }
        _ => {
            let verbs = VERBS.join(", ");
            let more = "or steps <owner/repo>, or regate <owner/repo> <red job ids>";
            return usage(&format!("pr-ci: one verb of {verbs}, {more}"));
        }
    };
    match read(verb, &crate::stdin()) {
        Ok((out, code)) => {
            if let Some(out) = out {
                println!("{out}");
            }
            code
        }
        Err(why) => {
            eprintln!("agent-core: pr-ci {verb}: {why}");
            2
        }
    }
}

/// `steps`: the PR JSON in `text` with its failed jobs' facts, printed; 2, printing nothing, for no verdict.
fn steps(repo: &str, text: &str) -> i32 {
    let read = json::parse(text).and_then(|pr| jobs::steps("", repo, &pr, &Settings::from_env()));
    match read {
        Some(out) => {
            println!("{}", out.to_json());
            0
        }
        None => {
            eprintln!("agent-core: pr-ci steps: no verdict (no PR JSON, or a job gh did not read)");
            2
        }
    }
}

/// What `verb` prints of the JSON in `text`, and its exit code.
fn read(verb: &str, text: &str) -> Result<(Option<String>, i32), String> {
    let v = json::parse(text).ok_or("stdin is not JSON")?;
    let set = Settings::from_env();
    let out = match verb {
        "line" => state_line(&v, &set)?,
        "list" => list_with_ci(&v, &set)?.to_json(),
        _ => {
            let checks = Checks::read(&v, &set)?;
            match verb {
                "infra" => return Ok((None, if checks.infra()? { 0 } else { 1 })),
                "red" => checks.red(),
                "red-runs" => checks.red_runs(),
                "red-list" => checks.red_list().to_json(),
                "live" => if checks.live() { "live" } else { "merge" }.to_string(),
                _ => checks.ci().to_string(),
            }
        }
    };
    Ok((Some(out), 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_verb_prints_its_reading_and_infra_is_the_exit_code() {
        let cut = r#"{"state":"OPEN","statusCheckRollup":[{"conclusion":"CANCELLED","detailsUrl":"https://github.com/o/r/actions/runs/7/job/9"}]}"#;
        let said = |verb: &str| read(verb, cut).unwrap();
        assert_eq!(said("ci"), (Some("FAIL".into()), 0));
        assert_eq!(said("red"), (Some("9".into()), 0));
        assert_eq!(said("red-runs"), (Some("7".into()), 0));
        assert_eq!(said("infra"), (None, 0));
        assert_eq!(said("line"), (Some("OPEN - - INFRA - 7 9".into()), 0));
        let green = r#"{"statusCheckRollup":[{"state":"SUCCESS"}]}"#;
        assert_eq!(read("infra", green).unwrap(), (None, 1));
        assert_eq!(read("red-list", green).unwrap(), (Some("[]".into()), 0));
        assert_eq!(
            read("list", "[{\"number\":1}]").unwrap().0.unwrap(),
            r#"[{"number":1,"ci":"NONE"}]"#
        );
    }

    #[test]
    fn a_head_is_live_while_it_has_checks_and_none_is_red_finished_or_not() {
        let live = |checks: &str| {
            let v = format!(r#"{{"statusCheckRollup":[{checks}]}}"#);
            read("live", &v).unwrap().0.unwrap()
        };
        assert_eq!(live(r#"{"state":"SUCCESS"},{"state":"PENDING"}"#), "live");
        assert_eq!(live(r#"{"state":"FAILURE"},{"state":"PENDING"}"#), "merge");
        assert_eq!(live(""), "merge");
    }

    #[test]
    fn stdin_that_is_no_prs_json_has_no_verdict() {
        for bad in ["", "OPEN - abc FAIL", "null"] {
            for verb in VERBS {
                assert!(read(verb, bad).is_err(), "{verb}: {bad}");
            }
        }
    }
}
