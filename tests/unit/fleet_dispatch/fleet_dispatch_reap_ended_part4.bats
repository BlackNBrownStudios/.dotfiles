#!/usr/bin/env bats
# A part of fleet_dispatch_reap_ended.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 156 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'common'
load 'fleet_dispatch_reap_ended'


@test "reap: a merged red watch item whose watch still trips waits in review, logs once, and closes ok once the watch reads OK (ar-5414)" {
  pr_item MERGED
  agent-queue set fix-crash "tags=red watch" "title=check(watch): spend tripped since 2026-11-20, expected: spend under cap" >/dev/null
  stub watch-companion-loop 'exit "$(cat "$NOTES_FIXTURE/watch.rc")"'
  echo 1 > "$NOTES_FIXTURE/watch.rc"
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  assert_equal "$(grep -c 'in review: PR o/game#12 merged, its watch still trips' "$FLEET_DISPATCH_JOURNAL")" 1
  assert_equal "$(grep -c -- '--action reaped' "$NOTES_FIXTURE/calls.log")" 1
  [ -e "$FLEET_DISPATCH_DIR/stuck/fix-crash" ] || fail "the merge ended the watch's wait"
  # Once the watch reads OK, the next pass closes it ok and ends the wait.
  echo 0 > "$NOTES_FIXTURE/watch.rc"
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .status] | join("|")')" 'done|ok'
  [ ! -e "$FLEET_DISPATCH_DIR/stuck/fix-crash" ] || fail "a closed item left its stuck marker"
}


@test "reap: a merged red alert item whose close cannot ask Prometheus for its CronJob's run closes ok, and the log says so (ar-10954)" {
  pr_item MERGED
  agent-queue set fix-crash "tags=red alert" "title=check(alert): HomelabCronJobFailed pg-backup firing since 2026-12-20" >/dev/null
  export CC_PROM_URL=http://prom.test
  stub curl 'exit 7'
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .status] | join("|")')" 'done|ok'
  assert_equal "$(grep -c 'reap: queue item fix-crash closed: .*fix-crash: proves_at not set, since Prometheus could not be asked' "$FLEET_DISPATCH_JOURNAL")" 1
}


@test "reap: a red watch item in review whose Sentinel reading since its watch hold still trips skips the live recheck; an older reading rechecks (ar-9334)" {
  pr_item MERGED
  agent-queue set fix-crash "tags=red watch" "title=check(watch): spend tripped since 2026-11-20, expected: spend under cap" >/dev/null
  stub watch-companion-loop 'echo "$*" >> "$NOTES_FIXTURE/watch.calls"; [ "$1" = quarantined ] && exit 0; exit "$(cat "$NOTES_FIXTURE/watch.rc")"'
  echo 1 > "$NOTES_FIXTURE/watch.rc"
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  # The loop's own reading, taken after the park, still trips: the pass leaves it in review with no 85 s recheck.
  local w="$HOME/.local/state/watch-companion"
  mkdir -p "$w"
  echo TRIP > "$w/spend.state"
  echo $(( $(date +%s) + 60 )) > "$w/spend.lastrun"
  : > "$NOTES_FIXTURE/watch.calls"
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  refute grep -q recheck "$NOTES_FIXTURE/watch.calls"
  # A review item reap does not hold for its watch (parked on its PR before the merge) rechecks live, however new the reading.
  rm -f "$FLEET_DISPATCH_DIR/stuck/fix-crash"
  run cmd_reap
  grep -q recheck "$NOTES_FIXTURE/watch.calls" || fail "no live recheck without a watch hold: $(cat "$NOTES_FIXTURE/watch.calls")"
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  # NEGATIVE CONTROL: a reading older than the hold decides nothing, so the close rechecks live, and closes on OK.
  : > "$NOTES_FIXTURE/watch.calls"
  echo 0 > "$w/spend.lastrun"
  echo 0 > "$NOTES_FIXTURE/watch.rc"
  run cmd_reap
  grep -q recheck "$NOTES_FIXTURE/watch.calls" || fail "no live recheck: $(cat "$NOTES_FIXTURE/watch.calls")"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .status] | join("|")')" 'done|ok'
}

@test "reap: an active list past the kernel's 128 KB a variable closes its merged item; the pass's snapshot is never exported (ar-9334)" {
  pr_item MERGED
  # Three queued items of 60 KB each: one argument each stays under MAX_ARG_STRLEN, their list does not.
  local pad i
  pad=$(head -c 61440 /dev/zero | tr '\0' x)
  for i in 1 2 3; do agent-queue add --project game --slug "pad-$i" "chore(game): pad $i $pad" >/dev/null; done
  [ "$(agent-queue list --json --state active | wc -c)" -gt 131072 ]
  run cmd_reap
  refute_output --partial 'Argument list too long'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .status] | join("|")')" 'done|ok'
}

