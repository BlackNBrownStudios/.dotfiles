#!/usr/bin/env bats
# fleet-dispatch, `fill` and `start` by a brief, a row or a resume, and the model, account and launch line a start gets.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in common.bash beside it.
# shard-seconds: 110 (estimated at 2 s a test; tests/shard.sh reads it until main's table lists this file)

load 'common'

@test "fill promotes picks into the queue with no gate and starts nothing; --dry-run lists them" {
  game_ready
  stub fleet-presence 'echo "here 0 tmux"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill --dry-run
  assert_success
  assert_line --index 0 'ready     game (beta) human, fleet, fix crash on load, high: fix crash on load [fleet, #high, beta]'
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" 2>/dev/null)" ] || fail "fill --dry-run queued an item"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill
  assert_success
  assert_output --partial 'queued game: gm-1'
  [ -n "$(qitem queued gm-1)" ] || fail "not queued"
  assert_not_called 'wt new'
}

@test "fill by hand with no DISPATCH_PER_PASS promotes up to DISPATCH_LOW_WATER picks, not every pick" {
  game_ready
  local a; for a in save menu audio; do
    row game human "fix crash on $a" "- [ ] fix crash on $a $T"
    verdict game human "fix crash on $a" dispatch S 1 "$a"
  done
  unset DISPATCH_PER_PASS
  DISPATCH_LOW_WATER=2 run "$REPO_ROOT/.local/bin/fleet-dispatch" fill
  assert_success
  assert_equal "$(ls "$AGENT_QUEUE_DIR/queued" | wc -l)" 2
}

@test "a queued board item holds its area against another pick" {
  game_ready
  row game human 'fix crash on save' "- [ ] fix crash on save $T"
  verdict game human 'fix crash on save' dispatch S 1 'fix crash on load'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill
  assert_success
  assert_equal "$(ls "$AGENT_QUEUE_DIR/queued" | wc -l)" 1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill --dry-run
  refute_output --partial 'ready'
}

# promote moves a human row it queues to the agent board, id kept (ar-7495), so a hand-back or drop lands there.
@test "a board item that ends failed or cancelled hands its row back once, recorded failed" {
  game_ready
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill
  grep -qF -- '- [/] fix crash on load' "$NOTES_FIXTURE/rows.game.agent" || fail "row not started"
  agent-queue cancel gm-1
  run cmd_reap
  assert_success
  assert_output --partial 'un-started game: gm-1 (queue item gm-1 ended cancelled)'
  grep -qF -- '- [ ] fix crash on load' "$NOTES_FIXTURE/rows.game.agent" || fail "row not un-started"
  assert_equal "$(tail -1 "$FLEET_DISPATCH_DIR/verdicts.jsonl" | jq -r .verdict)" failed
  run cmd_reap
  refute_output --partial 'un-started'
}

# ar-7645: the human cancelled the Fable phase ("CANCLE IT NOW"); reap un-started its row and the judge
# dispatched it again within the hour.
@test "a board item cancelled on the human's words drops its row with them, recorded nothing, and is never judged again" {
  game_ready
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill
  grep -qF -- '- [/] fix crash on load' "$NOTES_FIXTURE/rows.game.agent" || fail "row not started"
  # The record agent-queue's cancel_why writes for cancel --quote (an answered ask reads "(ask <id>)").
  agent-queue cancel gm-1 --why "no fable (the human: 'CANCLE IT NOW')"
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_success
  assert_output --partial "dropped game: gm-1 (queue item gm-1 cancelled: no fable (the human: 'CANCLE IT NOW'))"
  grep -qF -- "- [x] fix crash on load" "$NOTES_FIXTURE/rows.game.agent" || fail "row not dropped: $(cat "$NOTES_FIXTURE/rows.game.agent")"
  grep -qF -- "dropped: no fable (the human: 'CANCLE IT NOW')" "$NOTES_FIXTURE/rows.game.agent" || fail "drop lost the why"
  ! grep -q ' unstart ' "$NOTES_FIXTURE/calls.log" || fail "row un-started"
  assert_equal "$(jq -r .verdict "$FLEET_DISPATCH_DIR/verdicts.jsonl" | sort -u | paste -sd' ')" 'dispatch'
  run cmd_reap
  refute_output --partial 'dropped'
}

