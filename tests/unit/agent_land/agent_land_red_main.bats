#!/usr/bin/env bats
# agent-land: a red main holds a merge-queue enqueue (red-main gate, gate/redmain.rs; ar-10273). The ledger
# reading itself (two queue heads on one base, a later pass, the fix's files) is hub-core's red_main tests;
# here hub-cases is a stub, so these cases pin what the land does with each of its answers.
# The setup and fixtures are in common.bash beside it.
# shard-seconds: 4 (an estimate, never measured)

load 'common'

RED_LINE='fleet_bench_kpi.bats: kpi thresholds read failed on the merge queue runs of #6057, #6060 built on d72bc04a'
QUEUE_RULES='[{"type":"required_status_checks","parameters":{"strict_required_status_checks_policy":false,"required_status_checks":[{"context":"gate"}]}},{"type":"merge_queue","parameters":{"merge_method":"SQUASH","grouping_strategy":"ALLGREEN","max_entries_to_merge":5}}]'

# red_base: the base has a merge queue (its rules list a merge_queue rule; the queue's graphql read answers MERGED at once,
# on top of common.bash's gh stub; with a queued file, its first read answers OPEN and in the queue) and a hub-cases stub on the sandbox PATH:
# hub.rc, its exit codes one a line, popped as read (0 when empty); each call logs its argv, and its
# stdin lands in hub.stdin. On exit 1 it prints RED_LINE.
red_base() {
  echo "$QUEUE_RULES" >"$NOTES_FIXTURE/rules.json"
  echo '[{"name":"gate","bucket":"pass","workflow":"shell tests"}]' >"$NOTES_FIXTURE/checks.cancelled"
  printf '%s\n' "$@" >"$NOTES_FIXTURE/hub.rc"
  cat >"$SANDBOX/bin/hub-cases" <<EOF
#!/usr/bin/env bash
printf 'hub-cases %s\n' "\$*" >>"$NOTES_FIXTURE/calls.log"
cat >"$NOTES_FIXTURE/hub.stdin"
rc=\$(head -1 "$NOTES_FIXTURE/hub.rc"); sed -i 1d "$NOTES_FIXTURE/hub.rc"
[ "\${rc:-0}" != 1 ] || echo '$RED_LINE'
[ "\${rc:-0}" != 2 ] || echo 'hub-cases: reading the ledger: Permission denied' >&2
exit "\${rc:-0}"
EOF
  chmod +x "$SANDBOX/bin/hub-cases"
  mv "$NOTES_FIXTURE/gh.script" "$NOTES_FIXTURE/gh.main"
  gh_script <<'EOF2'
case "$1 $2" in
'api graphql') printf 'gh %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
  if [ -e "$NOTES_FIXTURE/queued" ]; then rm "$NOTES_FIXTURE/queued"
    echo '{"data":{"repository":{"pullRequest":{"id":"PR_q","state":"OPEN","isInMergeQueue":true}}}}'; exit 0; fi
  echo '{"data":{"repository":{"pullRequest":{"state":"MERGED"}}}}'; exit 0 ;;
esac
. "$NOTES_FIXTURE/gh.main"
EOF2
}

@test "a red main the PR does not fix holds the enqueue: past RED_MAIN_WAIT it exits 75 naming the test, nothing enqueued" {
  red_base 1
  printf 'docs/x.md\n' >"$NOTES_FIXTURE/files"
  AGENT_LAND_RED_MAIN_WAIT=0 run "$LAND" 42 --item ship
  assert_failure 75
  assert_output --partial "$RED_LINE"
  assert_output --partial 'agent-land: red-main: main is red on the test above and #42 changes neither its file nor its subject'
  refute_line 'landed #42'
  run grep '^gh pr merge' "$LOG"
  assert_failure
  run grep '^hub-cases' "$LOG"
  assert_output 'hub-cases red-main --repo o/r --base main --head pr-42 --files -'
  run cat "$NOTES_FIXTURE/hub.stdin"
  assert_output 'docs/x.md'
}

@test "a red main that clears while the land waits: one read a QUEUE_POLL, then the PR enqueues" {
  red_base 1 1 0
  fake_sleep
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'red-main: main is red; #42 waits for a pass, a read per 30s, up to 3600s'
  assert_line 'red-main: main reads green again; enqueueing'
  assert_line 'landed #42'
  run grep -c '^hub-cases red-main' "$LOG"
  assert_output 3
  run grep -c '^sleep 30$' "$LOG"
  assert_output 2
  run grep '^gh pr merge' "$LOG"
  assert_output 'gh pr merge 42 --squash --auto --match-head-commit 0123456789abcdef'
}

@test "the fix PR (hub-cases reads no red its files leave unfixed) enqueues, its changed files read on stdin" {
  red_base 0
  printf 'tests/unit/fleet_bench/fleet_bench_kpi.bats\n' >"$NOTES_FIXTURE/files"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'landed #42'
  refute_output --partial 'red-main:'
  run cat "$NOTES_FIXTURE/hub.stdin"
  assert_output 'tests/unit/fleet_bench/fleet_bench_kpi.bats'
}

@test "a PR already in the merge queue (a re-run) is not held on a red: a line says so and the land goes on" {
  red_base 1
  touch "$NOTES_FIXTURE/queued"
  AGENT_LAND_RED_MAIN_WAIT=0 run "$LAND" 42 --item ship
  assert_success
  assert_line 'red-main: main reads red, but #42 is already in its merge queue, so nothing is held'
  assert_line 'landed #42'
}

@test "a fork's PR reads the ledger with no --head: its branch name is not this repo's" {
  red_base 0
  echo true >"$NOTES_FIXTURE/head.cross"
  run "$LAND" 42 --item ship
  run grep '^hub-cases' "$LOG"
  assert_output 'hub-cases red-main --repo o/r --base main --files -'
}

@test "an unreadable ledger (or a hub-cases with no red-main) holds nothing: a line says so and the PR enqueues" {
  red_base 2
  run "$LAND" 42 --item ship
  assert_success
  assert_output --partial 'red-main: hub-cases red-main could not read the ledger (hub-cases: reading the ledger: Permission denied), so no red main is read; enqueueing'
  assert_line 'landed #42'
}

@test "negative control: a base with no merge queue never reads the ledger" {
  red_base 1
  rm "$NOTES_FIXTURE/rules.json"
  AGENT_LAND_RED_MAIN_WAIT=0 run "$LAND" 42 --item ship
  assert_success
  assert_line 'landed #42'
  run grep '^hub-cases' "$LOG"
  assert_failure
}

@test "the dry run names the red-main step" {
  run "$LAND" 42 --item ship --dry-run
  assert_success
  assert_output --partial 'red-main: on a GitHub base with a merge_queue rule and no --admin, its changed files | hub-cases red-main'
}
