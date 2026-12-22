#!/usr/bin/env bats
# fleet-shepherd pass (src/shepherd/ pass.rs, launch.rs, score.rs, ledger.rs): run and the scheduled pass in its tmux pane: the debounce, the run lock, the lease, scoring, the launcher and the log.
# fleet-shepherd is the scheduled shepherd's gate; every collaborator is a stub. The setup and stubs every fleet_shepherd_*.bats loads are in fleet_shepherd/common.bash.
# shard-seconds: 71 (share of fleet_shepherd.bats, 227.5 s in main run 46508954763; tests/shard.sh reads it until main's table lists this file)

load 'common'

# The real fleet-sessions, by path: the one on PATH is a stub here.
fleet-sessions-real() { "$REPO_ROOT/.local/bin/fleet-sessions" "$@"; }

outcome() { cat "$AGENTCTL_STATE_DIR/shepherd-test/last-outcome"; }

windows() { grep -c new-window "$HOME/tmux.calls"; }

# idle_pass: the running pass was handed nothing (its due count 0), so replacing it scores NOOP.
idle_pass() {
  awk -F'\t' -v OFS='\t' '{ $3 = 0; print }' "$FLEET_SHEPHERD_DIR/.pass" > "$FLEET_SHEPHERD_DIR/.pass.n0" &&
    mv "$FLEET_SHEPHERD_DIR/.pass.n0" "$FLEET_SHEPHERD_DIR/.pass"
}

# aged <minutes> [file] [column]: that ledger's time (.pass start by default) is that long ago.
aged() {
  local f="$FLEET_SHEPHERD_DIR/${2:-.pass}"
  awk -F'\t' -v t="$(date +%s)" -v m="$1" -v c="${3:-2}" 'BEGIN { OFS = FS } { $c = int(t - m * 60); print }' "$f" > "$HOME/p" && mv "$HOME/p" "$f"
}

@test "run with nothing due starts no pass, calls no model, and still refreshes the document" {
  doc "[$(row a WORKING false false)]"
  run "$SH" run
  assert_success
  assert_output 'shepherd-test: nothing due: no new pass'
  [ ! -e "$FLEET_SHEPHERD_DIR/.pass" ]
  [ ! -e "$HOME/tmux.calls" ] || assert_equal "$(starts)" 0
  [ ! -e "$HOME/run.args" ]
  assert_equal "$(outcome)" WORKED
  assert_equal "$(cat "$HOME/refresh.calls")" start
  [ ! -e "$HOME/sessions.calls" ]   # the one writer refreshes it, never a pass of the shepherd's own (ar-7540)
  [ ! -e "$HOME/pages" ]
  # Negative control: one line due starts the pass, and a pass given nothing to move is NOOP
  doc "[$(row a STALLED false false)]"
  run "$SH" run
  assert_output --partial 'started pass'
  local id; id="$(pass_id)"; live "$id" idle
  idle_pass
  run "$SH" run
  assert_success
  grep -qP "\t$id\tNOOP\t" "$FLEET_SHEPHERD_DIR/passes.tsv" || fail "$(cat "$FLEET_SHEPHERD_DIR/passes.tsv")"
}

@test "debounce: a line due within DEBOUNCE_MIN of the last pass waits for it, an urgent one does not, and a held line is not the last pass's miss" {
  agent_conf_set shepherd FLEET_SHEPHERD_DEBOUNCE_MIN 30
  doc "[$(row a NEEDS false false)]"
  "$SH" run >/dev/null
  local id; id="$(pass_id)"; live "$id" idle
  # the pass nudged a; b is new, not urgent, and the last pass started under 30 minutes ago
  doc "[$(row a NEEDS true true), $(row b NEEDS false false)]"
  run "$SH" run
  assert_success
  assert_output --partial '1 due, none urgent, last pass 0m ago: no new pass'
  assert_equal "$(pass_id)" "$id"
  assert_equal "$(starts)" 1
  # The pass start lands a minute after its tick, so the run one debounce later reads 29m: that
  # starts the pass (TICK_SLACK_MIN, 1), while 28m is still inside the debounce
  aged 28
  run "$SH" run
  assert_output --partial 'none urgent, last pass 28m ago'
  assert_equal "$(starts)" 1
  # b was held back, not handed: past the debounce it goes to the next pass plain, not as unhandled
  aged 29
  run "$SH" run
  assert_output --partial 'started pass'
  run prompt
  assert_line 'escalate NEEDS: b r-b; then: fleet-sessions escalate b "f-b"'
  refute_output --partial 'unhandled:'
  # the pass leaves b as it was: owed, but not urgent, so it waits for the debounce, and that wait is no streak
  live "$(pass_id)" idle
  local second; second="$(pass_id)"
  run "$SH" run
  assert_output --partial 'unhandled: escalate NEEDS: b r-b; then: fleet-sessions escalate b "f-b"'
  assert_output --partial 'none urgent'
  assert_equal "$(pass_id)" "$second"
  [ ! -e "$FLEET_SHEPHERD_DIR/.unhandled" ]
  # past the debounce the owed line starts a pass, and that check counts
  aged 31
  run "$SH" run
  assert_output --partial 'started pass'
  [ "$(pass_id)" != "$second" ]
  assert_equal "$(cut -f2 "$FLEET_SHEPHERD_DIR/.unhandled")" 1
  # a STALLED row is urgent too, however young the last pass, and so is each red the producers write
  live "$(pass_id)" idle
  doc "[$(row c STALLED false false)]"
  run "$SH" run
  assert_output --partial 'started pass'
  assert_equal "$(starts)" 4
  live "$(pass_id)" idle; idle_pass
  doc "[$(row c STALLED true true)]" '[{"repo":"r1","reason":"ci red","escalated":false}]'
  run "$SH" run
  assert_output --partial 'nightly red: r1'
  assert_output --partial 'started pass'
  assert_equal "$(starts)" 5
  live "$(pass_id)" idle; idle_pass
  doc "[]"
  STUB_VERDICT=HOLD run "$SH" run
  assert_output --partial 'pace: machine reads HOLD with no hold set'
  assert_output --partial 'started pass'
  assert_equal "$(starts)" 6
  # Negative control: another pace: line (a hold left set on a CLEAR machine) still waits for the debounce
  live "$(pass_id)" idle; idle_pass
  STUB_HOLDS=$'unity\tx' run "$SH" run
  assert_output --partial 'pace: hold unity while the machine reads CLEAR'
  assert_output --partial 'none urgent'
  assert_equal "$(starts)" 6
}

@test "a settled fleet pages once, and work coming back re-arms the page" {
  doc "[$(row a NEEDS false true)]"
  # Home's Only you figure, which hub-core counts: the shepherd prints it and filters nothing
  export STUB_ONLY_YOU=1
  "$SH" run
  "$SH" run
  run cat "$HOME/pages"
  assert_output '-p normal -t shepherd -r file:'"$FLEET_SHEPHERD_DIR"'/log.md fleet settled: 1 need you; rundown in '"$FLEET_SHEPHERD_DIR"'/log.md'
  [ "$(wc -l < "$HOME/pages")" -eq 1 ] || { cat "$HOME/pages"; false; }
  # work coming back is the Sessions card's Working part rising, which hub-core counts
  doc "[$(row a WORKING false false)]"
  export STUB_WORKING=1
  "$SH" run
  [ ! -e "$FLEET_SHEPHERD_DIR/.settled" ]
}

# Negative control: a Working figure hub cannot give is not a quiet fleet, whatever the state document says.
@test "no settled page while the Working figure cannot be read" {
  doc "[$(row a NEEDS false true)]"
  export STUB_WORKING=unread
  "$SH" run
  [ ! -s "$HOME/pages" ] || { cat "$HOME/pages"; false; }
}

@test "a settled page says ? when Home's Only you figure cannot be read, never 0" {
  doc "[$(row a NEEDS false true)]"
  export STUB_ONLY_YOU=unread
  "$SH" run
  run cat "$HOME/pages"
  assert_output --partial 'fleet settled: ? need you'
}

@test "the pass runs the skill the conf names, and a conf naming none starts no pass" {
  doc "[$(row a STALLED false false)]"
  STUB_SKILL=fleet-chief run "$SH" run
  assert_success
  run prompt
  assert_line '/fleet-chief pass'
  refute_output --partial '/fleet-lead'
  # a conf naming none fails the run before the live pass is replaced
  local id; id="$(pass_id)"
  STUB_SKILL= run "$SH" run
  assert_output --partial 'no SKILL= in the'
  assert_equal "$(pass_id)" "$id"
  assert_equal "$(outcome)" FAILED
}