# ar-7884: ar-3360 and ar-3430 were cancelled by their sessions as a duplicate and as done, and reap
# un-started their rows, back to Next up. ar-8161: so were moot, stale and owned-by cancels, and agent-land's
# cancel of a validate item whose PR head moved; each row was promoted and run again.
# The negative control, a plain cancel at a terminal handing the row back, is "a board item that ends failed or cancelled" above.
@test "a board item a session cancelled as moot drops its row and is not started again; a plain cancel from a session is refused" {
  game_ready
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill
  grep -qF -- '- [/] fix crash on load' "$NOTES_FIXTURE/rows.game.agent" || fail "row not started"
  # A session's plain cancel would read as a run's end and hand the row back, so agent-queue refuses it.
  CLAUDE_CODE_SESSION_ID=sess-9 run agent-queue cancel gm-1 --why "moot: the crash went with the loader rewrite"
  assert_failure; assert_output --partial "a plain cancel hands that row back to run again"
  CLAUDE_CODE_SESSION_ID=sess-9 run agent-queue move gm-1 done --status cancelled --why "moot"
  assert_failure; assert_output --partial "return gm-1"
  [ "$(agent-queue show gm-1 --json | jq -r .state)" = queued ]
  CLAUDE_CODE_SESSION_ID=sess-9 agent-queue cancel gm-1 --as moot --why "moot: the crash went with the loader rewrite"
  : > "$NOTES_FIXTURE/calls.log"; : > "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  run cmd_reap
  assert_success
  assert_output --partial 'dropped game: gm-1 (queue item gm-1 cancelled: moot: the crash went with the loader rewrite)'
  grep -qF -- 'dropped: moot: the crash went with the loader rewrite' "$NOTES_FIXTURE/rows.game.agent" || fail "row not dropped: $(cat "$NOTES_FIXTURE/rows.game.agent")"
  ! grep -q ' unstart ' "$NOTES_FIXTURE/calls.log" || fail "row un-started"
  ! grep -qs '"verdict":"failed"' "$FLEET_DISPATCH_DIR/verdicts.jsonl" || fail "a moot cancel was recorded failed"
  # Not promotable: the row stays closed and the next fill queues nothing for it.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill
  ! grep -qE -- '- \[[ /]\] fix crash on load' "$NOTES_FIXTURE/rows.game.agent" || fail "the dropped row is open again: $(cat "$NOTES_FIXTURE/rows.game.agent")"
  refute_output --partial 'fix crash on load'
  [ -z "$(compgen -G "$AGENT_QUEUE_DIR/queued/*.md")" ] || fail "the dropped row was promoted again: $(ls "$AGENT_QUEUE_DIR"/queued)"
  run cmd_reap
  refute_output --partial 'dropped'
}

@test "an answered ask drops the row too, but a return that names an ask, or an ask mentioned mid-why, hands it back" {
  game_ready
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill
  # A return carrying an ask (end_reason returned) whose row stayed started only handed the row back.
  agent-queue cancel gm-1 --why "parked (ask a1)"
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-gm-1.md)
  sed -i '/^status: /a end_reason: returned' "$f"
  run cmd_reap
  assert_output --partial 'un-started game: gm-1 (queue item gm-1 ended cancelled, returned)'
  grep -qF -- '- [ ] fix crash on load' "$NOTES_FIXTURE/rows.game.agent" || fail "returned row not un-started"
  # An ask named mid-why is no record of the human's answer: cancel_why ends with it.
  sed -i -e '/^end_reason: returned/d' -e 's/^cancel_why: .*/cancel_why: superseded, see (ask a1) later/' "$f"
  sed -i 's/- \[ \] fix crash on load/- [\/] fix crash on load/' "$NOTES_FIXTURE/rows.game.agent"
  run cmd_reap
  refute_output --partial 'dropped'
  # The record of a cancel on an answered ask drops it.
  sed -i -e 's/^cancel_why: .*/cancel_why: dead chain (ask a1)/' "$f"
  sed -i 's/- \[ \] fix crash on load/- [\/] fix crash on load/' "$NOTES_FIXTURE/rows.game.agent"
  run cmd_reap
  assert_output --partial 'dropped game: gm-1 (queue item gm-1 cancelled: dead chain (ask a1))'
  grep -qF -- 'dropped: dead chain (ask a1)' "$NOTES_FIXTURE/rows.game.agent" || fail "row not dropped: $(cat "$NOTES_FIXTURE/rows.game.agent")"
}

@test "a board item that ends on a usage limit hands its row back with no verdict, so the row is not held" {
  game_ready
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill
  grep -qF -- '- [/] fix crash on load' "$NOTES_FIXTURE/rows.game.agent" || fail "row not started"
  agent-queue move gm-1 done --status failed --end limit
  run cmd_reap
  assert_success
  assert_output --partial 'un-started game: gm-1 (queue item gm-1 ended failed, limit)'
  grep -qF -- '- [ ] fix crash on load' "$NOTES_FIXTURE/rows.game.agent" || fail "row not un-started"
  assert_equal "$(jq -r .verdict "$FLEET_DISPATCH_DIR/verdicts.jsonl" | sort -u | paste -sd' ')" 'dispatch'
  assert_equal "$(judged_keys | awk -F'\t' '$4 == "*"')" ''
  # the started row now carries its id, so it goes back to the judge as a candidate
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill --dry-run
  assert_output --partial 'unjudged  game (beta) agent: gm-1'
}

@test "a usage-limit end leaves a hold earlier real failures set" {
  game_ready
  local i
  for i in 1 2; do
    jq -cn '{project: "game", lane: "human", key: "gm-1", verdict: "failed", reason: "queue item ended failed", at: "2026-11-10T00:00:00Z"}' \
      >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  done
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill
  agent-queue move gm-1 done --status failed --end limit
  run cmd_reap
  assert_output --partial 'un-started game: gm-1'
  assert_equal "$(judged_keys | awk -F'\t' '$4 == "*" { print $3 }')" 'gm-1'
}

@test "a failed row goes back to the judge; DISPATCH_FIX_TRIES failures hold it, and a cleared sends it back again" {
  game_ready
  f() { jq -cn --arg v "$1" '{project: "game", lane: "human", key: "fix crash on load", verdict: $v, reason: "t", at: "2026-11-10T00:00:00Z"}' >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"; }
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill --dry-run
  assert_output --partial 'ready'   # control: its dispatch verdict picks it
  f failed
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill --dry-run
  refute_output --partial 'ready'   # the failure expired that verdict
  assert_output --partial 'unjudged  game (beta) human: fix crash on load'
  f failed
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill --dry-run
  refute_output --partial 'ready'
  refute_output --partial 'unjudged  game (beta) human: fix crash on load'   # held at the limit
  f cleared
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill --dry-run
  assert_output --partial 'unjudged  game (beta) human: fix crash on load'
}

@test "ask_failed_rows: a row at DISPATCH_FIX_TRIES failures joins the decision sheet with their reasons, is gated on its line, and its hold ends (plan naur P4)" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] fix(game): crash on load $T <!-- id:gm-1 -->"
  row game agent gm-2 "- [ ] fix(game): one failure $T <!-- id:gm-2 -->"
  row game agent gm-3 "- [/] fix(game): started again $T <!-- id:gm-3 -->"
  f() { jq -cn --arg k "$1" --arg r "$2" '{project: "game", lane: "agent", key: $k, verdict: "failed", reason: $r, at: "2026-11-10T00:00:00Z"}' >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"; }
  mkdir -p "$FLEET_DISPATCH_DIR"
  f gm-1 'queue item gm-1 ended failed, timeout'; f gm-1 'started 72h with no queue item'
  f gm-2 'queue item gm-2 ended failed'
  f gm-3 'x'; f gm-3 'y'
  sheet_asks
  run ask_failed_rows
  assert_success
  assert_output 'asked about game: gm-1 (failed 2 times, decision sheet sheet1)'
  # one line on one sheet, an approval only the human answers, recommended to start, with both reasons; no drop option
  local post; post=$(grep '^agent-ask post' "$NOTES_FIXTURE/calls.log")
  [[ $post == *'--kind approval --project game'* ]] || fail "not an approval for game: $post"
  [[ $post != *'drop='* ]] || fail "offers a drop: $post"
  [ "$(grep -c '^agent-ask post' "$NOTES_FIXTURE/calls.log")" = 1 ] || fail "asked about a row under the limit or started"
  grep -q '^context: .* - gm-1 (start): its last 2 runs failed: queue item gm-1 ended failed, timeout; started 72h with no queue item; ' "$HOME/.agent/asks/game/sheet1.md" ||
    fail "line: $(cat "$HOME/.agent/asks/game/sheet1.md")"
  grep -q '#ask/sheet1/line <!-- id:gm-1 -->' "$NOTES_FIXTURE/rows.game.agent" || fail "row not gated on its line"
  assert_equal "$(tail -1 "$FLEET_DISPATCH_DIR/verdicts.jsonl" | jq -r '"\(.key) \(.verdict) \(.ask)"')" 'gm-1 cleared sheet1'
  # the gate holds it now, not the failures, and a second pass asks nothing
  assert_equal "$(judged_keys | awk -F'\t' '$4 == "*" { print $3 }')" 'gm-3'
  : > "$NOTES_FIXTURE/calls.log"
  run ask_failed_rows
  assert_output ''
  run grep -cE '^agent-ask (post|line)' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "ask_failed_rows: a sheet that does not post, or a row the board will not gate, keeps the hold, and a sheet left with no row is cancelled" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] fix(game): crash on load $T <!-- id:gm-1 -->"
  mkdir -p "$FLEET_DISPATCH_DIR"
  local i
  for i in 1 2; do jq -cn '{project: "game", lane: "agent", key: "gm-1", verdict: "failed", reason: "r", at: "2026-11-10T00:00:00Z"}' >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"; done
  stub agent-ask 'printf "%s\n" "agent-ask $*" >> "$NOTES_FIXTURE/calls.log"; exit 1'
  run ask_failed_rows
  assert_success
  assert_equal "$(judged_keys | awk -F'\t' '$4 == "*" { print $3 }')" 'gm-1'
  grep -q 'ask_failed_rows: game agent row gm-1 did not join its board.s decision sheet' "$FLEET_DISPATCH_JOURNAL" || fail "no log line"
  # a board that will not take the tag: the new sheet is cancelled, and the hold stays for the next reap to retry
  sheet_asks
  mv "$SANDBOX/bin/notes" "$SANDBOX/bin/notes-real"
  stub notes '[[ " $* " == *" tag "* ]] && exit 1; exec notes-real "$@"'
  run ask_failed_rows
  assert_success
  grep -q '^agent-ask cancel sheet1' "$NOTES_FIXTURE/calls.log" || fail "sheet not cancelled"
  assert_equal "$(judged_keys | awk -F'\t' '$4 == "*" { print $3 }')" 'gm-1'
  run jq -r 'select(.verdict == "cleared") | .key' "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  assert_output ''
  # an open sheet on the board: the gate goes on before the line, so a refused tag leaves no line on it
  row game agent gm-7 "- [ ] fix(game): on the sheet $T #ask/sheet9/line <!-- id:gm-7 -->"
  printf 'id: sheet9\nstatus: pending\nquestion: Decision sheet: x\ncontext: c - gm-7 (leave): y\n' > "$HOME/.agent/asks/game/sheet9.md"
  : > "$NOTES_FIXTURE/calls.log"
  run ask_failed_rows
  assert_success
  run grep -E '^agent-ask (line|post)' "$NOTES_FIXTURE/calls.log"
  assert_failure
  run grep -c 'gm-1' "$HOME/.agent/asks/game/sheet9.md"
  assert_output 0
}

@test "ask_failed_rows: a row whose done item's PR merged is closed on merge proof, not asked about; a failed run's open PR does not hold it (ar-4678)" {
  # NEGATIVE CONTROL: before ar-4678 the merged row got a retry ask (2026-11-21: ar-4041, ar-225).
  landed_item MERGED
  printf 'fix crash\t- [ ] fix crash\n' > "$NOTES_FIXTURE/rows.game.agent"
  row game agent gm-3 "- [ ] fix(game): failed run left a pr open $T <!-- id:gm-3 -->"
  agent-queue add --project game --slug gm-3 "failed run" >/dev/null
  agent-queue set gm-3 row=game:gm-3 lane=agent pr=o/game#13 >/dev/null
  run agent-queue move gm-3 done --status failed
  assert_success
  mkdir -p "$FLEET_DISPATCH_DIR"
  local k
  for k in 'fix crash' 'fix crash' gm-3 gm-3; do jq -cn --arg k "$k" '{project: "game", lane: "agent", key: $k, verdict: "failed", reason: "r", at: "2026-11-10T00:00:00Z"}' >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"; done
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; case " $* " in *" 13 "*) echo "OPEN - h1 PASS MERGEABLE" ;; *) cat "$NOTES_FIXTURE/pr.state" ;; esac'
  stub agent-ask 'printf "%s\n" "agent-ask $*" >> "$NOTES_FIXTURE/calls.log"; [ "$1" = post ] && echo ask1; exit 0'
  run ask_failed_rows
  assert_success
  assert_output --partial 'closed game: fix crash (queue item fix-crash, PR o/game#12 merged)'
  run grep '^agent-ask post' "$NOTES_FIXTURE/calls.log"
  assert_equal "${#lines[@]}" 1
  assert_output --partial 'failed run left a pr open'
}

