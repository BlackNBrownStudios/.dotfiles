#!/usr/bin/env bats
# A part of fleet_dispatch_reap_settle.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 174 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'common'


@test "reap: a run type that exists only as a profile is watched by its liveness, with no code edit (ar-3937)" {
  project game beta "$SANDBOX/repos/game"
  started_item wgone lab:game-agent-7 && started_item wlive lab:game-agent-8
  sed -i 's/^agent: claude/agent: wombat/' "$AGENT_QUEUE_DIR"/running/*-wgone.md "$AGENT_QUEUE_DIR"/running/*-wlive.md
  printf 'game-agent-%s\n' 7 8 > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-7:1\",\"status\":\"busy\",\"session_id\":\"c7\"}"'
  stub agent-ask 'exit 0'
  jq '.run_types.wombat = {kind: "harness", harnesses: ["wombat"], default: false, item_match: "", liveness: "process", process_match: "agent-wombat go", ready_probe: null, judged_by: "none", end_classifier: "none", outside_ends: []}' \
    "$REPO_ROOT/.config/fleet-dispatch/run-types.json" > "$SANDBOX/run-types.json"
  export DISPATCH_RUN_TYPES="$SANDBOX/run-types.json" DISPATCH_PROC="$SANDBOX/proc" DISPATCH_REAP_CONFIRM=0
  mkdir -p "$DISPATCH_PROC/4001"; printf 'AGENT_QUEUE_ITEM=wlive\0' > "$DISPATCH_PROC/4001/environ"
  stub pgrep "[ \"\$*\" = \"-u $(id -u) -f agent-wombat go\" ] || exit 2; echo 4001"
  cmd_reap >/dev/null; cmd_reap >/dev/null
  [ -n "$(ls "$AGENT_QUEUE_DIR"/done/*/*-wgone.md 2>/dev/null)" ] || fail "a wombat item whose run is gone stayed active"
  [ -n "$(qitem running wlive)" ] || fail "reaped a wombat item whose run is live"
  # a profile with liveness none gives reap no witness: the same item is never reaped (negative control)
  started_item wnone lab:game-agent-7
  sed -i 's/^agent: claude/agent: wombat/' "$AGENT_QUEUE_DIR"/running/*-wnone.md
  jq '.run_types.wombat.liveness = "none" | .run_types.wombat.process_match = ""' "$SANDBOX/run-types.json" > "$SANDBOX/rt2.json"
  export DISPATCH_RUN_TYPES="$SANDBOX/rt2.json"
  cmd_reap >/dev/null; cmd_reap >/dev/null
  [ -n "$(qitem running wnone)" ] || fail "reaped an item whose run type has no liveness witness"
}


@test "reap settles a hub-window item once none of its Claude sessions is live, and keeps one whose session is" {
  project game beta "$SANDBOX/repos/game"
  started_item hubgone '' && started_item hublive ''
  sed -i '/^session: *$/d; s/^agent: claude/agent: claude\nsessions: h1 h2/' "$AGENT_QUEUE_DIR"/running/*-hubgone.md
  sed -i '/^session: *$/d; s/^agent: claude/agent: claude\nsessions: h3/' "$AGENT_QUEUE_DIR"/running/*-hublive.md
  stub agent-panel 'echo "{\"target\":\"hub/dotfiles:2\",\"status\":\"idle\",\"session_id\":\"h3\"}"'
  stub agent-ask 'exit 0'
  export DISPATCH_REAP_CONFIRM=0   # the second witness has its own test
  run cmd_reap
  run cmd_reap
  assert_success
  [ -n "$(ls "$AGENT_QUEUE_DIR"/done/*/*-hubgone.md 2>/dev/null)" ] || fail "a hub item with no live session stayed active"
  [ -n "$(qitem running hublive)" ] || fail "reaped a hub item whose session is live"
  grep -q 'reaped h2' "$FLEET_DISPATCH_JOURNAL" || fail "the log does not name the session: $(cat "$FLEET_DISPATCH_JOURNAL")"
  stub agent-panel 'exit 0'
  started_item hubblind ''
  sed -i '/^session: *$/d; s/^agent: claude/agent: claude\nsessions: h9/' "$AGENT_QUEUE_DIR"/running/*-hubblind.md
  run cmd_reap
  run cmd_reap
  [ -n "$(qitem running hubblind)" ] || fail "reaped on an empty panel"
}


# PRs #909 and #910: their items recorded no session, so reap never read them. NEGATIVE CONTROL: with
# item_sessions dropping such an item, the merged one stays in review and nothing is flagged.
@test "reap: an item with no session settles by its PR, and is flagged once when it cannot" {
  pr_item MERGED
  agent-queue move fix-crash review >/dev/null
  sed -i '/^session: /d' "$AGENT_QUEUE_DIR"/review/*-fix-crash.md
  started_item nopr '' '' '' human review
  sed -i '/^session: *$/d' "$AGENT_QUEUE_DIR"/review/*-nopr.md
  run cmd_reap
  assert_success
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)
  assert_equal "$(qfield "$f" status) $(qfield "$f" merged)" "ok $OID"
  assert_output --partial 'closed game: fix crash (queue item fix-crash, PR o/game#12 merged)'
  # No PR: no witness says it ended, so it is never failed, and the flag says what to do.
  [ -n "$(qitem review nopr)" ] || fail "moved an item nothing says has ended"
  assert_output --partial 'flagged queue item nopr (no session recorded: nothing watches this item'
  assert_equal "$(qfield "$(qitem review nopr)" note)" 'no session recorded: nothing watches this item; agent-queue claim it from a session, or close it'
  run cmd_reap
  refute_output --partial 'flagged queue item nopr'
  run grep -c 'queue item nopr: no session recorded' "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  run live_runs
  assert_output ''
  # A claim gives it a witness: from then on it is an ordinary item, flagged no more.
  agent-queue claim nopr --sid live-1 >/dev/null
  stub agent-panel 'echo "{\"target\":\"hub/d:1\",\"status\":\"busy\",\"session_id\":\"live-1\"}"'
  stub agent-ask 'exit 0'
  run cmd_reap
  [ -n "$(qitem running nopr)$(qitem review nopr)" ] || fail "a claimed live item closed"
}


@test "reap: an item with no session and an open or closed PR parks or fails on it, flagged while it is open" {
  pr_item OPEN
  sed -i '/^session: /d' "$AGENT_QUEUE_DIR"/running/*-fix-crash.md
  run cmd_reap
  assert_success
  [ -n "$(qitem review fix-crash)" ] || fail "an open PR did not park it in review"
  assert_output --partial 'flagged queue item fix-crash (no session recorded (PR o/game#12)'
  # Parked on its open PR, later passes neither flag it again nor record another reap.
  run cmd_reap
  refute_output --partial 'flagged queue item fix-crash'
  run grep -c 'action reaped --from game --item fix-crash' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  printf 'CLOSED \n' > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  assert_success
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)" status)" failed
  grep -qF -- '- [ ] fix crash' "$NOTES_FIXTURE/rows.game.agent" || fail "the row was not handed back"
  refute_output --partial 'flagged queue item fix-crash'
}


# ar-4551: agent-land records open_pr: before its checks and pr: only on a merge, so a landing that ends unmerged
# leaves a sessionless item with open_pr: alone. NEGATIVE CONTROL: reading only pr:, it is flagged and stays running.
@test "reap: an item with no session and only open_pr: settles by that PR (ar-4551)" {
  pr_item OPEN
  sed -i '/^session: /d; s/^pr: /open_pr: /' "$AGENT_QUEUE_DIR"/running/*-fix-crash.md
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.pr // "", .open_pr // ""] | join("|")')" "|o/game#12"
  run cmd_reap
  assert_success
  [ -n "$(qitem review fix-crash)" ] || fail "an open_pr: alone did not park it in review"
  assert_equal "$(agent-queue show fix-crash --json | jq -r .pr)" "o/game#12"
  printf 'CLOSED \n' > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)" status)" failed
}


# 2026-12-01: let-do-a-pass-dapper-forest-p2's session ended with #4377 open and green in open_pr:, and it failed
# "no PR", stopping its chain. NEGATIVE CONTROL: with item_with_branch_pr reading only pr: and the branch, it fails.
@test "reap: an item whose session is gone with only open_pr: parks in review on that PR, not failed" {
  pr_item OPEN
  sed -i 's/^pr: /open_pr: /' "$AGENT_QUEUE_DIR"/running/*-fix-crash.md
  run cmd_reap
  assert_success
  refute_output --partial 'failed queue item fix-crash'
  [ -n "$(qitem review fix-crash)" ] || fail "a gone session's open_pr: did not park it in review"
  assert_equal "$(agent-queue show fix-crash --json | jq -r .pr)" "o/game#12"
  grep -qF "its open_pr: PR o/game#12 recorded" "$FLEET_DISPATCH_JOURNAL" || fail "recorded PR not logged"
}


@test "reap: an open_pr: never replaces the pr: an item already records (ar-4551)" {
  pr_item OPEN
  sed -i '/^session: /d' "$AGENT_QUEUE_DIR"/running/*-fix-crash.md
  agent-queue set fix-crash open_pr=o/game#99 >/dev/null
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .pr, .open_pr] | join("|")')" "review|o/game#12|o/game#99"
}


@test "reap: an item whose pr: names two PRs reads each one, parks while either is open and records both merges in step (ar-1431)" {
  pr_item OPEN
  sed -i '/^session: /d' "$AGENT_QUEUE_DIR"/running/*-fix-crash.md
  agent-queue set fix-crash 'pr=o/game#12 o/game-private#7' >/dev/null
  # One merged and one closed unmerged: the work did not land, so it fails.
  started_item split ''
  agent-queue set split 'pr=o/game#12 o/game-private#8' >/dev/null
  printf 'CLOSED -\n' > "$NOTES_FIXTURE/pr.8"
  # Each ref answers on its own repo: a -R holding the whole list (a space or a #) is a repo gh cannot read.
  printf 'MERGED %s\n' "$OID" > "$NOTES_FIXTURE/pr.12"; printf 'OPEN -\n' > "$NOTES_FIXTURE/pr.7"
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; case "$5" in *" "* | *"#"*) exit 1 ;; esac; cat "$NOTES_FIXTURE/pr.$3"'
  run cmd_reap
  assert_success
  [ -n "$(qitem review fix-crash)" ] || fail "an open second PR did not park it in review"
  refute_output --partial 'could not read PR'
  grep -qF -- '-R o/game-private --json' "$NOTES_FIXTURE/calls.log" || fail "the second PR was not read on its own repo"
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-split.md)" status)" failed
  printf 'MERGED %s\n' 0123abcd > "$NOTES_FIXTURE/pr.7"
  run cmd_reap
  assert_success
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)
  assert_equal "$(qfield "$f" status)|$(qfield "$f" merged)" "ok|$OID 0123abcd"
}

@test "reap: a parked item on two PRs is owned on its first open one, and its brief names that PR alone (ar-11430)" {
  # NEGATIVE CONTROL: own_parked_pr took pr: whole, so the brief said "gh pr checkout 7 -R o/game#12 o/game-private".
  local h=1111111111111111111111111111111111111111
  pr_item OPEN
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; cat "$NOTES_FIXTURE/pr.$3"'
  agent-queue set fix-crash 'pr=o/game#12 o/game-private#7' >/dev/null
  agent-queue move fix-crash review >/dev/null
  printf 'MERGED %s\n' "$OID" > "$NOTES_FIXTURE/pr.12"; printf 'OPEN - %s FAIL\n' "$h" > "$NOTES_FIXTURE/pr.7"
  run cmd_reap
  assert_success
  assert_output --partial "fix-ci queue item fix-crash (PR o/game-private#7 red at ${h:0:12}, try 1 of 2)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .pr, .own_pr] | join("|")')" "queued|o/game#12 o/game-private#7|o/game-private#7"
  run item_brief "$(agent-queue show fix-crash --json)"
  assert_output --partial 'gh pr checkout 7 -R o/game-private here'
  # Down to one PR, the ref recorded before never outlives the one it is owned on now.
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash pr=o/game#12 session=lab:game-agent-1 >/dev/null
  agent-queue move fix-crash review >/dev/null
  printf 'OPEN - %s FAIL\n' "$h" > "$NOTES_FIXTURE/pr.12"
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h:0:12}, try 2 of 2)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r .own_pr)" 'o/game#12'
}

@test "reap: a green PR with a later PR of its item unmerged goes to a lander, and the last one lands headless (ar-11430)" {
  # NEGATIVE CONTROL: the first PR started a headless full landing, which agent-land refuses while the second is open.
  local h=1111111111111111111111111111111111111111
  pr_item OPEN
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; cat "$NOTES_FIXTURE/pr.$3"'
  stub systemctl 'echo "systemctl $*" >> "$NOTES_FIXTURE/calls.log"; false'
  echo 0 > "$NOTES_FIXTURE/land-unit.rc"
  agent-queue set fix-crash 'pr=o/game#12 o/game-private#7' >/dev/null
  agent-queue move fix-crash review >/dev/null
  printf 'OPEN - %s PASS\n' "$h" | tee "$NOTES_FIXTURE/pr.12" > "$NOTES_FIXTURE/pr.7"
  run cmd_reap
  assert_success
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${h:0:12}, try 1 of 2)"
  assert_not_called 'systemd-run --user --unit fleet-land-fix-crash'
  # The first merged: nothing is left for agent-land to refuse on.
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  agent-queue move fix-crash review >/dev/null
  printf 'MERGED %s\n' "$OID" > "$NOTES_FIXTURE/pr.12"
  run cmd_reap
  assert_output --partial "landing queue item fix-crash headless (PR o/game-private#7 green at ${h:0:12}, unit fleet-land-fix-crash)"
}
