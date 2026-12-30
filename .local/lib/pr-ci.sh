# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# pr-ci.sh - the bash side of the one reading of a PR's statusCheckRollup, for every script that asks gh
# whether a PR is red: fleet-dispatch (a parked review item's PR, whose red jobs fleet's src/pr_ci_jobs.rs reads); the PR board
# (pr-viewer) calls the Rust directly. The rule is Rust, fleet's src/pr_ci.rs, which says what ci, red and infra mean; pr_ci
# calls it. Here are its settings and pr_ci_jobs.rs's, exported because they read them from the environment (the fleet crate
# embeds them, build.rs PR_CI, for fleet-sessions, agent-land and fleet-dispatch's Rust, which run no bash).
#
# pr_ci <verb> -> that reading of the PR JSON on stdin; the verbs are agent-core's core_cli/pr_ci.rs (ci, red,
# red-runs, red-list, live, infra, line, list). Any rc but infra's 1 is no verdict, with nothing printed: a caller
# never reads it as a green, a red or "no checks".
pr_ci() {
  command -v agent-core >/dev/null || { echo "pr-ci: agent-core is not on PATH; build it: cargo build --release --features front --manifest-path ~/.dotfiles/.local/src/fleet/Cargo.toml" >&2; return 127; }
  agent-core pr-ci "$@"
}
# PR_CI_NO_VERDICT: an ERE over workflow names whose checks say nothing about the PR's own branch, left
# out of ci and red; empty: off. unity-core-playground's Drop closed gates runs on a PR's close or
# unlabel event and runs Checks again on the PRs the landing slot refused. Its jobs attach to the PR's
# head, and its concurrency group cancels the older run still queued, so PR #2870 (Checks SUCCESS
# @bcdee033) read CI FAIL and drew a false nudge (2026-11-18, ar-3499).
export PR_CI_NO_VERDICT="${PR_CI_NO_VERDICT-^Drop closed gates\$}"
# REVIEW_CONTEXT: the commit status a second agent's verdict is (agent-land --verdict, validate gate reads it), its one
# home (skip-guard reads it here too). It is a review, not CI, so ci, red and infra leave it out: a fail verdict
# would read as red Checks and draw a fix-ci session that has nothing to fix (ar-5450).
export REVIEW_CONTEXT=review
# PR_CI_REGATE: an ERE over a red job's failure annotations that marks the red as the merge gate's own
# re-gate, which the merge gate runs and no fix of the branch's can; empty: off. unity-core-playground's
# Checks fails its Merge gate line with "re-gate: main changed <files> that <classes> depend on" (gate-line.py
# STALE) when main moved under a green gate, and train.py conduct re-gates such a stale green. Of the last 40
# playground heads fleet-dispatch gave a fix-ci try, 21 were red on that line alone (#3227 spent 7, 2026-11-29, ar-6427).
export PR_CI_REGATE="${PR_CI_REGATE-^re-gate: }"
# PR_CI_PULL_CUT: an ERE over a red job's failure annotations that marks the red as the runners': the
# test-image action's (.github/actions/test-image) line when a pool pod's pull of the image ran out its cap,
# or the runner's line (actions/runner StepsRunner.cs) for tests.yml's `Fast tier shard` step or a notes
# part's `Notes bats (<part>)` step (ar-11427), or the build or save step of queue-bin-base or notes-bin or the
# upload of queue-bin, whose build has its job's guard alone (ar-11447; notes-bin's build and both saves are composite actions, whose cut the runner logs with no name) cut at its timeout-minutes (`base.s`: a third quote would break this line), those steps alone: a checkout
# stall's line stays beside a bats red, which adds no line of its own (unit/pr_ci.bats pins the names). Empty: off.
export PR_CI_PULL_CUT="${PR_CI_PULL_CUT-^(registry did not serve .* [(]cap [0-9]+ s[)]|The action '(Fast tier shard|Notes bats [(](plan|triage)[)]|Build the merge base.s fronts|Upload the fronts)' has timed out after [0-9]+ minutes[.]\$|The action has timed out[.]\$)}"
# PR_CI_HOOK_CUT: an ERE over a red job's failure annotations, the k8s container hook's line when the exec into the
# job pod is cut. It names no step and any failed exec of a pod can produce it, so alone it is no verdict: it counts
# as a cut (pullCut "hook") for a job that ran PR_CI_HOOK_CUT_S seconds or more, the guard of the fast shard's
# (tests.yml SHARD_GUARD, 600) and the notes parts' test steps and of the pool binary jobs' build steps,
# and (pullCut true) for one whose failed step ran whole minutes (PR_CI_HOOK_CUT_SLACK). A script that exits non-zero is
# neither, however long its job: the hook adds its "failed to run script step" line beside this one (ar-11427). Empty: off.
export PR_CI_HOOK_CUT="${PR_CI_HOOK_CUT-^Executing the custom container implementation failed[.]( Please contact your self hosted runner administrator[.])?\$}"
export PR_CI_HOOK_CUT_S="${PR_CI_HOOK_CUT_S-600}"
# PR_CI_EXEC_CUT: an ERE over a red job's failure annotations, the container hook's line when its exec POST to the node's
# kubelet got no answer, so the step's script never started. With nothing but PR_CI_HOOK_CUT's line beside it the job is
# a cut (pullCut true) at any length: a script that ran and failed says "command terminated with non-zero exit code".
# Empty: off.
export PR_CI_EXEC_CUT="${PR_CI_EXEC_CUT-^Error: failed to run script step: Internal error occurred: error sending request: Post \"https?://[^ \"/]+:10250/exec/}"
# PR_CI_HOOK_CUT_SLACK: how many seconds past a whole minute the failed step of a hook-only job may have run and still
# read as cut at its own timeout-minutes, whatever the job's length (ar-11188: a checkout, a registry save).
# measured: 2026-12-22, the 4 hook-only dotfiles jobs under 600 s in the ci-failures cache were each a checkout cut
# at its 2 minute guard, at 120 s.
export PR_CI_HOOK_CUT_SLACK="${PR_CI_HOOK_CUT_SLACK:-5}" # mechanism: the pod teardown a cut step is charged, not an operator choice
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: sessions