@test "fill --dry-run keys a row by its id and shows the priority it would queue at" {
  project game beta "$SANDBOX/repos/game"
  row game human gm-5 "- [ ] fix crash on load #low $T <!-- id:gm-5 -->"
  verdict game human gm-5 dispatch S 1 load
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill --dry-run
  assert_success
  assert_line --index 0 'ready     game (beta) human, fleet, load, low: gm-5 [fleet, #low, beta]'
}

@test "a hand start still goes ahead when no account has room" {
  project game beta "$SANDBOX/repos/game"
  row game agent 'tidy the loader' '- [ ] tidy the loader'
  printf 'brief\n' > "$SANDBOX/brief.md"
  stub claude-acct '[ "$1" = room ] && exit 1; echo /home/u/.claude-personal'
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --agent \
    --row 'tidy the loader' --brief "$SANDBOX/brief.md"
  assert_success
  assert_called 'CLAUDE_CONFIG_DIR=/home/u/.claude-personal claude --model'
}

@test "a start waits for another start of a queue item to claim its own, and leaves it queued past the wait" {
  two_items
  export DISPATCH_START_WAIT=0
  mkdir -p "$FLEET_DISPATCH_DIR/.start"; exec 7>"$FLEET_DISPATCH_DIR/.start/fix-app.lock"; flock 7
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-app
  exec 7>&-
  assert_failure
  assert_output --partial 'another start of fix-app held its lock for 0s; fix-app stays queued'
  [ -n "$(qitem queued fix-app)" ] || fail "fix-app stays queued"
  assert_not_called 'wt new'
}

# 2026-12-05: one lock for every start (#812) held each start's wt new, so the fleet started one session a minute.
@test "a start of one queue item does not wait on a start of another" {
  two_items
  export DISPATCH_START_WAIT=0
  # Negative control: a start of fix-app is refused while fix-app's own lock is held.
  mkdir -p "$FLEET_DISPATCH_DIR/.start"; exec 7>"$FLEET_DISPATCH_DIR/.start/fix-app.lock"; flock 7
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-app
  assert_failure
  exec 7>&-
  exec 7>"$FLEET_DISPATCH_DIR/.start/fix-game.lock"; flock 7
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-app
  exec 7>&-
  assert_success
  [ -z "$(qitem queued fix-app)" ] || fail "fix-app should have left queued: $output"
}

# 2026-12-05, razer-laptop: the tmux server a start's `wt new` created kept the start lock (fd 7) for its whole life,
# so every later start and kick waited DISPATCH_START_WAIT and failed. A child that can outlive the start runs under
# no_inherit, with none of the start's descriptors past stderr.
@test "a start's wt new, which may start the tmux server, inherits no lock descriptor of the start" {
  two_items
  stub wt 'for f in /proc/$$/fd/*; do readlink "$f"; done > "$NOTES_FIXTURE/wt.fds"; echo game-agent-1'
  # Negative control: the probe sees a lock descriptor its caller passes down.
  mkdir -p "$FLEET_DISPATCH_DIR/.start"; exec 7>"$FLEET_DISPATCH_DIR/.start/fix-app.lock"
  wt >/dev/null; exec 7>&-
  grep -q '/\.start/fix-app\.lock$' "$NOTES_FIXTURE/wt.fds" || fail "the fd probe missed an inherited lock: $(cat "$NOTES_FIXTURE/wt.fds")"
  rm "$NOTES_FIXTURE/wt.fds"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-app
  assert_success
  [ -s "$NOTES_FIXTURE/wt.fds" ] || fail "wt new never ran: $output"
  run grep -E '/\.(start/[^/]+\.lock|lock|beside)$' "$NOTES_FIXTURE/wt.fds"
  assert_failure
}

# 2026-12-07, razer-laptop: a kick's `wt new` started the lab tmux server inside agentctl@fleet-dispatch-kick.service,
# so the kick's end killed it and every session on it, again on each restart. Under a unit, wt new runs in a scope.
@test "under a systemd unit a start's wt new, which may start the tmux server, runs in a scope of its own" {
  two_items
  stub systemd-run 'echo "systemd-run $*" >> "$NOTES_FIXTURE/calls.log"; while [ "${1#--}" != "$1" ]; do shift; done; exec "$@"'
  stub wt 'echo "wt $*" >> "$NOTES_FIXTURE/calls.log"; for f in /proc/$$/fd/*; do readlink "$f"; done > "$NOTES_FIXTURE/wt.fds"; echo game-agent-1'
  INVOCATION_ID=kick1 run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-app
  assert_success
  assert_called "systemd-run --user --scope --quiet --collect wt new"
  [ -z "$(qitem queued fix-app)" ] || fail "fix-app should have left queued: $output"
  # The scope keeps no_inherit's other half: none of the start's lock descriptors.
  [ -s "$NOTES_FIXTURE/wt.fds" ] || fail "wt new never ran: $output"
  run grep -E '/\.(start/[^/]+\.lock|lock|beside)$' "$NOTES_FIXTURE/wt.fds"
  assert_failure
}

@test "start --resume opens its tmux session with none of its caller's lock descriptors" {
  project game beta "$SANDBOX/repos/game"
  tmux_script 'case "$*" in *new-session*) for f in /proc/$$/fd/*; do readlink "$f"; done > "$NOTES_FIXTURE/tmux.fds"; echo %1 ;; *has-session*) exit 1 ;; esac; exit 0'
  mkdir -p "$FLEET_DISPATCH_DIR/.start"; exec 7>"$FLEET_DISPATCH_DIR/.start/fix-app.lock"
  # Negative control: a child of `run` does get the descriptor, so the start below is handed it.
  run bash -c 'readlink /proc/$$/fd/7'
  assert_output --regexp '/\.start/fix-app\.lock$'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --profile bnb --project game \
    --server default --session fix-crash --cwd "$SANDBOX/repos/game" --resume abc-123
  exec 7>&-
  assert_success
  [ -s "$NOTES_FIXTURE/tmux.fds" ] || fail "tmux new-session never ran: $output"
  run grep -E '/\.(start/[^/]+\.lock|lock|beside)$' "$NOTES_FIXTURE/tmux.fds"
  assert_failure
}

@test "a start that cannot mark its item running closes the session it opened, so no pass starts the item twice (ar-2753)" {
  two_items
  # The queue refuses the move to running, as a lock miss does; every other call goes through.
  local real="$SANDBOX/bin/agent-queue.real"; cp -P "$SANDBOX/bin/agent-queue" "$real"
  stub agent-queue "[ \"\$1 \$3\" = 'move running' ] && { echo 'agent-queue: the queue is locked by another writer' >&2; exit 1; }; exec '$real' \"\$@\""
  stub tmux-close 'echo "tmux-close $*" >> "$NOTES_FIXTURE/calls.log"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-app
  assert_failure
  assert_output --partial 'could not mark queue item fix-app running; closed'
  assert_called 'tmux-close -L'
  [ -n "$(qitem queued fix-app)" ] || fail "fix-app stays queued"
  # A close that fails too is said, not hidden.
  stub tmux-close 'exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-app
  assert_failure
  assert_output --partial "could not mark queue item fix-app running, nor close"
  # Negative control: a move that goes through leaves the session up.
  : > "$NOTES_FIXTURE/calls.log"
  cp -P "$real" "$SANDBOX/bin/agent-queue"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-game
  assert_success
  assert_not_called 'tmux-close'
  [ -n "$(qitem running fix-game)" ] || fail "fix-game is not running"
}

# --- start: the one launch path for every agent-started session --------------------------
# 2026-10-28: only `run` tagged @dispatch and kept a record, so restored and hand-launched
# sessions showed no [dispatch] and an agent tagged two by hand with set-option.

@test "start --brief claims the row, promotes it to an item, and starts that item on the agent world" {
  project game beta "$SANDBOX/repos/game"
  row game agent 'tidy the loader' '- [ ] tidy the loader'
  printf '/one-shot tidy the loader\n' > "$SANDBOX/brief.md"
  stub wt 'printf "%s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; printf "%s\n" "$WT_NEW_CMD" > "$NOTES_FIXTURE/cmd"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --profile bnb --project game --agent \
    --row 'tidy the loader' --brief "$SANDBOX/brief.md"
  assert_success
  assert_output --partial 'started game-agent-1: game: gm-1'
  grep -qF -- '- [/] tidy the loader' "$NOTES_FIXTURE/rows.game.agent" || fail "row not claimed"
  assert_called "new --server lab --detach -c $SANDBOX/repos/game"
  assert_called 'tmux -L lab set-option -t =game-agent-1: @dispatch game: gm-1'
  f=$(qitem running gm-1)
  [ -n "$f" ] || fail "the row's item is not running"
  assert_equal "$(qfield "$f" session) $(qfield "$f" origin) $(qfield "$f" lane) $(qfield "$f" profile)" 'lab:game-agent-1 hand agent bnb'
  assert_equal "$(qfield "$f" from)" 'board:game:gm-1'
  # One /one-shot: the item's brief adds it, so the row brief's own is dropped.
  assert_equal "$(grep -o '/one-shot' "$NOTES_FIXTURE/cmd" | wc -l)" 1
  grep -qF 'AGENT_QUEUE_ITEM=gm-1' "$NOTES_FIXTURE/cmd" || fail "the session does not know its item"
}

