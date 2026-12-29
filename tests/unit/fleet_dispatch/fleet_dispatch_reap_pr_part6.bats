#!/usr/bin/env bats
# A part of fleet_dispatch_reap_pr.bats (see its header), split off fleet_dispatch_reap_pr_part4.bats to keep each file under 220 s (ar-10489).
# shard-seconds: 89 (main run 50370465881's per-test JUnit times for these tests, before the ar-9850 test joined them; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_reap_pr'

# ar-9850 (2026-12-13): (both items carry one queued stamp, so the step's earlier slug ranks it first.) A land step ar-8863's first lander filed (for its PR #5557) ended in review with no pr:; queued before its
# parked item, it still outranked it and ar-8863 (#5557, land try 1 of 2) got no second lander.
@test "reap: a land step in review whose session stopped owns nothing; its parked item's second lander starts" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  started_item a-land-fix-crash lab:game-agent-9 "" "" item:fix-crash review
  agent-queue set a-land-fix-crash 'title=land o/game#12 (fix-crash) once the forge answers' >/dev/null
  agent-queue set fix-crash "land_tries=1 $h1" >/dev/null
  # NEGATIVE CONTROL: the step's session is live, so the step owns the PR and no lander starts
  echo game-agent-9 >> "$NOTES_FIXTURE/tmux.sessions.lab"
  fix_ended "$h1" PASS
  run cmd_reap
  refute_output --partial 'land queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .land_tries, .note] | join("|")')" "review|1 $h1|PR o/game#12 is worked by queue item a-land-fix-crash"
  # The session stopped: the step owns nothing, and the second lander starts
  : > "$NOTES_FIXTURE/tmux.sessions.lab"
  run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${h1:0:12}, try 2 of 2)"
}


@test "reap: a spent PR whose ask agent-ask refuses keeps its old stamp, so the next pass asks (ar-9811)" {
  local h1=1111111111111111111111111111111111111111 real id old
  pr_item OPEN
  run cmd_reap
  real="$SANDBOX/bin/agent-ask.real"; cp -P "$SANDBOX/bin/agent-ask" "$real"
  stub agent-ask "[ \"\$1\" != post ] || [ ! -e '$NOTES_FIXTURE/ask.refuse' ] || { echo 'asks dir not writable' >&2; exit 1; }; exec '$real' \"\$@\""
  touch "$NOTES_FIXTURE/ask.refuse"
  for _ in 1 2 3; do fix_ended "$h1" FAIL; run cmd_reap; done
  assert_output --partial 'fleet-dispatch: ask_stuck: agent-ask post took no ask about queue item fix-crash (exit 1: asks dir not writable)'
  refute_output --partial 'asked about queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .fix_human // ""] | join("|")')" "review|"
  rm "$NOTES_FIXTURE/ask.refuse"
  fix_ended "$h1" FAIL; run cmd_reap
  id=$(agent-queue show fix-crash --json | jq -r .ask)
  assert_output --partial "asked about queue item fix-crash (PR o/game#12 is red at ${h1:0:12} after 2 fix-ci tries, ask $id, returned to its board row behind ask $id)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .fix_human] | join("|")')" "done|$h1 fix"
  run cmd_reap
  refute_output --partial 'fix-crash'
  assert_not_called 'ptask game --owner agent add'
}

