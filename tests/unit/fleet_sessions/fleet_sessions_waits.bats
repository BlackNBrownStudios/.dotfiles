#!/usr/bin/env bats
# fleet-sessions waits (src/sessions/row.rs, probes.rs): what a session is waiting on, so its idle reads WORKING, through the command
# line: real processes under live_wait and self_wait, output files, detached gates and the landing-queue gate end to end. The
# classifier rows are in bucket/classifier_tests.rs, the conf and argv reads in waits.rs, the wakes in wakes.rs and the killed gate in tasks.rs.
# The setup and fixtures every fleet_sessions_*.bats loads are in fleet_sessions/common.bash.

load 'common'

@test "live_wait finds a gate the session's claude runs in another directory (ar-69)" {
  # 2026-11-03 agent-49 read STALLED mid-gate: its gate ran in a subagent's worktree, not the session's.
  mkdir -p "$SANDBOX/wt" "$SANDBOX/sub/scripts/test"
  printf 'sleep 60\n' > "$SANDBOX/sub/scripts/test/ci-gate.sh"
  printf 'gate ci-gate.sh\n' > "$SANDBOX/time-use.conf"
  export FLEET_TIME_USE_CONF="$SANDBOX/time-use.conf"
  # root stands in for the session's claude; `; :` keeps bash from exec-ing the gate in its place,
  # and setsid gives it a process group, so teardown kills the gate's own sleep too
  (cd "$SANDBOX/sub" && exec setsid bash -c 'bash scripts/test/ci-gate.sh; :') >/dev/null 2>&1 3>&- &
  local root=$! child="" other
  # the process is the event: wait until /proc shows the child's exec, not for a delay
  until [ -n "$child" ] && grep -q ci-gate.sh "/proc/$child/cmdline" 2>/dev/null; do
    kill -0 "$root" || fail 'the gate stand-in exited before it started'
    child="$(pgrep -P "$root" || :)"; child="${child%%$'\n'*}"   # none yet is exit 1, not a failure
  done
  LIVE_PIDS="-$root"   # teardown kills these, pass or fail
  run live_wait "$SANDBOX/wt" "$root"
  assert_output 'queue'
  # negative controls: no claude pid, an unrelated one, and junk
  run live_wait "$SANDBOX/wt"
  assert_output ''
  sleep 60 3>&- &
  other=$!
  LIVE_PIDS="$LIVE_PIDS $other"
  run live_wait "$SANDBOX/wt" "$other"
  assert_output ''
  run live_wait "$SANDBOX/wt" junk
  assert_output ''
}

@test "a shell marked with gate-test-run is a gate wait past FLEET_SHELL_STALE_MIN, the same run unmarked is STALLED (ar-11860)" {
  # 2026-12-28 home-config #2710: the PR's gate asked for a restore drill on asus (6h fsck cap), run over ssh in a
  # background shell; no time-use.conf line names it, so the row read "background shell is not a gate or test".
  mkdir -p "$SANDBOX/wt"
  printf 'sleep 60\n' > "$SANDBOX/wt/restore-drill"
  printf 'gate agent-land\n' > "$SANDBOX/time-use.conf"
  export FLEET_TIME_USE_CONF="$SANDBOX/time-use.conf"
  local pid
  # the shipped wrapper, by its repo path, as the stowed one runs: its argv stays in /proc while the command runs
  (cd "$SANDBOX/wt" && exec "$REPO_ROOT/.local/bin/gate-test-run" 6h bash restore-drill) >/dev/null 2>&1 3>&- &
  pid=$!
  # the process is the event: wait until /proc shows the wrapper's exec, not for a delay
  until grep -q gate-test-run "/proc/$pid/cmdline" 2>/dev/null; do kill -0 "$pid" || fail "the wrapper exited before it started"; done
  run live_wait "$SANDBOX/wt"
  assert_output 'marked'
  run b shell 0 0 0 400 1 0 0 2710 OPEN PASS 1 - 2/3 x - marked
  assert_output 'WORKING shell'
  pkill -P "$pid"; wait "$pid" 2>/dev/null || true
  # negative control: the same command unmarked is a plain job, and the same 400 minutes read STALLED
  (cd "$SANDBOX/wt" && exec bash restore-drill) >/dev/null 2>&1 3>&- &
  pid=$!
  until grep -q restore-drill "/proc/$pid/cmdline" 2>/dev/null; do :; done
  run live_wait "$SANDBOX/wt"
  assert_output ''
  run b shell 0 0 0 400 1 0 0 2710 OPEN PASS 1 - 2/3 x - jobs
  assert_output --regexp '^STALLED .*, background shell is not a gate or test$'
  kill "$pid"; wait "$pid" 2>/dev/null || true
}

