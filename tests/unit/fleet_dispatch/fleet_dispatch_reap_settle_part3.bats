#!/usr/bin/env bats
# A part of fleet_dispatch_reap_settle.bats (see its header), split so each part fits one shard (ar-8486).

load 'common'


@test "reap: an item with no session and a report is done; a flag keeps the note it had" {
  started_item withreport '' && started_item noted ''
  agent-queue set withreport report=/tmp/r.md >/dev/null
  agent-queue set noted 'note=waiting on the vendor' >/dev/null
  run cmd_reap
  assert_success
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-withreport.md)" status)" ok
  assert_equal "$(qfield "$(qitem running noted)" note)" 'no session recorded: nothing watches this item; agent-queue claim it from a session, or close it; was: waiting on the vendor'
  run cmd_reap
  refute_output --partial 'flagged queue item noted'
}


# ar-7266: a phase another piece of work landed had no way to close, so its session cancelled the item and the cancel
# guard asked the human "drop the duplicate?". NEGATIVE CONTROLS: an open line, an unmerged PR, the item's own PR and no plan.
# The item whose own PR merged closes done ok on that PR (settle_queued_merged, ar-10522), never landed_by_other.
@test "reap: a plan item whose phase lines are ticked with merged PRs closes ok, landed_by_other; an open line, an unmerged PR or no plan leaves it, and its own merged PR goes to agent-land as its own (ar-7266, ar-10522, ar-12298)" {
  pr_item OPEN
  stub systemctl 'echo "systemctl $*" >> "$NOTES_FIXTURE/calls.log"; false'
  echo 0 > "$NOTES_FIXTURE/land-unit.rc"
  rm "$(qitem running fix-crash)"
  plan="$SANDBOX/landed-plan.md"
  printf '# p\n\n## Phases\n\n- [x] P1 one (#12)\n- [ ] P2 two\n- [x] P3 three, by other work (o/game#12)\n- [x] P4 four, ticked with no PR\n- [x] P5 five (#12)\n' > "$plan"
  for s in lp-p13:"1 3" lp-p2:2 lp-p4:4 lp-own:5; do
    agent-queue add --project game --slug "${s%%:*}" "phase ${s#*:}" >/dev/null
    agent-queue set "${s%%:*}" plan="$plan" phases="${s#*:}" >/dev/null
  done
  agent-queue set lp-own open_pr=o/game#12 >/dev/null
  agent-queue add --project game --slug noplan "no plan" >/dev/null
  # Ticked, but #12 is open: nothing closes, and each waiting item is logged once, not on every pass.
  run cmd_reap
  assert_success
  for s in lp-p13 lp-p2 lp-p4 lp-own noplan; do [ -n "$(qitem queued "$s")" ] || fail "$s moved while #12 is open"; done
  run cmd_reap
  assert_equal "$(grep -c 'queue item lp-p13: its phases are ticked as landed by other work, but PR o/game#12 OPEN, not merged' "$FLEET_DISPATCH_JOURNAL")" 1
  grep -q 'queue item lp-p2:\|queue item lp-p4:\|queue item noplan:' "$FLEET_DISPATCH_JOURNAL" && fail "logged an item whose lines are not all ticked with a PR"
  printf 'MERGED %s\n' "$OID" > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  assert_success
  assert_output --partial 'closed queue item lp-p13 (landed by o/game#12)'
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-lp-p13.md)
  assert_equal "$(qfield "$f" status)|$(qfield "$f" end_reason)|$(qfield "$f" outcome)|$(qfield "$f" pr)|$(qfield "$f" merged)" "ok|landed_by_other|unrated|o/game#12|$OID"
  [ ! -e "$FLEET_DISPATCH_DIR/landed-wait/lp-p13" ] || fail "the closed item's wait stamp was kept"
  for s in lp-p2 lp-p4 noplan; do [ -n "$(qitem queued "$s")" ] || fail "$s closed"; done
  # Its own merged PR goes to a headless agent-land, whose finish records the merge and closes it (ar-12298).
  grep -q '^systemd-run --user --unit fleet-land-lp-own .*agent-land 12 --repo o/game --item lp-own$' "$NOTES_FIXTURE/calls.log" || fail "no headless agent-land for lp-own"
  f=$(qitem queued lp-own) && [ -n "$f" ] || fail "lp-own left the queue before agent-land recorded it"
  assert_equal "$(qfield "$f" end_reason)|$(qfield "$f" headless_land | cut -d' ' -f1)" "|$OID"
  run cmd_reap
  assert_equal "$(grep -c 'queue item lp-own: .*it records a PR of its own, o/game#12' "$FLEET_DISPATCH_JOURNAL")" 1
}


