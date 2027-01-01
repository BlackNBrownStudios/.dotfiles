//! A gate that only waits on a machine is no question: "resume once the CPU hold clears" asks the human nothing, and
//! about 17 of the 31 gates filed with a check from 2026-12-17 to 12-31 were such waits, each on the human's list until
//! its check passed. `post` refuses one and names where that wait lives. A wait it does not know still posts, and the
//! machine-wait test (`agent_core::asks`) keeps it off the list.

/// What a check reads, by words in it, and where that wait belongs. The first that matches answers.
const WAITS: [(&[&str], &str); 3] = [
    (
        &["agent-hold check "],
        "a hold: `agent-queue requeue <slug> --hold <resource>`, and wind down; dispatch starts the item once the hold frees",
    ),
    (
        &["gh pr view ", "forge-pr view ", "pullRequest("],
        "a PR: queue what is left with `kblab item add --tags pr:<owner>/<repo>#<N>`, and wind down; dispatch starts it once the PR merged",
    ),
    (
        &["gh run view ", "gh run list ", "/actions/runs", "/actions/workflows/"],
        "a CI run: `kblab land merge <pr>` waits for its own checks and its base's build, so run it again; for any other run, `gh-run-wait` in the background",
    ),
];

/// Where a KIND ask with OPTIONS (`a|b`) and CHECK belongs when all it asks is to resume once a machine is done: a gate
/// that leads with `resume` or `retry`, on a check that reads a hold, a PR or a CI run. An ask for the human's own act or
/// choice names that act in its first option (merge, ship, fix), so it posts whatever its check reads.
pub(super) fn belongs(kind: &str, options: &str, check: &str) -> Option<&'static str> {
    let first = options.split('|').next().unwrap_or_default().trim();
    if kind != "gate" || !matches!(first, "resume" | "retry") {
        return None;
    }
    WAITS
        .iter()
        .find(|(reads, _)| reads.iter().any(|r| check.contains(r)))
        .map(|(_, home)| *home)
}

#[cfg(test)]
mod tests {
    use super::belongs;

    #[test]
    fn a_gate_that_resumes_once_a_machine_is_done_names_where_that_wait_lives() {
        // Real asks: 6EFqSt, QFef0L, tOXfQX, x4zRO1, 9lfnAi.
        for (options, check, home) in [
            ("resume|defer", "agent-hold check cpu", "a hold:"),
            (
                "resume|hold",
                r#"test "$(gh pr view 7512 --repo o/r --json state --jq .state)" = MERGED"#,
                "a PR:",
            ),
            (
                "resume",
                r#"gh api graphql -f query='{ repository(owner:"o", name:"r") { pullRequest(number:7878) { state } } }'"#,
                "a PR:",
            ),
            (
                "resume",
                "gh run list -R o/r --workflow tests.yml --branch main --limit 1 | rg -qx success",
                "a CI run:",
            ),
            (
                "retry|close",
                r#"test "$(gh run view 53039176996 -R o/r --json conclusion --jq .conclusion)" = success"#,
                "a CI run:",
            ),
        ] {
            let got = belongs("gate", options, check);
            assert!(got.is_some_and(|g| g.starts_with(home)), "{check}: {got:?}");
        }
    }

    #[test]
    fn an_ask_for_the_humans_act_or_choice_posts_whatever_its_check_reads() {
        // Real asks: gBOo6u (the speaker Pi), vsxdd9 (a credential), IPEKCL (a merge), RIXTKv (an enqueue).
        for (kind, options, check) in [
            ("gate", "fix|retire", "ping -c1 -W2 192.0.2.1"),
            (
                "gate",
                "a|b|c",
                "fleet-forge get git.example/o/r actions/secrets",
            ),
            (
                "gate",
                "merge|change",
                "gh pr view 1809 -R o/r --json state -q .state | grep -q MERGED",
            ),
            (
                "gate",
                "queued|hold",
                "gh pr view 7570 -R o/r --json state,autoMergeRequest",
            ),
            ("gate", "resume|hold", "ssh host true"),
            ("gate", "resume|hold", ""),
            ("question", "resume|hold", "agent-hold check cpu"),
        ] {
            assert_eq!(belongs(kind, options, check), None, "{options}: {check}");
        }
    }
}
