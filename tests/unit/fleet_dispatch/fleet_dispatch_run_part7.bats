#!/usr/bin/env bats
# A part of fleet_dispatch_run.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 121 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'run'


@test "a routed tier-3 item goes to no other harness past the ceiling; pinned to a headless one, its brief stops at the PR" {
  route_ready
  srcs codex:ok:5 reserve:ok:20
  agent-queue add --project game --slug ci-first --priority urgent "ci: the runner retries a dead batch" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'queue item ci-first has no source with room it may run on: codex: tier 3 is past the unattended ceiling; claude: no account has room; lazer-reserve: tier 3 is past the unattended ceiling'
  [ -n "$(qitem queued ci-first)" ] || fail "a routed tier 3 item went to a headless harness"
  [ -n "$(qitem running fix-menu)" ] || fail "the Sonnet item behind it did not route"
  # Pinned to codex by the human, it starts PR-only: the merge waits on a review codex cannot run.
  agent-queue set ci-first agent=codex model=sol >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item ci-first on codex (sol), the harness it is pinned to'
  assert_called 'Read ~/.claude/skills/one-shot/SKILL.md and follow it with --pr-only'
  assert_called 'agent-queue move ci-first review'
  assert_not_called 'Run agent-land in the foreground'
  assert_not_called 'merges only behind the red-fix gate'
}


@test "a pinned item starts on its harness in a pass, logged under eval, whoever else has room" {
  route_ready
  acct main:ok
  srcs codex:ok:5
  agent-queue add --project game --slug canary-codex --agent codex --priority urgent "canary: fix the menu" >/dev/null
  agent-queue set canary-codex model=sol >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item canary-codex on codex (sol), the harness it is pinned to'
  assert_called 'model-lane log --item canary-codex --task canary: fix the menu --lane eval --by human --harness codex --picked sol --ran sol'
  f=$(qitem running canary-codex)
  assert_equal "$(qfield "$f" agent) $(qfield "$f" routed)" 'codex '
  # A pinned item with no model is skipped with the reason, never a failed start on every pass.
  agent-queue add --project game --slug canary-bare --agent codex --priority urgent "canary: fix the map" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'queue item canary-bare has no source with room it may run on: codex: the item names no model: for it'
  refute_output --partial 'could not start queue item canary-bare'
  assert_equal "$(item_state canary-bare)" queued
}


@test "a pinned item whose source has no room is skipped, and the claude item behind it starts" {
  route_ready
  acct main:ok
  srcs eval:reserve:1
  agent-queue add --project game --slug gw-first --agent opencode --priority urgent "Eval" >/dev/null
  agent-queue set gw-first model=qwen >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'queue item gw-first has no source with room it may run on: opencode: eval: inside its reserve'
  [ -n "$(qitem queued gw-first)" ] || fail "a pass started a pinned item with no room"
  [ -n "$(qitem running fix-menu)" ] || fail "the claude item behind it did not start"
}


@test "a pinned item whose model's route is spent, under a source with room, is skipped, never a failed start" {
  route_ready
  acct main:ok
  srcs eval:ok:1
  route_spent 'code (qwen-3-coder)' 'eval: the gateway refuses code (qwen-3-coder): its deployment budget of $2.85 per 5h is spent ($2.88)'
  agent-queue add --project game --slug gw-first --agent opencode --priority urgent "Eval" >/dev/null
  agent-queue set gw-first model=qwen >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'queue item gw-first has no source with room it may run on: opencode: eval: the gateway refuses code (qwen-3-coder)'
  refute_output --partial 'could not start queue item gw-first'
  assert_called 'claude-acct room --source eval --model code (qwen-3-coder)'
  [ -n "$(qitem queued gw-first)" ] || fail "a pass started a pinned item on a spent route"
  [ -n "$(qitem running fix-menu)" ] || fail "the claude item behind it did not start"
  assert_equal "$(outcome)" WORKED
}


@test "a run pass says one pass steps line naming the reap's steps and the pass's, which add up to its total (ar-6530)" {
  game_ready
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(grep -c 'pass steps: ' <<<"$output")" 1
  line=$(grep 'pass steps: ' <<<"$output")
  for step in 'reap wait' 'reap rows' 'reap jobs' 'reap settle-after' 'reap ask-held' 'reap landed' 'reap queued-merged' 'reap sessions' 'reap replays' 'reap orphans' \
      'reap held rows' 'reap answered gates' 'reap moved gates' 'reap plans' 'reap epics' scan gates triage \
      exits beside pace room asks preempt top-ups floors fill 'rest (1 started)' judge; do
    [[ "$line" == *"$step "[0-9]*s* ]] || fail "no $step step in: $line"
  done
  # The line is on stderr, which fleet-triage triage greps with TRIAGE_ERR_RE: a step name that matches it
  # files a false red (K0u6wr, "reap failed rows"). Step labels differ from their function names for this.
  err_re=$(sed -nE 's/^: "\$\{TRIAGE_ERR_RE:=([^}]*)\}".*/\1/p' "$REPO_ROOT/.local/src/fleet-bench/fleet-bench")
  [[ -n "$err_re" ]] || fail "could not read TRIAGE_ERR_RE's default from fleet-bench"
  ! grep -qiE -- "$err_re" <<<"$line" || fail "a step name matches fleet-bench's TRIAGE_ERR_RE: $line"
  sum=$(grep -oE '[0-9]+s(,|;)' <<<"$line" | tr -dc '0-9\n' | awk '{ n += $1 } END { print n + 0 }')
  total=$(sed -E 's/.*; ([0-9]+)s in all$/\1/' <<<"$line")
  # The marks telescope, so total - sum is only the process start before the pass: bounding it would time the runner.
  [ "$sum" -le "$total" ] || fail "the steps add to ${sum}s of ${total}s: $line"
}


