#!/usr/bin/env bats
# agent-land: a GitHub base with a merge queue, the cases that need the real process: a wait whose binary is deleted under it, the handoff of a session's queue wait (AGENT_QUEUE_ITEM, AGENT_LAND_CLOCK and the handoffs store under $HOME, ar-11411), and a read from a reaped cwd.
# Every other merge queue case runs on the scripted-calls harness: fleet src/land/queue/{waits,writes}.rs (the store ops) and src/land/run/main/queued.rs (the landing).
# The setup and fixtures are in common.bash beside it.
# shard-seconds: 6 (an estimate, never measured)

load 'common'

# queue_base: the base's ruleset has a merge_queue rule, the head lists its required gate, and the
# queue's reads go on top of common.bash's gh stub, which this wraps: queue.seq, the merge queue reads,
# one JSON pullRequest answer per read (pr-dequeue's read too), popped as read, then {"state":"MERGED"}; a dequeue
# mutation answers ok, or fails with queue.dequeue.err as gh's error, and a disarm mutation with queue.disarm.err; queue.runs, the
# merge_group runs ([] when absent), or queue.runs.err, gh's error for a failed run list read; queue.jobs, a run's failed job names as gh run view -q prints them; queue.jobs.err, gh's errors for failed gh run view reads, one a line, popped as read.
queue_base() {
  echo "${1:-$QUEUE_RULES}" >"$NOTES_FIXTURE/rules.json"
  echo "$GATE_LISTED" >"$NOTES_FIXTURE/checks.cancelled"
  mv "$NOTES_FIXTURE/gh.script" "$NOTES_FIXTURE/gh.main"
  gh_script <<'EOF'
case "$1 $2" in
'api graphql') printf 'gh %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
  case "$*" in *dequeuePullRequest*)
    if [ -s "$NOTES_FIXTURE/queue.dequeue.err" ]; then cat "$NOTES_FIXTURE/queue.dequeue.err" >&2; exit 1; fi
    echo '{"data":{"dequeuePullRequest":{"clientMutationId":null}}}'; exit 0 ;;
  *disablePullRequestAutoMerge*)
    if [ -s "$NOTES_FIXTURE/queue.disarm.err" ]; then cat "$NOTES_FIXTURE/queue.disarm.err" >&2; exit 1; fi
    echo '{"data":{"disablePullRequestAutoMerge":{"clientMutationId":null}}}'; exit 0 ;; esac
  q="$NOTES_FIXTURE/queue.seq" r='{"state":"MERGED"}'
  if [ -s "$q" ]; then r=$(head -1 "$q"); sed -i 1d "$q"; fi
  printf '{"data":{"repository":{"pullRequest":%s}}}\n' "$r"; exit 0 ;;
'run list') case "$*" in *merge_group*) printf 'gh %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
  if [ -s "$NOTES_FIXTURE/queue.runs.err" ]; then cat "$NOTES_FIXTURE/queue.runs.err" >&2; exit 1; fi
  cat "$NOTES_FIXTURE/queue.runs" 2>/dev/null || echo '[]'; exit 0 ;; esac ;;
'run view') printf 'gh %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
  e="$NOTES_FIXTURE/queue.jobs.err"
  if [ -s "$e" ]; then head -1 "$e" >&2; sed -i 1d "$e"; exit 1; fi
  cat "$NOTES_FIXTURE/queue.jobs" 2>/dev/null; exit 0 ;;
esac
. "$NOTES_FIXTURE/gh.main"
EOF
}

QUEUE_RULES='[{"type":"required_status_checks","parameters":{"strict_required_status_checks_policy":false,"required_status_checks":[{"context":"gate"}]}},{"type":"merge_queue","parameters":{"merge_method":"SQUASH","grouping_strategy":"ALLGREEN","max_entries_to_merge":5}}]'
IN_QUEUE='{"state":"OPEN","isInMergeQueue":true,"autoMergeRequest":{"enabledAt":"2026-12-08T00:00:00Z"},"timelineItems":{"nodes":[]}}'
GATE_LISTED='[{"name":"gate","bucket":"pass","workflow":"shell tests"}]'