# ar-9102 (2026-12-15): in 7 days 21 lander sessions on 15 items (47 USD) only ran agent-land on a PR already green.
# Reap starts it in a transient user unit and leaves the PR to it while the unit runs; a lander comes once it ended.
@test "reap: a green PR lands headless in a transient unit, left to it while it runs, and its lander starts once it ended" {
  local h1=1111111111111111111111111111111111111111 host
  host=$(hostname -s 2>/dev/null) || host=$(hostname)
  pr_item OPEN
  run cmd_reap
  stub systemctl 'echo "systemctl $*" >> "$NOTES_FIXTURE/calls.log"; [ -e "$NOTES_FIXTURE/land-unit.active" ]'
  stub journalctl 'echo "agent-land: checks failed on o/game#12"'
  echo 0 > "$NOTES_FIXTURE/land-unit.rc"
  fix_ended "$h1" PASS
  run cmd_reap
  assert_success
  assert_output --partial "landing queue item fix-crash headless (PR o/game#12 green at ${h1:0:12}, unit fleet-land-fix-crash)"
  : > "$NOTES_FIXTURE/land-unit.active"
  refute_output --partial 'land queue item fix-crash'
  run grep -c -- "^systemd-run --user --unit fleet-land-fix-crash --collect --quiet -p WorkingDirectory=/ --setenv=PATH=.* -- agent-land 12 --repo o/game --item fix-crash$" "$NOTES_FIXTURE/calls.log"
  assert_output 1
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .headless_land, .land_tries // ""] | join("|")')" "review|$h1 $host|"
  # While the unit runs, the PR is its: no lander, no second unit.
  run cmd_reap
  refute_output --partial 'fix-crash'
  run grep -c -- '--unit fleet-land-fix-crash' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  # The unit, not the stamp, holds it: a stamp lost after the start still starts no lander and no second unit.
  agent-queue set fix-crash headless_land= >/dev/null
  run cmd_reap
  refute_output --partial 'fix-crash'
  agent-queue set fix-crash "headless_land=$h1 $host" >/dev/null
  # It ended without landing it: one headless try per head, so the lander takes it, and the journal says why.
  rm "$NOTES_FIXTURE/land-unit.active"
  run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${h1:0:12}, try 1 of 2)"
  run grep -c 'ended without landing it, or runs on that host .*(agent-land: checks failed on o/game#12)' "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  run grep -c -- '--unit fleet-land-fix-crash' "$NOTES_FIXTURE/calls.log"
  assert_output 1
}

@test "reap: a green PR whose headless unit does not start goes to its lander; a red PR never lands headless" {
  local h1=1111111111111111111111111111111111111111 h2=2222222222222222222222222222222222222222 host
  host=$(hostname -s 2>/dev/null) || host=$(hostname)
  pr_item OPEN
  run cmd_reap
  fix_ended "$h1" FAIL
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h1:0:12}, try 1 of 2)"
  refute_output --partial 'headless'
  # The fix turns it green; no unit runs (the shared systemctl stub reads it inactive), and setup's stub fails the unit's start (no land-unit.rc).
  fix_ended "$h2" PASS
  run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${h2:0:12}, try 1 of 2)"
  run grep -c "queue item fix-crash: headless agent-land of PR o/game#12 at ${h2:0:12} did not start" "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  # The stamp went first, so a start that failed still spent this head's one headless try.
  assert_equal "$(agent-queue show fix-crash --json | jq -r '.headless_land // ""')" "$h2 $host"
}

@test "headless_land: an item whose pr lists two PRs returns 1 with no stamp and no agent-land (ar-12094)" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  fix_ended "$h1" PASS
  echo 0 > "$NOTES_FIXTURE/land-unit.rc"
  run headless_land fix-crash "$(agent-queue show fix-crash --json)" "o/game#12 o2/game#13" "$h1"
  assert_failure 1
  assert_not_called '--unit fleet-land-fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '.headless_land // ""')" ""
}