@test "run starts a pass in window shepherd of session hub on the hub server, as the runner, and does not wait for it" {
  doc "[$(row a STALLED false false)]"
  run "$SH" run
  assert_success
  assert_output --partial 'started pass'
  local id; id="$(pass_id)"
  [[ "$id" =~ ^[0-9a-f-]{36}$ ]] || fail "no pass id recorded: '$id'"
  grep -qxF -- "-L hub new-window -d -P -F #{pane_id} -t =hub: -n shepherd -c $HOME/.dotfiles bash $(printf %q "$FLEET_SHEPHERD_DIR/.pass.sh")" "$HOME/tmux.calls" ||
    fail "$(cat "$HOME/tmux.calls")"
  assert_equal "$(cut -f4 "$FLEET_SHEPHERD_DIR/.pass")" %9
  # labelled shepherd, so fleet-sessions and the sessions feed list the pass but count it nowhere
  assert_equal "$(cat "$FLEET_SHEPHERD_DIR/labels/$id" | paste -sd' ')" 'manual shepherd'
  grep -qxF -- 'trust hub %9 bypass permissions on' "$HOME/trust.calls"
  grep -qE -- '^-L hub set-option -p -t %9 @shepherd [0-9]+$' "$HOME/tmux.calls"
  grep -qxF -- "report --name shepherd-test item=pass ${id:0:8}: tmux -L hub attach -t hub:shepherd" "$HOME/agentctl.calls"
  # the session exists, so nothing creates it, and a run never closes a session
  [ ! -e "$HOME/tmx.calls" ]
  run grep -c kill-session "$HOME/tmux.calls"
  assert_output 0
  assert_equal "$(outcome)" WORKED
  # The launcher: the observe role, the pass's own session id, the due lines, the runner's lease.
  run prompt
  assert_line '/fleet-lead pass'
  assert_line 'Roles due: shepherd'
  assert_line 'nudge STALLED: a f-a'
  run cat "$HOME/run.args"
  assert_line --index 0 --role
  assert_line --index 1 observe
  assert_line --index 2 --session-id
  assert_line --index 3 "$id"
  refute_output --partial --max-turns
  assert_equal "$(cat "$HOME/run.env")" "holder=runner account=$HOME/.claude-acct2"
}

@test "run says so and does not wait on the pass pane when the harness map states no ready for claude" {
  doc "[$(row a STALLED false false)]"
  echo '{"harnesses": {"claude": {}}}' > "$HOME/.config/agentctl/harnesses.json"
  run "$SH" run
  assert_success
  assert_output --partial "the pass pane is not waited on, claude's ready is unknown: it states no ready"
  [ ! -e "$HOME/trust.calls" ] || fail "trust ran with no ready to wait for: $(cat "$HOME/trust.calls")"
}

@test "a run while another holds the run lock starts nothing and touches no tmux; with the lock free it starts a pass" {
  doc "[$(row a STALLED false false)]"
  # flock holds the lock while the run inside it runs, so that run is the second one.
  run flock -n "$FLEET_SHEPHERD_DIR/.run.lock" "$SH" run
  assert_success
  assert_output --partial 'a run or a check holds the run lock now: no second pass'
  [ ! -e "$HOME/tmux.calls" ]
  [ ! -e "$FLEET_SHEPHERD_DIR/.pass" ]
  # Negative control: the lock free, the same run starts one.
  run "$SH" run
  assert_success
  assert_output --partial 'started pass'
}

@test "a check while a run holds the run lock waits for it, and past FLEET_SHEPHERD_CHECK_WAIT exits 75 having sampled nothing" {
  doc "[$(row a STALLED false false)]"
  mkdir -p "$FLEET_SHEPHERD_DIR"
  # flock holds the lock while the check inside it runs, as a run would.
  FLEET_SHEPHERD_CHECK_WAIT=0 run flock -n "$FLEET_SHEPHERD_DIR/.run.lock" "$SH" check
  [ "$status" -eq 75 ]
  assert_output 'shepherd-test: a run held the run lock past 0s: no check; run it again once that run ends'
  [ ! -e "$FLEET_SHEPHERD_DIR/.due" ]
  # Negative control: the lock free, the same check samples and prints what is due.
  run checked
  assert_success
  assert_output 'nudge STALLED: a f-a'
  [ -e "$FLEET_SHEPHERD_DIR/.due" ]
}

@test "no world declares the session: run stops and says so, and touches no tmux" {
  STUB_NO_WORLD=1 run "$REPO_ROOT/.local/bin/fleet-shepherd" run
  assert_failure
  assert_output --partial 'no world declares session hub'
  [ ! -e "$HOME/tmux.calls" ] || fail "called tmux with no server: $(cat "$HOME/tmux.calls")"
}

@test "with no hub session the world's own tmx ensure makes it, and with no tmux server it gets a scope of its own" {
  doc "[$(row a STALLED false false)]"
  STUB_TMUX_FAIL='has-session' run "$SH" run
  assert_success
  assert_equal "$(cat "$HOME/tmx.calls")" 'ensure hub hub'
  grep -q -- "-L hub new-window -d -P -F #{pane_id} -t =hub: -n shepherd -c $HOME/.dotfiles bash" "$HOME/tmux.calls"
  [ ! -e "$HOME/systemd-run.calls" ]
  rm "$FLEET_SHEPHERD_DIR/.pass"
  # The server starts on the user manager's environment, not the runner's, so no session it makes
  # reads as the shepherd; a value systemd prints escaped is left out.
  stub systemctl "printf '%s\n' HOME=/h PATH=/p \"ESC=\\\$'a\\\\nb'\""
  STUB_TMUX_FAIL='has-session|list-sessions' AGENTCTL_NAME=shepherd run "$SH" run
  assert_success
  assert_equal "$(cat "$HOME/systemd-run.calls")" "--user --scope --quiet env -i HOME=/h PATH=/p $SANDBOX/bin/tmx ensure hub hub"
  # With no user manager to read, it says so and starts nothing, never a server on the runner's env
  rm "$HOME/systemd-run.calls" "$FLEET_SHEPHERD_DIR/.pass"
  stub systemctl 'exit 1'
  STUB_TMUX_FAIL='has-session|list-sessions' run "$SH" run
  assert_output --partial 'no user manager environment'
  [ ! -e "$HOME/systemd-run.calls" ]
}

@test "a pass recorded in a window of session dotfiles, with no pane on record, is found by the registry and closed there" {
  doc "[$(row a STALLED false false)]"
  local old=11111111-2222-3333-4444-555555555555
  printf '%s\t%s\t1\tdotfiles:shepherd\n' "$old" "$(date +%s)" > "$FLEET_SHEPHERD_DIR/.pass"
  live "$old" idle 'dotfiles:@298.%304'
  export STUB_PANES='%304\tdotfiles\t4\tshepherd\t0\n'
  run "$SH" run
  # outside the pass session its pane closes, and the new pass gets the one pass window
  grep -qxF -- '-L hub kill-pane -t %304' "$HOME/tmux.calls"
  assert_equal "$(windows)" 1
  run grep -cE 'kill-session|kill-window|respawn-pane' "$HOME/tmux.calls"
  assert_output 0
}

@test "a registry entry naming another server's pane is not the pass; a shell left in a gone pass's pane is not touched" {
  doc "[$(row a STALLED false false)]"
  local old=11111111-2222-3333-4444-555555555555
  printf '%s\t%s\t1\t%%7\n' "$old" "$(date +%s)" > "$FLEET_SHEPHERD_DIR/.pass"
  # pane ids are per server: %7 here is someone else's, in session work
  live "$old" idle 'other:@1.%7'
  STUB_PANES='%7\twork\t1\tvim\t0\n' run "$SH" run
  # the recorded pane is the fallback, and it matched outside the pass session, so it closes there
  grep -qxF -- '-L hub kill-pane -t %7' "$HOME/tmux.calls"
  : > "$HOME/tmux.calls"; gone
  STUB_PANES='%9\thub\t2\tshepherd\t0\n' run "$SH" run
  run grep -cE 'kill-pane|respawn-pane' "$HOME/tmux.calls"
  assert_output 0
  assert_equal "$(windows)" 1
  # Negative control: the same pane dead is the pass's leftover, and the next pass takes it.
  : > "$HOME/tmux.calls"
  STUB_PANES='%9\thub\t2\tshepherd\t1\n' run "$SH" run
  grep -qxF -- "-L hub respawn-pane -k -t %9 -c $HOME/.dotfiles bash $(printf %q "$FLEET_SHEPHERD_DIR/.pass.sh")" "$HOME/tmux.calls"
  assert_equal "$(windows)" 0
}