# ar-11107's landing: a deploy removed the target folder an hour-long wait ran from, so the stamp's in-process
# agent-queue could not find its own checkout and the item was left without one.
@test "a merge queue wait whose binary is deleted under it still stamps the item (ar-11429)" {
  queue_base
  local co="$BATS_TEST_TMPDIR/co" bin
  bin="$co/.local/src/target/release/agent-land"
  mkdir -p "${bin%/*}"
  ln -s "$REPO_ROOT/.config" "$co/.config"
  ln -s "$REPO_ROOT/.local/lib" "$REPO_ROOT/.local/bin" "$co/.local/"
  ln -s "$REPO_ROOT/.local/src/agent-land" "$REPO_ROOT/.local/src/fleet" "$co/.local/src/"
  cp -L "$REPO_ROOT/.local/src/target/release/agent-land" "$bin"
  mv "$NOTES_FIXTURE/gh.script" "$NOTES_FIXTURE/gh.waited"
  gh_script <<EOF
[ "\$1 \$2" != 'api graphql' ] || rm -rf '$co/.local/src/target'
. "\$NOTES_FIXTURE/gh.waited"
EOF
  printf '%s\n' "$IN_QUEUE" "$IN_QUEUE" "$IN_QUEUE" >"$NOTES_FIXTURE/queue.seq"
  run "$bin" store pr-queue-wait --pr 42 --pr-ref o/r#42 --base main --wait 1 --poll 1 --item ship --busy 75 --tries 1 -- 0123456789abcdef 2026-12-08T00:00:00Z
  assert_failure 1
  assert_output --partial "#42 is still in main's merge queue after 1s"
  [ ! -e "$bin" ] || fail 'the stub deleted no binary'
  run jq -r .queue_stall < <(agent-queue show ship --json)
  assert_output 0123456789abcdef
}

# late_queue: a queue base whose land reads 5 s on its clock (AGENT_LAND_CLOCK) from the red-main read on, the last
# step before the merge, and 0 s before it, so a HANDOFF_AFTER of 4 passes in the queue wait and never in the checks wait.
late_queue() {
  queue_base
  echo 0 >"$NOTES_FIXTURE/clock"
  printf '#!/usr/bin/env bash\ncat >/dev/null\necho 5 >"$NOTES_FIXTURE/clock"\n' >"$SANDBOX/bin/hub-cases"
  chmod +x "$SANDBOX/bin/hub-cases"
  export AGENT_LAND_CLOCK="$NOTES_FIXTURE/clock"
  printf 'abcabcabcabcabca\n' >"$NOTES_FIXTURE/remote.tip"
  fake_sleep
}

# ar-11411: the queue wait ran inside one store call to its 3600s cap and exited 1, so #6891's session re-ran it for 2h.
@test "a dispatched session whose merge queue wait passes HANDOFF_AFTER hands its item off awaiting the PR and exits 6, its queue_stall stamped (ar-11411)" {
  item ship
  handoff_stub 0
  late_queue
  printf '%s\n' "$IN_QUEUE" "$IN_QUEUE" >"$NOTES_FIXTURE/queue.seq"
  AGENT_QUEUE_ITEM=ship AGENT_LAND_HANDOFF_AFTER=4 run "$LAND" 42 --item ship
  assert_failure 6
  assert_output --partial 'ship: handed off (1 of 2) to wait on o/r#42 in review'
  assert_output --partial "agent-land: waited 5s on #42's merge queue entry, past the cache TTL: ship is handed off"
  run grep -c -- '--await o/r#42' "$SANDBOX/handoff.log"
  assert_output 1
  # enqueued once and left in the queue, which merges it with no session waiting
  run grep '^gh pr merge' "$LOG"
  assert_output 'gh pr merge 42 --squash --auto --match-head-commit 0123456789abcdef'
  run jq -r .queue_stall < <(agent-queue show ship --json)
  assert_output 0123456789abcdef
  run cat "$HOME/.agent/handoffs/ship-land-o-r-42.md"
  assert_output --partial 'handed off while waiting on its merge queue entry'
  assert_output --partial '    agent-land 42 --item ship'
}

