#!/usr/bin/env bats
# A part of agent_land_head_catchup.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 166 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'common'
load 'agent_land_head_catchup'


@test "a pushed head that reports no checks, after the gate's head ran green, is never merged" {
  own_lines_move
  printf '0\n1\n' >"$NOTES_FIXTURE/behind.seq"
  printf 'green\n' >"$NOTES_FIXTURE/checks.seq"
  printf "no checks reported on the 'x' branch\n" >"$NOTES_FIXTURE/checks.out"
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_TRIES=2 run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial "though the gate's head ran green"
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}


@test "the base moves on again into a conflict: no green head behind it, the merge-up conflicts and exits 3" {
  printf '0\n1\n1\n' >"$NOTES_FIXTURE/behind.seq"
  : >"$NOTES_FIXTURE/tree.conflicts"
  run "$LAND" 42 --item ship
  assert_failure 3
  refute_output --partial 'landing that green head behind it'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}


@test "merged up before the gate, then the base moves on: no merge-up after the gate, the green head lands behind it (ar-6934)" {
  printf '2\n1\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  assert_output --partial 'landing that green head behind it'
  moved_again 1 1
}


@test "--merge-commit lands a train with a merge commit, never a squash, so its member heads stay reachable" {
  run "$LAND" 42 --item ship --merge-commit
  assert_success
  assert_line 'landed #42'
  run grep -c 'pr merge 42 --merge --match-head-commit 0123456789abcdef' "$LOG"
  assert_output 1
  run grep -c 'pr merge 42 --squash' "$LOG"
  assert_output 0
}


@test "--admin passes gh's --admin to the merge, after the checks" {
  AGENT_CALLER_FAKE='{"kind":"human"}' run "$LAND" 42 --item ship --admin
  assert_success
  assert_line 'landed #42'
  run grep -c 'pr merge 42 --squash --admin --match-head-commit 0123456789abcdef' "$LOG"
  assert_output 1
  [ "$(grep -n 'pr checks' "$LOG" | tail -1 | cut -d: -f1)" -lt "$(grep -n 'gh pr merge 42' "$LOG" | cut -d: -f1)" ]
}


@test "--admin is refused for an item dispatch started and for a headless run, before any merge (ar-6083)" {
  "$SANDBOX/bin/agent-queue" set ship origin=run >/dev/null
  run "$LAND" 42 --item ship --admin
  assert_failure
  assert_output --partial "--admin is the human's: queue item ship is origin run"
  run grep -c 'pr merge' "$LOG"
  assert_output 0
  "$SANDBOX/bin/agent-queue" set ship origin=hand >/dev/null
  AGENT_CALLER_FAKE='{"kind":"machine","claude":true,"headless":true}' run "$LAND" 42 --item ship --admin
  assert_failure
  assert_output --partial "caller kind machine"
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}


@test "--admin through an item with no origin is refused when the caller is a session, not the human (ar-6083, ar-6691)" {
  # ship carries no origin, as an item a session files itself with --running does; the caller is the session on launcher.
  item launcher
  "$SANDBOX/bin/agent-queue" set launcher origin=run >/dev/null
  AGENT_CALLER_FAKE='{"kind":"session","item":"launcher","claude":true}' run "$LAND" 42 --item ship --admin
  assert_failure
  assert_output --partial "caller kind session"
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}


@test "without --admin the merge carries no --admin" {
  run "$LAND" 42 --item ship
  assert_success
  run grep -c -- '--admin' "$LOG"
  assert_output 0
}


@test "a GitHub head that merges another history onto the base lands with --merge, not a squash (ar-7535)" {
  printf 'cafe2222cafe2222\n' >"$NOTES_FIXTURE/merges"
  : >"$NOTES_FIXTURE/off.base.cafe2222cafe2222^2"
  run "$LAND" 42 --item ship
  assert_success
  assert_line --partial 'merge: cafe2222 merges a history from outside origin/main'
  run grep -c 'pr merge 42 --merge --match-head-commit 0123456789abcdef' "$LOG"
  assert_output 1
}


@test "foreign_merge, real git: a catch-up merge under a merge-up of main lands as a merge commit (ar-7535)" {
  foreign_fixture
  run land_method
  assert_success
  assert_line "merge: ${CATCHUP:0:8} merges a history from outside origin/main onto it, so #42 lands as a merge commit, which keeps that parent, not a squash"
  assert_line 'method --merge'
}


@test "foreign_merge, real git: a PR's own commits merged up with main still squash (ar-7535)" {
  foreign_fixture
  git reset -q --hard origin/main~1
  git commit -q --allow-empty -m own-work
  git merge -q --no-edit origin/main
  run land_method
  assert_success
  assert_output 'method --squash'
}