@test "start --brief --mode plan queues a plan item and opens it in plan mode, once; --mode needs --brief" {
  project game beta "$SANDBOX/repos/game"
  row game agent 'tidy the loader' '- [ ] tidy the loader'
  printf 'Plan this row\n' > "$SANDBOX/brief.md"
  stub wt 'printf "%s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; printf "%s\n" "$WT_NEW_CMD" > "$NOTES_FIXTURE/cmd"; echo "game-agent-1"'
  # Setup turns add's own start off; on here, as live, so a second start would show.
  AGENT_QUEUE_START=1 run "$REPO_ROOT/.local/bin/fleet-dispatch" start --profile bnb --project game --agent \
    --row 'tidy the loader' --brief "$SANDBOX/brief.md" --mode plan
  assert_success
  f=$(qitem running gm-1)
  [ -n "$f" ] || fail "the row's item is not running"
  assert_equal "$(qfield "$f" mode)" plan
  grep -qF -- '--permission-mode plan' "$NOTES_FIXTURE/cmd" || fail "the session did not open in plan mode"
  refute grep -qF '/one-shot' "$NOTES_FIXTURE/cmd"
  # agent-queue add does not start the plan item itself: one wt new, one session.
  assert_equal "$(grep -c '^new ' "$NOTES_FIXTURE/calls.log")" 1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item gm-1 --mode plan
  assert_failure 2
  assert_output --partial '--mode sets the item --brief makes'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --row x --brief "$SANDBOX/brief.md" --mode later
  assert_failure 2
  assert_output --partial '--mode is oneshot or plan'
}

@test "start --row matches the row's id whatever its case, and queues the item under the lower-case id" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 '- [ ] tidy the loader <!-- id:gm-1 -->'
  printf '/one-shot tidy the loader\n' > "$SANDBOX/brief.md"
  stub wt 'printf "%s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; printf "%s\n" "$WT_NEW_CMD" > "$NOTES_FIXTURE/cmd"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --profile bnb --project game --agent --row GM-1 --brief "$SANDBOX/brief.md"
  assert_success
  assert_output --partial 'started game-agent-1: game: gm-1'
  [ -n "$(qitem running gm-1)" ] || fail "the row's item is not running under gm-1"
}

@test "start --brief refuses a row that is not open, and starts nothing" {
  project game beta "$SANDBOX/repos/game"
  row game human 'taken' '- [/] taken'
  printf 'brief\n' > "$SANDBOX/brief.md"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --row taken --brief "$SANDBOX/brief.md"
  assert_failure
  assert_output --partial 'row no longer open'
  assert_not_called 'wt new'
  [ -z "$(ls "$AGENT_QUEUE_DIR"/*/ 2>/dev/null)" ] || fail "queued an item"
}

# 2026-11-20: a row whose item closed cancelled was left started, a start of it was refused as "no longer
# open", and agent-11 filed its own item with --repeat to land it (ar-225, ar-5932).
@test "start --brief of a row left started by a cancelled item files a fresh item under its id and starts it, open, in the launch env" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 '- [ ] tidy the loader <!-- id:gm-1 -->'
  printf '/one-shot tidy the loader\n' > "$SANDBOX/brief.md"
  stub wt 'printf "%s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; printf "%s\n" "$WT_NEW_CMD" > "$NOTES_FIXTURE/cmd"; echo "game-agent-1"'
  stub tmux-close 'exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --profile bnb --project game --agent --row gm-1 --brief "$SANDBOX/brief.md"
  assert_success
  agent-queue cancel gm-1 --why 'superseded' >/dev/null 2>&1
  grep -qF -- '- [/] tidy the loader' "$NOTES_FIXTURE/rows.game.agent" || fail "the row is not left started"
  rm -f "$NOTES_FIXTURE/cmd"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --profile bnb --project game --agent --row gm-1 --brief "$SANDBOX/brief.md"
  assert_success
  assert_output --partial 'started game-agent-1: game: gm-1'
  grep -qF 'AGENT_QUEUE_ITEM=gm-1' "$NOTES_FIXTURE/cmd" || fail "the session does not know its item"
  f=$(qitem running gm-1)
  [ -n "$f" ] || fail "no fresh running item for the row"
  assert_equal "$(qfield "$f" from)" 'board:game:gm-1'
  assert_equal "$(agent-queue show gm-1 --json | jq -r .state)" running
  assert_equal "$(ls "$AGENT_QUEUE_DIR"/done/*/*-gm-1.md | wc -l)" 1
  grep -qF -- '- [/] tidy the loader' "$NOTES_FIXTURE/rows.game.agent" || fail "the row is not started"
}

@test "start --brief of a started row whose cancelled item a live item replaced is refused naming both, and files nothing" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 '- [/] tidy the loader <!-- id:gm-1 -->'
  printf '/one-shot tidy the loader\n' > "$SANDBOX/brief.md"
  agent-queue add --project game --slug gm-1 --from board:game:gm-1 'tidy the loader' >/dev/null
  agent-queue cancel gm-1 --why 'superseded' >/dev/null 2>&1
  agent-queue add --project game --slug other --from board:game:gm-1 'tidy the loader again' >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --profile bnb --project game --agent --row gm-1 --brief "$SANDBOX/brief.md"
  assert_failure
  assert_output --partial 'row gm-1 is started, its queue item gm-1 is done cancelled, and queue item other works it'
  assert_not_called 'wt new'
  [ -z "$(qitem queued gm-1)$(qitem running gm-1)" ] || fail "filed a fresh item beside the live one"
  [ -z "$(ls "$AGENT_QUEUE_DIR"/running/ 2>/dev/null)" ] || fail "an item is running"
}

@test "a row left started by a failed item restarts only by start --brief: the board's Start still refuses it, and a queued item of the row is refused by name" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 '- [/] tidy the loader <!-- id:gm-1 -->'
  printf '/one-shot tidy the loader\n' > "$SANDBOX/brief.md"
  stub wt 'printf "%s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; printf "%s\n" "$WT_NEW_CMD" > "$NOTES_FIXTURE/cmd"; echo "game-agent-1"'
  agent-queue add --project game --slug gm-1 --from board:game:gm-1 'tidy the loader' >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --profile bnb --project game --agent --row gm-1 --brief "$SANDBOX/brief.md"
  assert_failure
  assert_output --partial 'row gm-1 is started and its queue item gm-1 is queued, so no fresh item is filed'
  agent-queue move gm-1 done --status failed >/dev/null 2>&1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --agent --raw '- [/] tidy the loader <!-- id:gm-1 -->'
  assert_failure
  assert_output --partial 'row no longer open: gm-1'
  [ -z "$(qitem queued gm-1)" ] || fail "the board's Start filed an item for a started row"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --profile bnb --project game --agent --row gm-1 --brief "$SANDBOX/brief.md"
  assert_success
  grep -qF 'AGENT_QUEUE_ITEM=gm-1' "$NOTES_FIXTURE/cmd" || fail "the session does not know its item"
  assert_equal "$(agent-queue show gm-1 --json | jq -r .state)" running
}

# 2026-11-22 (ar-4654): a red's row whose item closed ok with no PR sat started 72h with no owner.
@test "promote --restart files a fresh item for a row its item closed ok with no PR; one with a PR, or without --restart, is refused" {
  project game beta "$SANDBOX/repos/game"
  # the ok close closes its row (close_row_on_item); the row is written after it, as one whose close failed
  agent-queue add --project game --slug gm-1 --from board:game:gm-1 'tidy the loader' >/dev/null
  agent-queue move gm-1 done --status ok >/dev/null 2>&1
  row game agent gm-1 '- [/] tidy the loader <!-- id:gm-1 -->'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --agent --raw '- [/] tidy the loader <!-- id:gm-1 -->'
  assert_failure
  assert_output --partial 'row no longer open: gm-1'
  [ -z "$(qitem queued gm-1)" ] || fail "a promote without --restart filed an item for a started row"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --agent --restart --raw '- [/] tidy the loader <!-- id:gm-1 -->'
  assert_success
  [ -n "$(qitem queued gm-1)" ] || fail "no fresh item for the row"
  grep -qF -- '- [/] tidy the loader' "$NOTES_FIXTURE/rows.game.agent" || fail "the row is not left started"
  # negative control: an ok item that records a PR is the orphan pass's (land_orphan), never restarted
  agent-queue add --project game --slug gm-2 --from board:game:gm-2 'fix the saver' >/dev/null
  agent-queue move gm-2 done --status ok >/dev/null 2>&1
  agent-queue set gm-2 pr=o/r#5 >/dev/null
  row game agent gm-2 '- [/] fix the saver <!-- id:gm-2 -->'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --agent --restart --raw '- [/] fix the saver <!-- id:gm-2 -->'
  assert_failure
  assert_output --partial 'queue item gm-2 is done ok, so no fresh item is filed'
  [ -z "$(qitem queued gm-2)" ] || fail "restarted a row whose item records a PR"
}