@test "a merge queue handoff agent-queue refuses is asked once, and the wait goes on to the merge (ar-11411)" {
  item ship
  handoff_stub 2
  late_queue
  printf '%s\n' "$IN_QUEUE" "$IN_QUEUE" "$IN_QUEUE" >"$NOTES_FIXTURE/queue.seq"
  AGENT_QUEUE_ITEM=ship AGENT_LAND_HANDOFF_AFTER=4 run "$LAND" 42 --item ship
  assert_success
  assert_output --partial 'wait: not handed off (agent-queue: ship has handed off 2 times'
  assert_line 'landed #42'
  run grep -c . "$SANDBOX/handoff.log"
  assert_output 1
}

# The second run must read the first entry's removal: agent-land passes one --since, taken before the first enqueue, to both.
@test "after a refused merge queue handoff the wait still reads the first enqueue's removal and red run (ar-11411)" {
  item ship
  handoff_stub 2
  late_queue
  export SANDBOX
  local at gone
  at=$(/bin/date -u +%FT%TZ)
  gone='{"state":"OPEN","isInMergeQueue":false,"autoMergeRequest":null,"timelineItems":{"nodes":[{"reason":"failed status checks","createdAt":"'$at'"}]}}'
  printf '%s\n' "$IN_QUEUE" "$gone" "$gone" >"$NOTES_FIXTURE/queue.seq"
  echo '[{"databaseId":9,"headBranch":"gh-readonly-queue/main/pr-42-abc","status":"completed","conclusion":"failure","createdAt":"'$at'"}]' >"$NOTES_FIXTURE/queue.runs"
  echo 'bats (3)' >"$NOTES_FIXTURE/queue.jobs"
  AGENT_QUEUE_ITEM=ship AGENT_LAND_HANDOFF_AFTER=4 run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial "#42 left main's merge queue unmerged (failed status checks; run 9, failed: bats (3))"
}

@test "a --partial landing's merge queue wait past HANDOFF_AFTER waits on, so its merge records partial: yes (ar-11411)" {
  item ship
  handoff_stub 0
  late_queue
  printf '%s\n' "$IN_QUEUE" "$IN_QUEUE" >"$NOTES_FIXTURE/queue.seq"
  AGENT_QUEUE_ITEM=ship AGENT_LAND_HANDOFF_AFTER=4 run "$LAND" 42 --item ship --partial
  assert_success
  [ ! -e "$SANDBOX/handoff.log" ]
  assert_equal "$(agent-queue show ship --json | jq -r .partial)" yes
}

@test "NEGATIVE CONTROL: a hand session's merge queue wait past HANDOFF_AFTER is never handed off (ar-11411)" {
  item ship
  handoff_stub 0
  late_queue
  printf '%s\n' "$IN_QUEUE" "$IN_QUEUE" >"$NOTES_FIXTURE/queue.seq"
  AGENT_LAND_HANDOFF_AFTER=4 run "$LAND" 42 --item ship
  assert_success
  [ ! -e "$SANDBOX/handoff.log" ]
}