@test "--merge-commit --dry-run names the merge-commit method" {
  run "$LAND" 42 --item ship --merge-commit --dry-run
  assert_success
  assert_output --partial 'gh pr merge 42 --merge --match-head-commit'
}


@test "the base moves on again, branch protection with strict checks: merged up again, and that head lands once its checks pass" {
  printf '0\n1\n1\n' >"$NOTES_FIXTURE/behind.seq"
  echo '{"required_status_checks":{"strict":true,"contexts":["Checks"]}}' >"$NOTES_FIXTURE/protection.json"
  for _ in 1 2 3; do echo '[{"name":"Checks","bucket":"pass","workflow":"Checks"}]'; done >"$NOTES_FIXTURE/checks.cancelled"
  run "$LAND" 42 --item ship
  moved_again 2 3
}


@test "the base moves on again, a ruleset with a strict checks policy: merged up again, and that head lands once its checks pass" {
  printf '0\n1\n1\n' >"$NOTES_FIXTURE/behind.seq"
  echo '[{"type":"deletion"},{"type":"required_status_checks","parameters":{"strict_required_status_checks_policy":true}}]' >"$NOTES_FIXTURE/rules.json"
  run "$LAND" 42 --item ship
  moved_again 2 3
  # a strict ruleset is enough: protection is not read
  run grep -c 'branches/main/protection' "$LOG"
  assert_output 0
}


@test "the base moves on, required checks that are not strict: the green head lands behind it" {
  printf '0\n1\n' >"$NOTES_FIXTURE/behind.seq"
  echo '[{"type":"required_status_checks","parameters":{"strict_required_status_checks_policy":false}}]' >"$NOTES_FIXTURE/rules.json"
  echo '{"required_status_checks":{"strict":false,"contexts":["Checks"]}}' >"$NOTES_FIXTURE/protection.json"
  for _ in 1 2 3; do echo '[{"name":"Checks","bucket":"pass","workflow":"Checks"}]'; done >"$NOTES_FIXTURE/checks.cancelled"
  run "$LAND" 42 --item ship
  assert_output --partial 'landing that green head behind it'
  moved_again 0 1
}


@test "the base moves on again, protection that cannot be read (not a 404): counted strict, merged up again" {
  printf '0\n1\n1\n' >"$NOTES_FIXTURE/behind.seq"
  echo 'gh: Must have admin rights to Repository. (HTTP 403)' >"$NOTES_FIXTURE/protection.err"
  run "$LAND" 42 --item ship
  moved_again 2 3
}


@test "the base moves on again, rulesets that cannot be read: counted strict, merged up again" {
  printf '0\n1\n1\n' >"$NOTES_FIXTURE/behind.seq"
  touch "$NOTES_FIXTURE/rules.fail"
  run "$LAND" 42 --item ship
  moved_again 2 3
}


@test "strictness is read once per landing, however many catch-up pushes it takes" {
  printf '0\n1\n1\n0\n' >"$NOTES_FIXTURE/behind.seq"
  echo '{"required_status_checks":{"strict":true}}' >"$NOTES_FIXTURE/protection.json"
  run "$LAND" 42 --item ship
  assert_success
  run grep -c '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG"
  assert_output 2
  run grep -c 'pr checks 42$' "$LOG"
  assert_output 3
  run grep -c 'branches/main/protection' "$LOG"
  assert_output 1
}


@test "a pushed catch-up head is merged only once GitHub reads that head with a known mergeable" {
  own_lines_move
  printf '0\n1\n' >"$NOTES_FIXTURE/behind.seq"
  printf '%s\n' 'fedcba9876543210 MERGEABLE' '0123456789abcdef UNKNOWN' >"$NOTES_FIXTURE/mergeable.seq"
  AGENT_LAND_CHECKS_POLL=0 run "$LAND" 42 --item ship
  assert_success
  run grep -c 'pr view 42 --json headRefOid,mergeable' "$LOG"
  assert_output 3
  # the merge comes after the last poll
  [ "$(grep -n 'headRefOid,mergeable' "$LOG" | tail -1 | cut -d: -f1)" -lt "$(grep -n 'gh pr merge 42' "$LOG" | cut -d: -f1)" ]
}


@test "behind after a green gate: the catch-up pushes to the PR's head branch, whatever the local branch tracks" {
  own_lines_move
  printf '0\n1\n' >"$NOTES_FIXTURE/behind.seq"
  printf 'feat/x\n' >"$NOTES_FIXTURE/head.ref"
  printf '%s\n' 'worktree /srv/here' 'HEAD 0123456789abcdef' 'branch refs/heads/agent-11' >"$NOTES_FIXTURE/worktree.list"
  run "$LAND" 42 --item ship
  assert_success
  run grep '^git push' "$LOG"
  assert_output 'git push -q origin HEAD:refs/heads/feat/x'
}