@test "check prints the skill and section under each due line; the prompt gives the path to read" {
  doc "[$(row a STALLED false false)]"
  STUB_HOLDS=$'unity\t2026\tme\twhy' run "$SH" check
  assert_line 'nudge STALLED: a f-a'
  assert_line '  -> shepherd (~/.claude/skills/shepherd/SKILL.md), "Verb: nudge"'
  assert_line '  -> fleet-pace (~/.claude/skills/fleet-pace/SKILL.md), "Pace check"'
  STUB_HOLDS=$'unity\t2026\tme\twhy' run "$SH" run
  run prompt
  assert_line '  shepherd: ~/.claude/skills/shepherd/SKILL.md, "Verb: nudge"'
  assert_line '  fleet-pace: ~/.claude/skills/fleet-pace/SKILL.md, "Pace check"'
}

@test "the pass prompt names only the role skills its due lines need" {
  doc "[$(row a STALLED false false)]"
  STUB_HOLDS=$'unity\t2026\tme\twhy' run "$SH" run
  run prompt
  assert_line 'Roles due: shepherd, fleet-pace'
  # Negative control: a pace line alone loads no shepherd, and infra alone loads no role.
  doc "[$(row a WORKING false false)]"
  STUB_HOLDS=$'unity\t2026\tme\twhy' run "$SH" run
  run prompt
  assert_line 'Roles due: fleet-pace'
  STUB_K3S='[{"metric":{"component":"nodes"},"value":[0,"1"]}]' run "$SH" run
  run prompt
  assert_line 'Roles due: none'
  # A starved queue loads fleet-dispatch for its self-heal; any other watch stays fleet-lead's own.
  STUB_TRIPPED='queue-starved\thigh\n' run "$SH" run
  run prompt
  assert_line 'Roles due: fleet-dispatch'
  STUB_TRIPPED='home-k3s-node-disk\turgent\n' run "$SH" run
  run prompt
  assert_line 'Roles due: none'
}

@test "a pass mid-sweep with nobody talking to it: the run starts nothing; past the limit it is STALLED and replaced" {
  doc "[$(row a STALLED false false)]"
  "$SH" run
  local id new; id="$(pass_id)"
  live "$id" busy
  run "$SH" run
  assert_success
  assert_output --partial "pass ${id:0:8} is mid-sweep (busy, 0m) and nobody is talking to it: no new pass"
  # one pass, still holding the lease, and nothing counted against it
  assert_equal "$(starts)" 1
  assert_equal "$(pass_id)" "$id"
  assert_equal "$(cut -d' ' -f3 "$FLEET_SHEPHERD_DIR/.lease")" "$id"
  [ ! -e "$FLEET_SHEPHERD_DIR/.unhandled" ]
  assert_equal "$(outcome)" WORKED
  live "$id" waiting
  run "$SH" run
  assert_success
  assert_equal "$(starts)" 1
  # Negative control: past the working limit it is closed STALLED and replaced.
  aged 31
  run "$SH" run
  assert_failure
  assert_equal "$(starts)" 2
  new="$(pass_id)"
  [ "$new" != "$id" ]
  assert_equal "$(outcome)" STALLED
  assert_output --partial "STALLED pass ${id:0:8}: 1 due, 31m, still waiting, replaced"
  grep -qP "\t$id\tSTALLED\tpass ${id:0:8}: 1 due, 31m, still waiting, replaced\t" "$FLEET_SHEPHERD_DIR/passes.tsv" ||
    fail "$(cat "$FLEET_SHEPHERD_DIR/passes.tsv")"
  grep -qxF -- "report --name shepherd-test item=pass ${new:0:8}: tmux -L hub attach -t hub:shepherd" "$HOME/agentctl.calls"
}

@test "a run that stands down for a busy pass or the human still types the close of a close-now row, and no other (ar-3808)" {
  doc "[$(row a STALLED false false)]"
  "$SH" run
  local id; id="$(pass_id)"
  doc "[$(crow 1 DONE now), $(crow 2 DONE keep), $(crow 3 DONE now '{"close_sent":true}')]"
  # Pass mid-sweep: no new pass, but row 1 is typed its close and the keep row is not.
  live "$id" busy
  : > "$HOME/panel.calls"
  STUB_PANE="$IDLE" run "$SH" run
  assert_success
  assert_output --partial 'is mid-sweep'
  assert_equal "$(starts)" 1
  run typed
  assert_line 'send --wait 0 --pane lab/%1 /wind-down auto'
  [ "$(typed | wc -l)" = 1 ]
  refute_line --partial 'lab/%2'
  refute_line --partial 'lab/%3'
  # The human talking to the pass is the other early return; a fresh claim is typed once for good.
  rm -f "$FLEET_SHEPHERD_DIR/.closed/1"
  said "$id" human "$(ago 20)" '/fleet-lead pass'
  said "$id" assistant "$(ago 19)" 'swept the fleet'
  said "$id" human "$(ago 10)" 'why is agent-47 stalled?'
  said "$id" assistant "$(ago 9)" 'looking at it'
  said "$id" human "$(ago 1)" 'and the NEEDS rows?'
  export STUB_PANES='%5\thub\t3\tshepherd\t0\n'
  live "$id" busy 'hub:@3.%5'
  aged 40
  : > "$HOME/panel.calls"
  STUB_PANE="$IDLE" run "$SH" run
  assert_output --partial 'the human is talking to pass'
  assert_equal "$(starts)" 1
  run typed
  assert_line 'send --wait 0 --pane lab/%1 /wind-down auto'
  # Negative control: a pane that is not an idle prompt is typed nothing on that run too.
  rm -f "$FLEET_SHEPHERD_DIR/.closed/1"
  : > "$HOME/panel.calls"
  STUB_PANE=$'working\nesc to interrupt' run "$SH" run
  [ ! -s "$HOME/panel.calls" ]
}

@test "a lease holder mid-sweep that the runner did not start stands the run down too; idle, it does not" {
  doc "[$(row a STALLED false false)]"
  printf 'interactive %s sid-h\n' "$(ago 5)" > "$FLEET_SHEPHERD_DIR/.lease"
  live sid-h busy
  run "$SH" run
  assert_success
  assert_output --partial 'pass sid-h is mid-sweep (busy, 5m)'
  [ ! -e "$HOME/tmux.calls" ] || assert_equal "$(starts)" 0
  live sid-h idle
  run "$SH" run
  assert_success
  assert_equal "$(starts)" 1
  assert_equal "$(cut -d' ' -f1,3 "$FLEET_SHEPHERD_DIR/.lease")" "runner $(pass_id)"
}

@test "only the pass holding the lease acts: the replaced pass's lease, skip, log, mark and escalate refuse" {
  doc "[$(row a STALLED false false)]"
  "$SH" run
  local old new lease
  old="$(pass_id)"
  live "$old" idle
  run "$SH" run
  new="$(pass_id)"
  [ "$new" != "$old" ]
  # the lease names the new pass from the moment it is started, before its claude registers
  assert_equal "$(cut -d' ' -f1,3 "$FLEET_SHEPHERD_DIR/.lease")" "runner $new"
  lease="$(cat "$FLEET_SHEPHERD_DIR/.lease")"
  local v
  for v in holds lease 'skip|nudge STALLED: a f-a|left it' 'log|nudged a'; do
    IFS='|' read -r -a argv <<<"$v"
    CLAUDE_CODE_SESSION_ID="$old" run "$SH" "${argv[@]}"
    assert_failure 3
    assert_output --partial "refused: pass ${new:0:8} holds the shepherd lease"
  done
  for v in mark escalate; do
    CLAUDE_CODE_SESSION_ID="$old" run fleet-sessions-real "$v" sid-9 'DONE f'
    assert_failure 3
  done
  [ ! -e "$FLEET_SHEPHERD_DIR/sid-9" ]
  [ ! -e "$FLEET_SHEPHERD_DIR/log.md" ]
  [ ! -s "$FLEET_SHEPHERD_DIR/.skipped" ]
  assert_equal "$(cat "$FLEET_SHEPHERD_DIR/.lease")" "$lease"
  # the holder acts, and so does a shell outside claude
  live "$new" busy
  CLAUDE_CODE_SESSION_ID="$new" run "$SH" skip 'nudge STALLED: a f-a' 'left it'
  assert_success
  CLAUDE_CODE_SESSION_ID="$new" run fleet-sessions-real mark sid-9 'DONE f'
  assert_success
  assert_equal "$(sed -n 's/^fact: //p' "$FLEET_SHEPHERD_DIR/sid-9")" 'DONE f'
  run "$SH" log 'from a shell'
  assert_success
  # Negative control: once the holder is gone and its lease window has passed, nobody holds it.
  gone
  CLAUDE_CODE_SESSION_ID="$old" run "$SH" holds
  assert_failure 3
  printf 'runner %s %s\n' "$(ago 31)" "$new" > "$FLEET_SHEPHERD_DIR/.lease"
  CLAUDE_CODE_SESSION_ID="$old" run "$SH" holds
  assert_success
}

