#!/usr/bin/env bats
# A part of fleet_dispatch_reap_ended.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 150 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'common'
load 'fleet_dispatch_reap_ended'


# ar-5322: ucp-2350's partial parked in review on 2026-11-22 01:26 behind an after: item done at 09:12,
# and nothing moved it again.
@test "reap: a parked partial goes back once its after: item closes after it parked, and parks for good when that run ends without the landing" {
  pr_item MERGED
  agent-queue set fix-crash "merged=$OID" partial=yes >/dev/null
  run cmd_reap
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  started_item gate '' '' '' auto:test queued
  agent-queue set fix-crash after=gate review=2026-01-01T00:00:00Z >/dev/null
  # NEGATIVE CONTROL: its after: item still open, it stays parked.
  run cmd_reap
  refute_output --partial 'requeued queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  # Only an ok close releases an after: hold (hold_for): a cancelled one would return the item to its row.
  agent-queue move gate done --status ok >/dev/null
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"; echo "{\"dispatch_model\":\"opus\"}"'
  agent-queue set fix-crash lane_run=r-parked >/dev/null
  run cmd_reap
  assert_output --partial 'requeued queue item fix-crash (game-agent-1 ended: its final landing, after o/game#12 merged as a partial, now that gate closed)'
  # The parked run ended without the final landing: its requeue stays rated.
  assert_called 'model-lane outcome r-parked redo --cause requeue'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .partial] | join(" ")')" 'queued yes'
  # That run also ends without the landing: it parks, and the closed gate does not send it back again.
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  run cmd_reap
  refute_output --partial 'requeued queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
}


# ar-5334: ar-5237's partial waited on validate-ar-5237-8f7334d4, and reap requeued it (a session with
# nothing to do), then filed a stuck row on its second end.
@test "reap: a partial whose final landing waits on a live validate item parks in review, with no requeue and no stuck row" {
  pr_item MERGED
  agent-queue set fix-crash "merged=$OID" partial=yes >/dev/null
  started_item validate-fix-crash-11111111 '' '' '' auto:validate queued
  agent-queue set fix-crash validate=validate-fix-crash-11111111 >/dev/null
  run cmd_reap
  assert_success
  refute_output --partial 'requeued queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .partial] | join(" ")')" 'review yes'
  run cmd_reap
  refute_output --partial 'agent row for queue item fix-crash'
  assert_not_called 'ptask game --owner agent add chore(land)'
  assert_equal "$(grep -c 'validate-fix-crash-11111111 lands its final landing' "$FLEET_DISPATCH_JOURNAL")" 1
  # NEGATIVE CONTROL: with no live validate item, an ended run goes back for its final landing as before.
  agent-queue drop validate-fix-crash-11111111 --why test >/dev/null
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  run cmd_reap
  assert_output --partial 'requeued queue item fix-crash (game-agent-1 ended: its final landing, after o/game#12 merged as a partial)'
}


# ar-8740: a split item files one validate item per PR, and the validate: field names only the latest filed.
@test "reap: a partial whose validate: field names a done item still waits on the other PR's live validate item" {
  pr_item MERGED
  agent-queue set fix-crash "merged=$OID" partial=yes >/dev/null
  started_item validate-fix-crash-11111111 '' '' '' auto:validate queued
  agent-queue set validate-fix-crash-11111111 tags=validate after=fix-crash >/dev/null
  started_item validate-fix-crash-22222222 '' '' '' auto:validate done
  agent-queue set fix-crash validate=validate-fix-crash-22222222 >/dev/null
  run cmd_reap
  assert_success
  refute_output --partial 'requeued queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '.state')" review
  assert_equal "$(grep -c 'validate-fix-crash-11111111 lands its final landing' "$FLEET_DISPATCH_JOURNAL")" 1
  # NEGATIVE CONTROL: the same live item without the validate tag is no validate item, so the run is requeued.
  agent-queue set validate-fix-crash-11111111 tags= >/dev/null
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  run cmd_reap
  assert_output --partial 'requeued queue item fix-crash'
}