# ar-4554: a hand tick that lists more than one ref, `(#N, unity-core #M)`, read as no PR, so a done phase sat queued
# 8.5h and set the queued age p90. NEGATIVE CONTROLS: words first `(see #12)`, a ref with a caveat `(#12 reverted)`,
# a second bare ref not merged `(#12, #34)` and a caveat on a second ref `(#12, #13 reverted)` each close nothing.
@test "reap: a phase ticked with a list closes on its bare refs; words first, a caveat or an unmerged second ref does not (ar-4554)" {
  pr_item MERGED
  rm "$(qitem running fix-crash)"
  plan="$SANDBOX/list-plan.md"
  printf '# p\n\n## Phases\n\n- [x] P1 one (#12, unity-core #77; a note)\n- [x] P2 two (see #12)\n- [x] P3 three (#12 reverted)\n- [x] P4 four (#12, #34)\n- [x] P5 five (#12, #13 reverted)\n' > "$plan"
  for s in ll-p1:1 ll-p2:2 ll-p3:3 ll-p4:4 ll-p5:5; do
    agent-queue add --project game --slug "${s%%:*}" "phase ${s#*:}" >/dev/null
    agent-queue set "${s%%:*}" plan="$plan" phases="${s#*:}" >/dev/null
  done
  printf 'MERGED %s\n' "$OID" > "$NOTES_FIXTURE/pr.state"
  # #12 is merged and #34 is open: only P4 reads #34, and it must wait on it.
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; case " $* " in *" view 34 "*) echo "OPEN -";; *) cat "$NOTES_FIXTURE/pr.state";; esac'
  run cmd_reap
  assert_success
  assert_output --partial 'closed queue item ll-p1 (landed by '
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-ll-p1.md)
  assert_equal "$(qfield "$f" status)|$(qfield "$f" end_reason)" "ok|landed_by_other"
  [[ "$(qfield "$f" pr)" == *'#12' ]] || fail "pr is not #12: $(qfield "$f" pr)"
  grep -q 'view 77 ' "$NOTES_FIXTURE/calls.log" && fail "a ref after a name was read as a PR"
  for s in ll-p2 ll-p3 ll-p4 ll-p5; do [ -n "$(qitem queued "$s")" ] || fail "$s closed"; done
  grep -q 'queue item ll-p4: .*PR o/game#34 OPEN, not merged' "$FLEET_DISPATCH_JOURNAL" || fail "ll-p4 did not wait on #34"
}


@test "reap leaves an item with no session alone inside its start grace" {
  started_item fresh '' '' '' human
  sed -i "/^session: *\$/d; s/^started: .*/started: $(date -u +%FT%TZ)/" "$AGENT_QUEUE_DIR"/running/*-fresh.md
  run cmd_reap
  assert_success
  refute_output --partial 'flagged'
  [ -n "$(qitem running fresh)" ] || fail "moved a fresh item"
}


# 2026-11-07 ar-900: one agent-panel read under load 33 left a live session out, and reap failed an
# urgent item whose re-read a minute later listed it. A miss is one witness; the gone verdict needs a
# second reap, DISPATCH_REAP_CONFIRM seconds or more later, that misses it too.
@test "reap fails a live-looking item only on two misses: one miss keeps it, a sighting between resets it, a quick re-run is no witness" {
  project game beta "$SANDBOX/repos/game"
  started_item flaky lab:game-agent-1 '' '' board:game:gm-7
  sed -i 's/^agent: claude/agent: claude\nsessions: s1\nrow: game:gm-7/' "$AGENT_QUEUE_DIR"/running/*-flaky.md
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-ask 'exit 0'
  miss() { stub agent-panel 'echo "{\"target\":\"lab/other-agent-9:1\",\"status\":\"busy\",\"session_id\":\"s9\"}"'; }
  seen() { stub agent-panel 'echo "{\"target\":\"lab/game-agent-1:1\",\"status\":\"busy\",\"session_id\":\"s1\"}"'; }
  mark="$FLEET_DISPATCH_DIR/reap-miss/flaky"
  # The 09:35 read: a non-empty panel that leaves the session out. One miss is not the verdict.
  miss; run cmd_reap; assert_success
  [ -n "$(qitem running flaky)" ] || fail "one agent-panel miss failed the item"
  [ -s "$mark" ] || fail "the miss was not recorded"
  # A re-run seconds later shares the same load, so it is no second witness.
  run cmd_reap
  [ -n "$(qitem running flaky)" ] || fail "a re-run inside DISPATCH_REAP_CONFIRM counted as a second witness"
  # The next read lists it: the miss is forgotten, and a later single miss starts over.
  seen; run cmd_reap
  [ -n "$(qitem running flaky)" ] && [ ! -e "$mark" ] || fail "a sighting did not clear the miss"
  miss; run cmd_reap
  [ -n "$(qitem running flaky)" ] || fail "a miss after a sighting failed the item"
  # A second miss a reap later (the mark aged past DISPATCH_REAP_CONFIRM) settles it, and its close
  # drops the mark at once, so an item agent-queue reopen puts back starts with no miss on record.
  echo $(( $(date +%s) - DISPATCH_REAP_CONFIRM - 1 )) > "$mark"
  run cmd_reap; assert_success
  [ -n "$(ls "$AGENT_QUEUE_DIR"/done/*/*-flaky.md 2>/dev/null)" ] || fail "two misses a reap apart did not settle the item"
  [ ! -e "$mark" ] || fail "the closed item's mark survived its close"
  # A mark whose slug is no longer active (an item closed some other way) is pruned on a pass that read
  # active items; a pass that read none (the queue may not have been readable) keeps them.
  echo 1 > "$mark"
  run cmd_reap
  [ -e "$mark" ] || fail "a pass that read no active item pruned the marks"
  started_item other lab:game-agent-1
  run cmd_reap
  [ ! -e "$mark" ] || fail "a stale mark survived a reap that read active items"
}