@test "gate-test-run kills its command at the cap and passes the command's status through (ar-11860)" {
  run "$REPO_ROOT/.local/bin/gate-test-run" 1s sleep 30
  assert_failure 124
  run "$REPO_ROOT/.local/bin/gate-test-run" 1m bash -c 'exit 3'
  assert_failure 3
  run "$REPO_ROOT/.local/bin/gate-test-run" soon true
  assert_failure 2
  # timeout 0 is no limit, so a zero cap is refused
  run "$REPO_ROOT/.local/bin/gate-test-run" 0m true
  assert_failure 2
  run "$REPO_ROOT/.local/bin/gate-test-run" 0.0 true
  assert_failure 2
  run "$REPO_ROOT/.local/bin/gate-test-run" 1m
  assert_failure 2
}

@test "self_wait finds a tail --pid on its own parent under the claude, and nothing else (ar-1118)" {
  # 2026-11-09 agent-51: a shell waited 100m on tail --pid=<its own pid> while the row read WORKING.
  # root stands in for the session's claude; `; :` keeps bash from exec-ing tail in its place.
  setsid bash -c 'bash -c "tail --pid=\$\$ -f /dev/null; :"; :' >/dev/null 2>&1 3>&- &
  local root=$! tl="" spins=0
  LIVE_PIDS="-$root"   # teardown kills the group, pass or fail
  # the process is the event: wait until /proc shows tail's exec, not for a delay
  until [ -n "$tl" ] && grep -q tail "/proc/$tl/cmdline" 2>/dev/null; do
    kill -0 "$root" || fail 'the stand-in exited before tail started'
    [ $((++spins)) -lt 20000 ] || fail 'tail never started'
    # its own session only: before the inner bash forked, `pgrep -P 0` found a CI job pod's PID 1, `tail -f /dev/null`
    tl="$(pgrep -s "$root" -x tail || :)"   # none yet is exit 1, not a failure
  done
  run self_wait "$root"
  assert_output 'hung'
  # negative controls: no claude pid, an unrelated one, junk
  run self_wait
  assert_output ''
  run self_wait junk
  assert_output ''
  sleep 60 3>&- &
  LIVE_PIDS="$LIVE_PIDS $!"
  run self_wait "$!"
  assert_output ''
}

@test "a running local gate writing Logs/gate.txt is activity, a stale log is not (ar-42)" {
  # 2026-11-04 agent-23: a local suite.sh gate wrote Logs/gate.txt (~80 classes done) while its transcript
  # was silent past 120m and the row read "background shell idle over 120m".
  landed_fixture
  mkdir -p "$SANDBOX/wt/Logs"
  : > "$SANDBOX/wt/Logs/gate.txt"
  PANEL_STATUS=shell PANEL_JOB=gate PANEL_IDLE_S=$((200 * 60)) panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  # the bucket counts the log write; idle_min stays the transcript's own silence
  [ "$(jq -r '"\(.bucket) \(.idle_min)"' <<<"$output")" = "WORKING 200" ]
  # a session started in a subdirectory of the worktree finds the same log
  mkdir -p "$SANDBOX/wt/sub"
  PANEL_STATUS=shell PANEL_JOB=gate PANEL_IDLE_S=$((200 * 60)) panel "$SANDBOX/wt/sub" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = "WORKING" ]
  PANEL_STATUS=shell PANEL_JOB=gate PANEL_IDLE_S=$((200 * 60)) panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  # negative control: the same gate whose log has not moved in 3h reads idle
  touch -d '3 hours ago' "$SANDBOX/wt/Logs/gate.txt"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = "LANDED" ]
  grep -q 'background shell idle over 120m' <<<"$(jq -r .reason <<<"$output")"
  # negative control: a fresh log does not rescue a shell that is not a gate or test
  touch "$SANDBOX/wt/Logs/gate.txt"
  PANEL_STATUS=shell PANEL_JOB=jobs PANEL_IDLE_S=$((200 * 60)) panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  grep -q 'not a gate or test' <<<"$(jq -r .reason <<<"$output")"
}