@test "reap: a red watch item whose recheck finds the Sentinel lock busy waits REAP_WATCH_WAIT_S, not the loop's 600 s, and closes on a later pass (ar-6530)" {
  pr_item MERGED
  agent-queue set fix-crash "tags=red watch" "title=check(watch): spend tripped since 2026-11-20, expected: spend under cap" >/dev/null
  stub watch-companion-loop 'echo "wait=${SENTINEL_LOCK_WAIT:-unset}" >> "$NOTES_FIXTURE/watch.waits"; exit "$(cat "$NOTES_FIXTURE/watch.rc")"'
  echo 75 > "$NOTES_FIXTURE/watch.rc"
  run cmd_reap
  assert_equal "$(cat "$NOTES_FIXTURE/watch.waits")" 'wait=30'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" running
  assert_equal "$(grep -c 'queue item fix-crash left in running for the next pass: its close found a lock busy' "$FLEET_DISPATCH_JOURNAL")" 1
  [ ! -e "$FLEET_DISPATCH_DIR/stuck/fix-crash" ] || fail "a busy lock read as a watch that still trips"
  # NEGATIVE CONTROL: the lock free, the next pass's close is the recheck, and it closes ok.
  echo 0 > "$NOTES_FIXTURE/watch.rc"
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .status] | join("|")')" 'done|ok'
}


@test "reap: a stuck item whose ask agent-ask refuses says so on stderr, pages nobody, and asks once agent-ask takes it (ar-9811)" {
  pr_item OPEN
  : > "$NOTES_FIXTURE/pr.state"
  local id real="$SANDBOX/bin/agent-ask.real"; cp -P "$SANDBOX/bin/agent-ask" "$real"
  stub agent-ask "[ \"\$1\" != post ] || [ ! -e '$NOTES_FIXTURE/ask.refuse' ] || { echo 'asks dir not writable' >&2; exit 1; }; exec '$real' \"\$@\""
  touch "$NOTES_FIXTURE/ask.refuse"
  run cmd_reap
  printf '%s 0\n%s\n' "$(( $(date +%s) - DISPATCH_ORPHAN_HOURS * 3600 ))" "$(sed -n 2p "$FLEET_DISPATCH_DIR/stuck/fix-crash")" > "$FLEET_DISPATCH_DIR/stuck/fix-crash"
  run cmd_reap
  assert_output --partial 'queue item fix-crash (not asked: agent-ask post exit 1)'
  # agent-ask's own reason rides on the stderr line
  assert_output --partial 'fleet-dispatch: ask_stuck: agent-ask post took no ask about queue item fix-crash (exit 1: asks dir not writable)'
  # NEGATIVE CONTROL: a refused post is not marked asked, so the next pass tries again
  run cmd_reap
  assert_output --partial 'not asked: agent-ask post exit 1'
  rm "$NOTES_FIXTURE/ask.refuse"
  run cmd_reap
  id=$(agent-queue show fix-crash --json | jq -r .ask)
  assert_output --partial "queue item fix-crash (ask $id, returned to its board row behind ask $id)"
  run cmd_reap
  refute_output --partial 'fix-crash'
  assert_not_called 'ptask game --owner agent add'
  assert_equal "$(grep -c 'agent-notify' "$NOTES_FIXTURE/calls.log")" 0
}


# ar-2897: make-logical-possum-p4b's row failed merge proof on every pass: home-config has no origin, only forgejo.
@test "reap: a Forgejo checkout with only its forgejo remote closes the row on merge proof there" {
  fj_item merged success
  git -C "$SANDBOX/repos/game" remote remove origin
  run cmd_reap
  assert_success
  assert_output --partial 'closed game: fix crash (queue item fix-crash, PR o/game#12 merged)'
  grep -q 'evidence commit .* is an ancestor of forgejo/main' "$FLEET_DISPATCH_JOURNAL" || fail "not proven on forgejo/main"
}


# ar-2897: fix-ci-ghw's merged: held its PR ref, so merge proof refused it on every pass.
@test "reap: a done item whose merged: is not a commit has it re-read from its forge, and its row closes; agent-queue refuses such a value" {
  pr_item MERGED
  run agent-queue set fix-crash merged=o/game#12
  assert_failure
  assert_output --partial 'merged is the merge commit sha of each PR in pr:'
  agent-queue set fix-crash "merged=$OID" >/dev/null
  agent-queue move fix-crash done --status ok >/dev/null
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)
  sed -i 's|^merged: .*|merged: o/game#12|' "$f"   # as the item held it, written before the check
  run close_row fix-crash
  assert_output --partial 'closed game: fix crash (queue item fix-crash, PR o/game#12 merged)'
  assert_equal "$(qfield "$f" merged)" "$OID"
}