# steam-beta-cut-1106 was failed "session ended" while its Claude worked: agent-panel left it out.
@test "reap keeps an item whose recorded Claude process is running though agent-panel leaves it out, and settles it once the process is gone" {
  project game beta "$SANDBOX/repos/game"
  started_item busy lab:game-agent-1
  sed -i 's/^agent: claude/agent: claude\nsessions: s1 s2/' "$AGENT_QUEUE_DIR"/running/*-busy.md
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-ask 'exit 0'
  stub agent-panel 'echo "{\"target\":\"lab/other-agent-9:1\",\"status\":\"busy\",\"session_id\":\"s9\"}"'
  export DISPATCH_REAP_CONFIRM=0
  tail -f /dev/null >/dev/null 2>&1 3>&- & pid=$!   # sleep is a stub here
  mkdir -p "$HOME/.claude-bnb/sessions"
  jq -nc --argjson p "$pid" '{pid: $p, sessionId: "s2"}' > "$HOME/.claude-bnb/sessions/$pid.json"
  cmd_reap >/dev/null; cmd_reap >/dev/null; cmd_reap >/dev/null
  [ -n "$(qitem running busy)" ] || { kill "$pid"; fail "reaped an item whose Claude process is running"; }
  # procStart is the pid's /proc start time: a match keeps the item, a different one is a reused pid.
  st=$(sed 's/.*) //' "/proc/$pid/stat" | cut -d' ' -f20)
  jq -nc --argjson p "$pid" --arg s "$st" '{pid: $p, sessionId: "s2", procStart: $s}' > "$HOME/.claude-bnb/sessions/$pid.json"
  echo '{"pid": 1' > "$HOME/.claude-bnb/sessions/0.json"   # a half-written file hides no other
  cmd_reap >/dev/null; cmd_reap >/dev/null
  [ -n "$(qitem running busy)" ] || { kill "$pid"; fail "a matching procStart did not keep the item"; }
  jq -nc --argjson p "$pid" '{pid: $p, sessionId: "s2", procStart: "1"}' > "$HOME/.claude-bnb/sessions/$pid.json"
  cmd_reap >/dev/null; cmd_reap >/dev/null
  [ -n "$(ls "$AGENT_QUEUE_DIR"/done/*/*-busy.md 2>/dev/null)" ] || { kill "$pid"; fail "a reused pid kept the item"; }
  rm -f "$FLEET_DISPATCH_DIR"/reap-miss/*
  agent-queue reopen busy --why test >/dev/null
  # A pid file for another session id, or a dead pid, is not this item's Claude.
  jq -nc --argjson p "$pid" '{pid: $p, sessionId: "other"}' > "$HOME/.claude-bnb/sessions/$pid.json"
  cmd_reap >/dev/null; cmd_reap >/dev/null
  [ -n "$(ls "$AGENT_QUEUE_DIR"/done/*/*-busy.md 2>/dev/null)" ] || { kill "$pid"; fail "another session's process kept the item"; }
  kill "$pid"; wait "$pid" 2>/dev/null || true
  rm -f "$FLEET_DISPATCH_DIR"/reap-miss/*
  agent-queue reopen busy --why test >/dev/null
  jq -nc --argjson p "$pid" '{pid: $p, sessionId: "s2"}' > "$HOME/.claude-bnb/sessions/$pid.json"
  cmd_reap >/dev/null; cmd_reap >/dev/null
  [ -n "$(ls "$AGENT_QUEUE_DIR"/done/*/*-busy.md 2>/dev/null)" ] || fail "a dead pid kept the item"
}