@test "a gate shell whose open output file is still being written is WORKING past FLEET_SHELL_STALE_MIN (ar-1334)" {
  # 2026-11-10 agent-92: gate-and-land.sh sat 2h in the landing-slot wait behind #2103, printing a line a minute,
  # and the row read STALLED by the transcript's idle minutes.
  landed_fixture
  local out="$SANDBOX/tasks/b1.output" done="$SANDBOX/tasks/b0.output" srv="$SANDBOX/tasks/b2.output"
  mkdir -p "$SANDBOX/tasks"
  export FLEET_TIME_USE_CONF="$SANDBOX/time-use.conf"
  printf 'gate gate-and-land.sh\ntest bats\n' > "$FLEET_TIME_USE_CONF"
  printf '==> landing slot: #2103 holds main\n' > "$out"; : > "$done"; : > "$srv"
  # launch <tool id> <command> <output file> <result text>: a Bash call and the result naming its output file,
  # in Claude Code's own wording (a run_in_background call, or one moved to the background at its timeout)
  launch() {
    printf '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"%s","name":"Bash","input":{"command":"%s"}}]}}\n' "$1" "$2"
    printf '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"%s","content":"%s Output is being written to: %s. You will be notified"}]}}\n' "$1" "$4" "$3"
  }
  {
    launch t0 'bats tests/unit' "$done" 'Command running in background with ID: b0.'
    printf '{"type":"user","message":{"content":"<task-notification>\\n<task-id>b0</task-id>\\n<output-file>%s</output-file>\\n<status>completed</status>"}}\n' "$done"
    launch t1 'scripts/git/gate-and-land.sh 2182' "$out" 'Command did not complete within its 120s timeout and was moved to the background (ID: b1).'
    launch t2 'npm run dev' "$srv" 'Command running in background with ID: b2.'
  } > "$SANDBOX/t.jsonl"
  PANEL_TRANSCRIPT="$SANDBOX/t.jsonl" PANEL_STATUS=shell PANEL_JOB=gate PANEL_IDLE_S=$((200 * 60)) panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  # the bucket counts the output write; idle_min stays the transcript's own silence
  [ "$(jq -r '"\(.bucket) \(.idle_min)"' <<<"$output")" = "WORKING 200" ]
  # negative control: the same gate whose output has not moved in 3h reads idle
  touch -d '3 hours ago' "$out"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = "LANDED" ]
  grep -q 'background shell idle over 120m' <<<"$(jq -r .reason <<<"$output")"
  # negative controls: a fresh file of a task the transcript saw finish, or of an open task that is not a gate
  # or test (a dev server beside a hung gate), does not count
  touch "$done" "$srv"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = "LANDED" ]
  # a gate that redirects into Logs/gate-and-land.out (a FLEET_GATE_LOGS default) counts the same way
  mkdir -p "$SANDBOX/wt/Logs"; : > "$SANDBOX/wt/Logs/gate-and-land.out"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = "WORKING" ]
}

@test "a shell with a growing output file reads WORKING shell, not STALLED (ar-9004)" {
  # 2026-12-11 hp-victus dotfiles-agent-30: a paced artifact purge (799/1860 deletes) printed as it went, and the
  # row read STALLED by the transcript's idle minutes. The job class was jobs: no gate or test.
  landed_fixture
  local out="$SANDBOX/tasks/b1.output"
  mkdir -p "$SANDBOX/tasks"
  export FLEET_TIME_USE_CONF="$SANDBOX/time-use.conf"
  printf 'gate gate-and-land.sh\n' > "$FLEET_TIME_USE_CONF"
  printf 'deleted 799/1860\n' > "$out"
  {
    printf '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"p1","name":"Bash","input":{"command":"scripts/purge-artifacts.sh --paced"}}]}}\n'
    printf '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"p1","content":"Command running in background with ID: b1. Output is being written to: %s. You will be notified"}]}}\n' "$out"
  } > "$SANDBOX/t.jsonl"
  FLEET_IDLE_MIN=20 FLEET_SHELL_STALE_MIN=120 PANEL_TRANSCRIPT="$SANDBOX/t.jsonl" PANEL_STATUS=shell PANEL_JOB=jobs PANEL_IDLE_S=$((200 * 60)) panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  FLEET_IDLE_MIN=20 FLEET_SHELL_STALE_MIN=120 run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  # the bucket counts the output write; idle_min stays the transcript's own silence
  [ "$(jq -r '"\(.bucket) \(.idle_min)"' <<<"$output")" = "WORKING 200" ]
  # negative control: the same shell whose output has not moved in 3h reads idle
  touch -d '3 hours ago' "$out"
  FLEET_IDLE_MIN=20 FLEET_SHELL_STALE_MIN=120 run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = "LANDED" ]
  grep -q 'not a gate or test' <<<"$(jq -r .reason <<<"$output")"
  # a fresh gate log of the worktree is not this shell's activity
  mkdir -p "$SANDBOX/wt/Logs"; : > "$SANDBOX/wt/Logs/gate-and-land.out"
  FLEET_IDLE_MIN=20 FLEET_SHELL_STALE_MIN=120 run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = "LANDED" ]
  rm "$SANDBOX/wt/Logs/gate-and-land.out"
  # a shell with no open output file in the transcript is unchanged
  : > "$SANDBOX/t.jsonl"; touch "$out"
  FLEET_IDLE_MIN=20 FLEET_SHELL_STALE_MIN=120 run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = "LANDED" ]
}

