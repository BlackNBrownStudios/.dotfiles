#!/usr/bin/env bats
# agent-land unjam: what holds a merge queue, and the human's forced merge past it, whose bypass closes however the run
# ends (fleet src/land/unjam.rs; docs/operations/merge-queue.md). gh is a fake throughout: no test reaches a real ruleset.
# shard-seconds: 8 (an estimate, never measured)

load 'common'

# unjam_repo: o/r with a merge queue and PRs 7 and 8, open, green and reviewed. pr.<n> is gh pr view's answer, queued.<n>
# marks one in the queue, commits.<n> its own commits, files.<n> the files it changes, bypass and actors the ruleset's bypass count and list, jobs the front build's check runs. A script on_merge runs inside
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

@test "no PR: the queue, its front build by what each job waits on, and the bypass; nothing is changed, whoever asks" {
  unjam_repo
  export AGENT_CALLER_FAKE='{"kind":"session","item":"x","claude":true}'
  cat >"$NOTES_FIXTURE/jobs" <<'JOBS'
{"name":"seed","status":"completed","conclusion":"success","details_url":"https://x/runs/3/job/1"}
{"name":"unit 1","status":"queued","conclusion":null,"details_url":"https://x/runs/3/job/2"}
JOBS
  unjam
  assert_success
  assert_line --partial 'queue: 2 waiting to merge into main of o/r, last merge #5'
  assert_line --partial 'front: #7 seven, queued'
  assert_line 'build: 1 waiting for a machine (unit 1), 1 passed; https://x/runs/3'
  assert_line 'bypass: off'
  run steps
  assert_output ''
}

@test "a queued PR leaves the queue before its merge, each merges at the head shown, and the bypass closes" {
  unjam_repo
  touch "$NOTES_FIXTURE/queued.7"
  unjam 7 8 <<<y
  assert_success
  assert_line '#7: merged'
  assert_line '#8: merged'
  assert_line 'bypass: off'
  run steps
  assert_output "bypass on
dequeuePullRequest
pulls/7/merge -f merge_method=squash -f sha=head7
pulls/8/merge -f merge_method=squash -f sha=head8
bypass off"
  assert_equal "$(cat "$NOTES_FIXTURE/bypass")" 0
}

@test "no yes, no change: an n, and a closed stdin" {
  unjam_repo
  unjam 7 <<<n
  assert_failure 1
  assert_output --partial 'nothing was changed'
  unjam 7 </dev/null
  assert_failure 1
  run steps
  assert_output ''
}

@test "an agent, and the human's own Claude session, are refused and given the human's command" {
  unjam_repo
  for who in '{"kind":"session","item":"x","claude":true}' '{"kind":"human","claude":true}'; do
    export AGENT_CALLER_FAKE="$who"
    unjam 7 --anyway 8 <<<y
    assert_failure 1
    assert_line --partial 'Give them this line: kblab land unjam 7 --anyway 8 --repo o/r'
    unjam --close
    assert_failure 1
  done
  run steps
  assert_output ''
}

@test "a red check, a pending one and a missing review are skipped, and --anyway lets one past" {
  unjam_repo
  pr_is 7 '.statusCheckRollup[0].conclusion = "FAILURE"'
  pr_is 8 '.statusCheckRollup |= .[:1]'
  pr_is 9 '.statusCheckRollup[0] |= (.status = "IN_PROGRESS" | .conclusion = "")'
  unjam 7 8 9 <<<y
  assert_failure 1
  assert_line --partial '#7 pr 7: skipped, its checks are red (to merge it all the same: --anyway 7)'
  assert_line --partial '#8 pr 8: skipped, it has no review status and is not in the queue'
  assert_line --partial '#9 pr 9: skipped, its checks have not finished'
  assert_line --partial 'none of these can be merged'
  run steps
  assert_output ''
  unjam 8 --anyway 7 <<<y
  assert_failure 1
  assert_line '#7: merged'
  refute_line '#8: merged'
}

@test "a red PR that changes CI stays out even with --anyway, and goes once its gate is green" {
  unjam_repo
  pr_is 7 '.statusCheckRollup[0].conclusion = "FAILURE"'
  printf 'docs/a.md\n.github/workflows/tests.yml\n' | tee "$NOTES_FIXTURE/files.7" >"$NOTES_FIXTURE/files.8"
  unjam --anyway 7 <<<y
  assert_failure 1
  assert_line --partial '#7 pr 7: skipped, it changes CI (.github/workflows/tests.yml) and its required check has not passed'
  refute_output --partial 'to merge it all the same'
  run steps
  assert_output ''
  unjam 8 <<<y
  assert_success
  assert_line '#8: merged'
}

@test "a CI change whose gate goes back to pending before the merge is refused, --anyway or not" {
  unjam_repo
  echo tests/run.sh >"$NOTES_FIXTURE/files.7"
  fake_sleep
  # The first merge call meets a moved base, and by the retry the check is running again on the same head.
  echo 'gh: Base branch was modified. (HTTP 405)' >"$NOTES_FIXTURE/merge.err"
  echo 'sed -i "s/\"COMPLETED\",\"conclusion\":\"SUCCESS\"/\"IN_PROGRESS\",\"conclusion\":\"\"/" "$F/pr.7"' >"$NOTES_FIXTURE/on_merge"
  unjam --anyway 7 <<<y
  assert_failure 1
  assert_line '#7 pr 7: ready'
  assert_output --partial 'it changes CI (tests/run.sh) and its required check has not passed'
  refute_line '#7: merged'
}