# ar-11411: the queue merges a PR its session handed off, and reap closed the item with its After deploy: steps never added.
@test "reap: a handed-off item whose PR the queue merged is recorded by a headless agent-land, and is held, not closed, once that ended without recording it" {
  pr_item OPEN
  run cmd_reap
  agent-queue set fix-crash end_reason=handoff >/dev/null
  sed -i 's/^agent: claude$/agent: claude\nawaiting: o\/game#12/' "$AGENT_QUEUE_DIR"/review/*-fix-crash.md
  stub systemctl '[ -e "$NOTES_FIXTURE/land-unit.active" ]'
  stub journalctl 'echo "agent-land: could not record"'
  echo 0 > "$NOTES_FIXTURE/land-unit.rc"
  printf 'MERGED %s\n' "$OID" > "$NOTES_FIXTURE/pr.state"
  # The load holds it for a later pass: a lander on a worker is no way to record a merge.
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  run cmd_reap
  assert_not_called '--unit fleet-land-fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  run cmd_reap
  assert_success
  : > "$NOTES_FIXTURE/land-unit.active"
  run grep -c -- '--unit fleet-land-fix-crash .* -- agent-land 12 --repo o/game --item fix-crash$' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .merged] | join("|")')" "review|$OID"
  # It ended with the item still in review: one try per merge, then a hold on an ask, never a close without its steps (ar-11665).
  rm "$NOTES_FIXTURE/land-unit.active"
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  run grep -c 'queue item fix-crash held, not closed: PR o/game#12 merged and agent-land never recorded its merge' "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  run grep -c -- '--unit fleet-land-fix-crash' "$NOTES_FIXTURE/calls.log"
  assert_output 1
}

# ar-11665: a PR parked in the merge queue gets one headless agent-land at its head (merge_queue_parked); that try failed,
# the queue merged the PR later, and reap closed the item with its After deploy: and after-merge steps never filed.
@test "reap: a queue-merged item whose headless agent-land failed is recorded at the merge, held if that fails too, and closes done once not handed off" {
  local h1=1111111111111111111111111111111111111111 host
  host=$(hostname -s 2>/dev/null) || host=$(hostname)
  pr_item OPEN
  run cmd_reap
  agent-queue set fix-crash "headless_land=$h1 $host" >/dev/null
  stub systemctl '[ -e "$NOTES_FIXTURE/land-unit.active" ]'
  stub journalctl 'echo "agent-land: the merge queue dropped o/game#12"'
  echo 0 > "$NOTES_FIXTURE/land-unit.rc"
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  printf 'MERGED %s\n' "$OID" > "$NOTES_FIXTURE/pr.state"
  # Its try at the PR head ended: a new one at the merge commit records the merge, and the item stays open meanwhile.
  run cmd_reap
  assert_success
  run grep -c -- '--unit fleet-land-fix-crash .* -- agent-land 12 --repo o/game --item fix-crash$' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .merged, .headless_land] | join("|")')" "review|$OID|$OID $host"
  # That one ended without recording it too: held in review on its ask, logged once, never closed done.
  run cmd_reap
  assert_success
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  run grep -c 'queue item fix-crash held, not closed: PR o/game#12 merged and agent-land never recorded its merge' "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  run grep -c 'queue item fix-crash done, PR o/game#12 merged' "$FLEET_DISPATCH_JOURNAL"
  assert_output 0
  run grep -c -- '--unit fleet-land-fix-crash' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  # An item no agent-land holds closes done on its merge, as before.
  agent-queue set fix-crash headless_land= >/dev/null
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .status] | join("|")')" 'done|ok'
  run grep -c 'queue item fix-crash done, PR o/game#12 merged' "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
}

# The validation of #5882: a reap started a unit for every green PR, past the dispatch hold and the load pace, and
# agent-land's overlay_gate runs bats here, so a backlog of 11 green PRs ran 11 at once.
@test "reap: a green PR's headless land waits, with no lander, under the dispatch hold, the load pace with no worker open, and the land units the load does not show yet" {
  local h1=1111111111111111111111111111111111111111 it
  pr_item OPEN
  run cmd_reap
  echo 0 > "$NOTES_FIXTURE/land-unit.rc"
  fix_ended "$h1" PASS
  stub agent-hold '[ "$2" = dispatch ] && { echo "held: dispatch since 2026-12-16T09:00 by human: reboot"; exit 1; }; exit 0'
  run cmd_reap
  refute_output --partial 'fix-crash'
  run grep -c "fix-crash: PR o/game#12 green at ${h1:0:12} waits for its headless agent-land, no lander: .*reboot" "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  stub agent-hold 'exit 0'
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  run cmd_reap
  refute_output --partial 'fix-crash'
  run grep -c "fix-crash: PR o/game#12 green at ${h1:0:12} waits for its headless agent-land, no lander: load .* over the .* pace" "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  # A forge pr_fj cannot read (rc past 2) is never read as GitHub: no unit, the lander's brief says so.
  it=$(agent-queue show fix-crash --json)
  run eval 'pr_fj() { return 3; }; headless_land fix-crash "$it" o/game#12 "$h1"'
  assert_failure
  # Land units this reap started this second, more than the cores, which systemd does not list yet: the load reads idle,
  # but they hold a core each (ar-11873).
  local i; local -A LAND_STARTED=()
  for ((i = 0; i < $(nproc) * 2; i++)); do LAND_STARTED[fleet-land-x$i.service]=$(date +%s); done
  run headless_land fix-crash "$(agent-queue show fix-crash --json)" o/game#12 "$h1"
  assert_success
  run grep -c "fix-crash: PR o/game#12 green at ${h1:0:12} waits for its headless agent-land, no lander: load .* plus .* it does not show yet of the .* started" "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  assert_not_called '--unit fleet-land-fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .headless_land // "", .land_tries // ""] | join("|")')" "review||"
  # NEGATIVE CONTROL: with every gate open the same reap starts it; no flag of an earlier start in this reap holds it.
  unset LAND_STARTED
  run cmd_reap
  assert_output --partial "landing queue item fix-crash headless (PR o/game#12 green at ${h1:0:12}, unit fleet-land-fix-crash)"
}

# The validation of #5882 at cb6368d2: under this machine's load the PR waited with no lander, where a lander could
# start on an open worker; and the reap runs before pass_room's probe_hosts, so remote_open read no worker at all.
@test "reap: a green PR under this machine's load goes to a lander when a worker is open, probed by the reap itself" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  echo 0 > "$NOTES_FIXTURE/land-unit.rc"
  fix_ended "$h1" PASS
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  # One placed worker that takes a session; the reap's HOST_PROBE starts empty, as in a real pass.
  probe_hosts() { touch "$NOTES_FIXTURE/probed"; HOST_PROBE[w1]="0.5 16 1 50"; HOST_ROOM[w1]='9 0 50 1 room' HOST_KIT[w1]=claude; }
  run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${h1:0:12}, try 1 of 2)"
  assert [ -e "$NOTES_FIXTURE/probed" ]
  run grep -c "fix-crash: PR o/game#12 green at ${h1:0:12} goes to a lander on an open worker, not headless here: load" "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  assert_not_called '--unit fleet-land-fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '.headless_land // ""')" ""
}

# 2026-12-15: agent-ask post ran the judge inline, which answered retry seconds after each ask; the answer went to the
# asker's stderr only and no delivery ran, so ar-8863 sat in review, asked every pass, and was never requeued (ar-9893).
@test "reap: a spent PR whose ask the judge answers at post goes back queued with its answer, once (ar-9893)" {
  local h1=1111111111111111111111111111111111111111 real id old
  pr_item OPEN
  run cmd_reap
  real="$SANDBOX/bin/agent-ask.real"; cp -P "$SANDBOX/bin/agent-ask" "$real"
  # the judge as answer_live runs it: a gate gets its recommend at post, an approval waits for the human
  stub agent-ask "if [ \"\$1\" = post ] && [ -e '$NOTES_FIXTURE/ask.judge' ] && [[ \" \$* \" != *' --kind approval '* ]]; then id=\$('$real' \"\$@\" | tail -n 1) || exit; '$real' answer --by judge \"\$id\" retry >/dev/null 2>&1 || exit; echo \"\$id\"; exit 0; fi; exec '$real' \"\$@\""
  touch "$NOTES_FIXTURE/ask.judge"
  for _ in 1 2 3; do fix_ended "$h1" FAIL; run cmd_reap; done
  id=$(agent-queue show fix-crash --json | jq -r .ask)
  assert_output --partial "asked about queue item fix-crash (PR o/game#12 is red at ${h1:0:12} after 2 fix-ci tries, ask $id, requeued with ask $id's answer (retry))"
  refute_output --partial 'left in review'
  assert_equal "$(agent-queue show fix-crash --json | jq -r --arg t "ask:$id=retry+close" '[.state, .fix_human, (.tags | split(" ") | index($t) != null)] | join("|")')" "queued|$h1 fix|true"
  # its retry fails at the same head after the session rewrote its tags: the answer is not delivered again, and the
  # ask goes to the human as an approval the judge leaves alone, its row waiting on it with the item returned (ar-11992)
  old=$id
  agent-queue set fix-crash tags=cleanup >/dev/null
  fix_ended "$h1" FAIL; run cmd_reap
  id=$(agent-queue show fix-crash --json | jq -r .ask)
  refute_output --partial "requeued with ask $old"
  assert_output --partial "ask $id, returned to its board row behind ask $id)"
  assert_equal "$(agent-ask show "$id" | sed -n 's/^\(kind\|status\): //p' | paste -sd'|')|$(agent-queue show fix-crash --json | jq -r .state)" "approval|pending|done"
  # brought back by its row's promote, an answered ask the item was requeued after is delivered already: park_on_ask delivers it no second time
  promote_back
  # (answered long before its delivery: the test runs both within one second)
  sed -i 's/^answered_at: .*/answered_at: 2026-01-01T00:00:00Z/' "$HOME"/.agent/asks/*/"$old".md
  agent-queue set fix-crash "ask=$old" >/dev/null
  run ask_answered_requeue fix-crash "$(agent-queue show fix-crash --json)" queued
  assert_failure
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, (.tags | split(" ") | first)] | join("|")')" "queued|cleanup"
}