@test "a pgrep loop on a live gate-and-land.sh reads as a queue gate, not 'not a gate or test' (ar-2121)" {
  # 2026-11-12 agent-24: its gate-and-land.sh ran before the PR existed, started outside the claude's tree, and the
  # session's background shell was `until ! pgrep -f 'gate-and-land.sh 7431211'; do sleep 20; done`, a `jobs` class by time-use.conf.
  landed_fixture
  export FLEET_TIME_USE_CONF="$SANDBOX/time-use.conf"
  printf 'gate gate-and-land.sh\n' > "$FLEET_TIME_USE_CONF"
  mkdir -p "$SANDBOX/tasks"
  local out="$SANDBOX/tasks/b1.output"; : > "$out"
  {
    jq -cn --arg c "until ! pgrep -f 'gate-and-land.sh 7431211'; do sleep 20; done" \
      '{type: "assistant", message: {content: [{type: "tool_use", id: "w1", name: "Bash", input: {command: $c}}]}}'
    printf '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"w1","content":"Command running in background with ID: b1. Output is being written to: %s. You will be notified"}]}}\n' "$out"
  } > "$SANDBOX/t.jsonl"
  printf 'sleep 300\n' > "$SANDBOX/gate-and-land.sh"
  # no live gate: the loop waits on a gate that has ended, and the reason says why it never exits (ar-5157)
  run watched_gate "$SANDBOX/t.jsonl"
  assert_output 'ended'
  PANEL_TRANSCRIPT="$SANDBOX/t.jsonl" PANEL_STATUS=shell PANEL_JOB=jobs PANEL_IDLE_S=$((200 * 60)) panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .open_job <<<"$output")" = "ended" ]
  grep -q 'pgrep -f matches the loop.s own shell' <<<"$(jq -r .reason <<<"$output")"
  ! grep -q 'not a gate or test' <<<"$(jq -r .reason <<<"$output")"
  # gate <PR>: a gate-and-land.sh of its own session (setsid: teardown kills the group and its sleep), up before it returns
  gate() {
    (exec setsid bash "$SANDBOX/gate-and-land.sh" "$1") >/dev/null 2>&1 3>&- &
    LIVE_PIDS="${LIVE_PIDS:-} -$!"
    until grep -q "gate-and-land.sh $1" <<<"$(tr "\0" " " 2>/dev/null < "/proc/$!/cmdline")"; do kill -0 "$!" 2>/dev/null || fail "gate $1 exited"; done
  }
  # negative controls: a gate of another PR (the loop's pattern names 7431211), and a claude whose dispatch prompt names agent-land
  gate 7431999
  printf '#!/usr/bin/env bash\nsleep 300\n' > "$SANDBOX/stub.sh"
  (exec setsid bash -c 'exec -a claude bash "$@"' x "$SANDBOX/stub.sh" 'dispatch prompt' zz-land-2121 7431211) >/dev/null 2>&1 3>&- &
  LIVE_PIDS="${LIVE_PIDS:-} -$!"
  until grep -q zz-land-2121 <<<"$(tr "\0" " " 2>/dev/null < "/proc/$!/cmdline")"; do kill -0 "$!" 2>/dev/null || fail "claude stub exited"; done
  run watched_gate "$SANDBOX/t.jsonl"
  assert_output 'ended'
  jq -cn --arg c "until ! pgrep -f zz-land-2121; do sleep 20; done" \
    '{type: "assistant", message: {content: [{type: "tool_use", id: "w1", name: "Bash", input: {command: $c}}]}}' > "$SANDBOX/t2.jsonl"
  printf '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"w1","content":"Output is being written to: %s. x"}]}}\n' "$out" >> "$SANDBOX/t2.jsonl"
  export FLEET_QUEUE_GATES=zz-land-2121   # a text no host process holds
  run watched_gate "$SANDBOX/t2.jsonl"
  assert_output 'ended'
  # the same text on a process that is not a claude is a gate
  (exec setsid bash "$SANDBOX/stub.sh" zz-land-2121 1) >/dev/null 2>&1 3>&- &
  LIVE_PIDS="${LIVE_PIDS:-} -$!"
  until grep -q "stub.sh zz-land-2121 1" <<<"$(tr "\0" " " 2>/dev/null < "/proc/$!/cmdline")"; do kill -0 "$!" 2>/dev/null || fail "stub exited"; done
  run watched_gate "$SANDBOX/t2.jsonl"
  assert_output 'queue'
  export FLEET_QUEUE_GATES='gate-and-land.sh|ci-gate.sh|gate-line.py --recheck|agent-land'
  # a live gate-and-land.sh of that PR: the loop is its wait
  gate 7431211
  run watched_gate "$SANDBOX/t.jsonl"
  assert_output 'queue'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .open_job <<<"$output")" = "queue" ]
  [ -n "$(jq -r .reason <<<"$output" | grep -v 'not a gate or test')" ]
  # negative control: a task the transcript saw end is no wait, however live the gate
  printf '{"type":"user","message":{"content":"<task-notification>\\n<output-file>%s</output-file>\\n<status>completed</status>"}}\n' "$out" >> "$SANDBOX/t.jsonl"
  run watched_gate "$SANDBOX/t.jsonl"
  assert_output ''
}