# 2026-12-01 (ar-7228): a loop of promotes (one per row) read the whole board three times each in fleet-dispatch's
# own code (parent_gate, sprint_rows_ready, the brief), on top of the one agent-queue gate makes.
@test "a promote reads the board through promote_feed: once for the promote, none for the next inside the time to live" {
  project game beta "$SANDBOX/repos/game"
  row game agent 'tidy the loader' '- [ ] tidy the loader <!-- id:gm-1 -->'
  row game agent 'fix the saver' '- [ ] fix the saver <!-- id:gm-2 -->'
  row game agent 'drop the cache' '- [ ] drop the cache <!-- id:gm-3 -->'
  boards() { grep -c '^notes board --json' "$NOTES_FIXTURE/calls.log" || true; }
  local b0 b1 b2 b3
  b0=$(boards)
  DISPATCH_FEED_TTL=60 run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --agent --raw '- [ ] tidy the loader <!-- id:gm-1 -->'
  assert_success
  [ -n "$(qitem queued gm-1)" ] || fail "gm-1 was not queued"
  b1=$(boards)
  DISPATCH_FEED_TTL=60 run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --agent --raw '- [ ] fix the saver <!-- id:gm-2 -->'
  assert_success
  [ -n "$(qitem queued gm-2)" ] || fail "gm-2 was not queued"
  b2=$(boards)
  # negative control: no time to live, every read goes to the board
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --agent --raw '- [ ] drop the cache <!-- id:gm-3 -->'
  assert_success
  [ -n "$(qitem queued gm-3)" ] || fail "gm-3 was not queued"
  b3=$(boards)
  assert_equal "$(( (b1 - b0) - (b2 - b1) ))" 1
  [ $(( b3 - b2 )) -ge $(( b1 - b0 + 1 )) ] || fail "reads: $(( b1 - b0 )) with the cache cold, $(( b2 - b1 )) warm, $(( b3 - b2 )) with none"
}

# 2026-11-19: a start of an open agent row without --agent was told "row no longer open".
@test "start --brief without --agent finds an agent row on the agent board; a row on neither board is named as missing" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 '- [ ] tidy the loader <!-- id:gm-1 -->'
  printf '/one-shot tidy the loader\n' > "$SANDBOX/brief.md"
  stub wt 'printf "%s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --profile bnb --project game --row gm-1 --brief "$SANDBOX/brief.md"
  assert_success
  assert_output --partial 'gm-1 is on the agent board'
  grep -qF -- '- [/] tidy the loader' "$NOTES_FIXTURE/rows.game.agent" || fail "row not claimed"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --profile bnb --project game --row gm-9 --brief "$SANDBOX/brief.md"
  assert_failure
  assert_output --partial 'gm-9 is not on either board of game'
  refute_output --partial 'no longer open'
}

# 2026-11-19: the human's "start it now" on a phase gated #after/ its stalled predecessor was refused,
# and a session edited the board file by hand to drop the gate.
@test "start --now starts a row past a pending #after/ and takes the tag off; without --now, or with an ask gate, it is refused" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] feat(game): p1 $T <!-- id:gm-1 -->"
  row game agent gm-2 "- [ ] feat(game): p3 $T #after/gm-1 <!-- id:gm-2 -->"
  row game agent gm-3 "- [ ] feat(game): asked $T #after/gm-1 #ask/hold1/b <!-- id:gm-3 -->"
  printf '/one-shot p3\n' > "$SANDBOX/brief.md"
  stub wt 'printf "%s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --profile bnb --project game --agent --row gm-2 --brief "$SANDBOX/brief.md"
  assert_failure
  assert_output --partial 'gm-2 waits on'
  assert_not_called 'wt new'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --profile bnb --project game --agent --row gm-3 --brief "$SANDBOX/brief.md" --now
  assert_failure
  assert_not_called 'wt new'
  refute grep -qF 'gm-3' "$FLEET_DISPATCH_JOURNAL"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --profile bnb --project game --agent --row gm-2 --brief "$SANDBOX/brief.md" --now
  assert_success
  [ -n "$(qitem running gm-2)" ] || fail "the gated row's item is not running"
  assert_called 'tag --remove after/gm-1 gm-2'
  grep -qF 'human start past #after/gm-1: game gm-2' "$FLEET_DISPATCH_JOURNAL" || fail "the pass past the gate was not logged"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --item gm-2 --now
  assert_failure 2
  assert_output --partial '--now starts a --row'
}

@test "promote refuses a parent an open #of/ row names, the Board tab's Start too; start --now takes one and logs it; a closed child holds nothing (ar-1836)" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] fix(game): the parent $T <!-- id:gm-1 -->"
  row game agent gm-2 "- [ ] fix(game): its child $T #of/gm-1 <!-- id:gm-2 -->"
  row game agent gm-3 "- [ ] fix(game): a parent done with $T <!-- id:gm-3 -->"
  row game agent gm-4 "- [x] fix(game): its closed child $T #of/gm-3 <!-- id:gm-4 -->"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --agent --raw "- [ ] fix(game): the parent $T <!-- id:gm-1 -->"
  assert_failure
  assert_output --partial 'skip game: gm-1 is a parent: 1 open row(s) name it in #of/'
  assert_not_called 'ptask game --agent --exact start -- - [ ] fix(game): the parent'
  [ -z "$(qitem queued gm-1)" ] || fail "a parent was queued"
  # negative control: a parent whose child closed is a row like any other
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --agent --raw "- [ ] fix(game): a parent done with $T <!-- id:gm-3 -->"
  assert_success
  [ -n "$(qitem queued gm-3)" ] || fail "a parent with no open child was not queued"
  # A feed with no open_of (an old notes) is said and passes: a pass already holds on it, and a hand start must not stop.
  row game agent gm-5 "- [ ] fix(game): a parent behind an old notes $T <!-- id:gm-5 -->"
  row game agent gm-6 "- [ ] fix(game): its child $T #of/gm-5 <!-- id:gm-6 -->"
  touch "$NOTES_FIXTURE/board.no_open_of"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --agent --raw "- [ ] fix(game): a parent behind an old notes $T <!-- id:gm-5 -->"
  assert_success
  assert_output --partial 'promote gm-5: no open_of from notes board --json'
  rm "$NOTES_FIXTURE/board.no_open_of"
  printf '/one-shot the parent\n' > "$SANDBOX/brief.md"
  stub wt 'printf "%s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --profile bnb --project game --agent --row gm-1 --brief "$SANDBOX/brief.md" --now
  assert_success
  [ -n "$(qitem running gm-1)" ] || fail "start --now did not take the parent"
  grep -qF 'human start past a parent: game gm-1 (1 open child row(s))' "$FLEET_DISPATCH_JOURNAL" || fail "the start past a parent was not logged"
}

@test "start --resume opens its own session on the named server running claude --resume, untagged, and leaves the sheet alone" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash' '- [/] fix crash'
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --profile bnb --project game \
    --server default --session fix-crash --cwd "$SANDBOX/repos/game" --resume abc-123
  assert_success
  assert_called "tmux -L default new-session -d -P -F #{pane_id} -s fix-crash -c $SANDBOX/repos/game ${LAUNCH_ENV}env -u CLAUDE_CONFIG_DIR claude --permission-mode bypassPermissions --resume abc-123"
  # No item from a start: the human's own conversation (a scratch send, a restore of their session).
  assert_not_called '@dispatch'
  assert_not_called 'start fix crash'
  assert_not_called 'wt new'
  grep -qF -- '- [/] fix crash' "$NOTES_FIXTURE/rows.game.human" || fail "touched the row"
  [ -z "$(ls "$AGENT_QUEUE_DIR"/*/ 2>/dev/null)" ] || fail "a restore with no item wrote one"
}