@test "a finished pass is scored by its log: WORKED when it logged a move, STALLED when not or when it planned (ar-646)" {
  doc "[$(row a STALLED false false)]"
  "$SH" run
  local id; id="$(pass_id)"
  live "$id" idle
  echo "- 10:00 UTC 11-04: nudged a" >> "$FLEET_SHEPHERD_DIR/log.md"
  run "$SH" run
  assert_success
  assert_output --partial "WORKED pass ${id:0:8}: 1 due"
  assert_equal "$(outcome)" WORKED
  [ ! -e "$FLEET_SHEPHERD_DIR/labels/$id" ]
  # Negative controls: the next pass ends without logging, and the one after logs but planned.
  id="$(pass_id)"; gone
  run "$SH" run
  assert_failure
  assert_equal "$(outcome)" STALLED
  id="$(pass_id)"
  echo "- 10:30 UTC 11-04: nudged a" >> "$FLEET_SHEPHERD_DIR/log.md"
  used "$id" ExitPlanMode
  run "$SH" run
  assert_failure
  assert_equal "$(cut -f3 "$FLEET_SHEPHERD_DIR/passes.tsv" | paste -sd' ')" 'WORKED STALLED STALLED'
  # A pass that logged its move and reported a session's plan waiting on the human did work: the
  # plan phrases describe the session, not the pass (ar-646, pass 5416cf0e).
  id="$(pass_id)"
  echo "- 11:00 UTC 11-04: escalated a" >> "$FLEET_SHEPHERD_DIR/log.md"
  said "$id" assistant "$(date +%s)" "Escalated: hub/dotfiles:1, plan awaiting your approval. The plan above is ready for your approval."
  run "$SH" run
  assert_success
  # A report line that is only the tool's name is prose, not the call.
  id="$(pass_id)"
  echo "- 11:30 UTC 11-04: escalated a" >> "$FLEET_SHEPHERD_DIR/log.md"
  said "$id" assistant "$(date +%s)" $'The session is stuck at:\nExitPlanMode'
  run "$SH" run
  assert_success
  # A report quoting another session's ask is not the pass asking: only its last text block is.
  id="$(pass_id)"
  echo "- 11:45 UTC 11-04: nudged a" >> "$FLEET_SHEPHERD_DIR/log.md"
  said "$id" assistant "$(date +%s)" 'hub/dotfiles:2 sits on "Would you like me to proceed?"'
  said "$id" assistant "$(date +%s)" "Nudged hub/dotfiles:2."
  run "$SH" run
  assert_success
  # Negative controls: the same report with no move logged, and a move then the pass asking leave.
  id="$(pass_id)"
  said "$id" assistant "$(date +%s)" "hub/dotfiles:1 has a plan awaiting your approval."
  run "$SH" run
  assert_failure
  id="$(pass_id)"
  echo "- 12:00 UTC 11-04: nudged a" >> "$FLEET_SHEPHERD_DIR/log.md"
  said "$id" assistant "$(date +%s)" "I drafted a change to the brief. Would you like me to proceed?"
  run "$SH" run
  assert_failure
  assert_equal "$(cut -f3 "$FLEET_SHEPHERD_DIR/passes.tsv" | paste -sd' ')" 'WORKED STALLED STALLED WORKED WORKED WORKED STALLED STALLED'
}

@test "the human talking to a pass: no new pass while it answers or is young; then the next takes its pane, with the conversation" {
  doc "[$(row a STALLED false false)]"
  "$SH" run
  local id new; id="$(pass_id)"
  said "$id" human "$(ago 20)" '/fleet-lead pass'
  said "$id" assistant "$(ago 19)" 'swept the fleet'
  said "$id" human "$(ago 10)" 'why is agent-47 stalled?'
  said "$id" assistant "$(ago 9)" 'looking at it'
  said "$id" assistant "$(ago 8)" 'it waits on CI'
  said "$id" human "$(ago 1)" 'and the NEEDS rows?'
  export STUB_PANES='%5\thub\t3\tshepherd\t0\n'
  # answering, past the working limit: the run starts nothing and types nothing
  live "$id" busy 'hub:@3.%5'
  aged 40
  : > "$HOME/tmux.calls"
  run "$SH" run
  assert_success
  assert_output --partial "the human is talking to pass ${id:0:8} (busy, 40m): no new pass"
  assert_equal "$(pass_id)" "$id"
  run grep -cE 'new-window|respawn-pane|send-keys|kill-' "$HOME/tmux.calls"
  assert_output 0
  # idle and young: still theirs
  live "$id" idle 'hub:@3.%5'
  aged 10
  run "$SH" run
  assert_output --partial "the human is talking to pass ${id:0:8} (idle, 10m): no new pass"
  assert_equal "$(pass_id)" "$id"
  # Negative control: idle past the limit, it is replaced in its own pane, never a new window.
  echo '- told the human why agent-47 waits' >> "$FLEET_SHEPHERD_DIR/log.md"
  aged 31
  run "$SH" run
  assert_success
  new="$(pass_id)"
  [ "$new" != "$id" ]
  grep -qxF -- "-L hub respawn-pane -k -t %5 -c $HOME/.dotfiles bash $(printf %q "$FLEET_SHEPHERD_DIR/.pass.sh")" "$HOME/tmux.calls"
  run grep -cE 'new-window|send-keys -t %5 -l|rename-window|kill-' "$HOME/tmux.calls"
  assert_output 0
  assert_equal "$(cut -f4 "$FLEET_SHEPHERD_DIR/.pass")" %5
  assert_equal "$(outcome)" WORKED
  local hand="$FLEET_SHEPHERD_DIR/.handover-$new"
  run prompt
  assert_line "Handover: $hand"
  run cat "$hand"
  assert_line "# Pass ${id:0:8}"
  assert_line 'why is agent-47 stalled?'
  assert_line 'it waits on CI'
  assert_line 'and the NEEDS rows?'
  refute_output --partial 'looking at it'
  refute_output --partial '/fleet-lead pass'
  refute_output --partial 'swept the fleet'
  # The next pass nobody talked to hands nothing on, and the handover file goes with its pass.
  live "$new" idle 'hub:@3.%5'
  echo '- answered the human' >> "$FLEET_SHEPHERD_DIR/log.md"
  run "$SH" run
  assert_success
  run prompt
  refute_output --partial Handover
  [ ! -e "$hand" ] || fail "the handover file outlived its pass"
}

@test "a pass nobody talked to hands nothing over; its own prompt is not the human, and a later turn is" {
  doc "[$(row a STALLED false false)]"
  "$SH" run
  local id; id="$(pass_id)"
  said "$id" human "$(ago 2)" '/fleet-lead pass'
  said "$id" assistant "$(ago 1)" 'swept the fleet'
  live "$id" idle
  run "$SH" run
  run prompt
  refute_output --partial Handover
  # Negative control: the human reached the next pass, which is idle past the limit, so it hands over.
  id="$(pass_id)"
  said "$id" human "$(ago 2)" '/fleet-lead pass'
  said "$id" human "$(( $(date +%s) - 5 ))" 'are you there?'
  live "$id" idle
  aged 31
  run "$SH" run
  run prompt
  assert_line --partial 'Handover: '
  run cat "$FLEET_SHEPHERD_DIR/.handover-$(pass_id)"
  assert_line 'are you there?'
}