@test "a bare pgrep loop counts only a gate in its own checkout, and reads ended once that gate is gone (ar-5157)" {
  # 2026-11-24 unity-core-playground-agent-22 sat 2h in `while pgrep -f gate-and-land` after its gate exited red: the
  # pattern matches the Bash tool's own shell, so the loop never exits, and it matches every other session's gate too.
  mkdir -p "$SANDBOX/tasks" "$SANDBOX/wt/sub" "$SANDBOX/other"
  git -C "$SANDBOX/wt" init -q
  local out="$SANDBOX/tasks/b1.output"; : > "$out"
  # loop <file> <pattern>: a transcript whose one open background task is a pgrep loop on <pattern>
  loop() {
    {
      jq -cn --arg c "while pgrep -f $2 >/dev/null; do sleep 20; done; tail -n 25 /tmp/gl.log" \
        '{type: "assistant", message: {content: [{type: "tool_use", id: "w1", name: "Bash", input: {command: $c}}]}}'
      printf '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"w1","content":"Output is being written to: %s. x"}]}}\n' "$out"
    } > "$1"
  }
  loop "$SANDBOX/t.jsonl" zz-gl-5157        # matches the text: the incident's spelling
  loop "$SANDBOX/t3.jsonl" zz-gl-5157.sh    # the bare text itself
  loop "$SANDBOX/t4.jsonl" vite             # names no gate
  export FLEET_QUEUE_GATES='zz-gl-5157.sh|agent-land'
  printf '#!/usr/bin/env bash\nsleep 300\n' > "$SANDBOX/zz-gl-5157.sh"
  # gate_in <dir> <n>: a zz-gl-5157.sh running with <dir> as its cwd, up before it returns
  gate_in() {
    (cd "$1" && exec setsid bash "$SANDBOX/zz-gl-5157.sh" "$2") >/dev/null 2>&1 3>&- &
    LIVE_PIDS="${LIVE_PIDS:-} -$!"
    until grep -q "zz-gl-5157.sh $2" <<<"$(tr "\0" " " 2>/dev/null < "/proc/$!/cmdline")"; do kill -0 "$!" 2>/dev/null || fail "gate $2 exited"; done
  }
  run watched_gate "$SANDBOX/t.jsonl" "$SANDBOX/wt"
  assert_output 'ended'
  run watched_gate "$SANDBOX/t4.jsonl" "$SANDBOX/wt"
  assert_output ''
  # negative control: another session's gate (cwd elsewhere) is not this loop's wait, in either spelling
  gate_in "$SANDBOX/other" 1
  run watched_gate "$SANDBOX/t.jsonl" "$SANDBOX/wt"
  assert_output 'ended'
  run watched_gate "$SANDBOX/t3.jsonl" "$SANDBOX/wt"
  assert_output 'ended'
  # with no cwd to scope it, any live gate counts, as before
  run watched_gate "$SANDBOX/t.jsonl"
  assert_output 'queue'
  # the session's own gate, started at its checkout's root while the session sits in a subdirectory: its wait
  gate_in "$SANDBOX/wt" 2
  run watched_gate "$SANDBOX/t.jsonl" "$SANDBOX/wt/sub"
  assert_output 'queue'
  run watched_gate "$SANDBOX/t3.jsonl" "$SANDBOX/wt/sub"
  assert_output 'queue'
}