# 2026-11-12: every restored or scratch-sent hand session came back labelled dispatch, and so
# did each window the human opened in it with Prefix+c.
@test "start --resume of a hand item (no origin) does not tag the session; the item records origin resume" {
  project game beta "$SANDBOX/repos/game"
  started_item mine hub:dotfiles
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --server default --session mine \
    --cwd "$SANDBOX/repos/game" --resume abc-123 --item mine
  assert_success
  assert_not_called '@dispatch'
  f=$(qitem running mine)
  assert_equal "$(qfield "$f" session) $(qfield "$f" origin) $(qfield "$f" sessions)" 'default:mine resume abc-123'
}

@test "start --resume --prompt gives the resumed conversation its first message; without a resume it is refused" {
  project game beta "$SANDBOX/repos/game"
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default --session fix-crash \
    --cwd "$SANDBOX/repos/game" --resume abc-123 --prompt "Answer to ask Ab12: b"
  assert_success
  assert_called "--resume abc-123 Answer\\ to\\ ask\\ Ab12:\\ b"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --item x --prompt hi
  assert_failure 2
  assert_output --partial 'first message of a --resume'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default --session fix-crash \
    --cwd "$SANDBOX/repos/game" --resume abc-123 --prompt "-x"
  assert_failure 2
  assert_output --partial 'cannot start with -'
}

@test "start --resume --item re-attaches the started item to the new session; a queued item or a --row is refused" {
  project game beta "$SANDBOX/repos/game"
  started_item fix-crash lab:game-agent-9 run '' 'board:game:fix crash'
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --server default --session fix-crash \
    --cwd "$SANDBOX/repos/game" --resume abc-123 --item fix-crash
  assert_success
  assert_called 'tmux -L default set-option -t =fix-crash: @dispatch game: fix-crash'
  f=$(qitem running fix-crash)
  assert_equal "$(qfield "$f" session) $(qfield "$f" origin)" 'default:fix-crash resume'
  # --resume keeps the conversation's id, so the item claims that one: the session's own start no longer does.
  assert_equal "$(qfield "$f" sessions)" 'abc-123'

  agent-queue add --project game --slug later "later" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --server default --session s2 --cwd "$SANDBOX/repos/game" --resume x --item later
  assert_failure
  assert_output --partial 'later is queued'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --row 'fix crash' --server default --session s3 \
    --cwd "$SANDBOX/repos/game" --resume x
  assert_failure
  assert_output --partial 'not --row'
  assert_not_called '-s s2 '
  assert_not_called '-s s3 '
}

@test "start runs claude on the account claude-acct picks, for a brief and for a resume" {
  project game beta "$SANDBOX/repos/game"
  row game agent 'tidy the loader' '- [ ] tidy the loader'
  printf 'brief\n' > "$SANDBOX/brief.md"
  stub claude-acct 'echo /home/u/.claude-personal'
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --agent \
    --row 'tidy the loader' --brief "$SANDBOX/brief.md"
  assert_success
  assert_called 'CLAUDE_CONFIG_DIR=/home/u/.claude-personal claude --model'
  # The session id is chosen at launch and claimed on the item here, before the session's preflight.
  sid=$(grep -o -- '--session-id [0-9a-f-]*' "$NOTES_FIXTURE/calls.log" | head -1 | cut -d' ' -f2)
  [[ "$sid" =~ ^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$ ]] || fail "no session id in the launch: $sid"
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/running/*.md)" sessions)" "$sid"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default \
    --session fix-crash --cwd "$SANDBOX/repos/game" --resume abc-123
  assert_success
  assert_called "fix-crash -c $SANDBOX/repos/game ${LAUNCH_ENV}CLAUDE_CONFIG_DIR=/home/u/.claude-personal claude --permission-mode bypassPermissions --resume abc-123"
}

@test "start hands the account's setup token to its claude as a substitution, never the token" {
  project game beta "$SANDBOX/repos/game"
  stub claude-acct '[ "$1" = token-prefix ] && { printf "CLAUDE_CODE_OAUTH_TOKEN=\"\$(claude-acct token x)\" "; exit 0; }; echo /home/u/.claude-personal'
  stub wt 'echo "game-agent-1"'
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default \
    --session fix-crash --cwd "$SANDBOX/repos/game" --resume abc-123
  assert_success
  assert_called 'CLAUDE_CODE_OAUTH_TOKEN="$(claude-acct token x)" CLAUDE_CONFIG_DIR=/home/u/.claude-personal claude --permission-mode'
}

@test "start --resume never lands in a session that already exists on that server" {
  project game beta "$SANDBOX/repos/game"
  printf 'dotfiles\n' > "$NOTES_FIXTURE/tmux.sessions.default"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default \
    --session dotfiles --cwd "$SANDBOX/repos/game" --resume abc-123
  assert_failure
  assert_output --partial 'already exists on default'
  assert_not_called 'new-session'
  assert_not_called 'set-option'
}

@test "start takes --server only for a resume: a new session goes to the agent world" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash' '- [ ] fix crash'
  printf 'brief\n' > "$SANDBOX/brief.md"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --row 'fix crash' --server hub --brief "$SANDBOX/brief.md"
  assert_failure 2
  assert_output --partial '--server is for --resume'
  assert_not_called 'wt new'
}

@test "start refuses to guess when no world declares @agents" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash' '- [ ] fix crash'
  printf 'brief\n' > "$SANDBOX/brief.md"
  rm "$HOME/.config/tmux-servers/lab.conf"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --row 'fix crash' --brief "$SANDBOX/brief.md"
  assert_failure 1
  assert_output --partial 'no world declares @agents'
  assert_not_called 'wt new'
}

@test "start refuses a call that is not exactly one launch" {
  printf 'brief\n' > "$SANDBOX/brief.md"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --row r
  assert_failure
  assert_output --partial 'exactly one of --brief, --item or --resume'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --row r --brief "$SANDBOX/brief.md" --resume x
  assert_failure
  assert_output --partial 'exactly one of --brief, --item or --resume'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --brief "$SANDBOX/brief.md"
  assert_failure
  assert_output --partial 'needs the --row'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --resume x --cwd "$SANDBOX"
  assert_failure
  assert_output --partial 'needs --session and --cwd'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project
  assert_failure
  assert_output --partial '--project needs a value'
  assert_not_called 'wt new'
  assert_not_called 'new-session'
}

@test "fill --dry-run lists ready picks then unjudged rows, and never judges, claims or launches" {
  game_ready
  row game human 'add a new map' "- [ ] add a new map $T"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill --dry-run
  assert_success
  assert_line --index 0 'ready     game (beta) human, fleet, fix crash on load, high: fix crash on load [fleet, #high, beta]'
  assert_line --index 1 'unjudged  game (beta) human: add a new map'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill --dry-run --json
  assert_equal "$(jq -r '"\(.state) \(.key)"' <<<"$output" | paste -sd, -)" 'ready fix crash on load,unjudged add a new map'
  assert_not_called 'judge called'
  assert_not_called 'wt new'
  assert_not_called 'start '
  [ -z "$(ls "$AGENT_QUEUE_DIR"/*/ 2>/dev/null)" ] || fail "fill --dry-run queued an item"
}

# ar-545: on 2026-11-06 dispatch was held and every start was a hand, plan or after: start, which
# defaulted to opus (35 opus items to 5 sonnet). The pick lives in cmd_start, so every start gets it.
@test "a hand start with no --model starts the model-lane pick and logs the run" {
  game_ready
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"
    case "$1" in classify) echo "{\"lane\":\"sonnet\",\"by\":\"rule\",\"model\":\"sonnet\",\"dispatch_model\":\"sonnet\"}" ;; log) echo run-8 ;; esac'
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu
  assert_success
  assert_called 'model-lane classify Fix the menu sides --floor sonnet'
  assert_called 'claude --model sonnet'
  assert_called 'model-lane log --item fix-menu --task Fix the menu sides --lane sonnet --by rule --picked sonnet --ran sonnet'
  f=$(qitem running fix-menu)
  assert_equal "$(qfield "$f" model) $(qfield "$f" origin) $(qfield "$f" lane_run)" 'sonnet hand run-8'
}

# ar-617: the Queue table's SIZE column reads the item, not the board, so start writes the size the
# task's #size/ tag gives next to account= and model=, in any case as row_size_set reads it; an
# unsized item gets no size line.
@test "start --item writes size= from the task's #size/ tag, and none for an unsized item" {
  game_ready
  agent-queue add --project game --slug sized "Fix the menu sides #size/M" >/dev/null
  agent-queue add --project game --slug plain "Fix the menu top" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item sized
  assert_success
  assert_equal "$(qfield "$(qitem running sized)" size)" m
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item plain
  assert_success
  ! grep -q '^size:' "$(qitem running plain)" || fail "wrote a size for an unsized item"
}

@test "a hand start whose model-lane fails starts opus and logs nothing" {
  game_ready
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"; exit 1'
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu
  assert_success
  assert_called 'model-lane classify'
  assert_called 'claude --model opus'
  assert_not_called 'model-lane log'
  f=$(qitem running fix-menu)
  assert_equal "$(qfield "$f" model)" opus
  [ -z "$(qfield "$f" lane_run)" ] || fail "stamped a run that was never logged"
}