# 2026-12-06: the skip exits ran before the starts and held every start of the 13:31 pass for 17 minutes.
@test "a pass takes its skip exits after its starts: the route step follows the starts' rest in its pass steps" {
  two_items
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  local steps; steps=$(grep -o 'pass steps: .*' <<<"$output") || fail "no pass steps line: $output"
  # exits_pass marks `exits` itself, so the mark proves it ran, and ran after the starts
  [[ $steps == *"rest ("*", exits "*", route "* ]] || fail "the exits did not run after the starts: $steps"
  # NEGATIVE CONTROL: no exits step ahead of the starts
  [[ $steps != *"exits "*"rest ("* ]] || fail "the exits ran before the starts: $steps"
}


@test "a run pass records its steps in the synced store, and a pass stopped by TERM records how far it got and exits 143 (ar-8757)" {
  game_ready
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  settled=$(tail -n 1 "$HOME/.local/state/agentctl/fleet-dispatch/passes.jsonl" | jq -r '[.outcome, .gate] | @tsv')
  # A stub the pass calls TERMs the pass's main shell, as systemd does at RuntimeMaxSec; the trap runs once the stub returns.
  # The main shell is the topmost ancestor running fleet-dispatch below bats, which the walk never passes.
  stub wt 'p=$PPID; top=; while [ "$p" -gt 1 ] && ! tr "\0" " " < /proc/$p/cmdline | grep -q bats-exec; do tr "\0" " " < /proc/$p/cmdline | grep -q "fleet-dispatch run" && top=$p; p=$(awk "{print \$4}" /proc/$p/stat); done; kill -TERM "${top:?no pass found}"; echo game-agent-2'
  agent-queue add --project game --slug second "fix the second crash" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_failure 143
  # Before the fix a stopped pass died naming no step, and its steps were lost with it.
  assert_output --partial 'pass stopped after '
  refute_output --partial 'pass steps: '
  log="$FLEET_DISPATCH_DIR/pass-steps.jsonl"
  # The finished pass, then the stopped one, stopped inside its starts: its steps end before the rest of the pass.
  assert_equal "$(jq -r '[.stopped, (.steps | test("reap wait [0-9]+s")), (.steps | test("rest \\(")), (.open >= 0 and .open <= .secs)] | @tsv' "$log")" $'false\ttrue\ttrue\ttrue\ntrue\ttrue\tfalse\ttrue'
  # The finished pass carries its last passes.jsonl outcome and gate, and its starts; the stopped one settled none (ar-10155).
  assert_equal "$(jq -r '[.outcome, (.gate // ""), .started] | @tsv' "$log")" "$settled"$'\t1\n\t\t0'
}


# ctl-hel1, 2026-12-17: passes stopped at the unit's deadline for hours with 205 items queued, and only the hub's red line said so.
@test "a second pass in a row stopped having started nothing pages the human high once, naming the holder, its slowest step and the pin back; a third pages no more (ar-10187)" {
  game_ready
  export FLEET_LEASE_STUB_HOMES="$FLEET_HOST ctl-hel1"
  stub agent-notify 'printf "agent-notify %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; while getopts "p:t:d:" o; do [ "$o" != t ] || printf "%s\n" "$OPTARG" > "$NOTES_FIXTURE/page.title"; done; shift $((OPTIND - 1)); printf "%s\n" "$*" > "$NOTES_FIXTURE/page.msg"'
  # The stub TERMs the pass's main shell inside its starts, as systemd does at RuntimeMaxSec (the ar-8757 case above).
  stub wt 'p=$PPID; top=; while [ "$p" -gt 1 ] && ! tr "\0" " " < /proc/$p/cmdline | grep -q bats-exec; do tr "\0" " " < /proc/$p/cmdline | grep -q "fleet-dispatch run" && top=$p; p=$(awk "{print \$4}" /proc/$p/stat); done; kill -TERM "${top:?no pass found}"; echo game-agent-2'
  log="$FLEET_DISPATCH_DIR/pass-steps.jsonl"; mkdir -p "$FLEET_DISPATCH_DIR"
  # NEGATIVE CONTROL: the first stopped pass of a streak pages nothing.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_failure 143
  assert_equal "$(jq -r '[.stopped, .started] | @tsv' "$log")" $'true\t0'
  assert_not_called 'agent-notify'
  # The second in a row pages once, high, under one key.
  agent-queue add --project game --slug second "fix the second crash" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_failure 143
  assert_equal "$(grep -c '^agent-notify -p high -d dispatch-passes-cut ' "$NOTES_FIXTURE/calls.log")" 1
  assert_equal "$(cat "$NOTES_FIXTURE/page.title")" "Dispatch is stuck on $FLEET_HOST: 2 passes in a row stopped"
  run cat "$NOTES_FIXTURE/page.msg"
  assert_output --regexp '^Nothing has started since [0-9]{2}:[0-9]{2}: each pass hit its deadline\. This one ran [0-9]+s, slowest step .+ [0-9]+s\. Move the lease: fleet-lease pin ctl-hel1$'
  # The page passes the page channel's lint (comms-standard rule 12).
  export COMMS_CHANNELS="$REPO_ROOT/.config/comms-lint/channels.toml"
  run "$REPO_ROOT/.local/bin/comms-lint" --channel page --priority high --title "$(cat "$NOTES_FIXTURE/page.title")" "$NOTES_FIXTURE/page.msg"
  assert_success
  # A third stopped pass in the same streak pages no more.
  agent-queue add --project game --slug third "fix the third crash" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_failure 143
  assert_equal "$(grep -c '^agent-notify' "$NOTES_FIXTURE/calls.log")" 1
}