# ar-9819: a checkout reaped under a running landing. A bash started in a deleted cwd prints its "shell-init: ...
# getcwd" warning. The gh stub is bash, as the fleet's gh wrapper is, and its `bash -c :` after the error is the
# wrapper's helpers, whose warnings came after gh's own error, so lastline named the warning (#5627's landing);
# the rm on PATH is a script, as Claude's rm-guard is, whose warning after a good read reached jq.
# reaped_run OP [ARG...]: the store op run on o/r#42 from a cwd deleted under it, with no -R (a landing with no --repo and no
# pr: on its item).
reaped_run() (
  mkdir -p "$BATS_TEST_TMPDIR/guard" && printf '#!/usr/bin/env bash\nexec /usr/bin/env -i PATH=/usr/bin:/bin rm "$@"\n' >"$BATS_TEST_TMPDIR/guard/rm"
  chmod +x "$BATS_TEST_TMPDIR/guard/rm" && PATH="$BATS_TEST_TMPDIR/guard:$PATH"
  mkdir "$BATS_TEST_TMPDIR/wt" && cd "$BATS_TEST_TMPDIR/wt" && rmdir "$BATS_TEST_TMPDIR/wt" || exit 9
  "$LAND" store "$1" --pr 42 --pr-ref o/r#42 --repo '' "${@:2}" 3>/dev/null
)

# queue_wait HEAD SINCE: the queue wait of a reaped landing; its progress (stdout) dropped.
queue_wait() { reaped_run pr-queue-wait --base main --wait "${WAIT_S:-60}" --poll 0 --busy 75 --tries 1 -- "$@" >/dev/null; }

@test "a queue read from a reaped worktree reads gh's own error: a network error is read again, a good read and the checks wait parse, any other error names gh's own, never the getcwd warning" {
  gh_script <<'STUB'
n=$(cat "$NOTES_FIXTURE/reads" 2>/dev/null || echo 0); echo $((n + 1)) >"$NOTES_FIXTURE/reads"
printf '%s %s %s\n' "${GH_REPO:-none}" "$1" "$2" >>"$NOTES_FIXTURE/gh_repo"
if [ "$n" = 0 ]; then cat "$NOTES_FIXTURE/read.err" >&2; bash -c :; exit 1; fi
case "$1 $2" in 'pr checks') echo 'gate	pass	1m	https://x'; bash -c :; exit 0 ;; esac
echo '{"data":{"repository":{"pullRequest":{"state":"MERGED"}}}}'
STUB
  echo 'Post "https://api.github.com/graphql": read tcp 10.0.0.2:4242->140.82.112.6:443: read: connection reset by peer' >"$NOTES_FIXTURE/read.err"
  # The read count goes first, before any run prints the output: the bug's own message ends in ": No such file
  # or directory", which tests/fail-before.sh reads as a missing file, so the check on base must fail on the count.
  queue_wait 0123456789abcdef 2026-12-15T00:00:00Z >"$BATS_TEST_TMPDIR/out" 2>&1 || echo "exit $?" >>"$BATS_TEST_TMPDIR/out"
  assert_equal "$(cat "$NOTES_FIXTURE/reads")" 2
  run cat "$BATS_TEST_TMPDIR/out"
  refute_output --partial 'exit '
  refute_output --partial getcwd
  # with no -R the repo comes from the PR's URL, since / has no checkout for gh to read it from
  run cat "$NOTES_FIXTURE/gh_repo"
  assert_output $'o/r api graphql\no/r api graphql'
  # the checks wait runs gh through timeout, past gh(): it too reads from /
  echo 1 >"$NOTES_FIXTURE/reads"
  run reaped_run pr-checks-watch -- 60 60
  assert_success
  assert_output $'gate\tpass\t1m\thttps://x'
  # NEGATIVE CONTROL: an error that is not the network's still fails the wait, and names gh's own error.
  rm "$NOTES_FIXTURE/reads"
  echo 'HTTP 401: Bad credentials (https://api.github.com/graphql)' >"$NOTES_FIXTURE/read.err"
  run queue_wait 0123456789abcdef 2026-12-15T00:00:00Z
  assert_failure 1
  assert_output "reading #42's merge queue entry: HTTP 401: Bad credentials (https://api.github.com/graphql)"
}