# ar-10202: ar-8975 sat in review from 2026-12-15 on validate-ar-8975-94ecfb67, held by its after: on ar-8975,
# after .dotfiles#5618 merged with no verdict: each waited on the other.
@test "reap: a parked partial whose rest merged after it parked cancels its moot validate item and goes back for its final landing" {
  pr_item MERGED
  agent-queue set fix-crash "merged=$OID" partial=yes 'pr=o/game#12 o/game#13' open_pr=o/game#13 landed_by=s1=o/game#12 >/dev/null
  agent-queue move fix-crash review >/dev/null
  agent-queue set fix-crash review=2026-01-01T00:00:00Z >/dev/null
  started_item validate-fix-crash-11111111 '' '' '' auto:validate queued
  agent-queue set validate-fix-crash-11111111 tags=validate after=fix-crash >/dev/null
  agent-queue set fix-crash validate=validate-fix-crash-11111111 >/dev/null
  # NEGATIVE CONTROL: its rest merged before it parked, so the verdict still gates nothing new: it waits as before.
  echo 'MERGED 2025-12-01T00:00:00Z' > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  refute_output --partial 'requeued queue item fix-crash'
  assert_equal "$(agent-queue show validate-fix-crash-11111111 --json | jq -r .state)" queued
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  echo 'MERGED 2026-06-01T00:00:00Z' > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  assert_output --partial 'requeued queue item fix-crash (game-agent-1 ended: its final landing, after o/game#12 merged as a partial, now that o/game#13 merged)'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .partial] | join(" ")')" 'queued yes'
  assert_equal "$(agent-queue show validate-fix-crash-11111111 --json | jq -r .state)" done
  grep -q 'cancelled validate item validate-fix-crash-11111111: o/game#13 merged without its verdict' "$FLEET_DISPATCH_JOURNAL"
}

# ar-6520: its partial (#3915) waited on ask KchbZD, and reap requeued it into a session with nothing to do;
# that run's end would have parked it in review with a stuck row.
# ar-11992: the next pass's sweep sends it back to its row behind the ask, and the row's promote reopens it, partial kept.
@test "reap: a partial whose final landing waits on a pending ask goes back to its row behind it, and the answer and promote bring it back with the partial kept" {
  pr_item MERGED
  agent-queue set fix-crash "merged=$OID" partial=yes >/dev/null
  id=$(agent-ask post --project game --task fix-crash --options 'a=exempt it|b=keep the cap' 'exempt the gaps?')
  run cmd_reap
  assert_success
  refute_output --partial 'requeued queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .partial, .tags] | join(" ")')" "queued yes ask:$id=a+b"
  # Held, it is settled: no second note, no stuck row; its row carries the wait, so the sweep returns it there.
  run cmd_reap
  refute_output --partial 'agent row for queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .end_reason, .partial, .pr] | join(" ")')" "done returned yes o/game#12"
  assert_not_called 'ptask game --owner agent add chore(land)'
  assert_equal "$(grep -c "queued on ask $id: its final landing waits on it" "$FLEET_DISPATCH_JOURNAL")" 1
  ( SETTINGS_OVERRIDES=/dev/null; agent-ask answer "$id" a && agent-ask deliver --all ) >/dev/null 2>&1
  promote_back "ask:$id=a+b"
  it=$(agent-queue show fix-crash --json)
  assert_equal "$(jq -r '[.state, .partial, .merged, .tags] | join(" ")' <<<"$it")" "queued yes $OID ask:$id=a+b"
  # NEGATIVE CONTROL: with the ask answered, an ended run goes back for its final landing as before.
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  run cmd_reap
  assert_output --partial 'requeued queue item fix-crash (game-agent-1 ended: its final landing, after o/game#12 merged as a partial)'
}