@test "an explicit --model wins over the lane: no classify, no log" {
  game_ready
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"
    case "$1" in classify) echo "{\"lane\":\"sonnet\",\"by\":\"rule\",\"model\":\"sonnet\",\"dispatch_model\":\"sonnet\"}" ;; log) echo run-8 ;; esac'
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu --model opus
  assert_success
  assert_called 'claude --model opus'
  assert_not_called 'model-lane'
  f=$(qitem running fix-menu)
  assert_equal "$(qfield "$f" model)" opus
  [ -z "$(qfield "$f" lane_run)" ] || fail "stamped a run for a model the human chose"
}

@test "a claude item's effort and never-run model reach claude as --effort and --model; an effort claude does not take refuses the start" {
  game_ready
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  agent-queue set fix-menu agent=claude model=haiku effort=maximum >/dev/null
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"'
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu
  assert_failure 2
  assert_output --partial "effort 'maximum' is not one claude takes"
  assert_not_called 'wt new'
  [ -n "$(qitem queued fix-menu)" ] || fail "a refused item left the queue"
  agent-queue set fix-menu effort=max >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu
  assert_success
  assert_called 'claude --model haiku --effort max'
  # A pin is the lane's own model: no classify, no lane run logged.
  assert_not_called 'model-lane'
  f=$(qitem running fix-menu)
  assert_equal "$(qfield "$f" model) $(qfield "$f" lane_run)" 'haiku '
  # A model a start recorded (the item has sessions) is no pin, so a requeued item is picked afresh.
  assert_equal "$(claude_pin '{"model": "haiku", "sessions": "s1"}')" ''
  assert_equal "$(claude_pin '{"agent": "codex", "model": "sol"}')" ''
}

@test "start --resume of a claude item resumes on the model its start ran, at the item's effort" {
  project game beta "$SANDBOX/repos/game"
  started_item fix-crash lab:game-agent-9 run
  agent-queue set fix-crash model=haiku effort=high >/dev/null
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --server default --session fix-crash \
    --cwd "$SANDBOX/repos/game" --resume abc-123 --item fix-crash
  assert_success
  assert_called 'claude --model haiku --effort high'
  assert_called '--resume abc-123'
}

@test "DISPATCH_COMPACT_WINDOW puts half the claude starts, by slug, on the earlier window and records each arm; 0 or a window claude ignores runs none" {
  game_ready
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-$$"'
  # fix-save's slug cksum is odd (treated), fix-menu's even (control).
  agent-queue add --project game --slug fix-save --priority high "Fix the save" >/dev/null
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu" >/dev/null
  DISPATCH_COMPACT_WINDOW=130000 run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-save
  assert_success
  assert_equal "$(grep -c 'CLAUDE_CODE_AUTO_COMPACT_WINDOW=130000 .*claude --model' "$NOTES_FIXTURE/calls.log")" 1
  assert_equal "$(qfield "$(qitem running fix-save)" compact_window)" 130000
  DISPATCH_COMPACT_WINDOW=130000 run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-menu
  assert_success
  assert_equal "$(grep -c CLAUDE_CODE_AUTO_COMPACT_WINDOW "$NOTES_FIXTURE/calls.log")" 1
  assert_equal "$(qfield "$(qitem running fix-menu)" compact_window)" control
  # A requeue drops the arm: the next start records its own.
  agent-queue move fix-save queued >/dev/null
  assert_equal "$(qfield "$(qitem queued fix-save)" compact_window)" ''
  # Off (the fixture's 0), or under claude's floor: no window on the line and no arm on the item.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-save
  assert_success
  assert_equal "$(grep -c CLAUDE_CODE_AUTO_COMPACT_WINDOW "$NOTES_FIXTURE/calls.log")" 1
  assert_equal "$(qfield "$(qitem running fix-save)" compact_window)" ''
  agent-queue move fix-save queued >/dev/null
  DISPATCH_COMPACT_WINDOW=50000 run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-save
  assert_success
  assert_output --partial 'DISPATCH_COMPACT_WINDOW=50000 is neither 0 nor a window of at least 100000 tokens'
  assert_equal "$(grep -c CLAUDE_CODE_AUTO_COMPACT_WINDOW "$NOTES_FIXTURE/calls.log")" 1
  assert_equal "$(qfield "$(qitem running fix-save)" compact_window)" ''
}

@test "start --resume keeps the compaction arm its start recorded, with the knob off" {
  project game beta "$SANDBOX/repos/game"
  started_item fix-crash lab:game-agent-9 run
  agent-queue set fix-crash compact_window=130000 >/dev/null
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --server default --session fix-crash \
    --cwd "$SANDBOX/repos/game" --resume abc-123 --item fix-crash
  assert_success
  assert_called 'CLAUDE_CODE_AUTO_COMPACT_WINDOW=130000 '
  started_item fix-load lab:game-agent-8 run
  agent-queue set fix-load compact_window=control >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --server default --session fix-load \
    --cwd "$SANDBOX/repos/game" --resume abc-456 --item fix-load
  assert_success
  assert_called '--resume abc-456'
  assert_not_called 'CLAUDE_CODE_AUTO_COMPACT_WINDOW'
}

@test "start --item waits for the new claude's mode footer, answering a trust prompt, and says when it never shows" {
  project game beta "$SANDBOX/repos/game"
  stub claude-acct '[ "$1" = trust ] && { echo "claude-acct $*" >> "$NOTES_FIXTURE/calls.log"; exit "$(cat "$NOTES_FIXTURE/trust.rc" 2>/dev/null || echo 0)"; }; exit 0'
  agent-queue add --project game --slug a "do a"
  agent-queue add --project game --slug p --mode plan "plan p"
  cmd_start --item a >/dev/null || fail "start a"
  echo 1 > "$NOTES_FIXTURE/trust.rc"
  run cmd_start --item p
  assert_success
  assert_output --partial 'game-agent-1: claude did not show "plan mode on"; look at its pane'
  assert_called 'claude-acct trust lab =game-agent-1: bypass permissions on'
  assert_called 'claude-acct trust lab =game-agent-1: plan mode on'
  [ -n "$(qitem running p)" ] || fail "p is running even when its footer never showed"
}

@test "start --item with a map that states no ready for claude says so, waits on no pane, and still starts the item" {
  project game beta "$SANDBOX/repos/game"
  stub claude-acct '[ "$1" = trust ] && echo "claude-acct $*" >> "$NOTES_FIXTURE/calls.log"; exit 0'
  echo '{"harnesses": {"claude": {}}}' > "$HOME/.config/agentctl/harnesses.json"
  agent-queue add --project game --slug a "do a"
  run cmd_start --item a
  assert_success
  assert_output --partial "start: claude's ready is unknown, so its pane is not waited on: it states no ready (ready in $HOME/.config/agentctl/harnesses.json)"
  assert_not_called 'claude-acct trust'
  [ -n "$(qitem running a)" ] || fail "a is not running"
}

@test "start --item refuses an item that is not queued, and a failed launch leaves it queued" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug a "do a"
  stub wt 'exit 1'
  run cmd_start --item a
  assert_failure
  [ -n "$(qitem queued a)" ] || fail "a left queued/"
  run cmd_start --item nope
  assert_failure
  assert_output --partial 'no queue item: nope'
}

@test "start --item refuses a queued item whose hold is pending before it opens a session (ar-3260)" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug first "do first"
  legacy second "after: first" --project game "do second"
  run cmd_start --item second
  assert_failure
  assert_output --partial 'start: second waits on after first'
  assert_not_called 'wt new'
  [ -n "$(qitem queued second)" ] || fail "second left queued/"
}

@test "a started session's launch line labels its spans with the project and queue item" {
  # A pane gets the tmux server's environment, so only the launch line can say this; off the LAN
  # the snippet defines nothing, and every other start test here runs that way.
  project game beta "$SANDBOX/repos/game"
  transcript abc-123 '{"permissionMode":"plan"}'
  printf 'dotfiles\n' > "$NOTES_FIXTURE/tmux.sessions.default"
  cp "$REPO_ROOT/.config/shared-hooks/project-name.sh" "$HOME/.config/shared-hooks/"
  stub getent 'exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default --session dotfiles \
    --window crash --cwd "$SANDBOX/repos/game" --resume abc-123
  assert_success
  assert_called 'OTEL_RESOURCE_ATTRIBUTES='
  assert_called 'project=game'
}