@test "a queued PR with no review status is ready, its landing settled the review; a failed review is not" {
  unjam_repo
  pr_is 7 '.statusCheckRollup |= .[:1]'
  pr_is 8 '.statusCheckRollup[1].state = "FAILURE"'
  touch "$NOTES_FIXTURE/queued.7" "$NOTES_FIXTURE/queued.8"
  fake_sleep
  # the retry reads #7 again once it is out of the queue
  echo 'gh: Base branch was modified. (HTTP 405)' >"$NOTES_FIXTURE/merge.err"
  unjam 7 8 <<<y
  assert_failure 1
  assert_line '#7 pr 7: ready'
  assert_line --partial '#8 pr 8: skipped, its review is failure'
  assert_line '#7: merged'
  run steps
  refute_output --partial 'pulls/8/merge'
}

@test "a green PR whose required check never reported is skipped" {
  unjam_repo
  pr_is 7 '.statusCheckRollup[0].name = "lint"'
  unjam 7 <<<y
  assert_failure 1
  assert_line --partial '#7 pr 7: skipped, required check gate has not passed'
  run steps
  assert_output ''
}

@test "a PR that merges outside history stays out even with --anyway: a squash would drop it" {
  unjam_repo
  printf '%s\n' '{"sha":"x","parents":["base1"]}' '{"sha":"head7","parents":["base2","x"]}' >"$NOTES_FIXTURE/commits.7"
  unjam --anyway 7 <<<y
  assert_failure 1
  assert_line --partial '#7 pr 7: skipped, it merges a history from outside main'
  run steps
  assert_output ''
}

@test "a bypass that is already on is left as it is, and --close asks before it removes one this command did not add" {
  unjam_repo
  echo 1 >"$NOTES_FIXTURE/bypass"
  echo '[{"repositoryRoleDatabaseId":null,"actor":{"__typename":"App"}}]' >"$NOTES_FIXTURE/actors"
  unjam 7 <<<y
  assert_failure 1
  assert_line --partial 'the bypass is already on'
  unjam --close <<<n
  assert_failure 1
  assert_output --partial 'holds App, which this command did not add'
  run steps
  assert_output ''
  unjam --close <<<y
  assert_success
  assert_equal "$(cat "$NOTES_FIXTURE/bypass")" 0
}

@test "a draft and a conflict stay out even with --anyway" {
  unjam_repo
  pr_is 7 '.isDraft = true'
  pr_is 8 '.mergeable = "CONFLICTING"'
  unjam --anyway 7 --anyway 8 <<<y
  assert_failure 1
  assert_line '#7 pr 7: skipped, it is a draft'
  assert_line '#8 pr 8: skipped, it conflicts with main'
  run steps
  assert_output ''
}

@test "a head that moves after it was shown is not merged, and the bypass closes" {
  unjam_repo
  # #7's merge is when #8 gets a push
  echo 'sed -i s/head8/moved/ "$F/pr.8"' >"$NOTES_FIXTURE/on_merge"
  unjam 7 8 <<<y
  assert_failure 1
  assert_line '#7: merged'
  assert_line '#8: NOT merged, its head changed after it was shown'
  run steps
  refute_output --partial 'pulls/8/merge'
  assert_equal "$(cat "$NOTES_FIXTURE/bypass")" 0
}

@test "a 405 is tried again; any other refusal is not, names the way back into the queue, and the bypass closes" {
  unjam_repo
  fake_sleep
  echo 'gh: Base branch was modified. Review and try the merge again. (HTTP 405)' >"$NOTES_FIXTURE/merge.err"
  unjam 7 <<<y
  assert_success
  assert_line '#7: merged'
  touch "$NOTES_FIXTURE/queued.8"
  echo 'gh: Server Error (HTTP 502)' >"$NOTES_FIXTURE/merge.err"
  unjam 8 <<<y
  assert_failure 1
  assert_line --partial '#8: NOT merged, gh: Server Error (HTTP 502); it is out of the queue now, so its session puts it back with: kblab land merge 8'
  assert_equal "$(cat "$NOTES_FIXTURE/bypass")" 0
}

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

@test "a bypass that does not close is said loudly, with the command that closes it" {
  unjam_repo
  fake_sleep
  echo 'gh: Server Error (HTTP 502)' >"$NOTES_FIXTURE/close.err"
  unjam 7 <<<y
  assert_failure 1
  assert_line '#7: merged'
  assert_line --partial 'THE BYPASS MAY STILL BE ON (gh: Server Error (HTTP 502))'
  assert_line --partial 'kblab land unjam --close --repo o/r'
  unjam
  assert_line --partial 'bypass: ON'
  rm "$NOTES_FIXTURE/close.err"
  unjam --close
  assert_success
  assert_line 'bypass: off'
  assert_equal "$(cat "$NOTES_FIXTURE/bypass")" 0
}
