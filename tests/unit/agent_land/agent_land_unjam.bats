#!/usr/bin/env bats
# agent-land unjam: what holds a merge queue, and the human's forced merge past it, whose bypass closes however the run
# ends (fleet src/land/unjam.rs; docs/operations/merge-queue.md). gh is a fake throughout: no test reaches a real ruleset.
# The rest of unjam runs on the scripted-calls harness (src/land/unjam/flow_tests.rs); this case stays here because it needs a
# real signal sent to the process mid-merge.

load 'common'

# unjam_repo: o/r with a merge queue and PRs 7 and 8, open, green and reviewed. pr.<n> is gh pr view's answer, queued.<n>
# marks one in the queue, commits.<n> its own commits, files.<n> the files it changes, bypass and actors the ruleset's bypass count and list, jobs the front build's check runs. Each head has a green full run and its own green run. A script on_merge runs inside
# the merge call; merge.err is the errors merge calls fail with, one a line, popped as read; close.err makes a close fail.
unjam_repo() {
  export AGENT_CALLER_FAKE='{"kind":"human"}'
  echo 0 >"$NOTES_FIXTURE/bypass"
  echo '[]' >"$NOTES_FIXTURE/actors"
  : >"$NOTES_FIXTURE/jobs"
  pr_is 7
  pr_is 8
  gh_script <<'STUB'
F="$NOTES_FIXTURE"
printf 'gh %s\n' "$*" >>"$F/calls.log"
case "$*" in
*dequeuePullRequest*) for a in "$@"; do case "$a" in id=*) rm -f "$F/queued.${a#id=node}" ;; esac; done; echo '{}' ;;
*isInMergeQueue*)
  for a in "$@"; do case "$a" in n=*) n=${a#n=} ;; esac; done
  q=false; [ ! -f "$F/queued.$n" ] || q=true
  printf '{"data":{"repository":{"pullRequest":{"id":"node%s","state":"OPEN","isInMergeQueue":%s,"autoMergeRequest":null}}}}\n' "$n" "$q" ;;
*bypassActors*)
  printf '{"data":{"repository":{"defaultBranchRef":{"name":"main","target":{"history":{"nodes":[{"associatedPullRequests":{"nodes":[{"number":5,"mergedAt":"2026-12-22T10:00:00Z"}]}}]}}},"mergeQueue":{"url":"https://q","entries":{"totalCount":2,"nodes":[{"enqueuedAt":"2026-12-22T11:00:00Z","headCommit":{"oid":"front1"},"pullRequest":{"number":7,"title":"seven"}}]}},"rulesets":{"nodes":[{"databaseId":99,"enforcement":"ACTIVE","rules":{"totalCount":1},"bypassActors":{"totalCount":%s,"nodes":%s}}]}}}}\n' "$(cat "$F/bypass")" "$(cat "$F/actors")" ;;
*rulesets/99*)
  body=$(cat)
  case "$body" in
  *RepositoryRole*) echo "bypass on" >>"$F/calls.log"; echo 1 >"$F/bypass"; echo '[{"repositoryRoleDatabaseId":5}]' >"$F/actors" ;;
  *) echo "bypass off" >>"$F/calls.log"
    if [ -s "$F/close.err" ]; then cat "$F/close.err" >&2; exit 1; fi
    echo 0 >"$F/bypass"; echo '[]' >"$F/actors" ;;
  esac ;;
*rules/branches/main*) echo '[{"type":"merge_queue"},{"type":"required_status_checks","parameters":{"required_status_checks":[{"context":"gate"}]}}]' ;;
*pulls/*/commits*) n=${3#*pulls/}; cat "$F/commits.${n%%/*}" ;;
*pulls/*/files*) n=${3#*pulls/}; cat "$F/files.${n%%/*}" ;;
*check-runs*) cat "$F/jobs" ;;
*workflows/tests.yml/runs*) echo '[{"id":"6","event":"workflow_dispatch","conclusion":"success"},{"id":"1","event":"pull_request","conclusion":"success"}]' ;;
*actions/runs/1/jobs*) echo '{"name":"gate","conclusion":"success"}' ;;
'pr view '*) cat "$F/pr.$3" ;;
*pulls/*/merge*)
  n=${4#*pulls/}; n=${n%/merge}
  [ ! -f "$F/on_merge" ] || . "$F/on_merge"
  if [ -f "$F/queued.$n" ]; then echo 'gh: Pull Request is in the merge queue (HTTP 405)' >&2; exit 1; fi
  if [ -s "$F/merge.err" ]; then head -1 "$F/merge.err" >&2; sed -i 1d "$F/merge.err"; exit 1; fi
  sed -i 's/"OPEN"/"MERGED"/' "$F/pr.$n"; echo '{"merged":true}' ;;
*) echo "gh stub: no answer for $*" >&2; exit 1 ;;
esac
STUB
}

# pr_is <n> [<jq edit>]: PR n as gh pr view answers it.
pr_is() {
  jq -nc --arg n "$1" '{number: ($n | tonumber), title: "pr \($n)", state: "OPEN", isDraft: false, mergeable: "MERGEABLE",
    headRefOid: "head\($n)", baseRefName: "main", statusCheckRollup: [
      {name: "gate", workflowName: "tests", status: "COMPLETED", conclusion: "SUCCESS", detailsUrl: "https://x/actions/runs/1/job/2"},
      {context: "review", state: "SUCCESS"}]}' | jq -c "${2:-.}" >"$NOTES_FIXTURE/pr.$1"
  echo "{\"sha\":\"head$1\",\"parents\":[\"base1\"]}" >"$NOTES_FIXTURE/commits.$1"
  echo docs/a.md >"$NOTES_FIXTURE/files.$1"
}

unjam() { run "$LAND" unjam "$@" --repo o/r; }
# steps: what changed something, in order
steps() { grep -oE '^bypass (on|off)|dequeuePullRequest|pulls/[0-9]+/merge.*' "$LOG"; }

@test "Ctrl-C and a closed terminal in the middle of a merge: the next PR is left alone and the bypass closes" {
  for sig in INT:130 HUP:129; do
    unjam_repo
    rm -f "$LOG"
    echo "kill -${sig%:*} \$PPID" >"$NOTES_FIXTURE/on_merge"
    unjam 7 8 <<<y
    assert_failure "${sig#*:}"
    assert_line '#7: merged'
    assert_line '#8: NOT merged, the run stopped first'
    assert_equal "$(cat "$NOTES_FIXTURE/bypass")" 0
    run steps
    refute_output --partial 'pulls/8/merge'
  done
}