@test "end to end: a red gate line is CI running while the session's own gate shell waits for the landing slot (ar-2366)" {
  # 2026-11-13 agent-15 #2546, agent-18 #2516 and agent-68 #2483 read STALLED CI red: each one's
  # gate-and-land.sh was queued behind #2559 for the landing slot, so no Tests run was on its head
  # yet, and Checks' Merge gate line refused the head until one is.
  landed_fixture
  export MAIN_CACHE="$SANDBOX/cache" FLEET_SHELL_STALE_MIN=30
  job 77 'Harness tests:success' 'Merge gate line:failure'
  ledger feat/x '[]'; open_pr FAIL 77
  PANEL_STATUS=shell PANEL_JOB=gate panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = WORKING ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI running, background shell idle over 30m' ]

  # a gate red on an older commit is what the queued gate re-runs, so it still reads running
  ledger feat/x "[$(gate 'Tests (affected)' completed failure "$(git -C "$SANDBOX/wt" rev-parse HEAD~1)" 5)]"; open_pr FAIL 77
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI running, background shell idle over 30m' ]

  # negative controls: a gate already red on the head, the shell is not a gate, the session has no
  # shell open, or the red is real
  ledger feat/x "[$(gate 'Tests (affected)' completed failure "$(git -C "$SANDBOX/wt" rev-parse HEAD)" 5)]"; open_pr FAIL 77
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI red, background shell idle over 30m' ]
  PANEL_STATUS=shell PANEL_JOB=jobs panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  ledger feat/x '[]'; open_pr FAIL 77
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI red, background shell is not a gate or test' ]
  PANEL_JOB=gate panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  ledger feat/x '[]'; open_pr FAIL 77
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI red' ]
  job 78 'Docs within their budgets:failure' 'Merge gate line:failure'
  PANEL_STATUS=shell PANEL_JOB=gate panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  ledger feat/x '[]'; open_pr FAIL 78
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI red, background shell idle over 30m' ]
}

@test "end to end: a gate detached with & reads a gate wait on an idle session, not STALLED (ar-1085)" {
  # unity-core-playground-agent-3 (run 42525454189): ci-gate.sh ran on in the worktree after the Bash call that started
  # it with & returned, the session read idle, and live_wait never ran, so the row read STALLED.
  landed_fixture
  export MAIN_CACHE="$SANDBOX/cache" FLEET_TIME_USE_CONF="$SANDBOX/time-use.conf"
  printf 'gate ci-gate.sh\n' > "$FLEET_TIME_USE_CONF"
  mkdir -p "$SANDBOX/wt/scripts/test"
  printf 'sleep 60\n' > "$SANDBOX/wt/scripts/test/ci-gate.sh"
  job 77 'Harness tests:failure'
  ledger feat/x '[]'; open_pr FAIL 77
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI red' ]
  local gate
  (cd "$SANDBOX/wt" && exec -a x bash scripts/test/ci-gate.sh) >/dev/null 2>&1 3>&- &
  gate=$!; LIVE_PIDS="$gate"
  until grep -q ci-gate.sh "/proc/$gate/cmdline" 2>/dev/null; do :; done
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = WORKING ]
  [ "$(jq -r .reason <<<"$output")" = 'gate running detached, nothing wakes the session when it ends' ]
  # ci-gate.sh is a landing-queue gate: it ends itself, so FLEET_SHELL_STALE_MIN does not make it stale
  [ "$(jq -r .open_job <<<"$output")" = queue ]
  FLEET_SHELL_STALE_MIN=30 run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'gate running detached, nothing wakes the session when it ends' ]
  # negative controls: a session idle under FLEET_IDLE_MIN, and one whose gate ended
  PANEL_IDLE_S=300 panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'idle 5m' ]
  panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  kill "$gate"; wait "$gate" 2>/dev/null || true
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI red' ]
}