@test "behind after a green gate with a fork head: names the push to run, nothing pushed or merged" {
  own_lines_move
  printf '0\n1\n' >"$NOTES_FIXTURE/behind.seq"
  printf 'true\n' >"$NOTES_FIXTURE/head.cross"
  run "$LAND" 42 --item ship
  assert_failure
  assert_output --partial 'on a fork'
  run grep -c '^git push\|pr merge' "$LOG"
  assert_output 0
}


@test "behind after a green gate with a conflicting merge: aborted, exit 3, nothing pushed or merged" {
  own_lines_move
  printf '0\n1\n' >"$NOTES_FIXTURE/behind.seq"
  : >"$NOTES_FIXTURE/merge.conflicts"
  run "$LAND" 42 --item ship
  assert_failure 3
  assert_output --partial 'behind origin/main by 1 and merging it conflicts'
  run grep -c '^git merge --abort$' "$LOG"
  assert_output 1
  run grep -c 'git push\|pr merge\|^notes' <(not_recorded)
  assert_output 0
}


@test "strict base, behind after a green gate, another PR up to date with its checks pending: waits for it to land, then merges up once and lands (ar-7346)" {
  fake_sleep
  strict_base
  in_flight 1
  # before: current; after: 1 behind; after the wait #50 has landed, 2 behind; the merged-up head's run: current
  printf '0\n1\n2\n0\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  assert_line 'fetch: #50, up to date with origin/main with its checks pending, lands first; waiting for it before this merge-up'
  assert_line 'fetch: merged origin/main (2 behind) into the head and pushed it'
  second_wait
  run grep -c '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG"
  assert_output 1
  run grep -c '^sleep 10$' "$LOG"
  assert_output 1
  [ "$(grep -n '^sleep 10$' "$LOG" | cut -d: -f1)" -lt "$(grep -n '^git merge -q --no-edit .*origin/main$' "$LOG" | cut -d: -f1)" ]
}


@test "strict base, the PR with checks pending is itself behind the base: its run is stale already, so no wait, merged up (ar-7346)" {
  fake_sleep
  strict_base
  in_flight 1
  : >"$NOTES_FIXTURE/behind.5050505050505050"
  printf '0\n1\n0\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  assert_line 'fetch: merged origin/main (1 behind) into the head and pushed it'
  second_wait
  no_turn_wait
}


@test "strict base, only this PR and a draft have checks pending: no wait (ar-7346)" {
  fake_sleep
  strict_base
  printf '%s\n' '[{"number":42,"isDraft":false,"headRefOid":"0123456789abcdef","statusCheckRollup":[{"__typename":"CheckRun","status":"QUEUED"}]},{"number":51,"isDraft":true,"headRefOid":"5151515151515151","statusCheckRollup":[{"__typename":"StatusContext","state":"PENDING"}]}]' >"$NOTES_FIXTURE/open.seq"
  printf '0\n1\n0\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  second_wait
  no_turn_wait
}


@test "strict base, an up-to-date PR pushed seconds ago with no check registered yet: in flight, waited for (ar-7346)" {
  fake_sleep
  strict_base
  printf '%s\n' '[{"number":50,"isDraft":false,"headRefOid":"5050505050505050","statusCheckRollup":[]}]' >"$NOTES_FIXTURE/open.seq"
  printf '0\n1\n2\n0\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  assert_line 'fetch: #50, up to date with origin/main with its checks pending, lands first; waiting for it before this merge-up'
  second_wait
  run grep -c '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG"
  assert_output 1
}


@test "strict base, an up-to-date PR whose only open status is EXPECTED (posted by nobody yet, maybe a person): no wait (ar-7346)" {
  fake_sleep
  strict_base
  printf '%s\n' '[{"number":50,"isDraft":false,"headRefOid":"5050505050505050","statusCheckRollup":[{"__typename":"StatusContext","state":"EXPECTED"},{"__typename":"CheckRun","status":"COMPLETED"}]}]' >"$NOTES_FIXTURE/open.seq"
  printf '0\n1\n0\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  second_wait
  no_turn_wait
}


@test "strict base, an up-to-date PR whose only pending status is one the base names a queue wait: no wait (ar-9892)" {
  fake_sleep
  strict_base
  printf '# waits for a turn, runs nothing\nLanding lane\n' >"$NOTES_FIXTURE/queue-statuses"
  printf '%s\n' '[{"number":50,"isDraft":false,"headRefOid":"5050505050505050","statusCheckRollup":[{"__typename":"StatusContext","context":"Landing lane","state":"PENDING"},{"__typename":"CheckRun","status":"COMPLETED"}]}]' >"$NOTES_FIXTURE/open.seq"
  printf '0\n1\n0\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  second_wait
  no_turn_wait
}