# ar-10621: human_merges_pr's case table, each row's answer column written as the ask file its merge_ask names.
@test "human_merges_pr: every row of tests/fixtures/human-merges-pr.tsv" {
  local n=0 bad='' tags owner_ owner color stamp ans head want case it got asks="$HOME/.agent/asks/p"
  mkdir -p "$asks"
  while IFS=$'\t' read -r tags owner_ owner color stamp ans head want case; do
    case "$ans" in
      none) printf -- '---\nid: a1\nquestion: q?\nstatus: pending\n---\n' ;;
      judge) printf -- '---\nid: a1\nquestion: q?\nstatus: answered\nanswered_by: judge\nanswer: approve\n---\n' ;;
      *) printf -- '---\nid: a1\nquestion: q?\nstatus: answered\nanswered_by: human\nanswer: %s\n---\n' "$ans" ;;
    esac > "$asks/a1.md"
    [ "$tags" != - ] || tags=''
    [ "$stamp" != - ] || stamp=''
    [ "$color" != - ] || color=''
    it=$(jq -nc --arg t "$tags" --arg o "$owner_" --arg m "$stamp" '{tags: $t, pr_owner: $o, merge_ask: $m}')
    if human_merges_pr "$it" "$owner" "$color" "$head"; then got=yes; else got=no; fi
    [ "$got" = "$want" ] || bad="$bad'$tags' $owner_/$owner $color '$stamp' $ans at $head -> $got (want $want): $case"$'\n'
    n=$((n + 1))
  done < <(grep -v '^#' "$REPO_ROOT/tests/fixtures/human-merges-pr.tsv" | grep -v '^$')
  [ "$n" -ge 18 ] || fail "the fixture lost its rows: $n"
  [ -z "$bad" ] || fail "$bad"
}