@test "a pass with only its own prompt is not talked to, even just after local midnight" {
  # `date -d ""` is midnight today, so an empty last human turn once read as the human talking.
  local s=$(( $(date -u +%s) % 86400 - 60 ))
  (( s >= 0 )) || s=$(( s + 86400 ))
  export TZ="TST+$(( s / 3600 )):$(( s % 3600 / 60 )):$(( s % 60 ))"
  [ "$(date +%H:%M)" = 00:01 ] || fail "TZ pin missed: $(date)"
  doc "[$(row a STALLED false false)]"
  "$SH" run
  local id; id="$(pass_id)"
  said "$id" human "$(ago 4)" '/fleet-lead pass'
  live "$id" busy
  run "$SH" run
  assert_output --partial 'nobody is talking to it: no new pass'
}

@test "the pass launcher carries the conf's budget caps, so agentctl-run in the pane holds it to them, not the default" {
  doc "[$(row a STALLED false false)]"
  BUDGET_CALL_USD=5 BUDGET_DAY_USD=100 MAX_CALLS_HOUR=8 run "$SH" run
  assert_success
  grep -qxF 'export BUDGET_DAY_USD=100' "$FLEET_SHEPHERD_DIR/.pass.sh"
  grep -qxF 'export BUDGET_CALL_USD=5' "$FLEET_SHEPHERD_DIR/.pass.sh"
  grep -qxF 'export MAX_CALLS_HOUR=8' "$FLEET_SHEPHERD_DIR/.pass.sh"
}

@test "the pass launcher carries the runner's live ssh agent, so a pass reaches a fleet worker whatever the hub session's environment holds" {
  doc "[$(row a STALLED false false)]"
  local sock="$BATS_TEST_TMPDIR/agent.sock"
  python3 -c 'import socket, sys; socket.socket(socket.AF_UNIX).bind(sys.argv[1])' "$sock"
  SSH_AUTH_SOCK="$sock" run "$SH" run
  assert_success
  grep -qxF "export SSH_AUTH_SOCK=$(printf %q "$sock")" "$FLEET_SHEPHERD_DIR/.pass.sh"
  # negative controls: no agent, or a dead one, writes no export over the pane's own
  local dead
  for dead in "" "$BATS_TEST_TMPDIR/gone.sock"; do
    rm -f "$FLEET_SHEPHERD_DIR/.pass.sh" "$FLEET_SHEPHERD_DIR/.pass"
    SSH_AUTH_SOCK="$dead" "$SH" run
    [ -f "$FLEET_SHEPHERD_DIR/.pass.sh" ]
    ! grep -q 'SSH_AUTH_SOCK' "$FLEET_SHEPHERD_DIR/.pass.sh" || fail "a ${dead:-missing} agent was exported"
  done
}

@test "a pass runs agentctl-run under claude-telemetry.sh's environment, and without it where the file is not deployed" {
  doc "[$(row a STALLED false false)]"
  run "$SH" run
  run tail -n 1 "$FLEET_SHEPHERD_DIR/.pass.sh"
  assert_output --regexp '^exec agentctl-run '
  mkdir -p "$HOME/.config/shared-hooks"
  printf 'echo "$1" > "$HOME/telemetry.verb"; exec "${@:2}"\n' > "$HOME/.config/shared-hooks/claude-telemetry.sh"
  idle_pass; doc "[$(row b STALLED false false)]"
  run "$SH" run
  run tail -n 1 "$FLEET_SHEPHERD_DIR/.pass.sh"
  assert_output --regexp '^exec bash [^ ]*/claude-telemetry\.sh exec agentctl-run '
  prompt >/dev/null
  assert_equal "$(cat "$HOME/telemetry.verb")" exec
  assert_equal "$(grep -c 'holder=runner' "$HOME/run.env")" 1
  # A file older than its verbs exits 0 having run nothing: the pass still starts, without it.
  echo 'export A=1' > "$HOME/.config/shared-hooks/claude-telemetry.sh"
  idle_pass; doc "[$(row c STALLED false false)]"
  run "$SH" run
  run tail -n 1 "$FLEET_SHEPHERD_DIR/.pass.sh"
  assert_output --regexp '^exec agentctl-run '
}

@test "a pass starts on the account claude-acct room names; with none it starts on the best one and pages once, at normal, naming it" {
  doc "[$(row a STALLED false false)]"
  STUB_ROOM="$HOME/.claude-acct3" run "$SH" run
  bash "$FLEET_SHEPHERD_DIR/.pass.sh"
  assert_equal "$(tail -n 1 "$HOME/run.env")" "holder=runner account=$HOME/.claude-acct3"
  # the main account: room says so with an empty line, and no config dir is set
  # a fresh due line each run, and the last pass given nothing: replacing it is NOOP, not STALLED
  idle_pass; doc "[$(row b STALLED false false)]"
  STUB_ROOM='' run "$SH" run
  bash "$FLEET_SHEPHERD_DIR/.pass.sh"
  assert_equal "$(tail -n 1 "$HOME/run.env")" 'holder=runner account=default'
  [ ! -e "$HOME/pages" ]
  # no room anywhere is not a skip: the pass runs, and the human hears about it once
  idle_pass; doc "[$(row c STALLED false false)]"
  STUB_NO_ROOM=1 run "$SH" run
  assert_success
  assert_equal "$(starts)" 3
  bash "$FLEET_SHEPHERD_DIR/.pass.sh"
  assert_equal "$(tail -n 1 "$HOME/run.env")" "holder=runner account=$HOME/.claude-best"
  idle_pass; doc "[$(row d STALLED false false)]"
  STUB_NO_ROOM=1 run "$SH" run
  assert_equal "$(starts)" 4
  assert_equal "$(grep -c 'alt is the closest' "$HOME/pages")" 1
  # the pass carries on as before, so it is normal, not high, and it says which account and how far
  local page='Passes keep running on the closest account and dispatch starts nothing new. No account has room; alt is the closest, 1 point over its weekly pace (15% used, 9% of its week gone, 5 points of slack), runs out Mon 10:40 at this rate.'
  assert_equal "$(cat "$HOME/pages")" "-p normal -t No account has room for new starts $page"
  # the page channel's budgets from this repo; the prose checker is the private de-ai-writing one
  echo 'raise SystemExit(0)' > "$HOME/prose-check"
  COMMS_CHANNELS="$REPO_ROOT/.config/comms-lint/channels.toml" COMMS_PROSE_CHECK="$HOME/prose-check" \
    run "$REPO_ROOT/.local/bin/comms-lint" --channel page --priority normal --title 'No account has room for new starts' - <<<"$page"
  assert_success
  # a room with nothing to say still pages a whole sentence
  rm -f "$HOME/pages" "$FLEET_SHEPHERD_DIR/.noroom"
  idle_pass; doc "[$(row e STALLED false false)]"
  STUB_NO_ROOM=1 STUB_ROOM_QUIET=1 run "$SH" run
  assert_equal "$(cat "$HOME/pages")" '-p normal -t No account has room for new starts Passes keep running on the closest account and dispatch starts nothing new.'
  # room came back: the next time none has any is news again
  run "$SH" run
  STUB_NO_ROOM=1 run "$SH" run
  assert_equal "$(grep -c 'alt is the closest' "$HOME/pages")" 1
}

@test "a pass that cannot start in tmux is FAILED and leaves no pass behind; the next run starts one" {
  doc "[$(row a STALLED false false)]"
  STUB_TMUX_FAIL='new-window' run "$SH" run
  assert_failure
  assert_equal "$(outcome)" FAILED
  [ ! -e "$FLEET_SHEPHERD_DIR/.pass" ]
  run compgen -G "$FLEET_SHEPHERD_DIR/.proof-*"
  assert_failure
  run "$SH" run
  assert_success
  [ -e "$FLEET_SHEPHERD_DIR/.pass" ]
}

@test "passes lists the pass running now, then the scored ones newest first" {
  run "$SH" passes
  assert_success
  assert_output --partial 'no passes yet'
  doc "[$(row a STALLED false false)]"
  "$SH" run
  local first; first="$(pass_id)"
  echo "- moved" >> "$FLEET_SHEPHERD_DIR/log.md"
  "$SH" run
  local id; id="$(pass_id)"
  run "$SH" passes
  assert_line --index 0 --regexp "^[0-9-]+ [0-9:]+	$id	now	1 due, gone$"
  assert_line --index 1 --regexp "	$first	WORKED	"
}