# ar-10196: 49 of 194 queued items were later plan phases held after the phase before, work nothing could start.
# The first phase runs on a live session, as it does in the fleet. An item with no plan goes too (ar-10197), one after
# an item with no row gated on that item's slug, and a shaping one (ar-12084). NEGATIVE CONTROL: a phase a queued
# item outside the chain waits after stays queued.
@test "reap: a queued item held after a live item goes back to its row gated #after/ that item's row or slug, the ones after it too; only an outside follower keeps it (ar-10196, ar-12145, ar-12084)" {
  project game beta "$SANDBOX/repos/game"
  plan="$SANDBOX/chain-plan.md"
  # One phase per item: a phase another live item holds is refused (addcheck.rs, the plan phase check).
  printf '# p\n\n## Phases\n\n' > "$plan"; for n in 1 2 3 4 5 6 7; do printf -- '- [ ] P%s phase %s\n' "$n" "$n" >> "$plan"; done
  # q <slug> <row id or -> <after or -> [plan phase]
  q() {
    agent-queue add --project game --slug "$1" "work $1" >/dev/null
    [ "$2" = - ] || agent-queue set "$1" "row=game:$2" >/dev/null
    [ "$3" = - ] || agent-queue set "$1" "after=$3" >/dev/null
    [ -z "${4:-}" ] || agent-queue set "$1" "plan=$plan" "phases=$4" >/dev/null
  }
  echo game-agent-1 > "$NOTES_FIXTURE/tmux.sessions.lab"
  started_item gp-p1 lab:game-agent-1
  agent-queue set gp-p1 row=game:gm-1 >/dev/null
  q gp-p2 gm-2 gp-p1 2
  q gp-p3 gm-3 gp-p2 3
  q nr-p1 - -
  q nr-p2 gm-5 nr-p1 4
  q pr-p1 gm-6 -
  agent-queue set pr-p1 open_pr=o/game#12 >/dev/null
  q pr-p2 gm-7 pr-p1 5
  q np gm-8 gp-p1
  q of-p1 gm-9 -
  q of-p2 gm-10 of-p1 6
  q of-x - of-p2
  # a machine filer's item with no row, which no return files one for (a hand add gets one, ar-12084)
  agent-queue set of-x from=auto:plans >/dev/null
  q sh-p1 gm-11 -
  q sh-p2 gm-12 sh-p1 7
  agent-queue set sh-p2 tags=shaping >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_success
  grep -q 'reap: held item gp-p2 returned to its board row (waits after gp-p1)' "$FLEET_DISPATCH_JOURNAL" || fail "no journal line for the return"
  assert_called 'tag --add after/gm-1 gm-2'
  assert_called 'tag --add after/gm-2 gm-3'
  assert_called 'tag --add after/gm-1 gm-8'
  assert_called 'tag --add after/nr-p1 gm-5'
  assert_called 'tag --add after/gm-11 gm-12'
  [ -n "$(qitem running gp-p1)" ] || fail "the running phase moved"
  for s in gp-p2 gp-p3 np pr-p2 nr-p2 sh-p2; do assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-"$s".md)" end_reason)" returned; done
  for s in nr-p1 pr-p1 of-p1 of-p2 of-x sh-p1; do [ -n "$(qitem queued "$s")" ] || fail "$s left the queue"; done
  # Nothing left to return: the next pass gates no row.
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_success
  assert_equal "$(grep -c 'returned to its board row' "$FLEET_DISPATCH_JOURNAL")" 5
  ! grep -q 'tag --add after/' "$NOTES_FIXTURE/calls.log" || fail "a second pass gated a row again"
}