# ar-7078: ar-6900 was requeued for its final landing, waited on ask MiA7JX, and the first run the answer
# started parked in review as its second: the `was:` of its note still held the requeue.
@test "reap: a partial's first run after an ask's answer goes back for its final landing; only the note's head counts" {
  pr_item MERGED
  agent-queue set fix-crash "merged=$OID" partial=yes >/dev/null
  run cmd_reap
  assert_output --partial 'requeued queue item fix-crash (game-agent-1 ended: its final landing'
  id=$(agent-ask post --project game --task fix-crash --options 'a=exempt it|b=keep the cap' 'exempt the gaps?')
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" queued
  # NEGATIVE CONTROL: the requeue is still in the note, behind the ask's; a whole-note match read it as this run's.
  [[ "$(agent-queue show fix-crash --json | jq -r .note)" == *"was: "*"ended: its final landing"* ]] || fail 'the requeue left the note'
  ( SETTINGS_OVERRIDES=/dev/null; agent-ask answer "$id" a && agent-ask deliver --all ) >/dev/null 2>&1
  agent-queue move fix-crash running --if queued >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  run cmd_reap
  assert_output --partial 'requeued queue item fix-crash (game-agent-1 ended: its final landing'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" queued
  assert_not_called 'ptask game --owner agent add chore(land)'
}


# 2026-12-18 (ar-9893): has-our-agent-dr-iridescent-spin-p3 and giggly-beaming-pixel-p12 parked .dotfiles#6148 and #6169 in review on
# hp-victus, then a canary started in the same tmux session name there (a worktree slot's, lab:dotfiles-agent-17). Reap read the
# canary's live pane as theirs, so neither PR got a lander when it fell into conflict, and pr-blocked tripped.
@test "reap reads a review item's tmux session as gone once a later item holds it, and its conflicting PR gets a lander (ar-9893)" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  worker '2.0 16 1 50'
  stub model-lane 'echo "{\"dispatch_model\":\"opus\"}"'
  stub store-sync 'exit 0'
  fix_ended "$h1" "NONE CONFLICTING"
  sed -i 's/^session: .*/&\nhost: razer-laptop/' "$(qitem review fix-crash)"
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  # Its session live on the worker and no later item in it: the item stays parked.
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  started_item canary lab:game-agent-1 '' '' human running
  sed -i "s/^started: .*/started: $(date -u -d '+1 hour' +%FT%TZ)/; s/^session: .*/&\nhost: razer-laptop/" "$(qitem running canary)"
  run cmd_reap
  assert_success
  assert_output --partial 'land queue item fix-crash (PR o/game#12 in conflict with its base'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .pr_owner] | join("|")')" 'queued|land'
  [ -n "$(qitem running canary)" ] || fail 'the later item that holds the session was settled'
}

# Negative control: a running item keeps a session a later item shares, as a session that files a second item of its own does.
@test "reap leaves a running item live in a tmux session a later item also holds (ar-9893)" {
  pr_item OPEN
  worker '2.0 16 1 50'
  stub store-sync 'exit 0'
  sed -i 's/^session: .*/&\nhost: razer-laptop/' "$(qitem running fix-crash)"
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  started_item canary lab:game-agent-1 '' '' human running
  sed -i "s/^started: .*/started: $(date -u -d '+1 hour' +%FT%TZ)/; s/^session: .*/&\nhost: razer-laptop/" "$(qitem running canary)"
  run cmd_reap
  assert_success
  [ -n "$(qitem running fix-crash)" ] || fail 'a running item sharing its session with a later item was settled'
}

# Negative control: a later item that names the review item's Claude session is one that session filed itself, still live in its pane.
@test "reap leaves a review item live in a tmux session its own Claude session filed a later item in (ar-9893)" {
  local h1=1111111111111111111111111111111111111111 sid=0e56dc0f-0db2-412c-8be0-a150bcdf8cf6
  pr_item OPEN
  worker '2.0 16 1 50'
  stub model-lane 'echo "{\"dispatch_model\":\"opus\"}"'
  stub store-sync 'exit 0'
  fix_ended "$h1" "NONE CONFLICTING"
  sed -i "/^sessions: /d; s/^session: .*/&\nhost: razer-laptop\nsessions: $sid/" "$(qitem review fix-crash)"
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  started_item canary lab:game-agent-1 '' '' human running
  sed -i "/^sessions: /d; s/^started: .*/started: $(date -u -d '+1 hour' +%FT%TZ)/; s/^session: .*/&\nhost: razer-laptop\nsessions: $sid/" "$(qitem running canary)"
  run cmd_reap
  assert_success
  refute_output --partial 'land queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .sessions] | join("|")')" "review|$sid"
}