@test "a lease taken outside claude does not stand the runner down, and the lease moves to the new pass" {
  doc "[$(row a STALLED false false)]"
  "$SH" lease
  assert_equal "$(cut -d' ' -f1,3 "$FLEET_SHEPHERD_DIR/.lease")" 'interactive -'
  run "$SH" run
  assert_success
  assert_equal "$(starts)" 1
  assert_equal "$(cut -d' ' -f1,3 "$FLEET_SHEPHERD_DIR/.lease")" "runner $(pass_id)"
}

@test "log - writes one stamped line per stdin line, in one call" {
  echo "earlier" > "$FLEET_SHEPHERD_DIR/log.md"
  run "$SH" log - <<<$'nudged a\n\nskipped b: waits on CI'
  assert_success
  run cat "$FLEET_SHEPHERD_DIR/log.md"
  assert_line --index 1 --regexp '^- [0-9]{2}:[0-9]{2} UTC [0-9-]+: nudged a$'
  assert_line --index 2 --regexp ': skipped b: waits on CI$'
  [ "$(wc -l < "$FLEET_SHEPHERD_DIR/log.md")" -eq 3 ]
}

@test "log stamps each entry with the clock's time and appends to the rundown" {
  # 2026-10-28: a model-typed ledger carried "00:55 UTC 10-29" at a real 23:44 UTC 10-28.
  export FLEET_SHEPHERD_NOW=1793231040 # 2026-10-28 23:44 UTC
  echo "earlier pass" > "$FLEET_SHEPHERD_DIR/log.md"
  run "$SH" log --heading shepherd
  assert_success
  run "$SH" log "GO agent-25: one run of its class"
  assert_success
  run cat "$FLEET_SHEPHERD_DIR/log.md"
  assert_output "earlier pass

## 2026-10-28 23:44 UTC shepherd
- 23:44 UTC 10-28: GO agent-25: one run of its class"
}

@test "log refuses an empty entry" {
  run "$SH" log
  assert_failure
  run "$SH" log --heading
  assert_failure
  [ ! -e "$FLEET_SHEPHERD_DIR/log.md" ]
}

@test "log --rundown keeps each rundown as its own record and points at it from the log" {
  export FLEET_SHEPHERD_NOW=1793732700 # 2026-11-03 19:05 UTC
  run "$SH" log --rundown "what is agent-48 doing" <<< "agent-48 is on enemies-throw-real, PR #1680 red on PlayMode."
  assert_success
  assert_output "$FLEET_SHEPHERD_DIR/rundowns/2026-11-03T1905Z.md"
  run "$SH" log --rundown "fleet at 19:05" <<< "3 working, 1 needs you."
  assert_success
  assert_output "$FLEET_SHEPHERD_DIR/rundowns/2026-11-03T1905Z-2.md"
  run cat "$FLEET_SHEPHERD_DIR/rundowns/2026-11-03T1905Z.md"
  assert_output "# what is agent-48 doing

2026-11-03 19:05 UTC

## Your requests

- ci-cleanup, 1 of 3

agent-48 is on enemies-throw-real, PR #1680 red on PlayMode."
  run cat "$FLEET_SHEPHERD_DIR/log.md"
  assert_output "- 19:05 UTC 11-03: rundown: what is agent-48 doing (rundowns/2026-11-03T1905Z.md)
- 19:05 UTC 11-03: rundown: fleet at 19:05 (rundowns/2026-11-03T1905Z-2.md)"
}

@test "log --rundown keeps the record and says so when the requests cannot be read" {
  export STUB_BENCH_FAIL=1
  run "$SH" log --rundown "fleet" <<< "3 working."
  assert_success
  run cat "$output"
  assert_output --partial "## Your requests"
  assert_output --partial "Unreadable, so this record does not say what the human is waiting on"
  assert_output --partial "3 working."
}

@test "log --rundown refuses a missing title or an empty body and writes nothing" {
  run "$SH" log --rundown <<< "a body"
  assert_failure
  run "$SH" log --rundown "a title" <<< "   "
  assert_failure
  [ ! -e "$FLEET_SHEPHERD_DIR/log.md" ]
  [ -z "$(ls -A "$FLEET_SHEPHERD_DIR/rundowns" 2>/dev/null)" ]
}

@test "debounce: a line left unhandled is as urgent as the line itself, so an owed red does not wait" {
  agent_conf_set shepherd FLEET_SHEPHERD_DEBOUNCE_MIN 30
  export STUB_TRIPPED='queue-starved\thigh\n'
  doc "[$(row d WORKING false false)]"
  "$SH" run >/dev/null
  live "$(pass_id)" idle
  local id; id="$(pass_id)"
  run "$SH" run
  assert_output --partial 'unhandled: watch: queue-starved tripped (high)'
  assert_output --partial 'started pass'
  [ "$(pass_id)" != "$id" ]
  assert_equal "$(cut -f2 "$FLEET_SHEPHERD_DIR/.unhandled")" 1
}

@test "an unreadable state document fails the run; it does not read as a quiet fleet, and the pass still starts, told why" {
  echo 'not json' > "$FLEET_STATE_FILE"
  run "$SH" run
  assert_failure 2
  assert_equal "$(outcome)" FAILED
  [ ! -e "$HOME/pages" ]
  assert_equal "$(starts)" 1
  run prompt
  assert_line --partial 'could not refresh or read the state document'
  refute_line nothing
}

@test "check refreshes like run and prints what is due, calling no model" {
  doc "[$(row a STALLED false false)]"
  run checked
  assert_success
  assert_line 'nudge STALLED: a f-a'
  assert_equal "$(cat "$HOME/refresh.calls")" start
  [ ! -e "$FLEET_SHEPHERD_DIR/.pass" ]
}

@test "check on a quiet fleet exits 1 and pages settled once" {
  doc "[$(row a NEEDS false true)]"
  run checked
  assert_failure 1
  assert_output ''
  "$SH" check || true
  [ "$(wc -l < "$HOME/pages")" -eq 1 ] || { cat "$HOME/pages"; false; }
}

@test "check exits 2 when the document cannot be refreshed, and run records FAILED with a pass started" {
  export STUB_REFRESH_FAIL=1
  run checked
  assert_failure 2
  run "$SH" run
  assert_failure
  assert_equal "$(outcome)" FAILED
  assert_equal "$(starts)" 1
}

@test "stats counts the ledgers: open, unhandled, skipped and paged lines, 24h receipts from log.md, the last pass" {
  run "$SH" stats
  assert_success
  assert_equal "$(jq -c '[.state, .due, .nudges_24h, .passes_24h, .last_pass_epoch]' <<< "$output")" '[0,0,0,0,null]'
  mkdir -p "$FLEET_SHEPHERD_DIR"
  printf 'k1\tshepherd\t1\tnudge STALLED: a\nk2\tshepherd\t1\tunhandled: escalate NEEDS: b\n' > "$FLEET_SHEPHERD_DIR/.due"
  printf 'k3\twhy\t1\n' > "$FLEET_SHEPHERD_DIR/.skipped"
  "$SH" log "nudged a: done, wind down"
  "$SH" log "escalated b: 2 asks"
  "$SH" log "skipped: c: still gating"
  printf -- '- %s: nudged old\n' "$(date -u -d '30 hours ago' '+%H:%M UTC %m-%d')" >> "$FLEET_SHEPHERD_DIR/log.md"
  printf '%s\tp1\tWORKED\tx\n' "$(date -u -d '10 minutes ago' '+%F %H:%M')" > "$FLEET_SHEPHERD_DIR/passes.tsv"
  run "$SH" stats
  assert_success
  assert_equal "$(jq -c '[.due, .unhandled, .skipped, .nudges_24h, .escalations_24h, .skips_24h, .passes_24h, .last_verdict, .pass_running]' <<< "$output")" '[2,1,1,1,1,1,1,"WORKED",false]'
  age="$(jq .last_pass_age_s <<< "$output")"
  [ "$age" -ge 540 ] && [ "$age" -le 720 ] || fail "last_pass_age_s $age"
  assert_equal "$(jq -c '[.pass_id, .pass_status, .pass_age_s, .attach, .last_pass_id, .stuck]' <<< "$output")" '[null,null,null,null,"p1",false]'
}