@test "reap re-queues the items of a host unanswered for DISPATCH_HOST_DEAD from their pushed branch, and the new brief says where the run was" {
  lost_host_item
  run cmd_reap
  assert_success
  [ -n "$(qitem running fix-crash)" ] || fail "one miss re-queued the item"
  [ -s "$MISS" ] || fail "no mark for the host that did not answer"
  # The first miss is older than DISPATCH_HOST_DEAD and the last one a pass ago: unanswered on every reap since.
  echo $(( $(date +%s) - DISPATCH_HOST_DEAD - 100 )) > "$MISS"
  touch -d '-100 seconds' "$MISS"
  run cmd_reap
  assert_success
  assert_output --partial 'requeued queue item fix-crash (its host razer-laptop is lost)'
  it=$(agent-queue show fix-crash --json)
  assert_equal "$(jq -r '[.state, .salvage, .lost] | join("|")' <<<"$it")" 'queued|feat/fix@abc123|razer-laptop sid-a'
  [[ "$(jq -r .note <<<"$it")" == "session game-agent-1 lost with its host razer-laptop, unanswered for ${DISPATCH_HOST_DEAD}s; requeued from feat/fix@abc123; was: patched the parser, tests next" ]] || fail "note: $(jq -r .note <<<"$it")"
  grep -q 'host razer-laptop lost, queue item fix-crash requeued from feat/fix@abc123' "$FLEET_DISPATCH_JOURNAL" || fail 'no log line for the lost host'
  grep -q 'razer-laptop does not answer ctl-hel1 either' "$FLEET_DISPATCH_JOURNAL" || fail 'requeued with no second lease home confirming the host is down'
  run item_brief "$it"
  assert_output --partial 'left its unfinished work on branch feat/fix at abc123 on origin'
  assert_output --partial 'An earlier run of this item on razer-laptop was lost when that machine stopped answering, rebooted or ran out of memory: anything it had not pushed is gone with it. Its last note: patched the parser, tests next'
}


# fleet-home-resilience P7, end to end (ar-6908): the killed worker's item is picked up by a node that
# answers. The two reaps above and the brief are each proven alone; this runs the pass that follows them.
@test "a killed worker's item is started again by the next pass on a node that answers, from its pushed branch, never on the lost host" {
  lost_host_item
  run cmd_reap
  assert_success
  [ -n "$(qitem running fix-crash)" ] || fail "one miss re-queued the item"
  echo $(( $(date +%s) - DISPATCH_HOST_DEAD - 100 )) > "$MISS"
  touch -d '-100 seconds' "$MISS"
  run cmd_reap
  assert_output --partial 'requeued queue item fix-crash (its host razer-laptop is lost)'
  [ -n "$(qitem queued fix-crash)" ] || fail "the lost host's item is not back in the queue"
  : > "$NOTES_FIXTURE/calls.log"
  # The start's brief is the last shell word of the command wt opens the pane with (printf %q'd there).
  stub wt 'echo "wt $*" >> "$NOTES_FIXTURE/calls.log"; eval "set -- $WT_NEW_CMD"; printf "%s\n" "${@: -1}" > "$NOTES_FIXTURE/brief.txt"; echo "game-agent-1"'
  # The worker still does not answer (ssh 255), so no probe lists it: the pass has only this machine.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item fix-crash'
  assert_not_called 'wt new --host razer-laptop'
  f=$(qitem running fix-crash)
  [ -n "$f" ] || fail "fix-crash did not start again"
  [ "$(qfield "$f" host)" != razer-laptop ] || fail "the item went back to the lost host"
  # The new session is told to start from the pushed branch and what the lost run last said.
  run cat "$NOTES_FIXTURE/brief.txt"
  assert_output --partial 'left its unfinished work on branch feat/fix at abc123 on origin'
  assert_output --partial 'Its last note: patched the parser, tests next'
  # The lost run's session stays named on the item: the Stop hook's fence for a host that wakes up.
  assert_equal "$(agent-queue show fix-crash --json | jq -r .lost)" 'razer-laptop sid-a'
}


