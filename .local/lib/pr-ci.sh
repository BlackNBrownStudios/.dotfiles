# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# pr-ci.sh - the one reading of a PR's statusCheckRollup, for every script that asks gh whether a
# PR is red: fleet-sessions (a live session's PR), fleet-dispatch (a parked review item's PR,
# own_parked_pr), agent-land and the PR board (pr-viewer.sh). Prefix it to a jq filter
# over a PR's JSON: ci and red are defs.
#
# checks -> the rollup with each check's older runs dropped. A new run of a workflow on the same commit (a
# pull_request edit or a manual run, not a re-run attempt) is a new check suite, and the rollup keeps
# the old one beside it: platform#1551's failed `Task line` stayed next to the passing one 40s later and
# read CI red while `gh pr checks` was all green (2026-11-14). A check is its workflow plus its name, and
# only its entries from the newest Actions run (the run id in detailsUrl) count, so matrix shards that
# share a name all stay; a status or an entry with no run id is kept as it is. A Forgejo status (so_forgejo_checks) comes
# with its run id in detailsUrl and its context as its name, so each context counts only its newest run (ar-5884). A cancelled matrix job
# that never expanded keeps its template name (`fast (${{ matrix.n }})`), which no newer entry shares: it
# goes once an entry of a newer run of its workflow matches the template. A PR opened and pushed to in the
# same second gets two pull_request runs on one head and concurrency cancels the older (dotfiles#2437
# runs 44346646978 and 44346649779, 2026-11-18, ar-3095). Concurrency can also cancel the run with the higher
# id (#6713's gate guard runs 50916519708 success, 50916521236 cancelled, ar-11108), so ids do not order such
# twins. So a red that is no verdict of its own (a cancelled job, or a failure that started once its run's cuts
# were over: an aggregate) goes while another run has that job unfinished, and once another run of the workflow
# passed whole (every job green or skipped) with that job, started no earlier than the red (an aggregate that
# run skipped counts, an `if: failure()` one). A failure beside the cuts stands, and without real start times
# the id order does.
# ci -> NONE, PENDING, FAIL or PASS: red only once every check has finished.
# red -> the red checks' Actions job ids, comma-separated, - for one that is not a job (fleet-sessions'
# gate_ci reads their steps for a gate-line-only red).
# infra -> true for a FAIL that is the runners' and not the code's: every red check concluded CANCELLED
# or TIMED_OUT (a job cut at its timeout-minutes on a starved node) or is a cut below, apart from a FAILURE that started
# only after every such check of its own run had finished, which is an aggregate reading its cancelled
# needs (dotfiles `gate`, needs: all). One other red beside them is a code red. On 2026-11-25 #3516,
# #3538 and #3576 read red with every job cancelled at ~617s on starved ARC runners, spent two fix-ci
# tries each and sat escalated with nothing to fix (fleet-dispatch own_parked_pr reruns them now).
# A FAILURE that carries stepCount 0 (pr_ci_steps adds it; the rollup itself has no steps) is a cut too:
# GitHub failed the job having run no step, most often a runner lost before the job began (ar-8164); a
# container or services image that cannot start looks the same and costs its head's one rerun first.
# no_step is that reading, the one home of the rule; job_unstarted applies it to an Actions job's own facts
# ({conclusion, steps}, as fleet-sessions' job_facts keeps them), which carry no rollup stepCount.
# A FAILURE that carries pullCut (pr_ci_steps adds it) is a cut too: every failure annotation of the job is
# PR_CI_PULL_CUT's, the test image the registry did not serve, so the job stopped before any test ran (PR 5268
# run 48233639630 spent fix-ci tries on it, ar-8724), or the fast shard's or a notes part's test step, or a binary job's build or
# upload step (ar-11447), cut at its own timeout-minutes, the guard since the job's stopped counting the pod's start and stop (ar-10263), or
# the same cut on an ARC pod, which ends with PR_CI_HOOK_CUT's line alone and no runner "timed out" line, and only
# when the job ran PR_CI_HOOK_CUT_S or longer (ar-10623: #6377 run 50461303789, shards 16/64 and 20/64 at 600 s) or
# its failed step ran whole minutes, its own timeout-minutes (ar-11188, PR_CI_HOOK_CUT_SLACK).
# pull_cut is that reading.
# red_runs -> the Actions run ids of the red checks, comma-separated, - for none (what a rerun reruns).
# PR_CI_NO_VERDICT: an ERE over workflow names whose checks say nothing about the PR's own branch, left
# out of ci and red; empty: off. unity-core-playground's Drop closed gates runs on a PR's close or
# unlabel event and runs Checks again on the PRs the landing slot refused. Its jobs attach to the PR's
# head, and its concurrency group cancels the older run still queued, so PR #2870 (Checks SUCCESS
# @bcdee033) read CI FAIL and drew a false nudge (2026-11-18, ar-3499). CI_JQ reads it as $ENV.
export PR_CI_NO_VERDICT="${PR_CI_NO_VERDICT-^Drop closed gates\$}"
# REVIEW_CONTEXT: the commit status a second agent's verdict is (agent-land --verdict, validate_gate reads it), its one
# home (skip-guard reads it here too). It is a review, not CI, so ci, red and infra leave it out: a fail verdict
# would read as red Checks and draw a fix-ci session that has nothing to fix (ar-5450). CI_JQ reads it as $ENV.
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
# annotation is one line of PR_CI_PULL_CUT's (pr_ci_failures), so CI_JQ infra can read one that ran none, or
# stopped at the image pull, as a cut. A Forgejo status (its URL is no github.com job) and every other check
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
          if one($ENV.PR_CI_PULL_CUT) then "true"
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
  if ! jq -e "$CI_JQ"' infra' <<<"$out" >/dev/null &&
    jq -e "$CI_JQ"' .statusCheckRollup |= map(if .pullCut == "unread" then .pullCut = true else . end) | infra' <<<"$out" >/dev/null; then
    return 1
  fi
  jq -c '.statusCheckRollup |= map(if .pullCut == "unread" then del(.pullCut) else . end)' <<<"$out"
}
# shellcheck disable=SC2034  # read by the scripts that source it
CI_JQ='def red_re: "FAIL|ERROR|CANCEL|TIMED_OUT|ACTION_REQUIRED";
  def run_of: (.detailsUrl // "") | ((capture("/actions/runs/(?<r>[0-9]+)") | .r | tonumber) // null);
  def same_job($e): .workflowName == $e.workflowName and ((.name // "") as $n | ($e.name // "") as $en
    | if $en | test("[$][{][{]")
      then $n | test("^" + ($en | gsub("[$][{][{][^}]*[}][}]"; "\u0001") | gsub("(?<c>[.*+?()\\[\\]{}|^$\\\\])"; "\\\(.c)")
        | gsub("\u0001"; ".+")) + "$")
      else $n == $en end);
  def checks: ($ENV.PR_CI_NO_VERDICT // "") as $nv | .statusCheckRollup // []
    | map(select($nv == "" or ((.workflowName // "") | test($nv) | not)) | select(.context == null or .context != $ENV.REVIEW_CONTEXT)
      | . + {_run: run_of})
    | . as $every
    | ([$every[] | select(._run != null and ((.conclusion // "") | test("CANCEL")))] | group_by(._run)
       | map({key: (.[0]._run | tostring), value: (map(.completedAt // "~") | max)}) | from_entries) as $cut_at
    | map(select(. as $e | ($cut_at[$e._run | tostring] as $cut | $cut != null
        and (($e.conclusion // "" | test("CANCEL")) or ($e.conclusion == "FAILURE" and ($e.startedAt // "") >= $cut))
        and (any($every[]; ._run != null and ._run != $e._run and same_job($e) and (.conclusion // "") == "")
          or (($e.startedAt // "") > "2000"
            and any([$every[] | select(._run != null and ._run != $e._run and .workflowName == $e.workflowName)] | group_by(._run)[];
              all(.[]; .conclusion | IN("SUCCESS", "SKIPPED", "NEUTRAL")) and any(.[]; .conclusion == "SUCCESS")
              and any(.[]; same_job($e) and (.startedAt // "") >= $e.startedAt
                and (.conclusion == "SUCCESS" or ($e.conclusion == "FAILURE" and .conclusion == "SKIPPED")
                  or ($e.name // "" | test("[$][{][{]")))))))) | not))
    | (map(select(._run != null)) | group_by([.workflowName // "", .name // ""])
       | map(map(._run) as $r | .[] | select(._run == ($r | max))))
      + map(select(._run == null))
    | . as $all
    | map(select(. as $e | if $e._run != null and ($e.conclusion // "" | test("CANCEL")) and ($e.name // "" | test("[$][{][{]"))
        then $all | any((._run // 0) > $e._run and same_job($e)) | not
        else true end))
    | map(del(._run));
  def ci: checks | map(.conclusion // .state // "") as $c
  | if ($c | length) == 0 then "NONE"
    elif any($c[]; test("^$|PENDING|QUEUED|IN_PROGRESS|EXPECTED")) then "PENDING"
    elif any($c[]; test(red_re)) then "FAIL"
    else "PASS" end;
  def red: [checks | .[] | select((.conclusion // .state // "") | test(red_re))
            | ((.detailsUrl // "") | capture("/job/(?<j>[0-9]+)") | .j) // "-"]
          | if length == 0 then "-" else join(",") end;
  def no_step: (.conclusion // .state // "") == "FAILURE" and .stepCount == 0;
  def job_unstarted: {conclusion: ((.conclusion // "") | ascii_upcase), stepCount: ((.steps // []) | length)} | no_step;
  def ran_s: ((.completedAt | fromdateiso8601) - (.startedAt | fromdateiso8601)) // 0;
  def pull_cut: (.conclusion // .state // "") == "FAILURE"
    and (.pullCut == true or (.pullCut == "hook" and (try ran_s catch 0) >= ($ENV.PR_CI_HOOK_CUT_S | tonumber)));
  def infra: ci == "FAIL" and ([checks[] | . + {_run: run_of, _c: (.conclusion // .state // "")} | select(._c | test(red_re))
      | ._cut = ((._c | test("CANCEL|TIMED_OUT")) or no_step or pull_cut)] as $r
    | ($r | map(select(._cut))) as $cut
    | ($cut | length) > 0
      and all($r[] | select(._cut | not); . as $f
        | ($cut | map(select($f._run != null and ._run == $f._run))) as $mine
        | ($mine | length) > 0 and ($f.startedAt // "") >= ($mine | map(.completedAt // "~") | max)));
  def red_runs: [checks[] | select((.conclusion // .state // "") | test(red_re)) | run_of | select(. != null) | tostring]
          | unique | if length == 0 then "-" else join(",") end;'