# ar-10621: platform#1896, a legal-pr Terms fix, sat 28h green after the human approved its text in a question ask, since
# human_merges_pr barred a lander whatever the approval. Now dispatch asks once per head, and the human's approve lands it.
@test "reap: a legal-pr item's green PR gets one merge ask per head, and the human's approve at that head gives it a lander (ar-10621)" {
  local h1=1111111111111111111111111111111111111111 h2=2222222222222222222222222222222222222222 h3=3333333333333333333333333333333333333333 id id2 id3 at f
  pr_item OPEN
  run cmd_reap
  agent-queue set fix-crash tags=legal-pr pr_owner=human >/dev/null
  fix_ended "$h1" PASS
  run cmd_reap
  assert_success
  assert_output --partial "merge ask "
  refute_output --partial 'land queue item fix-crash'
  read -r id at <<<"$(agent-queue show fix-crash --json | jq -r .merge_ask)"
  assert_equal "$at" "$h1"
  f=$(ls "$HOME"/.agent/asks/*/"$id".md) || fail "no file for ask $id"
  grep -qx 'kind: approval' "$f" || fail 'the merge ask is no approval, so the judge could answer it'
  grep -q "Merge PR o/game#12 at ${h1:0:12}?" "$f" || fail 'the ask lacks the PR and its head'
  grep -q '^task: .' "$f" && fail 'a task: would park the review item on the ask (item_ask)'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  # pending: no second ask at the same head, and no lander
  run cmd_reap
  refute_output --partial 'merge ask'
  refute_output --partial 'land queue item fix-crash'
  # cancelled at the same head (expire, or by hand), it asked nobody: the next pass asks again, still no lander
  agent-ask drop "$id" "idle" >/dev/null
  run cmd_reap
  assert_output --partial "merge ask "
  refute_output --partial 'land queue item fix-crash'
  read -r id2 at <<<"$(agent-queue show fix-crash --json | jq -r .merge_ask)"
  assert_equal "$at" "$h1"
  [ "$id2" != "$id" ] || fail 'the cancelled ask still stands for its head'
  id=$id2
  # a push while it is pending: the new head is asked about and the old head's ask is cancelled
  fix_ended "$h2" PASS
  run cmd_reap
  assert_output --partial "merge ask "
  read -r id2 at <<<"$(agent-queue show fix-crash --json | jq -r .merge_ask)"
  assert_equal "$at" "$h2"
  [ "$id2" != "$id" ] || fail 'the new head joined the old head'"'"'s ask'
  grep -qx 'status: cancelled' <<<"$(agent-ask show "$id")" || fail "ask $id still pending for a head no lander can merge"
  # the human answers approve at h2: a lander, told the approval
  f=$(ls "$HOME"/.agent/asks/*/"$id2".md)
  sed -i -e '/^status: /d' -e '/^answer: /d' -e '/^answered_by: /d' "$f"
  printf 'status: answered\nanswer: approve\nanswered_by: human\n' >> "$f"
  run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${h2:0:12}, try 1 of 2)"
  run item_brief "$(agent-queue show fix-crash --json)"
  assert_output --partial "they approved its merge at ${h2:0:12} in ask $id2"
  assert_output --partial 'agent-land 12 --repo o/game --item fix-crash'
  # NEGATIVE CONTROL: that approval is for h2 alone; a push to h3 is asked about again, with no lander
  fix_ended "$h3" PASS
  run cmd_reap
  assert_output --partial "merge ask "
  refute_output --partial 'land queue item fix-crash'
  read -r id3 at <<<"$(agent-queue show fix-crash --json | jq -r .merge_ask)"
  assert_equal "$at" "$h3"
  grep -qx 'status: answered' <<<"$(agent-ask show "$id2")" || fail "the answered ask $id2 was touched"
  # the human merges it by hand: the item closes and its pending merge ask goes with it
  printf 'MERGED %s %s PASS\n' "$OID" "$h3" > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" done
  grep -qx 'status: cancelled' <<<"$(agent-ask show "$id3")" || fail "ask $id3 still asks about a merged PR"
}
