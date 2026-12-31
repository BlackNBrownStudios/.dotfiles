#!/usr/bin/env bats
# fleet-dispatch, `fill` and `start` by a brief, a row or a resume, and the model, account and launch line a start gets.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in common.bash beside it.

load 'common'


@test "fill promotes picks into the queue with no gate and starts nothing; --dry-run lists them" {
  game_ready
  stub fleet-presence 'echo "here 0 tmux"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill --dry-run
  assert_success
  assert_line --index 0 'ready     game (beta) human, board, fix crash on load, high: fix crash on load [board, #high, beta]'
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" 2>/dev/null)" ] || fail "fill --dry-run queued an item"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill
  assert_success
  assert_output --partial 'queued game: gm-1'
  [ -n "$(qitem queued gm-1)" ] || fail "not queued"
  assert_not_called 'wt new'
}


@test "fill by hand promotes every pick, one an area" {
  game_ready
  local a; for a in save menu audio; do
    row game human "fix crash on $a" "- [ ] fix crash on $a $T"
    verdict game human "fix crash on $a" dispatch S 1 "$a"
  done
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill
  assert_success
  assert_equal "$(ls "$AGENT_QUEUE_DIR/queued" | wc -l)" 4
}


# A row waits on no queue item (the file rule decides at the queue, ar-10415), so the sibling of a queued item is ready
# for the next fill, its PR or none; a pass still promotes one row an area.
@test "a pass promotes one row an area; the sibling of a queued board item is ready for the next fill, whether or not that item has an open PR" {
  game_ready
  row game human 'fix crash on save' "- [ ] fix crash on save $T"
  verdict game human 'fix crash on save' dispatch S 1 'fix crash on load'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill
  assert_success
  assert_equal "$(ls "$AGENT_QUEUE_DIR/queued" | wc -l)" 1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill --dry-run
  assert_output --partial 'fix crash on save'
  assert_output --partial 'ready'
  sed -i '0,/^---$/s//open_pr: o\/game#7\n---/' "$AGENT_QUEUE_DIR"/queued/*.md
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill --dry-run
  assert_output --partial 'ready'
}


# promote moves a human row it queues to the agent board, id kept (ar-7495), so a hand-back or drop lands there.
@test "a board item that ends failed or cancelled hands its row back once, recorded failed" {
  game_ready
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill
  grep -qF -- '- [/] fix crash on load' "$NOTES_FIXTURE/rows.game.agent" || fail "row not started"
  agent-queue drop gm-1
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
  # The record agent-queue's cancel_why (fleet close.rs) writes for drop --quote (an answered ask reads "(ask <id>)").
  agent-queue drop gm-1 --why "no fable (the human: 'CANCLE IT NOW')"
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
# The negative control, a plain drop at a terminal handing the row back, is "a board item that ends failed or cancelled" above.
@test "a board item a session cancelled as moot drops its row and is not started again; a plain drop from a session is refused" {
  game_ready
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill
  grep -qF -- '- [/] fix crash on load' "$NOTES_FIXTURE/rows.game.agent" || fail "row not started"
  # A session's plain drop would read as a run's end and hand the row back, so agent-queue refuses it.
  CLAUDE_CODE_SESSION_ID=sess-9 run agent-queue drop gm-1 --why "moot: the crash went with the loader rewrite"
  assert_failure; assert_output --partial "a plain drop hands that row back to run again"
  CLAUDE_CODE_SESSION_ID=sess-9 run agent-queue move gm-1 done --status cancelled --why "moot"
  assert_failure; assert_output --partial "return gm-1"
  [ "$(agent-queue show gm-1 --json | jq -r .state)" = queued ]
  CLAUDE_CODE_SESSION_ID=sess-9 agent-queue drop gm-1 --as moot --why "moot: the crash went with the loader rewrite"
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
  agent-queue drop gm-1 --why "parked (ask a1)"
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
    jq -cn '{project: "game", owner: "human", key: "gm-1", verdict: "failed", reason: "queue item ended failed", at: "2026-11-10T00:00:00Z"}' \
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
  f() { jq -cn --arg v "$1" '{project: "game", owner: "human", key: "fix crash on load", verdict: $v, reason: "t", at: "2026-11-10T00:00:00Z"}' >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"; }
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
  f() { jq -cn --arg k "$1" --arg r "$2" '{project: "game", owner: "agent", key: $k, verdict: "failed", reason: $r, at: "2026-11-10T00:00:00Z"}' >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"; }
  mkdir -p "$FLEET_DISPATCH_DIR"
  f gm-1 'queue item gm-1 ended failed, timeout'; f gm-1 'started 72h with no queue item'
  f gm-2 'queue item gm-2 ended failed'
  f gm-3 'x'; f gm-3 'y'
  sheet_asks
  # Verdicts that cannot be read are said and fail, never read as no held row (ar-10975); the next call asks.
  sed 's/^DISPATCH_FIX_TRIES=/DISPATCH_FIX_TRIE=/' "$REPO_ROOT/tests/fixtures/fleet-dispatch.conf" > "$SANDBOX/bad.conf"
  DISPATCH_CONF="$SANDBOX/bad.conf" run env -u DISPATCH_FIX_TRIES "$REPO_ROOT/.local/bin/fleet-dispatch" store failed-rows </dev/null
  assert_failure 1
  grep -q 'ask_failed_rows: the verdicts could not be read' "$FLEET_DISPATCH_JOURNAL" || fail "no log line"
  run dispatch_store failed-rows </dev/null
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
  run dispatch_store failed-rows </dev/null
  assert_output ''
  run grep -cE '^agent-ask post' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}


@test "ask_failed_rows: a sheet that does not post, or a row the board will not gate, keeps the hold, and a sheet left with no row is cancelled" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] fix(game): crash on load $T <!-- id:gm-1 -->"
  mkdir -p "$FLEET_DISPATCH_DIR"
  local i
  for i in 1 2; do jq -cn '{project: "game", owner: "agent", key: "gm-1", verdict: "failed", reason: "r", at: "2026-11-10T00:00:00Z"}' >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"; done
  stub agent-ask 'printf "%s\n" "agent-ask $*" >> "$NOTES_FIXTURE/calls.log"; exit 1'
  run dispatch_store failed-rows </dev/null
  assert_success
  assert_equal "$(judged_keys | awk -F'\t' '$4 == "*" { print $3 }')" 'gm-1'
  grep -q 'ask_failed_rows: game agent row gm-1 did not join its board.s decision sheet' "$FLEET_DISPATCH_JOURNAL" || fail "no log line"
  # a board that will not take the tag: the new sheet is cancelled, and the hold stays for the next reap to retry
  sheet_asks
  mv "$SANDBOX/bin/notes" "$SANDBOX/bin/notes-real"
  stub notes '[[ " $* " == *" tag "* ]] && exit 1; exec notes-real "$@"'
  run dispatch_store failed-rows </dev/null
  assert_success
  grep -q '^status: cancelled' "$HOME/.agent/asks/game/sheet1.md" || fail "sheet not cancelled: $(cat "$HOME/.agent/asks/game/sheet1.md")"
  assert_equal "$(judged_keys | awk -F'\t' '$4 == "*" { print $3 }')" 'gm-1'
  run jq -r 'select(.verdict == "cleared") | .key' "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  assert_output ''
  # an open sheet on the board: the gate goes on before the line, so a refused tag leaves no line on it
  row game agent gm-7 "- [ ] fix(game): on the sheet $T #ask/sheet9/line <!-- id:gm-7 -->"
  printf 'id: sheet9\nstatus: pending\nquestion: Decision sheet: x\ncontext: c - gm-7 (sheet): y\n' > "$HOME/.agent/asks/game/sheet9.md"
  : > "$NOTES_FIXTURE/calls.log"
  run dispatch_store failed-rows </dev/null
  assert_success
  run grep -E '^agent-ask post' "$NOTES_FIXTURE/calls.log"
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
  agent-queue set gm-3 row=game:gm-3 owner=agent pr=o/game#13 >/dev/null
  run agent-queue move gm-3 done --status failed
  assert_success
  mkdir -p "$FLEET_DISPATCH_DIR"
  local k
  for k in 'fix crash' 'fix crash' gm-3 gm-3; do jq -cn --arg k "$k" '{project: "game", owner: "agent", key: $k, verdict: "failed", reason: "r", at: "2026-11-10T00:00:00Z"}' >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"; done
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; case " $* " in *" 13 "*) echo "OPEN - h1 PASS MERGEABLE" ;; *) cat "$NOTES_FIXTURE/pr.state" ;; esac'
  stub agent-ask 'printf "%s\n" "agent-ask $*" >> "$NOTES_FIXTURE/calls.log"; [ "$1" = post ] && echo ask1; exit 0'
  run dispatch_store failed-rows </dev/null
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
  assert_line --index 0 'ready     game (beta) human, board, load, low: gm-5 [board, #low, beta]'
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
  start_locks_now
  mkdir -p "$FLEET_DISPATCH_DIR/.start"; exec 7>"$FLEET_DISPATCH_DIR/.start/fix-app.lock"; flock 7
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-app
  exec 7>&-
  assert_failure
  assert_output --partial 'another start of fix-app held its lock for 120s; fix-app stays queued'
  [ -n "$(qitem queued fix-app)" ] || fail "fix-app stays queued"
  assert_not_called 'wt new'
}


# 2026-12-05: one lock for every start (#812) held each start's wt new, so the fleet started one session a minute.
@test "a start of one queue item does not wait on a start of another" {
  two_items
  start_locks_now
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
# sys.rs no_inherit, with none of the start's descriptors past stderr.
@test "a start's wt new, which may start the tmux server, inherits no lock descriptor of the start and none of its START_ words" {
  two_items
  stub wt 'for f in /proc/$$/fd/*; do readlink "$f"; done > "$NOTES_FIXTURE/wt.fds"; env | grep "^START_" > "$NOTES_FIXTURE/wt.env"; echo game-agent-1'
  # Negative control: the probe sees a lock descriptor its caller passes down.
  mkdir -p "$FLEET_DISPATCH_DIR/.start"; exec 7>"$FLEET_DISPATCH_DIR/.start/fix-app.lock"
  wt >/dev/null; exec 7>&-
  grep -q '/\.start/fix-app\.lock$' "$NOTES_FIXTURE/wt.fds" || fail "the fd probe missed an inherited lock: $(cat "$NOTES_FIXTURE/wt.fds")"
  rm "$NOTES_FIXTURE/wt.fds"
  START_ORIGIN=run START_VERDICT='' START_PULL=round run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-app
  assert_success
  [ -s "$NOTES_FIXTURE/wt.fds" ] || fail "wt new never ran: $output"
  assert_equal "$(cat "$NOTES_FIXTURE/wt.env")" ''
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
  assert_called "systemd-run --user --scope --expand-environment=no --quiet --collect timeout --kill-after=5 600 wt new"
  [ -z "$(qitem queued fix-app)" ] || fail "fix-app should have left queued: $output"
  # The scope keeps sys.rs no_inherit's other half: none of the start's lock descriptors.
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

@test "a start whose brief cannot be built opens no session and leaves its item queued" {
  two_items
  # NEGATIVE CONTROL: with the brief's exit dropped, this opened a session with no task and marked the item running.
  echo '[]' > "$SANDBOX/kinds.json"
  DISPATCH_KINDS="$SANDBOX/kinds.json" run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-app
  assert_failure 1
  assert_output --partial 'could not build the brief of fix-app; it stays queued'
  assert_not_called 'new-session'
  [ -n "$(qitem queued fix-app)" ] || fail "fix-app stays queued"
  # With its registry back, the same item starts.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-app
  assert_success
  [ -n "$(qitem running fix-app)" ] || fail "fix-app is not running"
}

# --- start: the one launch path for every agent-started session --------------------------
# 2026-10-28: only `run` tagged @dispatch and kept a record, so restored and hand-launched
# sessions showed no [dispatch] and an agent tagged two by hand with set-option.

@test "start --brief claims the row, promotes it to an item, and starts that item on the agent world" {
  project game beta "$SANDBOX/repos/game"
  row game agent 'tidy the loader' '- [ ] tidy the loader'
  printf '/one-shot tidy the loader\n' > "$SANDBOX/brief.md"
  stub wt 'printf "%s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; printf "%s\n" "$WT_NEW_CMD" > "$NOTES_FIXTURE/cmd"; echo "game-agent-1"'
  AGENT_CALLER_FAKE='{"kind":"human","tool":"fleet-dispatch"}' run "$REPO_ROOT/.local/bin/fleet-dispatch" start --profile bnb --project game --agent \
    --row 'tidy the loader' --brief "$SANDBOX/brief.md"
  assert_success
  assert_output --partial 'started game-agent-1: game: gm-1'
  grep -qF -- '- [/] tidy the loader' "$NOTES_FIXTURE/rows.game.agent" || fail "row not claimed"
  assert_called "new --server lab --detach -c $SANDBOX/repos/game"
  assert_called 'tmux -L lab set-option -t =game-agent-1: @dispatch game: gm-1'
  f=$(qitem running gm-1)
  [ -n "$f" ] || fail "the row's item is not running"
  assert_equal "$(qfield "$f" session) $(qfield "$f" origin) $(qfield "$f" owner) $(qfield "$f" profile)" 'lab:game-agent-1 hand agent bnb'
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
  agent-queue drop gm-1 --why 'superseded' >/dev/null 2>&1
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