@test "activity_line: parked, testing and editing win; then the head's open run, then its reds by workflow; else gating or the status" {
  now=$(date -ud 2026-10-29T10:30:00Z +%s)
  run_row() { printf '{"workflowName":"%s","workflowPath":"%s.yml","status":"%s","conclusion":%s,"headSha":"%s","createdAt":"2026-10-29T10:%02d:00Z"}' "$1" "${1%% *}" "${@:2}"; }
  open="[$(run_row Tests in_progress null h 10),$(run_row Lint queued null h 20),$(run_row Tests completed '"failure"' old 5)]"
  red="[$(run_row Tests completed '"failure"' h 1),$(run_row Tests completed '"success"' h 2),$(run_row Lint completed '"failure"' h 3),$(run_row Docs completed '"cancelled"' h 4)]"
  # the runs are the ledger's rows on feat/x (src/sessions/runs.rs branch_runs); a new set clears the pass cache
  git init -q "$SANDBOX/one"; git -C "$SANDBOX/one" remote add origin git@github.com:o/one.git
  export MAIN_CACHE="$SANDBOX/main"; CACHE="$SANDBOX/pass"
  runs() { ledger feat/x "$1"; rm -rf "$CACHE"; mkdir -p "$CACHE"; }
  runs "$open"
  # the ledger is asked only once CI decides the line
  [ "$(activity_line parked test - "$SANDBOX/one" feat/x h "$now")" = parked ]
  [ "$(activity_line busy test Edit:x "$SANDBOX/one" feat/x h "$now")" = testing ]
  [ "$(activity_line busy build Edit:x "$SANDBOX/one" feat/x h "$now")" = building ]
  [ "$(activity_line busy agent 'Edit: fleet-sessions' "$SANDBOX/one" feat/x h "$now")" = editing ]
  [ -z "$(grep '^runs ' "$LEDGER_DIR/calls" 2>/dev/null)" ]
  [ "$(activity_line busy agent 'Bash: make' "$SANDBOX/one" feat/x h "$now")" = 'waiting on Tests 20m +1' ]
  # runs of another head say nothing about this one
  [ "$(activity_line idle gate - "$SANDBOX/one" feat/x other "$now")" = gating ]
  # Tests went green on a re-run, Lint is red, a cancelled run decides nothing
  runs "$red"
  [ "$(activity_line idle gate - "$SANDBOX/one" feat/x h "$now")" = 'red on Lint' ]
  # a workflow is its file: a green under another title clears the red (ar-1048)
  runs "[$(run_row 'Tests (affected)' completed '"failure"' h 1),$(run_row 'Tests (all)' completed '"success"' h 2)]"
  [ "$(activity_line idle gate - "$SANDBOX/one" feat/x h "$now")" = gating ]
  # on a branch a partial run is the gate, so its red counts: FLEET_PARTIAL_RUNS is main_state's alone
  runs "[$(run_row 'Tests (affected)' completed '"failure"' h 1)]"
  [ "$(activity_line idle gate - "$SANDBOX/one" feat/x h "$now")" = 'red on Tests (affected)' ]
  # no dir (the default branch, or no git) reads no CI
  : > "$LEDGER_DIR/calls"
  [ "$(activity_line idle none - - feat/x h "$now")" = idle ]
  [ "$(activity_line '' - - - - - "$now")" = - ]
  [ ! -s "$LEDGER_DIR/calls" ]
}

