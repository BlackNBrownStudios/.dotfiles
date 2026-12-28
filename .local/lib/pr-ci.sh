# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# pr-ci.sh - the bash side of the one reading of a PR's statusCheckRollup, for every script that asks gh
# whether a PR is red: fleet-dispatch (a parked review item's PR, own_parked_pr) and the PR board
# (pr-viewer.sh). The rule is Rust, fleet's src/pr_ci.rs, which says what ci, red and infra mean; pr_ci
# calls it. Here are its settings, exported because it reads them from the environment (the fleet crate embeds the three
# it reads, build.rs PR_CI, for fleet-sessions and agent-land, which run no bash), and the gh reads it needs beside the rollup.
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
# part's `Notes bats (<part>)` step (ar-11427), or the build or upload step of queue-bin-base or notes-bin or the
# upload of queue-bin, whose build has its job's guard alone (ar-11447; notes-bin's build is a composite action, whose cut the runner logs with no name) cut at its timeout-minutes (`base.s`: a third quote would break this line), those steps alone: a checkout
# stall's line stays beside a bats red, which adds no line of its own (unit/pr_ci.bats pins the names). Empty: off.
export PR_CI_PULL_CUT="${PR_CI_PULL_CUT-^(registry did not serve .* [(]cap [0-9]+ s[)]|The action '(Fast tier shard|Notes bats [(](plan|triage)[)]|Build the merge base.s fronts|Upload the (fronts|base fronts|notes binary))' has timed out after [0-9]+ minutes[.]\$|The action has timed out[.]\$)}"
# PR_CI_HOOK_CUT: an ERE over a red job's failure annotations, the k8s container hook's line when the exec into the
# job pod is cut. It names no step and any failed exec of a pod can produce it, so alone it is no verdict: it counts
# as a cut (pullCut "hook") for a job that ran PR_CI_HOOK_CUT_S seconds or more, the guard of the fast shard's
# (tests.yml SHARD_GUARD, 600) and the notes parts' test steps and of the pool binary jobs' build and upload steps,
# and (pullCut true) for one whose failed step ran whole minutes (PR_CI_HOOK_CUT_SLACK). A script that exits non-zero is
# neither, however long its job: the hook adds its "failed to run script step" line beside this one (ar-11427). Empty: off.
export PR_CI_HOOK_CUT="${PR_CI_HOOK_CUT-^Executing the custom container implementation failed[.]( Please contact your self hosted runner administrator[.])?\$}"
export PR_CI_HOOK_CUT_S="${PR_CI_HOOK_CUT_S-600}"
# PR_CI_EXEC_CUT: an ERE over a red job's failure annotations, the container hook's line when its exec POST to the node's
# kubelet got no answer, so the step's script never started. With nothing but PR_CI_HOOK_CUT's line beside it the job is
# a cut (pullCut true) at any length: a script that ran and failed says "command terminated with non-zero exit code".
# tests.yml's stalled job reads the same line on a merge queue run (ar-11446). Empty: off.
export PR_CI_EXEC_CUT="${PR_CI_EXEC_CUT-^Error: failed to run script step: Internal error occurred: error sending request: Post \"https?://[^ \"/]+:10250/exec/}"
# PR_CI_HOOK_CUT_SLACK: how many seconds past a whole minute the failed step of a hook-only job may have run and still
# read as cut at its own timeout-minutes, whatever the job's length (ar-11188: a checkout, a registry save).
# measured: 2026-12-22, the 4 hook-only dotfiles jobs under 600 s in the ci-failures cache were each a checkout cut
# at its 2 minute guard, at 120 s.
export PR_CI_HOOK_CUT_SLACK="${PR_CI_HOOK_CUT_SLACK:-5}" # mechanism: the pod teardown a cut step is charged, not an operator choice
# pr_ci_regate <owner/repo> <red job ids> -> true when every red check is an Actions job whose failure
# annotations, less the runner's own "Process completed with exit code" line, are all PR_CI_REGATE's: a
# re-gate red and nothing else. A check that is not a job (-), a job with no such annotation, any other
# annotation beside it (a fetch error, "a Checks job ended failure" for a red sibling) is a code red (1); a
# job whose annotations gh cannot read returns 2, no verdict. <owner/repo> may be gh's {owner}/{repo}, for a
# caller inside the checkout.
pr_ci_regate() {
  local id msgs
  [ -n "$PR_CI_REGATE" ] && [ "${2:--}" != - ] || return 1
  for id in ${2//,/ }; do
    [ "$id" != - ] || return 1
    msgs=$(set -o pipefail; pr_ci_failures "$1" "$id" | jq -r 'if length > 0 and all(test($ENV.PR_CI_REGATE)) then "regate" else "other" end') || return 2
    [ "$msgs" = regate ] || return 1
  done
}
# pr_ci_failures <owner/repo> <job id> -> the job's failure annotations as one JSON array of messages, less
# the runner's own "Process completed with exit code" line; rc 1 when gh cannot read them. Every page, read
# as one list: a job's notices can push its failures past the first page. pr_ci_regate and ci-lost-runner read it.
pr_ci_failures() {
  (set -o pipefail; gh api "repos/$1/check-runs/$2/annotations?per_page=100" --paginate 2>/dev/null | jq -cs '
    [add // [] | .[] | select(.annotation_level == "failure") | .message | select(test("^Process completed with exit code [0-9]+[.]?$") | not)]')
}
# pr_ci_steps <owner/repo> -> the PR JSON on stdin, each FAILURE check that is a GitHub Actions job given
# stepCount, the steps the jobs API lists for it, and pullCut: true when it ran steps and every failure
# annotation is one line of PR_CI_PULL_CUT's (pr_ci_failures), or PR_CI_EXEC_CUT's with the hook's own, so pr_ci
# infra can read one that ran none, or stopped at the image pull or a pod exec, as a cut. A Forgejo status (its URL is no github.com job) and every other check
# pass unchanged. rc 1, printing nothing, when stdin is not a PR's JSON or gh cannot read a job, or cannot
# read the annotations of a job whose pull verdict decides infra; one that decides nothing reads as no cut.
# <owner/repo> may be gh's {owner}/{repo}.
pr_ci_steps() {
  local pr ids id n d p out m='' unread=''
  pr=$(cat)
  ids=$(jq -r '.statusCheckRollup // [] | .[] | select(.conclusion == "FAILURE") | (.detailsUrl // "")
    | capture("^https://github[.]com/[^/]+/[^/]+/actions/runs/[0-9]+/job/(?<j>[0-9]+)") | .j' <<<"$pr" 2>/dev/null) || return 1
  for id in $ids; do
    n=$(gh api "repos/$1/actions/jobs/$id" --jq '(.steps // []) as $s | "\($s | length) \(first($s[] | select(.conclusion == "failure" or .conclusion == "cancelled")
      | try ((.completed_at | fromdateiso8601) - (.started_at | fromdateiso8601)) catch -1) // -1)"' 2>/dev/null) &&
      [[ "$n" =~ ^[0-9]+\ -?[0-9]+$ ]] || return 1
    d=${n#* } n=${n% *}
    p=false
    if [ "$n" -gt 0 ] && [ -n "$PR_CI_PULL_CUT" ]; then
      p=$(set -o pipefail; pr_ci_failures "$1" "$id" |
        jq -r 'def one(re): length > 0 and all((contains("\n") | not) and test(re));
          def is(re): (re // "") != "" and test(re);
          if one($ENV.PR_CI_PULL_CUT) then "true"
          elif any(is($ENV.PR_CI_EXEC_CUT)) and all((contains("\n") | not) and (is($ENV.PR_CI_EXEC_CUT) or is($ENV.PR_CI_HOOK_CUT))) then "true"
          elif ($ENV.PR_CI_HOOK_CUT // "") != "" and one($ENV.PR_CI_PULL_CUT + "|" + $ENV.PR_CI_HOOK_CUT) then "hook"
          else "false" end') || { p=unread unread=1; }
    fi
    # a hook-only job whose failed step ran N whole minutes was cut at that step's guard, however short the job (ar-11188)
    [ "$p" != hook ] || [ "$d" -lt 60 ] || [ $((d % 60)) -gt "$PR_CI_HOOK_CUT_SLACK" ] || p=true
    m+="$id $n $p"$'\n'
  done
  out=$(jq -c --slurpfile m <(jq -Rn '[inputs | select(. != "") | split(" ") | {key: .[0], value: {n: (.[1] | tonumber), p: .[2]}}] | from_entries' <<<"$m") \
    '$m[0] as $m | .statusCheckRollup |= (. // [] | map((first((.detailsUrl // "") | capture("/job/(?<j>[0-9]+)") | .j) // null) as $j
    | if .conclusion == "FAILURE" and $j != null and $m[$j] != null
      then . + {stepCount: $m[$j].n} + ({"true": {pullCut: true}, "hook": {pullCut: "hook"}, "unread": {pullCut: "unread"}}[$m[$j].p] // {}) else . end))' <<<"$pr") || return 1
  [ -n "$unread" ] || { printf '%s\n' "$out"; return 0; }
  # An unread job decides the verdict when the red reads infra with it a pull cut and not without it (ar-8724 review:
  # a lost runner's red beside its gate, whose annotations gh failed to read, must still read infra).
  if ! pr_ci infra <<<"$out" &&
    jq -c '.statusCheckRollup |= map(if .pullCut == "unread" then .pullCut = true else . end)' <<<"$out" | pr_ci infra; then
    return 1
  fi
  jq -c '.statusCheckRollup |= map(if .pullCut == "unread" then del(.pullCut) else . end)' <<<"$out"
}
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: sessions