@test "strict base, an up-to-date PR with a pending status the base does not name a queue wait: in flight, waited for (ar-9892)" {
  fake_sleep
  strict_base
  printf 'Landing lane\n' >"$NOTES_FIXTURE/queue-statuses"
  printf '%s\n' '[{"number":50,"isDraft":false,"headRefOid":"5050505050505050","statusCheckRollup":[{"__typename":"StatusContext","context":"Landing lane","state":"PENDING"},{"__typename":"StatusContext","context":"deploy-preview","state":"PENDING"}]}]' >"$NOTES_FIXTURE/open.seq"
  printf '0\n1\n2\n0\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  assert_line 'fetch: #50, up to date with origin/main with its checks pending, lands first; waiting for it before this merge-up'
  second_wait
}


@test "no strict checks, an overlap merge-up carries the landing trailer, so other landers yield to its run (ar-7346)" {
  printf '0\n1\n0\n' >"$NOTES_FIXTURE/behind.seq"
  own_lines_move
  run "$LAND" 42 --item ship
  moved_again 1 2
  run grep -c '^git merge -q --no-edit -m Merge origin/main into pr-42 -m Landing: agent-land origin/main$' "$LOG"
  assert_output 1
}


@test "no strict checks, the base moves on during the checks while a merged-up head sharing a file is in its run: waits for it, then lands behind the move with no merge-up (ar-7346)" {
  fake_sleep
  in_flight 1
  marked 5050505050505050
  printf '%s\n' .local/bin/fleet-dispatch >"$NOTES_FIXTURE/head.files"
  printf '%s\n' .local/bin/fleet-dispatch docs/y.md >"$NOTES_FIXTURE/own.5050505050505050"
  printf '%s\n' README.md >"$NOTES_FIXTURE/base.files"
  printf '0\n1\n2\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  assert_line 'fetch: #50, a merged-up head in its checks that changes files this head changes (.local/bin/fleet-dispatch), lands first; waiting for it before this land'
  assert_line 'fetch: origin/main moved on by 2 during the checks; landing that green head behind it (no strict checks on main)'
  moved_again 0 1
  run grep -c '^git merge -q' "$LOG"
  assert_output 0
  [ "$(grep -n '^sleep 10$' "$LOG" | cut -d: -f1)" -lt "$(grep -n 'gh pr merge 42' "$LOG" | cut -d: -f1)" ]
}


@test "no strict checks, this head is itself a marked merge-up and green: it lands without waiting on another marked run (#3511, ar-7346)" {
  fake_sleep
  in_flight 1
  marked 5050505050505050
  marked HEAD
  printf '%s\n' .local/bin/fleet-dispatch >"$NOTES_FIXTURE/head.files"
  printf '%s\n' .local/bin/fleet-dispatch >"$NOTES_FIXTURE/own.5050505050505050"
  printf '%s\n' README.md >"$NOTES_FIXTURE/base.files"
  printf '0\n1\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  moved_again 0 1
  no_turn_wait
}


@test "no strict checks, the run in flight is no marked merge-up: no wait (ar-7346)" {
  fake_sleep
  in_flight 1
  printf '%s\n' .local/bin/fleet-dispatch >"$NOTES_FIXTURE/head.files"
  printf '%s\n' .local/bin/fleet-dispatch >"$NOTES_FIXTURE/own.5050505050505050"
  printf '%s\n' README.md >"$NOTES_FIXTURE/base.files"
  printf '0\n1\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  moved_again 0 1
  no_turn_wait
}


@test "no strict checks, a marked run in flight that shares no file with this head: no wait (ar-7346)" {
  fake_sleep
  in_flight 1
  marked 5050505050505050
  printf '%s\n' .local/bin/fleet-dispatch >"$NOTES_FIXTURE/head.files"
  printf '%s\n' .local/bin/agent-land >"$NOTES_FIXTURE/own.5050505050505050"
  printf '%s\n' README.md >"$NOTES_FIXTURE/base.files"
  printf '0\n1\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  moved_again 0 1
  no_turn_wait
}


@test "the read of the open PRs fails: no wait, the landing goes on as before (ar-7346)" {
  fake_sleep
  strict_base
  printf 'ERR\n' >"$NOTES_FIXTURE/open.seq"
  printf '0\n1\n0\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  assert_line 'fetch: merged origin/main (1 behind) into the head and pushed it'
  second_wait
  no_turn_wait
}