@test "a resume that killed its background gate is STALLED with its own fact until the gate runs again (ar-1902)" {
  landed_fixture
  export FLEET_TIME_USE_CONF="$BATS_TEST_DIRNAME/../../../.config/agent-panel/time-use.conf"
  PANEL_TRANSCRIPT="$SANDBOX/t.jsonl"
  killed_gate_transcript "$SANDBOX/t.jsonl"
  # idle 5m is under FLEET_IDLE_MIN, so before this the row read WORKING idle 5m
  PANEL_IDLE_S=300 panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  [ "$(jq -r .reason <<<"$output")" = 'resume killed its background gate (gate-and-land.sh) before it finished' ]
  [ "$(jq -r .fact <<<"$output")" = 'STALLED resume killed its background gate (gate-and-land.sh) before it finished @feat/x at 2026-11-12T15:43' ]
  # a row already STALLED for its branch (commits after the merged PR) reads the lost gate instead: rerunning it is the next step.
  # The commit holds a file main lacks: an empty one is no commit after the PR (ar-5151).
  echo more > "$SANDBOX/wt/more.txt"; git -C "$SANDBOX/wt" add more.txt
  git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t commit -q -m more
  PANEL_IDLE_S=1800 panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'resume killed its background gate (gate-and-land.sh) before it finished' ]
  git -C "$SANDBOX/wt" reset -q --hard HEAD~1
  # Negative controls: the gate ran again after the notice, just resumed (under the grace), a busy row, a killed
  # command that is no gate or test, and the background-agent notice (the subagent's own row covers that).
  jq -cn '{type: "assistant", timestamp: "2026-11-12T15:50:00.000Z", message: {content: [{type: "tool_use", id: "toolu_r",
    name: "Bash", input: {command: "scripts/test/gate-and-land.sh --item ucp-634 > Logs/gate-and-land.out 2>&1"}}]}}' >> "$SANDBOX/t.jsonl"
  PANEL_IDLE_S=300 panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = WORKING ]
  killed_gate_transcript "$SANDBOX/t.jsonl"
  PANEL_IDLE_S=60 panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = WORKING ]
  PANEL_STATUS=busy PANEL_IDLE_S=300 panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = busy ]
  killed_gate_transcript "$SANDBOX/t.jsonl" 'sleep 600'
  PANEL_IDLE_S=300 panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = WORKING ]
  killed_gate_transcript "$SANDBOX/t.jsonl"
  sed -i "s/Background shell command didn't finish/1 background agent didn't finish/" "$SANDBOX/t.jsonl"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = WORKING ]
  # every phase ticked and the PR merged: finished, so not this row's (which gate it names: tasks.rs
  # resume_killed_gate_names_the_newest_notices_first_killed_gate_or_test_until_any_gate_runs)
  phases_plan '- [x] Phase 1: fleet-sessions (#875)'
  killed_gate_transcript "$SANDBOX/t.jsonl"
  PANEL_IDLE_S=300 panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" != STALLED ]
}

@test "end to end: a forgejo-only clone's open PR under a CI status poll is a gate wait, not LANDED (ar-11283)" {
  # 2026-12-22 home-config-agent-1, PR #2672: the clone's one remote is `forgejo`, so no PR store key and no base were
  # read, and its curl poll of the commit status was a plain job: LANDED 'clean, nothing on the branch'.
  landed_fixture
  export MAIN_CACHE="$SANDBOX/cache" SO_FORGEJO_HOSTS=fj.example
  local g=(git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t) poll job
  echo a > "$SANDBOX/wt/a.txt"; "${g[@]}" add a.txt; "${g[@]}" commit -q -m a
  "${g[@]}" remote rename origin forgejo
  "${g[@]}" remote set-url forgejo https://fj.example/o/r.git
  rm "$LEDGER_DIR/prs.tsv"
  printf 'feat/x\t9\tOPEN\tPENDING\t%s\t-\n' "$("${g[@]}" rev-parse HEAD)" > "$LEDGER_DIR/prs_fj.example_o_r.tsv"
  # the poll and its class are a line of the golden agent-core's cargo test holds time_use.rs to under the shipped conf
  IFS=$'\t' read -r job poll < <(grep -F 'commits/d81ce70b/status' "$REPO_ROOT/tests/fixtures/time-use-commands.tsv")
  [[ "$poll" == 'for i in '* ]] || fail "the golden has no commit status poll: $poll"
  assert_equal "$job" gate
  PANEL_STATUS=shell PANEL_JOB="$job" panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  assert_equal "$(jq -c '[.bucket, .reason, .pr, .pr_state, .ci]' <<<"$output")" '["WORKING","shell","9","OPEN","PENDING"]'

  # NEGATIVE CONTROL: the same shell classed a plain job is named as one, beside the PR that is still read
  PANEL_STATUS=shell PANEL_JOB=jobs panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_equal "$(jq -r .reason <<<"$output")" 'PR #9 CI running, background shell is not a gate or test'
}