@test "stats names the pass running now: its id, status, age and attach line, wherever its pane is" {
  printf '%s\tp1\tWORKED\tx\n' "$(date -u -d '30 minutes ago' '+%F %H:%M')" > "$FLEET_SHEPHERD_DIR/passes.tsv"
  printf 'sid-2\t%s\t3\t%%9\n' "$(( $(date +%s) - 120 ))" > "$FLEET_SHEPHERD_DIR/.pass"
  live sid-2 busy
  export STUB_PANES='%9\thub\t2\tshepherd\t0\n'
  run "$SH" stats
  assert_success
  assert_equal "$(jq -c '[.pass_running, .pass_id, .pass_status, .attach, .last_pass_id, .last_verdict]' <<< "$output")" \
    '[true,"sid-2","busy","tmux -L hub attach -t hub:2","p1","WORKED"]'
  age="$(jq .pass_age_s <<< "$output")"
  [ "$age" -ge 115 ] && [ "$age" -le 180 ] || fail "pass_age_s $age"
  assert_equal "$(jq .last_pass_age_s <<< "$output")" "$age"
  # a resume put it in a window of another session, under another name, in another pane
  live sid-2 busy 'dotfiles:@12.%31'
  STUB_PANES='%9\thub\t2\tzsh\t0\n%31\tdotfiles\t1\tsid-2\t0\n' run "$SH" stats
  assert_equal "$(jq -c '[.pass_running, .pass_status, .attach]' <<< "$output")" '[true,"busy","tmux -L hub attach -t dotfiles:1"]'
  # Negative control: no pane anywhere, the recorded place is all there is.
  gone
  STUB_PANES='' run "$SH" stats
  assert_equal "$(jq -c '[.pass_status, .attach]' <<< "$output")" '["gone","tmux -L hub attach -t hub:shepherd"]'
}

@test "lean start: a pass gets the conf's PASS_TOOLS and lists by name only every skill and command the routing table names no row for" {
  mkdir -p "$HOME/.claude/skills/shepherd" "$HOME/.claude/skills/fleet-pace" "$HOME/.claude/skills/bug-bash" "$HOME/.claude/commands/my"
  touch "$HOME/.claude/skills/shepherd/SKILL.md" "$HOME/.claude/skills/fleet-pace/SKILL.md" "$HOME/.claude/skills/bug-bash/SKILL.md" "$HOME/.claude/commands/my/autopilot.md"
  doc "[$(row a STALLED false false)]"
  PASS_TOOLS=Bash,Read,Skill run "$SH" run
  assert_success
  bash "$FLEET_SHEPHERD_DIR/.pass.sh"
  run cat "$HOME/run.args"
  assert_line --index 4 --tools
  assert_line --index 5 Bash,Read,Skill
  assert_line --index 6 --settings
  assert_equal "$(sed -n 8p "$HOME/run.args" | jq -c .)" '{"skillOverrides":{"bug-bash":"name-only","my:autopilot":"name-only"}}'
  # a list that is not tool names starts the pass with every tool and says why, never a broken flag
  idle_pass; doc "[$(row b STALLED false false)]"
  PASS_TOOLS='Bash Read' run "$SH" run
  assert_output --partial 'PASS_TOOLS is not a comma list of tool names'
  bash "$FLEET_SHEPHERD_DIR/.pass.sh"
  run cat "$HOME/run.args"
  refute_line --tools
  assert_line --index 4 --settings
  # Negative control: with no PASS_TOOLS and every skill in the table, the pass starts as before
  rm -r "$HOME/.claude/skills/bug-bash" "$HOME/.claude/commands"
  idle_pass; doc "[$(row c STALLED false false)]"
  "$SH" run >/dev/null
  bash "$FLEET_SHEPHERD_DIR/.pass.sh"
  run cat "$HOME/run.args"
  refute_line --tools
  refute_line --settings
}

@test "canary lane: every CANARY_EVERY-th pass runs on CANARY_MODEL, and passes.tsv scores each pass's lane from the due lines" {
  export MODEL=claude-opus-5-5 CANARY_MODEL=claude-sonnet-5-5 CANARY_EVERY=3
  model_of() { grep -oP '^export MODEL=\K.*' "$FLEET_SHEPHERD_DIR/.pass.sh"; }
  doc "[$(row a STALLED false false), $(row b STALLED false false)]"
  run "$SH" run
  assert_equal "$(model_of)" claude-opus-5-5
  # the pass nudged a (gone now) and left b as it was (owed); a run the debounce holds in between
  # prunes a from .handed, and the score still counts it, from the pass's own lane file
  doc "[$(row b STALLED false false)]"
  agent_conf_set shepherd FLEET_SHEPHERD_DEBOUNCE_MIN 30
  FLEET_SHEPHERD_URGENT_RE='^$' run "$SH" run
  assert_output --partial 'none urgent'
  refute_output --partial 'started pass'
  run grep -c '^nudge STALLED: a' "$FLEET_SHEPHERD_DIR/.handed"
  assert_output 0
  agent_conf_set shepherd FLEET_SHEPHERD_DEBOUNCE_MIN 0   # the debounce held that one run only
  run "$SH" run  # a pass with no transcript is STALLED (exit 1); this test reads its lane, not its verdict
  assert_equal "$(model_of)" claude-opus-5-5
  assert_equal "$(cut -f5- "$FLEET_SHEPHERD_DIR/passes.tsv")" "$(printf 'claude-opus-5-5\t1\t0\t1\t0\t0\tnudge STALLED')"
  # the third pass is the canary's; a nudge whose session is due an escalation now (only NEEDS escalates) did not move it
  doc "[$(row c STALLED false false)]"
  run "$SH" run
  assert_equal "$(model_of)" claude-sonnet-5-5
  doc "[$(row c NEEDS true false)]"
  run "$SH" run
  assert_output --partial 'escalate NEEDS: c r-c; then: fleet-sessions escalate c "f-c"'
  assert_equal "$(model_of)" claude-opus-5-5
  assert_equal "$(sed -n 3p "$FLEET_SHEPHERD_DIR/passes.tsv" | cut -f5-)" "$(printf 'claude-sonnet-5-5\t1\t1\t0\t0\t0\t-')"
  # Negative control: no CANARY_MODEL, no canary
  unset CANARY_MODEL
  doc "[$(row d STALLED false false)]"
  run "$SH" run; run "$SH" run
  assert_equal "$(model_of)" claude-opus-5-5
}

@test "canary lane: a park the pass made counts wrong only when the pace line names that session exactly" {
  export CLAUDE_ACCT_PARKED_DIR="$HOME/parked"; mkdir -p "$CLAUDE_ACCT_PARKED_DIR"
  doc "[$(row a STALLED false false)]"
  "$SH" run >/dev/null
  local id; id="$(pass_id)"; live "$id" idle
  aged 1
  # while it ran it parked lab/q (named on a clear machine, once by session and once as <session>:%<pane> with its target) and p and hub:2 (named nowhere)
  touch "$CLAUDE_ACCT_PARKED_DIR/q" "$CLAUDE_ACCT_PARKED_DIR/p" "$CLAUDE_ACCT_PARKED_DIR/hub:2"
  printf "target=lab/q:1\n" > "$CLAUDE_ACCT_PARKED_DIR/z:%9"
  doc "[$(jq -c '.bucket = "PARKED" | .target = "lab/q:1" | .pane = "%9"' <<<"$(row q DONE true true)"), $(row b STALLED false false)]"
  run "$SH" run
  assert_output --partial 'pace: parked lab/q:1 [%9] while the machine reads CLEAR'
  assert_equal "$(grep -P "\t$id\t" "$FLEET_SHEPHERD_DIR/passes.tsv" | cut -f9,10)" "$(printf '2\t4')"
}

@test "a session line keeps its identity when the window renumbers: the pane id, not the index, keys it" {
  doc "[$(paned hub/demo:5 STALLED %7)]"
  run checked
  assert_output 'nudge STALLED: hub/demo:5 [%7] stalled'
  # renumber-windows closed an earlier window: same pane, now :4. It is the line the pass was
  # handed and left, so it comes back owed, not as a new line.
  doc "[$(paned hub/demo:4 STALLED %7)]"
  run checked
  assert_output 'unhandled: nudge STALLED: hub/demo:4 [%7] stalled'
  "$SH" skip 'nudge STALLED: hub/demo:4 [%7] stalled' 'waits on purpose'
  doc "[$(paned hub/demo:3 STALLED %7)]"
  run checked
  assert_failure 1
  # Negative control: another pane at the same index is another session, and a new line
  doc "[$(paned hub/demo:3 STALLED %8)]"
  run checked
  assert_output 'nudge STALLED: hub/demo:3 [%8] stalled'
}