@test "a started session's launch line exports telemetry and drops a parent Claude session's identity" {
  # The pane runs no rc file and gets the tmux server's environment; a server started from inside a
  # Claude session held no endpoint and that session's id and flags (16 of 16 queue sessions, 2026-11-08).
  project game beta "$SANDBOX/repos/game"
  transcript abc-123 '{"permissionMode":"plan"}'
  printf 'dotfiles\n' > "$NOTES_FIXTURE/tmux.sessions.default"
  stub getent 'exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default --session dotfiles \
    --window crash --cwd "$SANDBOX/repos/game" --resume abc-123
  assert_success
  assert_called 'OTEL_EXPORTER_OTLP_ENDPOINT=http://hp-victus:4318'
  assert_called 'OTEL_EXPORTER_OTLP_METRICS_TEMPORALITY_PREFERENCE=cumulative'
  assert_called '-u CLAUDE_CODE_SESSION_ID'
  assert_called '-u CLAUDE_CODE_SESSION_ATTENDED'
}

@test "off the LAN a started session's launch line exports no telemetry, and still drops the parent's identity" {
  project game beta "$SANDBOX/repos/game"
  transcript abc-123 '{"permissionMode":"plan"}'
  printf 'dotfiles\n' > "$NOTES_FIXTURE/tmux.sessions.default"
  stub getent 'exit 2'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default --session dotfiles \
    --window crash --cwd "$SANDBOX/repos/game" --resume abc-123
  assert_success
  assert_called '-u CLAUDE_CODE_SESSION_ID'
  assert_not_called 'OTEL_'
}

@test "start --resume --window opens a window of a live session, keeps a plan mode, and leaves its label alone" {
  project game beta "$SANDBOX/repos/game"
  transcript abc-123 '{"permissionMode":"plan"}'
  printf 'dotfiles\n' > "$NOTES_FIXTURE/tmux.sessions.default"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default --session dotfiles \
    --window crash --cwd "$SANDBOX/repos/game" --resume abc-123
  assert_success
  assert_called "new-window -d -P -F #{pane_id} -t =dotfiles: -n crash -c $SANDBOX/repos/game ${LAUNCH_ENV}env -u CLAUDE_CONFIG_DIR claude --permission-mode plan --allow-dangerously-skip-permissions --resume abc-123"
  assert_not_called 'new-session'
  assert_not_called 'set-option'
}

# ar-70: on 2026-11-03 a hand resume of an unapproved plan item came back in bypass with no item.
@test "start --resume with no --item finds the item that lists the conversation, and a plan item with no mode on record stays in plan" {
  project game beta "$SANDBOX/repos/game"
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  CLAUDE_CODE_SESSION_ID=conv-plan agent-queue add --project game --running --mode plan --slug plan-work "plan work" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --server default --session planned \
    --cwd "$SANDBOX/repos/game" --resume conv-plan
  assert_success
  assert_called "-c $SANDBOX/repos/game AGENT_QUEUE_ITEM=plan-work ${LAUNCH_ENV}env -u CLAUDE_CONFIG_DIR claude --disallowedTools Workflow,ScheduleWakeup,Artifact --permission-mode plan --allow-dangerously-skip-permissions --resume conv-plan"
  # The session filed its own item (no origin): a hand session, so no @dispatch label.
  assert_not_called '@dispatch'
  f=$(qitem running plan-work)
  assert_equal "$(qfield "$f" session) $(qfield "$f" origin)" 'default:planned resume'

  # Once the transcript shows the plan approved, the resume goes on in the mode it ran in.
  transcript conv-plan '{"permissionMode":"plan"}
{"permissionMode":"bypassPermissions"}'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --server default --session planned2 \
    --cwd "$SANDBOX/repos/game" --resume conv-plan
  assert_success
  assert_called "AGENT_QUEUE_ITEM=plan-work ${LAUNCH_ENV}env -u CLAUDE_CONFIG_DIR claude --disallowedTools Workflow,ScheduleWakeup,Artifact --permission-mode bypassPermissions --resume conv-plan"
}

# ar-7352: last_mode globbed only ~/.claude/projects, so a conversation run on an account with its own
# projects dir (not a link to ~/.claude's) reopened in bypassPermissions, not its last mode.
@test "start --resume reopens a conversation in its last mode when its transcript is under another account's dir" {
  project game beta "$SANDBOX/repos/game"
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  mkdir -p "$HOME/.claude-acct2/projects/p"
  printf '%s\n' '{"permissionMode":"bypassPermissions"}' '{"type":"permission-mode","permissionMode":"plan"}' > "$HOME/.claude-acct2/projects/p/conv-acct2.jsonl"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default --session s1 \
    --cwd "$SANDBOX/repos/game" --resume conv-acct2
  assert_success
  assert_called "claude --permission-mode plan --allow-dangerously-skip-permissions --resume conv-acct2"
}

@test "start --resume refuses a conversation still running, and takes the newest of two items that list one (ar-2676)" {
  project game beta "$SANDBOX/repos/game"
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  mkdir -p "$HOME/.claude/sessions"
  printf '{"pid":%s,"sessionId":"conv-live"}' "$$" > "$HOME/.claude/sessions/$$.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default --session s1 \
    --cwd "$SANDBOX/repos/game" --resume conv-live
  assert_failure
  assert_output --partial 'conv-live is still running'

  CLAUDE_CODE_SESSION_ID=conv-two agent-queue add --project game --running --slug one "one" >/dev/null
  CLAUDE_CODE_SESSION_ID=conv-two agent-queue add --project game --running --slug two "two" >/dev/null
  touch -d '1 hour ago' "$(qitem running one)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default --session s2 \
    --cwd "$SANDBOX/repos/game" --resume conv-two
  assert_success
  assert_called "AGENT_QUEUE_ITEM=two "

  # A queue that cannot answer (none installed) resumes with no item.
  stub agent-queue 'echo "agent-queue: command not found" >&2; exit 127'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default --session s3 \
    --cwd "$SANDBOX/repos/game" --resume conv-two
  assert_success
  assert_called "-s s3 -c $SANDBOX/repos/game ${LAUNCH_ENV}env -u CLAUDE_CONFIG_DIR claude --permission-mode bypassPermissions --resume conv-two"
}

@test "start --resume --window makes the session when it is not there yet, named as asked" {
  project game beta "$SANDBOX/repos/game"
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server default --session dotfiles \
    --window crash --cwd "$SANDBOX/repos/game" --resume abc-123
  assert_success
  assert_called "new-session -d -P -F #{pane_id} -s dotfiles -n crash -c $SANDBOX/repos/game ${LAUNCH_ENV}env -u CLAUDE_CONFIG_DIR claude --permission-mode bypassPermissions --resume abc-123"
}

# 2026-11-21: a world restore made hub:dotfiles with an agent's window first, tagged the session, and
# Prefix+w showed every window of it [dispatch], the human's own included.
@test "start --resume --window of an agent item tags the window it opened, never the session" {
  project game beta "$SANDBOX/repos/game"
  started_item fix-crash lab:game-agent-9 run '' 'board:game:fix crash'
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --server default --session dotfiles \
    --window crash --cwd "$SANDBOX/repos/game" --resume abc-123 --item fix-crash
  assert_success
  assert_called 'tmux -L default set-option -w -t =dotfiles: @dispatch game: fix-crash'
  assert_not_called 'set-option -t =dotfiles: @dispatch'
  # Joined into the live session, the window still gets its own label.
  : > "$NOTES_FIXTURE/calls.log"
  printf 'dotfiles\n' > "$NOTES_FIXTURE/tmux.sessions.default"
  printf '%%42\n' > "$NOTES_FIXTURE/tmux.new_pane"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --server default --session dotfiles \
    --window crash --cwd "$SANDBOX/repos/game" --resume abc-123 --item fix-crash
  assert_success
  # The pane new-window opened, not =dotfiles: (the session's active window, maybe the human's).
  assert_called 'tmux -L default set-option -w -t %42 @dispatch game: fix-crash'
  assert_not_called 'set-option -t =dotfiles: @dispatch'
}

# ar-7240: one door from board to queue. `agent-queue add --row` without --running queues nothing and names
# this form, so a row is queued by its id through the same promote as the Board tab's Start (--raw).
@test "promote --row queues a row by its id as --raw does; an id not on the board, or both forms, is refused" {
  project game beta "$SANDBOX/repos/game"
  row game agent 'tidy the loader' '- [ ] tidy the loader <!-- id:gm-1 -->'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --agent --row GM-1
  assert_success
  [ -n "$(qitem queued gm-1)" ] || fail "gm-1 was not queued"
  # NEGATIVE CONTROL: an id the board does not have queues nothing.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile bnb --agent --row gm-9
  assert_failure
  assert_output --partial 'gm-9 is not on the game agent board'
  [ -z "$(qitem queued gm-9)" ] || fail "an id not on the board was queued"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --agent --row gm-1 --raw '- [ ] tidy the loader <!-- id:gm-1 -->'
  assert_failure 2
  assert_output --partial 'not both'
}