@test "reap: a parked PR is read once a reap, before its loop; a reading that moved since is confirmed live before a lander is queued (ar-9642)" {
  local h1=1111111111111111111111111111111111111111 h2=2222222222222222222222222222222222222222
  pr_item OPEN
  run cmd_reap
  fix_ended "$h1" NONE
  # A state read pops the next line of pr.seq (none left: unreadable); any other gh call reads pr.state.
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"
case "$*" in *statusCheckRollup,mergeable*) l=$(head -n 1 "$NOTES_FIXTURE/pr.seq"); [ -n "$l" ] || exit 1; sed -i 1d "$NOTES_FIXTURE/pr.seq"; printf "%s\n" "$l"; exit ;; esac
[ -s "$NOTES_FIXTURE/pr.state" ] || exit 1; cat "$NOTES_FIXTURE/pr.state"'
  printf 'OPEN - %s NONE\n' "$h1" > "$NOTES_FIXTURE/pr.seq"; : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_success
  assert_equal "$(grep -c 'statusCheckRollup,mergeable' "$NOTES_FIXTURE/calls.log")" 1
  refute_output --partial 'could not read'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  # Green at the reap's start, a new head with no checks by the time its owner is chosen: no lander yet.
  printf 'OPEN - %s PASS\nOPEN - %s NONE\n' "$h1" "$h2" > "$NOTES_FIXTURE/pr.seq"
  run cmd_reap
  refute_output --partial 'land queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  grep -q "queue item fix-crash: PR o/game#12 read OPEN - $h2 NONE - - - live" "$FLEET_DISPATCH_JOURNAL" || fail 'no log line for the moved reading'
  # Cut on runner timeouts at the reap's start, at a new head by the time it is acted on: no rerun of the old head's
  # jobs. Where both reads agree, the rerun runs (fleet_dispatch_reap_pr_part4.bats, runner timeouts).
  printf 'OPEN - %s INFRA MERGEABLE 101 -\nOPEN - %s INFRA MERGEABLE 102 -\n' "$h1" "$h2" > "$NOTES_FIXTURE/pr.seq"
  run cmd_reap
  refute_output --partial 'rerun queue item'
  assert_not_called 'gh run rerun'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '.rerun_tries // ""')" ''
  # NEGATIVE CONTROL: the live read agrees with the prefetch, so the green PR gets its lander.
  printf 'OPEN - %s PASS\nOPEN - %s PASS\n' "$h2" "$h2" > "$NOTES_FIXTURE/pr.seq"
  run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${h2:0:12}, try 1 of 2)"
}


@test "reap: a live read of mergeable UNKNOWN agrees with the prefetch's; any other moved field still waits (ar-9893)" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  fix_ended "$h1" NONE
  gh_script 'case "$*" in *statusCheckRollup,mergeable*) l=$(head -n 1 "$NOTES_FIXTURE/pr.seq"); [ -n "$l" ] || exit 1; sed -i 1d "$NOTES_FIXTURE/pr.seq"; printf "%s\n" "$l"; exit ;; esac
[ -s "$NOTES_FIXTURE/pr.state" ] || exit 1; cat "$NOTES_FIXTURE/pr.state"'
  # NEGATIVE CONTROL: the checks moved between the reads, so the item still waits for the next pass.
  printf 'OPEN - %s PASS CONFLICTING - -\nOPEN - %s FAIL UNKNOWN - -\n' "$h1" "$h1" > "$NOTES_FIXTURE/pr.seq"
  run cmd_reap
  refute_output --partial 'queue item fix-crash (PR'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  # Conflicting at the reap's start, UNKNOWN live while GitHub recomputes after a base push: the lander is queued.
  printf 'OPEN - %s PASS CONFLICTING - -\nOPEN - %s PASS UNKNOWN - -\n' "$h1" "$h1" > "$NOTES_FIXTURE/pr.seq"
  run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#12 in conflict with its base at ${h1:0:12}, try 1 of 2)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" queued
}

@test "reap: a prefetch that read mergeable UNKNOWN routes on the live read, so a PR conflicting live gets the conflict lander, not a green one (ar-9893)" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  fix_ended "$h1" NONE
  gh_script 'case "$*" in *statusCheckRollup,mergeable*) l=$(head -n 1 "$NOTES_FIXTURE/pr.seq"); [ -n "$l" ] || exit 1; sed -i 1d "$NOTES_FIXTURE/pr.seq"; printf "%s\n" "$l"; exit ;; esac
[ -s "$NOTES_FIXTURE/pr.state" ] || exit 1; cat "$NOTES_FIXTURE/pr.state"'
  printf 'OPEN - %s PASS UNKNOWN - -\nOPEN - %s PASS CONFLICTING - -\n' "$h1" "$h1" > "$NOTES_FIXTURE/pr.seq"
  run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#12 in conflict with its base at ${h1:0:12}, try 1 of 2)"
  refute_output --partial 'green'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .land_tries)" "1 $h1 conflict"
}