@test "a skip written after the windows renumber still lands: the line check printed names an index that has moved" {
  doc "[$(paned hub/dotfiles:6 STALLED %37), $(paned hub/dotfiles:15 STALLED %41)]"
  run checked
  assert_output 'nudge STALLED: hub/dotfiles:6 [%37] stalled
nudge STALLED: hub/dotfiles:15 [%41] stalled'
  # 2026-11-13: earlier windows closed between check and skip (:6 -> :4, :15 -> :13), and :13 is
  # where another session was. The pass copies the lines check printed, and they still match.
  doc "[$(paned hub/dotfiles:4 STALLED %37), $(paned hub/dotfiles:13 STALLED %41)]"
  run "$SH" skip 'nudge STALLED: hub/dotfiles:6 [%37] stalled' 'waits on purpose'
  assert_success
  run "$SH" skip 'nudge STALLED: hub/dotfiles:15 [%41] stalled' 'waits on purpose'
  assert_success
  run checked
  assert_failure 1
  # Negative control: a pane that was never due is refused, whatever index it names
  run "$SH" skip 'nudge STALLED: hub/dotfiles:13 [%99] stalled' 'nope'
  assert_failure 2
}

@test "a limit line is keyed by its pane: a skip survives the renumbering, another pane at the index is a new line" {
  doc "[$(acct_row hub/dotfiles:3 %19 waiting main)]"
  STUB_ACCTS="$(accts true 100 40)" run checked
  assert_output 'limit: hub/dotfiles:3 [%19] on main, out of usage, is in a dialog; then: list it for the human, and fleet-shepherd skip it'
  "$SH" skip 'limit: hub/dotfiles:3 [%19] on main, out of usage, is in a dialog; then: list it for the human, and fleet-shepherd skip it' 'listed'
  doc "[$(acct_row hub/dotfiles:2 %19 waiting main)]"
  STUB_ACCTS="$(accts true 100 40)" run checked
  assert_failure 1
  # Negative control: another pane at the index is another session, and a new line
  doc "[$(acct_row hub/dotfiles:2 %20 waiting main)]"
  STUB_ACCTS="$(accts true 100 40)" run checked
  assert_output --partial 'limit: hub/dotfiles:2 [%20] on main'
}

@test "a pane stopped on the usage limit is keyed by its pane id too" {
  doc "[$(idle_row lab/agent-1:3 %5 9)]"
  STUB_PANE='You have hit your weekly limit\n' run checked
  assert_output 'limit: lab/agent-1:3 [%5] stopped on the usage limit'
  "$SH" skip 'limit: lab/agent-1:3 [%5] stopped on the usage limit' 'listed'
  doc "[$(idle_row lab/agent-1:2 %5 9)]"
  STUB_PANE='You have hit your weekly limit\n' run checked
  assert_failure 1
}

@test "a pace line keys each parked target by its pane id, so a renumbered window is the same line" {
  doc "[$(prow lab/p:3 | jq -c '.pane = "%8"'), $(prow lab/q:4 | jq -c '.pane = "%9"')]"
  run checked
  assert_output 'pace: parked lab/p:3 [%8], lab/q:4 [%9] while the machine reads CLEAR with no hold; then: claude-acct unpark each'
  "$SH" skip 'pace: parked lab/p:3 [%8], lab/q:4 [%9] while the machine reads CLEAR with no hold; then: claude-acct unpark each' 'held on purpose'
  doc "[$(prow lab/p:2 | jq -c '.pane = "%8"'), $(prow lab/q:3 | jq -c '.pane = "%9"')]"
  run checked
  assert_failure 1
}

@test "an overdue line keeps its identity while its basis count grows: a skip still matches" {
  phase s1 shell 40 200
  sed -i 's/"fact":"f"/"fact":"f","pane":"%3"/' "$HOME/rows"
  sed -i 's/"basis":"b"/"basis":"project-median(274) x1.06 (n=1019)"/' "$HOME/eta"
  sed -i "s/t-s1/hub\/demo:2/" "$HOME/rows" "$HOME/eta"
  phases_doc
  run checked
  assert_output --partial "overdue: hub/demo:2 [%3] phase 2/4 'P2 the thing' open 200m, expected 40m (project-median(274) x1.06 (n=1019))"
  "$SH" skip "overdue: hub/demo:2 [%3] phase 2/4 'P2 the thing' open 200m, expected 40m (project-median(274) x1.06 (n=1019))" 'moving'
  # a phase closed elsewhere: n grows, the age moves, the line is the same one
  sed -i 's/n=1019/n=1020/; s/x1.06/x1.07/' "$HOME/eta"
  sed -i 's/demo:2/demo:1/' "$HOME/rows" "$HOME/eta"   # renumber-windows closed an earlier window
  phases_doc
  run checked
  assert_failure 1
}

@test "canary lane: a nudge to a pane-tagged session that is due an escalation now still scores as survived" {
  export MODEL=claude-opus-5-5 CANARY_MODEL=claude-sonnet-5-5 CANARY_EVERY=1
  doc "[$(paned lab/c:3 STALLED %4)]"
  run "$SH" run
  doc "[$(paned lab/c:2 NEEDS %4 | jq -c '.nudged = true')]"
  run "$SH" run
  assert_output --partial 'escalate NEEDS: lab/c:2 [%4]'
  assert_equal "$(sed -n 1p "$FLEET_SHEPHERD_DIR/passes.tsv" | cut -f5-)" "$(printf 'claude-sonnet-5-5\t1\t1\t0\t0\t0\t-')"
}

@test "a scored pass's measured cost is one calls.jsonl line under the runner's name, and the day budget over those lines holds the next pass" {
  export AGENTCTL_CALLS="$AGENTCTL_STATE_DIR/calls.jsonl"
  doc "[$(row a STALLED false false)]"
  "$SH" run >/dev/null
  local a; a="$(pass_id)"
  STUB_USAGE="$(jq -nc --arg s "$a" '{session_id:$s, cost_usd:0.85, usage_source:"otel", duration_s:300,
    cost_by_model:{"claude-opus-5-5":0.84, "claude-haiku-5-5":0.01},
    tokens:{input:10, output:9000, cacheRead:1000000, cacheCreation:62000}}')" run "$SH" run
  assert_output --partial 'started pass'
  run jq -c '[.agent, .session_id == "'"$a"'", .cost_usd, ."gen_ai.request.model", .cache_read_tokens]' "$AGENTCTL_CALLS"
  assert_output '["shepherd-test",true,0.85,"claude-opus-5-5",1000000]'
  # Negative control: a pass with no measured cost writes no line, never a $0 one, and says so
  run "$SH" run
  assert_output --partial 'has no measured cost (agent-usage source: none)'
  assert_equal "$(grep -c . "$AGENTCTL_CALLS")" 1
  # over BUDGET_DAY_USD today: no new pass, the stop says why and pages the raise
  local n; n="$(starts)"
  BUDGET_DAY_USD=0.5 run "$SH" run
  assert_success
  assert_output --partial 'over its daily budget: $0.85 of $0.5 (BUDGET_DAY_USD)'
  assert_output --partial 'no new pass'
  assert_equal "$(starts)" "$n"
  grep -q 'stopped at its budget' "$HOME/pages" || fail "$(cat "$HOME/pages" 2>/dev/null)"
  # Negative control: a hand run (no AGENTCTL_NAME) is not an automated lane, so it is not held
  AGENTCTL_NAME='' BUDGET_DAY_USD=0.5 run "$SH" run
  assert_output --partial 'started pass'
}

@test "an unhandled page names the window the line is about, not only its pane id" {
  doc "[$(paned hub/demo:2 NEEDS %7)]"
  export STUB_TRIPPED=''
  "$SH" check >/dev/null
  "$SH" check >/dev/null
  sed -i 's/\t[0-9]*$/\t1000/' "$FLEET_SHEPHERD_DIR/.handed"
  "$SH" check >/dev/null
  run grep 'escalate NEEDS' "$HOME/pages"
  assert_output --partial '-r tmux:hub/demo:2 unhandled'
  assert_output --partial 'escalate NEEDS: hub/demo:2 [%7]'
}
