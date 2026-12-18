#!/usr/bin/env bats
# fleet-sessions waits (lib/facts.sh): what a session is waiting on, so its idle reads WORKING: background shells and gates,
# live_wait, self_wait, detached gates, the landing-queue gate and the wakes a cron or Monitor holds.
# The setup and fixtures every fleet_sessions_*.bats loads are in fleet_sessions/common.bash.

load 'common'

@test "a background shell is WORKING until FLEET_SHELL_STALE_MIN, then the facts decide" {
  run b shell 0 0 0 119 1 0 0 875 MERGED PASS 1 - 2/3 x
  assert_output 'WORKING shell'
  run b shell 0 0 0 120 1 0 0 875 MERGED PASS 1 - 2/3 x
  assert_output 'LANDED PR #875 merged, tree clean, next phase: x, background shell idle over 120m'
  FLEET_SHELL_STALE_MIN=30 run b shell 0 0 0 45 1 2 0 - - - 1 - 1/2 x
  assert_output 'STALLED 2 dirty file(s), no PR, background shell idle over 30m'
}

@test "a background shell waits FLEET_SHELL_STALE_MIN only on a gate, a test or a subagent" {
  # 2026-11-03: 13 of 24 "WORKING shell" sessions waited on no gate or test, idle up to 107m.
  run b shell 0 0 0 25 1 0 0 875 MERGED PASS 1 - 2/3 x - jobs
  assert_output 'LANDED PR #875 merged, tree clean, next phase: x, background shell is not a gate or test'
  run b shell 0 0 0 25 1 2 0 - - - 1 - 1/2 x - none
  assert_output 'STALLED 2 dirty file(s), no PR, background shell is not a gate or test'
  # negative controls: real waits, unknown class (an older agent-panel) and under FLEET_IDLE_MIN
  for job in gate test agent human -; do
    run b shell 0 0 0 90 1 0 0 875 MERGED PASS 1 - 2/3 x - "$job"
    assert_output 'WORKING shell'
  done
  run b shell 0 0 0 19 1 0 0 875 MERGED PASS 1 - 2/3 x - jobs
  assert_output 'WORKING shell'
}

@test "a background subagent is WORKING over this tree's finished facts until FLEET_SHELL_STALE_MIN (ar-69)" {
  # 2026-11-03: agent-10 read DONE and agent-56 LANDED while a background subagent worked a phase
  # in its own worktree; Claude leaves a session idle, not shell, for a subagent.
  run b idle 0 0 0 25 1 0 0 875 MERGED PASS 1 - 3/3 - - agent
  assert_output 'WORKING subagent running'
  run b idle 0 0 0 119 1 0 0 875 MERGED PASS 1 - 2/3 x - agent
  assert_output 'WORKING subagent running'
  run b idle 0 0 0 120 1 0 0 875 MERGED PASS 1 - 2/3 x - agent
  assert_output 'LANDED PR #875 merged, tree clean, next phase: x, subagent running over 120m'
  run b idle 0 1 0 25 1 0 0 - - - 1 - - - - agent
  assert_output 'NEEDS 1 pending ask(s), carrying on'
  # a finished plan's shell waits on a subagent before DONE
  run b shell 0 0 0 25 1 0 0 875 MERGED PASS 1 - 3/3 - - agent
  assert_output 'WORKING shell'
  run b shell 0 0 0 120 1 0 0 875 MERGED PASS 1 - 3/3 - - agent
  assert_output 'DONE PR #875 merged, tree clean, all 3 phases done, background shell idle over 120m'
  # negative controls: an idle session with any other open job, or under FLEET_IDLE_MIN, and a
  # finished plan's shell on a plain job
  for job in jobs none gate -; do
    run b idle 0 0 0 25 1 0 0 875 MERGED PASS 1 - 3/3 - - "$job"
    assert_output 'DONE PR #875 merged, tree clean, all 3 phases done'
  done
  run b idle 0 0 0 19 1 0 0 875 MERGED PASS 1 - 3/3 - - agent
  assert_output 'WORKING idle 19m'
  # and a gate or test left running past a finished plan is not its work
  for job in jobs gate test; do
    run b shell 0 0 0 25 1 0 0 875 MERGED PASS 1 - 3/3 - - "$job"
    assert_output 'DONE PR #875 merged, tree clean, all 3 phases done, background shell still running'
  done
}

@test "an idle session whose gate runs detached waits as a gate shell does, and names its next wake-up (ar-1085)" {
  # unity-core-playground-agent-3 (run 42525454189): ci-gate.sh ran on with & after its Bash call returned, so Claude read
  # idle and the row read STALLED. The 25th argument is the session's next wake-up, none when it has none.
  run b idle 0 0 0 25 1 0 0 9 OPEN FAIL 1 - 1/2 x - gate - - - - - - - none
  assert_output 'WORKING gate running detached, nothing wakes the session when it ends'
  run b idle 0 0 0 25 1 0 0 9 OPEN FAIL 1 - 1/2 x - test - - - - - - - none
  assert_output 'WORKING test running detached, nothing wakes the session when it ends'
  run b idle 0 0 0 25 1 0 0 9 OPEN FAIL 1 - 1/2 x - gate - - - - - - - 'a ScheduleWakeup at Fri 10:00'
  assert_output 'WORKING gate running detached, its next wake-up is a ScheduleWakeup at Fri 10:00'
  # a wait the facts already name reads as that wait
  run b idle 0 0 0 25 1 0 0 9 OPEN PENDING 1 - 1/2 x - gate - - - - - - - none
  assert_output 'WORKING PR #9 CI running'
  # a landing-queue gate outlasts FLEET_SHELL_STALE_MIN by design; any other is stale past it
  run b idle 0 0 0 300 1 0 0 9 OPEN FAIL 1 - 1/2 x - queue - - - - - - - none
  assert_output 'WORKING gate running detached, nothing wakes the session when it ends'
  run b idle 0 0 0 120 1 0 0 9 OPEN FAIL 1 - 1/2 x - gate - - - - - - - none
  assert_output 'STALLED PR #9 CI red, detached gate idle over 120m'
  # an ask still reads carrying on, and a finished plan is not waiting on it
  run b idle 0 1 0 25 1 0 0 9 OPEN FAIL 1 - 1/2 x - gate - - - - - - - none
  assert_output 'NEEDS 1 pending ask(s), carrying on'
  run b idle 0 0 0 25 1 0 0 875 MERGED PASS 1 - 3/3 - - gate - - - - - - - none
  assert_output 'DONE PR #875 merged, tree clean, all 3 phases done, detached gate still running'
  # negative controls: no detached process, and a subagent's own wait
  run b idle 0 0 0 25 1 0 0 9 OPEN FAIL 1 - 1/2 x - gate - - - - - - - -
  assert_output 'STALLED PR #9 CI red'
  run b idle 0 0 0 25 1 0 0 9 OPEN FAIL 1 - 1/2 x - agent - - - - - - - none
  assert_output 'WORKING subagent running'
}

@test "detached_gate names an idle session's detached gate only in a checkout no other live row shares (ar-1085 review)" {
  mkdir -p "$SANDBOX/wt/scripts/test" "$SANDBOX/other"
  git -C "$SANDBOX/wt" init -q
  printf 'sleep 60\n' > "$SANDBOX/wt/scripts/test/ci-gate.sh"
  printf 'gate ci-gate.sh\n' > "$SANDBOX/time-use.conf"
  export FLEET_TIME_USE_CONF="$SANDBOX/time-use.conf"
  local gate me='{"target":"lab/s1:1","cwd":"'"$SANDBOX/wt"'"}'
  (cd "$SANDBOX/wt" && exec -a x bash scripts/test/ci-gate.sh) >/dev/null 2>&1 3>&- &
  gate=$!; LIVE_PIDS="$gate"
  until grep -q ci-gate.sh "/proc/$gate/cmdline" 2>/dev/null; do :; done
  run detached_gate - idle 25 none "$SANDBOX/wt" 0 lab/s1:1 "$me"
  assert_output queue
  # negative controls: another live row in the same checkout or in a subdirectory of it, a busy or shell
  # session (the shell probes own those), under FLEET_IDLE_MIN, a worker's row, a subagent's wait, and no checkout
  run detached_gate - idle 25 none "$SANDBOX/wt" 0 lab/s1:1 "$me"$'\n''{"target":"lab/s2:1","cwd":"'"$SANDBOX/wt"'"}'
  assert_output ''
  run detached_gate - idle 25 none "$SANDBOX/wt" 0 lab/s1:1 "$me"$'\n''{"target":"lab/s2:1","cwd":"'"$SANDBOX/wt/scripts"'"}'
  assert_output ''
  run detached_gate - shell 25 none "$SANDBOX/wt" 0 lab/s1:1 "$me"
  assert_output ''
  run detached_gate - idle 19 none "$SANDBOX/wt" 0 lab/s1:1 "$me"
  assert_output ''
  run detached_gate razer idle 25 none "$SANDBOX/wt" 0 lab/s1:1 "$me"
  assert_output ''
  run detached_gate - idle 25 agent "$SANDBOX/wt" 0 lab/s1:1 "$me"
  assert_output ''
  run detached_gate - idle 25 none "$SANDBOX/other" 0 lab/s1:1 "$me"
  assert_output ''
}

@test "a worker row's gate reads from the processes its worker listed: detached, live, queued and its log (ar-7461)" {
  # 2026-11-29 razer unity-core-playground-agent-10 read STALLED 1.7h while its gate-and-land.sh ran under a Monitor:
  # every process check needed host = -. The worker reads its own /proc (wp_wait, tests/unit/fleet_hosts.bats).
  printf 'gate ci-gate.sh\n' > "$SANDBOX/time-use.conf"
  export FLEET_TIME_USE_CONF="$SANDBOX/time-use.conf"
  local w='{"procs":[[11,600,"bash /w/gate-and-land.sh 12"],[15,1260,"agent-land 77 --plan p"],[12,5,"claude --x"],[13,9,"zsh -c gate-and-land.sh"]],"alone":true,"log_min":3}'
  local ci='{"procs":[[14,60,"bash scripts/test/ci-gate.sh"]],"alone":true,"log_min":null}'
  # the cwd names a path on the worker: nothing here is read
  run detached_gate razer idle 25 none /no/such/wt 0 razer@lab/s:1 '' "$w"
  assert_output queue
  run live_wait /no/such/wt 0 "$ci"
  assert_output gate
  run queue_wait_of /no/such/wt 0 - "$w"
  assert_output "$(printf '21\t-\t77\t-')"
  run gate_log_idle razer detached gate /no/such/wt 50 /no/such/transcript "$w"
  assert_output 3
  run gate_log_idle razer shell gate /no/such/wt 2 '' "$w"
  assert_output 2
  # negative controls: a checkout another row on the worker shares, a worker that sent no wait, only a claude and a -c
  # line, no gate log, and a shell that is not a gate
  run detached_gate razer idle 25 none /no/such/wt 0 razer@lab/s:1 '' "$(jq -c '.alone = false' <<<"$w")"
  assert_output ''
  run detached_gate razer idle 25 none /no/such/wt 0 razer@lab/s:1 ''
  assert_output ''
  run live_wait /no/such/wt 0 '{"procs":[[12,5,"claude --x"],[13,9,"zsh -c gate-and-land.sh"]],"alone":true,"log_min":null}'
  assert_output ''
  run gate_log_idle razer shell gate /no/such/wt 50 '' "$ci"
  assert_output 50
  run gate_log_idle razer shell gate /no/such/wt 50 ''
  assert_output 50
  run gate_log_idle razer shell jobs /no/such/wt 50 '' "$w"
  assert_output 50
}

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

@test "live_wait finds run.sh under timeout and a pipe, and unity-method.sh under derive.sh, below the claude (ar-41)" {
  # 2026-11-04 agent-29: scripts/test/run.sh under `timeout -k .. | tail | cut` waited on a slot flock and read
  # "background shell is not a gate or test"; agent-36: derive.sh's scripts/authoring/unity-method.sh queued on slots.sh.
  # The stand-ins sleep instead of queuing: live_wait reads the command line, not what the process waits on.
  mkdir -p "$SANDBOX/wt" "$SANDBOX/sub/scripts/test" "$SANDBOX/sub/scripts/authoring"
  printf 'sleep 60\n' > "$SANDBOX/sub/scripts/test/run.sh"
  printf 'sleep 60\n' > "$SANDBOX/sub/scripts/authoring/unity-method.sh"
  printf 'bash scripts/authoring/unity-method.sh RenderCli\n' > "$SANDBOX/sub/derive.sh"
  printf 'gate agent-land\ntest scripts/test/run.sh\nbuild unity-method.sh\n' > "$SANDBOX/time-use.conf"
  export FLEET_TIME_USE_CONF="$SANDBOX/time-use.conf"
  local want cmd root script
  for want in test build; do
    case "$want" in
      test) cmd='timeout -k 5 600 bash scripts/test/run.sh 2>&1 | tail -n 40 | cut -c1-300; :'; script='^bash scripts/test/run\.sh' ;;
      build) cmd='bash derive.sh; :'; script='^bash scripts/authoring/unity-method\.sh' ;;
    esac
    # root stands in for the session's claude; the job sits below a wrapper shell, outside the session's worktree
    (cd "$SANDBOX/sub" && exec setsid bash -c "$cmd") >/dev/null 2>&1 3>&- &
    root=$!; LIVE_PIDS="-$root"   # teardown kills the group, pass or fail
    # the process is the event: wait until /proc shows the script's own exec in this stand-in's session (timeout moves its child to its own process group)
    # (the anchor skips the wrapper's `bash -c` line, which holds the same text), not for a delay
    until pgrep -s "$root" -f "$script" >/dev/null; do
      kill -0 "$root" 2>/dev/null || fail "the $want stand-in exited before it started"
    done
    run live_wait "$SANDBOX/wt" "$root"
    assert_output "$want"
    # negative controls: no claude pid, and a conf with neither a test nor a build line
    run live_wait "$SANDBOX/wt"
    assert_output ''
    printf 'gate agent-land\ntest bats\n' > "$SANDBOX/other.conf"
    FLEET_TIME_USE_CONF="$SANDBOX/other.conf" run live_wait "$SANDBOX/wt" "$root"
    assert_output ''
    pkill -KILL -s "$root" || true; wait "$root" 2>/dev/null || true
  done
}

@test "live_wait reads a background agentctl-playground-night as a test, by the repo's own time-use.conf (ar-1846)" {
  # 2026-11-22 agent-3 read "background shell is not a gate or test" while its shell ran the human's night run
  # (agentctl-playground-night --sha <commit>), and the nudge would have told it to stop the night. Reads the shipped
  # conf, not a copy, so dropping the `test agentctl-playground-night` line fails here.
  mkdir -p "$SANDBOX/wt" "$SANDBOX/bin"
  printf 'sleep 60\n' > "$SANDBOX/bin/agentctl-playground-night"
  export FLEET_TIME_USE_CONF="$BATS_TEST_DIRNAME/../../../.config/agent-panel/time-use.conf"
  # root stands in for the session's claude; the night run sits below it, outside the session's worktree
  (cd "$SANDBOX/bin" && exec setsid bash -c 'bash agentctl-playground-night --sha a99a6eb5b; :') >/dev/null 2>&1 3>&- &
  local root=$!; LIVE_PIDS="-$root"
  # the process is the event: wait until /proc shows the script's own exec (the anchor skips the wrapper's `bash -c`)
  until pgrep -s "$root" -f '^bash agentctl-playground-night' >/dev/null; do
    kill -0 "$root" 2>/dev/null || fail "the night stand-in exited before it started"
  done
  run live_wait "$SANDBOX/wt" "$root"
  assert_output 'test'
  # negative control: a conf without the line reads nothing
  printf 'gate agent-land\ntest bats\n' > "$SANDBOX/other.conf"
  FLEET_TIME_USE_CONF="$SANDBOX/other.conf" run live_wait "$SANDBOX/wt" "$root"
  assert_output ''
  pkill -KILL -s "$root" || true; wait "$root" 2>/dev/null || true
}

@test "a session's own background ansible-playbook apply reads as a build wait, not a plain job (ar-8686)" {
  # 2026-12-09 agent-8 (ucp-4535): an arc-pool apply on 4 hosts ran in the background while the session waited on its
  # completion notice; no conf line named it, so the shell read "background shell is not a gate or test" and drew a
  # LANDED nudge. Reads the shipped conf, so dropping the `build ansible-playbook` line fails here.
  mkdir -p "$SANDBOX/wt" "$SANDBOX/bin"
  printf 'import time\ntime.sleep(60)\n' > "$SANDBOX/bin/ansible-playbook"
  export FLEET_TIME_USE_CONF="$BATS_TEST_DIRNAME/../../../.config/agent-panel/time-use.conf"
  # root stands in for the session's claude; the apply sits below it, as `python3 <script>` the way a shebang runs it
  (cd "$SANDBOX/bin" && exec setsid bash -c 'python3 ansible-playbook playbooks/arc-pool.yml --limit arc-1,arc-2; :') >/dev/null 2>&1 3>&- &
  local root=$!; LIVE_PIDS="-$root"
  # the process is the event: wait until /proc shows the interpreter's own exec (the anchor skips the wrapper's `bash -c`)
  until pgrep -s "$root" -f '^python3 ansible-playbook' >/dev/null; do
    kill -0 "$root" 2>/dev/null || fail "the apply stand-in exited before it started"
  done
  run live_wait "$SANDBOX/wt" "$root"
  assert_output 'build'
  # the row waits on that build: no blocker, no LANDED nudge, until the stale threshold
  run b shell 0 0 0 37 1 0 0 875 MERGED PASS 1 - 2/3 x - build
  assert_output 'WORKING shell'
  # negative controls: a conf without the line reads nothing, and the same minutes on a plain job still read the blocker
  printf 'gate agent-land\ntest bats\n' > "$SANDBOX/other.conf"
  FLEET_TIME_USE_CONF="$SANDBOX/other.conf" run live_wait "$SANDBOX/wt" "$root"
  assert_output ''
  run b shell 0 0 0 37 1 0 0 875 MERGED PASS 1 - 2/3 x - jobs
  assert_output --partial 'background shell is not a gate or test'
  pkill -KILL -s "$root" || true; wait "$root" 2>/dev/null || true
}

@test "live_wait reads the platform's background preview-gate.sh as a gate, by the repo's own time-use.conf (ar-5160)" {
  # 2026-11-24 platform-agent-4 (pmp-169, PR #1666) read "background shell is not a gate or test" while its shell ran the
  # release gate (deploy wait, smoke, ~520 Playwright tests). Reads the shipped conf, so dropping the line fails here.
  # The sourced preview_gate_run form is seen only from the transcript (open_job), pinned by tests/fixtures/time-use-commands.tsv.
  mkdir -p "$SANDBOX/wt" "$SANDBOX/plat/scripts"
  printf 'sleep 60\n' > "$SANDBOX/plat/scripts/preview-gate.sh"
  export FLEET_TIME_USE_CONF="$BATS_TEST_DIRNAME/../../../.config/agent-panel/time-use.conf"
  # root stands in for the session's claude; the gate sits below it, outside the session's worktree
  (cd "$SANDBOX/plat" && exec setsid bash -c 'bash scripts/preview-gate.sh --no-e2e; :') >/dev/null 2>&1 3>&- &
  local root=$!; LIVE_PIDS="-$root"
  # the process is the event: wait until /proc shows the script's own exec (the anchor skips the wrapper's `bash -c`)
  until pgrep -s "$root" -f '^bash scripts/preview-gate\.sh' >/dev/null; do
    kill -0 "$root" 2>/dev/null || fail "the gate stand-in exited before it started"
  done
  run live_wait "$SANDBOX/wt" "$root"
  assert_output 'gate'
  # negative control: a conf without the line reads nothing
  printf 'gate agent-land\ntest bats\n' > "$SANDBOX/other.conf"
  FLEET_TIME_USE_CONF="$SANDBOX/other.conf" run live_wait "$SANDBOX/wt" "$root"
  assert_output ''
  pkill -KILL -s "$root" || true; wait "$root" 2>/dev/null || true
}

@test "live_wait reads a time-use.conf line only where it starts the argv, never inside another command's arguments (ar-3521)" {
  # 2026-11-18 ar-1284 review: the short lines (bats, make test, gh pr view) matched as a substring of any command line,
  # so `vim x.bats` and `grep make test` read as a test run. The shipped conf, as the other three readers match it.
  # `exec -a <argv0> bash <script> <args>` makes /proc show exactly `<argv0> <script> <args>`, the argv a real run has.
  mkdir -p "$SANDBOX/wt/scripts/test"
  export FLEET_TIME_USE_CONF="$BATS_TEST_DIRNAME/../../../.config/agent-panel/time-use.conf"
  local row a0 script rest want pid
  # argv0|script|args|class: first the commands that only name a test or a gate, then the real runs, wrapped and not
  for row in 'vim|x.bats||' 'grep|make|test|' 'grep|gh|pr view|' 'less|pytest.log||' 'vim|scripts/test/run.sh||' \
             'bats|x.bats||test' 'make|test||test' 'gh|pr|view 3|gate' '/bin/bash|scripts/test/run.sh||test' \
             'python3|pytest|-q|test' 'node|vitest|run|test' 'env|gh-run-wait|12 checks|gate'; do
    IFS='|' read -r a0 script rest want <<<"$row"
    printf 'sleep 60\n' > "$SANDBOX/wt/$script"
    # shellcheck disable=SC2086  # rest is a word list
    (cd "$SANDBOX/wt" && exec -a "$a0" bash "$script" $rest) >/dev/null 2>&1 3>&- &
    pid=$!
    # the process is the event: wait until /proc shows the exec, not for a delay
    until grep -qa "$script" "/proc/$pid/cmdline" 2>/dev/null; do kill -0 "$pid" || fail "the $row stand-in exited before it started"; done
    run live_wait "$SANDBOX/wt"
    assert_output "$want"
    kill "$pid"; wait "$pid" 2>/dev/null || true
    rm -f "$SANDBOX/wt/$script"
  done
}

@test "live_wait finds a gate or test process running in the session worktree, and only there" {
  # 2026-11-07 unity-core-playground-agent-30: a gate detached with & left only its until-loop in the
  # transcript (open job jobs), so a Tests run in progress read STALLED.
  mkdir -p "$SANDBOX/wt/scripts/test" "$SANDBOX/other"
  printf 'sleep 60\n' > "$SANDBOX/wt/scripts/test/ci-gate.sh"
  printf 'gate ci-gate.sh\ntest bats\n' > "$SANDBOX/time-use.conf"
  export FLEET_TIME_USE_CONF="$SANDBOX/time-use.conf"
  run live_wait "$SANDBOX/wt"
  assert_output ''
  (cd "$SANDBOX/wt" && exec -a x bash scripts/test/ci-gate.sh) >/dev/null 2>&1 3>&- &
  local pid=$!
  # the process is the event: wait until /proc shows its exec, not for a delay
  until grep -q ci-gate.sh "/proc/$pid/cmdline" 2>/dev/null; do :; done
  run live_wait "$SANDBOX/wt"
  assert_output 'queue'
  # negative controls: another worktree, and a shell that only holds the script text after -c
  run live_wait "$SANDBOX/other"
  assert_output ''
  kill "$pid"; wait "$pid" 2>/dev/null || true
  # the session's own claude names agent-land in its dispatch prompt: not a gate
  (cd "$SANDBOX/wt" && exec -a claude bash scripts/test/ci-gate.sh) >/dev/null 2>&1 3>&- &
  pid=$!
  until grep -q ci-gate.sh "/proc/$pid/cmdline" 2>/dev/null; do :; done
  run live_wait "$SANDBOX/wt"
  assert_output ''
  kill "$pid"; wait "$pid" 2>/dev/null || true
  (cd "$SANDBOX/wt" && exec bash -c 'sleep 60; : scripts/test/ci-gate.sh') >/dev/null 2>&1 3>&- &
  pid=$!
  until grep -q ci-gate.sh "/proc/$pid/cmdline" 2>/dev/null; do :; done
  run live_wait "$SANDBOX/wt"
  assert_output ''
  kill "$pid"; wait "$pid" 2>/dev/null || true
}

@test "live_wait reads /proc once a pass: a later call sees the snapshot, an empty ppid file does not blind the cwd match (ar-2304)" {
  mkdir -p "$SANDBOX/wt/scripts/test"
  printf 'sleep 60\n' > "$SANDBOX/wt/scripts/test/ci-gate.sh"
  printf 'gate ci-gate.sh\n' > "$SANDBOX/time-use.conf"
  export FLEET_TIME_USE_CONF="$SANDBOX/time-use.conf" PROC_SNAP="$SANDBOX/procs"
  run live_wait "$SANDBOX/wt"
  assert_output ''
  [ -s "$PROC_SNAP.cwd" ]
  (cd "$SANDBOX/wt" && exec -a x bash scripts/test/ci-gate.sh) >/dev/null 2>&1 3>&- &
  local pid=$!
  # the process is the event: wait until /proc shows its exec, not for a delay
  until grep -q ci-gate.sh "/proc/$pid/cmdline" 2>/dev/null; do :; done
  # the pass's snapshot predates the gate: the next tick sees it
  run live_wait "$SANDBOX/wt"
  assert_output ''
  rm -f "$PROC_SNAP".*
  proc_snapshot "$PROC_SNAP"
  : > "$PROC_SNAP.ppid"   # a failed ps
  run live_wait "$SANDBOX/wt"
  assert_output 'queue'
  kill "$pid"; wait "$pid" 2>/dev/null || true
}

@test "a silent agent-land waiting on its checks or the landing slot is a queue gate, whatever its output age (ar-2244)" {
  # 2026-11-13 agent-1 (#2421 queued behind #2514), agent-13 (#2500) and agent-3 (#2448) were gating
  # and read "background shell idle over 120m": agent-land waits on a queued run with no limit.
  mkdir -p "$SANDBOX/wt" "$SANDBOX/other"
  printf 'sleep 60\n' > "$SANDBOX/wt/agent-land"
  printf 'gate agent-land\n' > "$SANDBOX/time-use.conf"
  export FLEET_TIME_USE_CONF="$SANDBOX/time-use.conf"
  local pid
  (cd "$SANDBOX/wt" && exec -a x bash agent-land 2421 --item x) >/dev/null 2>&1 3>&- &
  pid=$!
  # the process is the event: wait until /proc shows its exec, not for a delay
  until grep -q agent-land "/proc/$pid/cmdline" 2>/dev/null; do :; done
  run live_wait "$SANDBOX/wt"
  assert_output 'queue'
  # and the row built from that class stays WORKING with the shell silent for 5h
  run b shell 0 0 0 300 1 0 0 2421 OPEN PEND 1 - 2/3 x - queue
  assert_output 'WORKING shell'
  # negative controls: another worktree, and the session's own claude (its argv names agent-land)
  run live_wait "$SANDBOX/other"
  assert_output ''
  kill "$pid"; wait "$pid" 2>/dev/null || true
  (cd "$SANDBOX/wt" && exec -a claude bash agent-land) >/dev/null 2>&1 3>&- &
  pid=$!
  until grep -q agent-land "/proc/$pid/cmdline" 2>/dev/null; do :; done
  run live_wait "$SANDBOX/wt"
  assert_output ''
  kill "$pid"; wait "$pid" 2>/dev/null || true
}

@test "a shell running a Unity authoring build reads WORKING, a plain job STALLED (ar-2061)" {
  # 2026-11-12 unity-core-playground agent-8 (37m) and agent-9 (29m) waited on the Unity slot flock in
  # scripts/authoring/unity-method.sh and read "background shell is not a gate or test".
  run b shell 0 0 0 37 1 0 0 875 MERGED PASS 1 - 2/3 x - build
  assert_output 'WORKING shell'
  # negative controls: the same minutes on a plain job, and a build past the stale threshold
  run b shell 0 0 0 37 1 0 0 875 MERGED PASS 1 - 2/3 x - jobs
  assert_output --partial 'background shell is not a gate or test'
  run b shell 0 0 0 200 1 0 0 875 MERGED PASS 1 - 2/3 x - build
  assert_output --partial 'background shell idle over 120m'
}

@test "live_wait reads a unity-method.sh process as build, after a gate and a test (ar-2061)" {
  mkdir -p "$SANDBOX/wt/scripts/authoring" "$SANDBOX/other"
  printf 'sleep 60\n' > "$SANDBOX/wt/scripts/authoring/unity-method.sh"
  printf 'gate agent-land\ntest bats\nbuild unity-method.sh\n' > "$SANDBOX/time-use.conf"
  export FLEET_TIME_USE_CONF="$SANDBOX/time-use.conf"
  (cd "$SANDBOX/wt" && exec bash scripts/authoring/unity-method.sh RenderCli) >/dev/null 2>&1 3>&- &
  local pid=$!
  # the process is the event: wait until /proc shows its exec, not for a delay
  until grep -q unity-method.sh "/proc/$pid/cmdline" 2>/dev/null; do kill -0 "$pid" || fail "the build stand-in exited before it started"; done
  run live_wait "$SANDBOX/wt"
  assert_output 'build'
  # negative controls: another worktree, and a conf with no build line
  run live_wait "$SANDBOX/other"
  assert_output ''
  printf 'gate agent-land\ntest bats\n' > "$SANDBOX/time-use.conf"
  run live_wait "$SANDBOX/wt"
  assert_output ''
  kill "$pid"; wait "$pid" 2>/dev/null || true
}

@test "a live landing-queue gate is WORKING past FLEET_SHELL_STALE_MIN, a gate that is not queued is idle (ar-2346)" {
  # 2026-11-13 agents 25, 37, 40 and 68 each ran a gate-and-land.sh or ci-gate.sh waiting for its landing
  # turn behind another PR (checks every 120s, gives up after 280m); the row read idle over 120m.
  run b shell 0 0 0 200 1 0 0 875 MERGED PASS 1 - 2/3 x - queue
  assert_output 'WORKING shell'
  # negative controls: the same minutes on a plain gate, and a finished plan, still read as before
  run b shell 0 0 0 200 1 0 0 875 MERGED PASS 1 - 2/3 x - gate
  assert_output 'LANDED PR #875 merged, tree clean, next phase: x, background shell idle over 120m'
  run b shell 0 0 0 200 1 0 0 875 MERGED PASS 1 - 3/3 - - queue
  assert_output 'DONE PR #875 merged, tree clean, all 3 phases done, background shell still running'
}

@test "live_wait reads a gate-and-land.sh, ci-gate.sh, agent-land or gate-line.py --recheck process as queue, and only those (ar-2346)" {
  mkdir -p "$SANDBOX/wt/scripts/test"
  printf 'sleep 60\n' > "$SANDBOX/wt/scripts/test/gate-and-land.sh"
  printf 'gate gh-run-wait\n' > "$SANDBOX/time-use.conf"
  export FLEET_TIME_USE_CONF="$SANDBOX/time-use.conf"
  local pid
  # a gate that is not queue-shaped stays a gate: gh-run-wait is a conf gate line, not a queue gate
  printf 'sleep 60\n' > "$SANDBOX/wt/gh-run-wait"
  (cd "$SANDBOX/wt" && exec bash gh-run-wait 12 checks) >/dev/null 2>&1 3>&- &
  pid=$!
  until grep -q gh-run-wait "/proc/$pid/cmdline" 2>/dev/null; do :; done
  run live_wait "$SANDBOX/wt"
  assert_output 'gate'
  kill "$pid"; wait "$pid" 2>/dev/null || true
  # the process is the event: wait until /proc shows its exec, not for a delay
  (cd "$SANDBOX/wt" && exec -a x bash scripts/test/gate-and-land.sh) >/dev/null 2>&1 3>&- &
  pid=$!
  until grep -q gate-and-land.sh "/proc/$pid/cmdline" 2>/dev/null; do :; done
  run live_wait "$SANDBOX/wt"
  assert_output 'queue'
  # the same process in another worktree is not this session's
  mkdir -p "$SANDBOX/other"
  run live_wait "$SANDBOX/other"
  assert_output ''
  kill "$pid"; wait "$pid" 2>/dev/null || true
  # gate-line.py --recheck is one, and a list from FLEET_QUEUE_GATES replaces the default
  printf 'sleep 60\n' > "$SANDBOX/wt/gate-line.py"
  (cd "$SANDBOX/wt" && exec -a x bash gate-line.py --recheck) >/dev/null 2>&1 3>&- &
  pid=$!
  until grep -q 'gate-line.py' "/proc/$pid/cmdline" 2>/dev/null; do :; done
  run live_wait "$SANDBOX/wt"
  assert_output 'queue'
  # the queue wait does not depend on time-use.conf being readable
  FLEET_TIME_USE_CONF="$SANDBOX/missing.conf" run live_wait "$SANDBOX/wt"
  assert_output 'queue'
  FLEET_QUEUE_GATES='nothing-like-it' run live_wait "$SANDBOX/wt"
  assert_output ''
  # gate-line.py without --recheck is not a queue wait
  kill "$pid"; wait "$pid" 2>/dev/null || true
  (cd "$SANDBOX/wt" && exec -a x bash gate-line.py --check) >/dev/null 2>&1 3>&- &
  pid=$!
  until grep -q 'gate-line.py' "/proc/$pid/cmdline" 2>/dev/null; do :; done
  run live_wait "$SANDBOX/wt"
  assert_output ''
  kill "$pid"; wait "$pid" 2>/dev/null || true
}

@test "queue_gate_of: the minutes the session's oldest queue gate has run, and nothing without one (ar-2525)" {
  # 2026-11-15 unity-core-playground-agent-3's gate-and-land.sh sat 3.5h in the landing-slot queue, and no line named the wait.
  mkdir -p "$SANDBOX/wt/scripts/test"
  printf 'sleep 60\n' > "$SANDBOX/wt/scripts/test/gate-and-land.sh"
  printf 'sleep 60\n' > "$SANDBOX/wt/waiter.sh"
  printf 'gate gh-run-wait\n' > "$SANDBOX/time-use.conf"
  export FLEET_TIME_USE_CONF="$SANDBOX/time-use.conf"
  local gate other
  queue_gate_min() { queue_gate_of "$@" | cut -f1; }
  # ps answers the age of the pids it is asked about: the gate 3.5h, anything else 5h
  ps() {
    if [ "${1:-}" = -o ] && [ "${2:-}" = etimes=,pid= ]; then
      local p; for p in ${4//,/ }; do [ "$p" = "$gate" ] && echo " 12600 $p" || echo " 18000 $p"; done
    else command ps "$@"; fi
  }
  # a gate that is not queue-shaped has no landing wait, however old
  (cd "$SANDBOX/wt" && exec -a x bash waiter.sh gh-run-wait) >/dev/null 2>&1 3>&- &
  other=$!
  until grep -q gh-run-wait "/proc/$other/cmdline" 2>/dev/null; do :; done
  LIVE_PIDS="$other"
  run queue_gate_min "$SANDBOX/wt"
  assert_output ''
  (cd "$SANDBOX/wt" && exec -a x bash scripts/test/gate-and-land.sh) >/dev/null 2>&1 3>&- &
  gate=$!
  until grep -q gate-and-land.sh "/proc/$gate/cmdline" 2>/dev/null; do :; done
  LIVE_PIDS="$other $gate"
  run queue_gate_min "$SANDBOX/wt"
  assert_output '210'
  # negative controls: another worktree, and the knob naming no gate
  mkdir -p "$SANDBOX/other"
  run queue_gate_min "$SANDBOX/other"
  assert_output ''
  FLEET_QUEUE_GATES='nothing-like-it' run queue_gate_min "$SANDBOX/wt"
  assert_output ''
}

@test "queue_gate_of: the oldest gate's minutes, the repo it lands in and the PR agent-land names (ar-4303)" {
  # 2026-11-21 lab/dotfiles-agent-24 waited on a lander for unity-core-playground #2492 and its line read dotfiles #2492.
  local qlive=""; local -a qline=() qvalid=(); local -A qidx=()  # collect declares the index q_index fills
  mkdir -p "$SANDBOX/wt"
  git -C "$SANDBOX/wt" init -q
  git -C "$SANDBOX/wt" remote add origin https://github.com/o/ucp.git
  printf 'sleep 60\n' > "$SANDBOX/wt/agent-land"
  printf 'gate gh-run-wait\n' > "$SANDBOX/time-use.conf"
  export FLEET_TIME_USE_CONF="$SANDBOX/time-use.conf"
  local gate
  ps() {
    if [ "${1:-}" = -o ] && [ "${2:-}" = etimes=,pid= ]; then
      local p; for p in ${4//,/ }; do echo " 600 $p"; done
    else command ps "$@"; fi
  }
  # the checkout's own origin and the number agent-land names
  (cd "$SANDBOX/wt" && exec -a x bash agent-land 2492 --item x) >/dev/null 2>&1 3>&- &
  gate=$!
  until grep -q 'agent-land' "/proc/$gate/cmdline" 2>/dev/null; do :; done
  LIVE_PIDS="$gate"
  run queue_gate_of "$SANDBOX/wt"
  assert_output "$(printf '10\to/ucp\t2492\t%s' "$(readlink -f "$SANDBOX/wt")")"
  kill "$gate"; wait "$gate" 2>/dev/null || true
  # --repo outranks the checkout, and a gate that names no number reads -
  (cd "$SANDBOX/wt" && exec -a x bash agent-land --repo a/b) >/dev/null 2>&1 3>&- &
  gate=$!
  until grep -q 'a/b' "/proc/$gate/cmdline" 2>/dev/null; do :; done
  LIVE_PIDS="$gate"
  run queue_gate_of "$SANDBOX/wt"
  assert_output "$(printf '10\ta/b\t-\t%s' "$(readlink -f "$SANDBOX/wt")")"
  kill "$gate"; wait "$gate" 2>/dev/null || true
  # flags before the number, and a number inside --phase text, are not the PR; the item's own pr: names the repo
  CACHE="$SANDBOX/pass"; mkdir -p "$CACHE"
  printf '%s\n' '{"slug":"other","pr":"z/z#2492"}' '{"slug":"it","pr":"x/y#5 a/c#2492"}' > "$CACHE/qall"
  q_index "$CACHE/qall"
  (cd "$SANDBOX/wt" && exec -a x bash agent-land --item it 2492 --phase "Phase 3 of 4") >/dev/null 2>&1 3>&- &
  gate=$!
  until grep -q 'Phase' "/proc/$gate/cmdline" 2>/dev/null; do :; done
  LIVE_PIDS="$gate"
  run queue_gate_of "$SANDBOX/wt"
  assert_output "$(printf '10\ta/c\t2492\t%s' "$(readlink -f "$SANDBOX/wt")")"
  kill "$gate"; wait "$gate" 2>/dev/null || true
  : > "$CACHE/qall"; q_index "$CACHE/qall"
  (cd "$SANDBOX/wt" && exec -a x bash agent-land --item it --phase "Phase 3 of 4") >/dev/null 2>&1 3>&- &
  gate=$!
  until grep -q 'Phase' "/proc/$gate/cmdline" 2>/dev/null; do :; done
  LIVE_PIDS="$gate"
  run queue_gate_of "$SANDBOX/wt"
  assert_output "$(printf '10\to/ucp\t-\t%s' "$(readlink -f "$SANDBOX/wt")")"
  kill "$gate"; wait "$gate" 2>/dev/null || true
  # a checkout with no origin has no repo
  rm -rf "$SANDBOX/wt/.git"
  (cd "$SANDBOX/wt" && exec -a x bash agent-land 7) >/dev/null 2>&1 3>&- &
  gate=$!
  until grep -q 'agent-land' "/proc/$gate/cmdline" 2>/dev/null; do :; done
  LIVE_PIDS="$gate"
  run queue_gate_of "$SANDBOX/wt"
  assert_output "$(printf '10\t-\t7\t%s' "$(readlink -f "$SANDBOX/wt")")"
  kill "$gate"; wait "$gate" 2>/dev/null || true
}

@test "wait_project names the project of the worktree a queue gate runs in, only when it is not the session's own (ar-9013)" {
  # 2026-12-11 hp-victus dotfiles-agent-6 gated a unity-core-playground PR and its landing: line read as a dotfiles wait.
  resolve_project_name() { case "$1" in */ucp-wt*) echo unity-core-playground ;; */dot-wt*) echo dotfiles ;; /tmp*) echo _unscoped ;; esac; }
  run wait_project /w/ucp-wt/scripts /w/dot-wt
  assert_output unity-core-playground
  # negative controls: the session's own project, no gate dir, a dir no project owns
  run wait_project /w/dot-wt/scripts /w/dot-wt
  [ "$output" = - ]
  run wait_project - /w/dot-wt
  [ "$output" = - ]
  run wait_project /w/elsewhere /w/dot-wt
  [ "$output" = - ]
  # the reserved name for a path no project owns (a scratch dir, a removed worktree) is no project
  run wait_project /tmp/scratch /w/dot-wt
  [ "$output" = - ]
}

@test "wait_project names the project of the repo a gate lands in, run from the session's own worktree (ar-10111)" {
  # 2026-12-16 unity-core sessions ran agent-land on unity-core-playground PRs from their unity-core worktrees, and
  # the landing: line read 'unity-core, 0 PRs in the landing queue'.
  resolve_project_name() { case "$1" in */uc-wt*) echo unity-core ;; */ucp-wt*) echo unity-core-playground ;; esac; }
  project_lookup() { case "$1" in */unity-core-playground) echo unity-core-playground ;; */unity-core) echo unity-core ;; *) return 1 ;; esac; }
  run wait_project /w/uc-wt /w/uc-wt O/unity-core-playground
  assert_output unity-core-playground
  # the repo wins over the gate's directory, and a repo no project names falls back to that directory
  run wait_project /w/ucp-wt /w/uc-wt O/unity-core
  [ "$output" = - ]
  run wait_project /w/ucp-wt /w/uc-wt O/unknown
  assert_output unity-core-playground
  # negative controls: no repo is the directory's answer, as before; a worker's gate (no directory) still names its repo's
  run wait_project /w/uc-wt /w/uc-wt -
  [ "$output" = - ]
  run wait_project - /w/uc-wt O/unity-core-playground
  assert_output unity-core-playground
}

@test "queue_match takes a gate-and-land.sh, ci-gate.sh, agent-land or gate-line.py --recheck argument, and not a reader of its log (ar-2346)" {
  queue_match 'bash scripts/test/gate-and-land.sh 2102 ' gate-and-land.sh
  queue_match 'bash ci-gate.sh ' ci-gate.sh
  queue_match 'python3 gate-line.py --repo x --recheck ' 'gate-line.py --recheck'
  queue_match 'python3 gate-line.py --recheck=1 ' 'gate-line.py --recheck'
  # negative controls: no --recheck, a log or an editor that only names the script
  ! queue_match 'python3 gate-line.py --check ' 'gate-line.py --recheck'
  ! queue_match 'tail -f logs/ci-gate.sh.log ' ci-gate.sh
  ! queue_match 'tail -f scripts/test/ci-gate.sh ' ci-gate.sh
  ! queue_match 'vim scripts/test/ci-gate.sh ' ci-gate.sh
  ! queue_match 'shellcheck gate-and-land.sh ' gate-and-land.sh
  queue_match 'bash /home/u/.local/bin/agent-land 2421 --item x ' agent-land
  ! queue_match 'ugrep agent-land logs ' agent-land
  ! queue_match 'watch -n5 pgrep -f agent-land ' agent-land
  ! queue_match 'git log --grep agent-land ' agent-land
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

@test "self_wait finds a tail the shell exec-ed, waiting on its own pid (ar-1118)" {
  printf 'exec tail --pid=$$ -f /dev/null\n' > "$SANDBOX/waits.sh"
  setsid bash -c 'bash "$1"; :' _ "$SANDBOX/waits.sh" >/dev/null 2>&1 3>&- &
  local root=$! tl="" spins=0
  LIVE_PIDS="-$root"
  until [ -n "$tl" ] && grep -q tail "/proc/$tl/cmdline" 2>/dev/null; do
    kill -0 "$root" || fail 'the stand-in exited before tail started'
    [ $((++spins)) -lt 20000 ] || fail 'tail never started'
    tl="$(pgrep -P "$root" -x tail || :)"
  done
  run self_wait "$root"
  assert_output 'hung'
}

@test "a shell waiting on itself is not WORKING, and is a blocker on the row (ar-1118)" {
  FLEET_IDLE_MIN=20 FLEET_SHELL_STALE_MIN=120
  # an open green PR, 25m idle: a real gate would read WORKING shell
  run b shell 0 0 0 25 1 0 0 875 OPEN PASS 1 - 2/3 next - gate
  assert_output 'WORKING shell'
  run b shell 0 0 0 25 1 0 0 875 OPEN PASS 1 - 2/3 next - hung
  assert_output 'STALLED PR #875 green, not merged, background shell is waiting on itself (tail --pid of its own parent)'
  # just ended a turn: not yet
  run b shell 0 0 0 19 1 0 0 875 OPEN PASS 1 - 2/3 next - hung
  assert_output 'WORKING shell'
  run work_blockers '' shell 0 0 0 25 1 0 0 875 OPEN PASS 1 - 2/3 next - hung
  assert_output --partial 'background shell is waiting on itself'
  # negative controls: any other job names no such blocker, nor does a session that is not in a shell
  run work_blockers '' shell 0 0 0 25 1 0 0 875 OPEN PASS 1 - 2/3 next - gate
  refute_output --partial 'waiting on itself'
  run work_blockers '' idle 0 0 0 25 1 0 0 875 OPEN PASS 1 - 2/3 next - hung
  refute_output --partial 'waiting on itself'
  # a finished plan is DONE and told to stop its shell: not a blocker
  run work_blockers '' shell 0 0 0 25 1 0 0 875 MERGED PASS 1 - 3/3 - - hung
  assert_output ''
}

@test "live checkout descendants keep a shell WORKING while an idle sleep loop stays STALLED (ar-1065)" {
  # Deterministic /proc snapshot: pid 1 has a readable cmdline but is never in live_wait's
  # ancestor exclusion (which stops at init). All process discovery is stubbed; no job starts.
  mkdir -p "$SANDBOX/wt" "$SANDBOX/other"
  printf 'gate ci-gate.sh\ntest bats\n' > "$SANDBOX/time-use.conf"
  export FLEET_TIME_USE_CONF="$SANDBOX/time-use.conf"
  ls() { printf 'lrwx------ 1 user user 0 Nov 8 00:00 /proc/1/cwd -> %s\n' "$SANDBOX/other"; }
  ps() { printf '1 4343\n4343 4242\n4242 0\n'; }
  tr() { printf '%s ' "$PROCESS_CMD"; }
  local PROCESS_CMD job
  for PROCESS_CMD in 'git submodule update --init --recursive' \
      '/usr/bin/git -c filter.lfs.required=true submodule update --init' \
      'git submodule--helper update --recursive' 'git -C target checkout main' 'git clone repo target' \
      'git lfs pull' 'git-lfs smudge -- path' 'git-lfs filter-process'; do
    job="$(live_wait "$SANDBOX/wt" 4242)"
    [ "$job" = checkout ]
    run b shell 0 0 0 33 1 2 0 - - - 1 - 1/2 x - "$job"
    assert_output 'WORKING shell'
    # A still-live operation retains the same stale-shell limit as gates and tests.
    run b shell 0 0 0 120 1 2 0 - - - 1 - 1/2 x - "$job"
    assert_output 'STALLED 2 dirty file(s), no PR, background shell idle over 120m'
    # Neither a missing root nor an unrelated session can claim the transfer.
    run live_wait "$SANDBOX/wt" 9999
    assert_output ''
    run live_wait "$SANDBOX/wt"
    assert_output ''
  done
  PROCESS_CMD='git-lfs filter-process'
  run live_wait "$SANDBOX/other"
  assert_output 'checkout'
  FLEET_TIME_USE_CONF="$SANDBOX/missing" run live_wait "$SANDBOX/wt" 4242
  assert_output 'checkout'
  for PROCESS_CMD in 'sleep 60' 'bash -c while sleep 60; do git submodule update; done' \
      'git status' 'git log --grep=checkout' 'echo git lfs smudge' \
      'git-lfs version' 'claude prompt git submodule update'; do
    job="$(live_wait "$SANDBOX/wt" 4242)"
    [ -z "$job" ]
    run b shell 0 0 0 33 1 2 0 - - - 1 - 1/2 x - "${job:-jobs}"
    assert_output 'STALLED 2 dirty file(s), no PR, background shell is not a gate or test'
  done
}

@test "a finished plan is DONE past FLEET_IDLE_MIN even with a background shell" {
  # 2026-10-27: hub/dotfiles:1 sat 5/5 for over an hour as WORKING shell, never told to wind down.
  run b shell 0 0 0 20 1 0 0 875 MERGED PASS 1 - 3/3 -
  assert_output 'DONE PR #875 merged, tree clean, all 3 phases done, background shell still running'
  run b shell 0 0 0 19 1 0 0 875 MERGED PASS 1 - 3/3 -
  assert_output 'WORKING shell'
  # an open ask is not finished, and it is the human's, not the shell's
  run b shell 0 1 0 20 1 0 0 875 MERGED PASS 1 - 3/3 -
  assert_output 'NEEDS 1 pending ask(s)'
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
  jq -r .reason <<<"$output" | grep -q 'background shell idle over 120m'
  # negative control: a fresh log does not rescue a shell that is not a gate or test
  touch "$SANDBOX/wt/Logs/gate.txt"
  PANEL_STATUS=shell PANEL_JOB=jobs PANEL_IDLE_S=$((200 * 60)) panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  jq -r .reason <<<"$output" | grep -q 'not a gate or test'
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
  jq -r .reason <<<"$output" | grep -q 'background shell idle over 120m'
  # negative controls: a fresh file of a task the transcript saw finish, or of an open task that is not a gate
  # or test (a dev server beside a hung gate), does not count
  touch "$done" "$srv"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = "LANDED" ]
  run open_outputs "$SANDBOX/t.jsonl"
  assert_output "$out"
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
  jq -r .reason <<<"$output" | grep -q 'not a gate or test'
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
  jq -r .reason <<<"$output" | grep -q 'pgrep -f matches the loop.s own shell'
  ! jq -r .reason <<<"$output" | grep -q 'not a gate or test'
  # gate <PR>: a gate-and-land.sh of its own session (setsid: teardown kills the group and its sleep), up before it returns
  gate() {
    (exec setsid bash "$SANDBOX/gate-and-land.sh" "$1") >/dev/null 2>&1 3>&- &
    LIVE_PIDS="${LIVE_PIDS:-} -$!"
    until tr "\0" " " 2>/dev/null < "/proc/$!/cmdline" | grep -q "gate-and-land.sh $1"; do kill -0 "$!" 2>/dev/null || fail "gate $1 exited"; done
  }
  # negative controls: a gate of another PR (the loop's pattern names 7431211), and a claude whose dispatch prompt names agent-land
  gate 7431999
  printf '#!/usr/bin/env bash\nsleep 300\n' > "$SANDBOX/stub.sh"
  (exec setsid bash -c 'exec -a claude bash "$@"' x "$SANDBOX/stub.sh" 'dispatch prompt' zz-land-2121 7431211) >/dev/null 2>&1 3>&- &
  LIVE_PIDS="${LIVE_PIDS:-} -$!"
  until tr "\0" " " 2>/dev/null < "/proc/$!/cmdline" | grep -q zz-land-2121; do kill -0 "$!" 2>/dev/null || fail "claude stub exited"; done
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
  until tr "\0" " " 2>/dev/null < "/proc/$!/cmdline" | grep -q "stub.sh zz-land-2121 1"; do kill -0 "$!" 2>/dev/null || fail "stub exited"; done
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
  jq -r .reason <<<"$output" | grep -vq 'not a gate or test'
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
    until tr "\0" " " 2>/dev/null < "/proc/$!/cmdline" | grep -q "zz-gl-5157.sh $2"; do kill -0 "$!" 2>/dev/null || fail "gate $2 exited"; done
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

@test "pgrep_pattern reads the literal pattern after pgrep, and nothing for one the shell expands (ar-2121)" {
  run pgrep_pattern "until ! pgrep -f 'gate-and-land.sh 12'; do sleep 2; done"
  assert_output 'gate-and-land.sh 12'
  run pgrep_pattern 'while pgrep -fa "agent-land 7" >/dev/null; do :; done'
  assert_output 'agent-land 7'
  run pgrep_pattern 'until ! pgrep -u kb -f gate-and-land.sh; do :; done'
  assert_output 'gate-and-land.sh'
  # negative controls: an expanded word, a command with no pgrep pattern
  run pgrep_pattern 'until ! pgrep -f "gate-and-land.sh $PR"; do :; done'
  assert_failure
  run pgrep_pattern 'until ! pgrep -f "$(cat gate.pid)"; do :; done'
  assert_failure
  run pgrep_pattern 'sleep 5'
  assert_failure
}

@test "end to end: a red gate line is CI running while the session's own gate shell waits for the landing slot (ar-2366)" {
  # 2026-11-13 agent-15 #2546, agent-18 #2516 and agent-68 #2483 read STALLED CI red: each one's
  # gate-and-land.sh was queued behind #2559 for the landing slot, so no Tests run was on its head
  # yet, and Checks' Merge gate line refused the head until one is.
  landed_fixture
  export FLEET_MAIN_TTL=0 MAIN_CACHE="$SANDBOX/cache" FLEET_SHELL_STALE_MIN=30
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
  export FLEET_MAIN_TTL=0 MAIN_CACHE="$SANDBOX/cache" FLEET_TIME_USE_CONF="$SANDBOX/time-use.conf"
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
  # branch_runs is asked only once CI decides the line
  branch_runs() { echo x >> "$SANDBOX/asked"; cat "$SANDBOX/runs"; }
  echo "$open" > "$SANDBOX/runs"
  [ "$(activity_line parked test - "$SANDBOX" feat/x h "$now")" = parked ]
  [ "$(activity_line busy test Edit:x "$SANDBOX" feat/x h "$now")" = testing ]
  [ "$(activity_line busy build Edit:x "$SANDBOX" feat/x h "$now")" = building ]
  [ "$(activity_line busy agent 'Edit: fleet-sessions' "$SANDBOX" feat/x h "$now")" = editing ]
  [ ! -e "$SANDBOX/asked" ]
  [ "$(activity_line busy agent 'Bash: make' "$SANDBOX" feat/x h "$now")" = 'waiting on Tests 20m +1' ]
  # runs of another head say nothing about this one
  [ "$(activity_line idle gate - "$SANDBOX" feat/x other "$now")" = gating ]
  # Tests went green on a re-run, Lint is red, a cancelled run decides nothing
  echo "$red" > "$SANDBOX/runs"
  [ "$(activity_line idle gate - "$SANDBOX" feat/x h "$now")" = 'red on Lint' ]
  # a workflow is its file: a green under another title clears the red (ar-1048)
  echo "[$(run_row 'Tests (affected)' completed '"failure"' h 1),$(run_row 'Tests (all)' completed '"success"' h 2)]" > "$SANDBOX/runs"
  [ "$(activity_line idle gate - "$SANDBOX" feat/x h "$now")" = gating ]
  # on a branch a partial run is the gate, so its red counts: FLEET_PARTIAL_RUNS is main_state's alone
  echo "[$(run_row 'Tests (affected)' completed '"failure"' h 1)]" > "$SANDBOX/runs"
  [ "$(activity_line idle gate - "$SANDBOX" feat/x h "$now")" = 'red on Tests (affected)' ]
  # no dir (the default branch, or no git) reads no CI
  [ "$(activity_line idle none - - feat/x h "$now")" = idle ]
  [ "$(activity_line '' - - - - - "$now")" = - ]
  [ "$(wc -l < "$SANDBOX/asked")" -eq 5 ]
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
}

@test "resume_killed_gate names the newest notice's first killed gate or test until any gate runs, and a finished session is left to DONE (ar-1902)" {
  export FLEET_TIME_USE_CONF="$BATS_TEST_DIRNAME/../../../.config/agent-panel/time-use.conf"
  killed_gate_transcript "$SANDBOX/t.jsonl" 'scripts/test/run.sh --filter Playground.PlayTests.OutfitsPlayTests'
  run resume_killed_gate "$SANDBOX/t.jsonl"
  assert_output "$(printf 'test scripts/test/run.sh\t2026-11-12T15:43')"
  # two shells in one notice: a dev server first, then a train wait
  jq -cn '{type: "assistant", message: {content: [{type: "tool_use", id: "toolu_s", name: "Bash", input: {command: "pnpm dev"}},
    {type: "tool_use", id: "toolu_w", name: "Bash", input: {command: "gh-run-wait 4321"}}]}}' > "$SANDBOX/t2.jsonl"
  jq -cn '{type: "user", timestamp: "2026-11-12T15:43:35.000Z", message: {content: "<task-notification>\n<task-id>a</task-id>\n<tool-use-id>toolu_s</tool-use-id>\n<task-id>b</task-id>\n<tool-use-id>toolu_w</tool-use-id>\n<status>stopped</status>\n<summary>2 Background shell commands didn'"'"'t finish before the previous session ended</summary>\n</task-notification>"}}' >> "$SANDBOX/t2.jsonl"
  run resume_killed_gate "$SANDBOX/t2.jsonl"
  assert_output "$(printf 'gate gh-run-wait\t2026-11-12T15:43')"
  run resume_killed_gate "$SANDBOX/missing.jsonl"
  assert_output ''
  # any later gate or test clears it (the session landed another way), and a newer notice that killed no gate leaves
  # the older one standing (ar-1902 review)
  killed_gate_transcript "$SANDBOX/t.jsonl"
  cp "$SANDBOX/t.jsonl" "$SANDBOX/t3.jsonl"
  jq -cn '{type: "assistant", message: {content: [{type: "tool_use", id: "toolu_l", name: "Bash", input: {command: "agent-land 12 --item ucp-634"}}]}}' >> "$SANDBOX/t.jsonl"
  run resume_killed_gate "$SANDBOX/t.jsonl"
  assert_output ''
  jq -cn '{type: "assistant", message: {content: [{type: "tool_use", id: "toolu_x", name: "Bash", input: {command: "sleep 600"}}]}}' >> "$SANDBOX/t3.jsonl"
  jq -cn '{type: "user", timestamp: "2026-11-13T09:00:00.000Z", message: {content: "<task-notification>\n<tool-use-id>toolu_x</tool-use-id>\n<status>stopped</status>\n<summary>Background shell command didn'"'"'t finish before the previous session ended</summary>\n</task-notification>"}}' >> "$SANDBOX/t3.jsonl"
  run resume_killed_gate "$SANDBOX/t3.jsonl"
  assert_output "$(printf 'gate gate-and-land.sh\t2026-11-12T15:43')"
  # stopped_bucket: a nightly-red suspect, a PR conflict and a red CI run keep their own row; another STALLED row does not
  run stopped_bucket "$SANDBOX/t3.jsonl" 'STALLED nightly red after PR #12: Tests (all)' 'Tests (all)'
  assert_output ''
  run stopped_bucket "$SANDBOX/t3.jsonl" 'STALLED PR #12 conflicts with the default branch' -
  assert_output ''
  run stopped_bucket "$SANDBOX/t3.jsonl" 'STALLED PR #12 CI red' -
  assert_output ''
  run stopped_bucket "$SANDBOX/t3.jsonl" 'STALLED 2 dirty file(s), no PR' -
  assert_output "$(printf 'STALLED resume killed its background gate (gate-and-land.sh) before it finished\t2026-11-12T15:43')"
  # every phase ticked and the PR merged: finished, so not this row's
  landed_fixture
  phases_plan '- [x] Phase 1: fleet-sessions (#875)'
  killed_gate_transcript "$SANDBOX/t.jsonl"
  PANEL_TRANSCRIPT="$SANDBOX/t.jsonl" PANEL_IDLE_S=300 panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" != STALLED ]
}

@test "self_wait reads a tail --pid on another process as an event wait, and the row stays WORKING (ar-2426)" {
  # 2026-11-14: a `tail --pid <pid>` waiting on another process, the event wait the rules ask for,
  # read "background shell is not a gate or test" and drew a nudge.
  setsid bash -c 'sleep 60 & bash -c "tail --pid=\$1 -f /dev/null; :" _ "$!"; :' >/dev/null 2>&1 3>&- &
  local root=$! tl="" spins=0
  LIVE_PIDS="-$root"
  until [ -n "$tl" ] && grep -q tail "/proc/$tl/cmdline" 2>/dev/null; do
    kill -0 "$root" || fail 'the stand-in exited before tail started'
    [ $((++spins)) -lt 20000 ] || fail 'tail never started'
    # its own session only: before the inner bash forked, `pgrep -P 0` found a CI job pod's PID 1, `tail -f /dev/null`
    tl="$(pgrep -s "$root" -x tail || :)"   # none yet is exit 1, not a failure
  done
  run self_wait "$root"
  assert_output 'wait'
  FLEET_IDLE_MIN=20 FLEET_SHELL_STALE_MIN=120
  run b shell 0 0 0 25 1 0 0 875 MERGED PASS 1 - 2/3 x - wait
  assert_output 'WORKING shell'
  # past FLEET_SHELL_STALE_MIN it is bucketed on its facts, as a gate is
  run b shell 0 0 0 120 1 0 0 875 MERGED PASS 1 - 2/3 x - wait
  assert_output 'LANDED PR #875 merged, tree clean, next phase: x, background shell idle over 120m'
  # a tail on a shell further up its own tree than its parent is hung, not a wait
  setsid bash -c 'bash -c '\''g=$$ bash -c "tail --pid=\$g -f /dev/null; :"; :'\''; :' >/dev/null 2>&1 3>&- &
  local deep=$!
  LIVE_PIDS="$LIVE_PIDS -$deep"; spins=0
  until pgrep -s "$deep" -x tail >/dev/null; do
    kill -0 "$deep" || fail 'the deep stand-in exited before tail started'
    [ $((++spins)) -lt 20000 ] || fail 'deep tail never started'
  done
  run self_wait "$deep"
  assert_output 'hung'
  # negative control: a shell the transcript could not class, with no such tail, is still not a wait
  run b shell 0 0 0 25 1 0 0 875 MERGED PASS 1 - 2/3 x - jobs
  assert_output 'LANDED PR #875 merged, tree clean, next phase: x, background shell is not a gate or test'
}

@test "self_wait reads a background gh event listen as an event wait, and a gh command that is not one as nothing (ar-5664)" {
  # 2026-11-24 dotfiles-agent-20 waited on #3501 with a background `gh event listen` and read STALLED
  # "background shell is not a gate or test". perl's $0 gives the stand-in gh's own command line.
  stand_in() {
    printf '%s\n' "perl -e '\$0 = \"$1\"; sleep 60'; :" > "$SANDBOX/$2.sh"
    setsid bash -c 'bash "$1"; :' _ "$SANDBOX/$2.sh" >/dev/null 2>&1 3>&- &
    SI_ROOT=$!
    local spins=0
    LIVE_PIDS="${LIVE_PIDS:-} -$SI_ROOT"   # teardown kills it, pass or fail
    until pgrep -s "$SI_ROOT" -f "^$1" >/dev/null; do
      kill -0 "$SI_ROOT" || fail "the $2 stand-in exited before it started"
      [ $((++spins)) -lt 20000 ] || fail "the $2 stand-in never started"
    done
  }
  stand_in 'gh event listen --resource PR_kwDOabc' listen
  run self_wait "$SI_ROOT"
  assert_output 'wait'
  FLEET_IDLE_MIN=20 FLEET_SHELL_STALE_MIN=120
  run b shell 0 0 0 25 1 0 0 875 OPEN PENDING 1 - 1/3 x - wait
  assert_output 'WORKING shell'
  # a global flag before the subcommand is the same wait
  stand_in 'gh -R o/r event listen --resource PR_kwDOabc' flagged
  run self_wait "$SI_ROOT"
  assert_output 'wait'
  # negative control: another gh command under the claude is no event wait
  stand_in 'gh event list' other
  run self_wait "$SI_ROOT"
  assert_output ''
}

# A phase a live cron of the session runs is the session's own, in place (ar-2449: the coordinator
# hub/dotfiles:1 read LANDED "P3 land today" and drew a wind-down nudge while its hourly cron ran P3).
@test "a next phase a live cron runs reads WORKING, not LANDED; the same row with no cron stays LANDED (ar-2449)" {
  # args: status plan asks heavy idle git dirty ahead pr state ci in_pr red phases next conflicts job names landed item train cron
  run b idle 0 0 0 30 1 0 0 - - - 1 - 1/3 'P3 land today' - - - - - - yes
  assert_output 'WORKING clean, nothing on the branch, a live cron runs its next phase: P3 land today'
  run b idle 0 0 0 30 1 0 0 - - - 1 - 1/3 'P3 land today' - - - - - - -
  assert_output 'LANDED clean, nothing on the branch, next phase: P3 land today'
  # the same through a merged PR
  run b idle 0 0 0 30 1 0 0 875 MERGED PASS 1 - 1/3 'P3 land today' - - - - - - yes
  assert_output 'WORKING PR #875 merged, tree clean, a live cron runs its next phase: P3 land today'
  # a cron does not hide unlanded work, an open ask or a finished plan
  run b idle 0 0 0 30 1 3 0 - - - 1 - 1/3 'P3' - - - - - - yes
  assert_output 'STALLED 3 dirty file(s), no PR'
  run b idle 0 1 0 30 1 0 0 - - - 1 - 1/3 'P3' - - - - - - yes
  assert_output --partial 'NEEDS'
  run b idle 0 0 0 30 1 0 0 - - - 1 - 3/3 - - - - - - - yes
  assert_output --partial 'DONE'
}

@test "pending_wakes cron: a recurring job is live until cancelled, after the claude start, and under 7 days old (ar-2449)" {
  local t="$BATS_TEST_TMPDIR/t.jsonl" now start
  now="$(date -u -d 2026-11-16T12:00:00Z +%s)"; start="$(date -u -d 2026-11-14T00:00:00Z +%s)"
  {
    echo '{"type":"assistant","message":{"content":[{"type":"text","text":"Scheduled recurring job zzzz"}]}}'   # prose, not a result
    cron_line 2026-11-15T10:00:00.123Z 'Scheduled recurring job a6a8114f (Every hour at :17). Next run: Nov 15 11:17am. Session-only.'
  } > "$t"
  run pending_wakes "$t" "$start" "$now"; assert_line --regexp $'^cron\t'
  # a one-shot is not in-place work
  cron_line 2026-11-15T10:00:00Z 'Scheduled one-shot task f0f8a782 (43 9 13 11 *). Next run: Nov 13 9:43am.' > "$BATS_TEST_TMPDIR/o.jsonl"
  run pending_wakes "$BATS_TEST_TMPDIR/o.jsonl" "$start" "$now"; refute_output --partial $'cron\t'
  # cancelled
  cron_line 2026-11-15T20:00:00Z 'Cancelled job a6a8114f.' >> "$t"
  run pending_wakes "$t" "$start" "$now"; refute_output --partial $'cron\t'
  # a second job keeps it live, a cancel of the first notwithstanding
  cron_line 2026-11-15T21:00:00Z 'Scheduled recurring job b7b7b7b7 (7,27,47 * * * *). Next run: x. Session-only.' >> "$t"
  run pending_wakes "$t" "$start" "$now"; assert_line --regexp $'^cron\t'
  # made before this claude started: the process that held it is gone
  run pending_wakes "$t" "$(date -u -d 2026-11-15T22:00:00Z +%s)" "$now"; refute_output --partial $'cron\t'
  # past the 7-day expiry
  run pending_wakes "$t" "$start" "$(date -u -d 2026-11-23T00:00:00Z +%s)"; refute_output --partial $'cron\t'
  # no transcript, no cron
  run pending_wakes "$BATS_TEST_TMPDIR/none.jsonl" "$start" "$now"; refute_output --partial $'cron\t'
}

@test "pending_wakes cron: a durable job survives a resume; an unknown claude start counts no session-only job (ar-2449)" {
  local t="$BATS_TEST_TMPDIR/d.jsonl" now start
  now="$(date -u -d 2026-11-16T12:00:00Z +%s)"; start="$(date -u -d 2026-11-16T00:00:00Z +%s)"
  cron_line 2026-11-15T10:00:00Z 'Scheduled recurring job c1c1c1c1 (Every hour at :17). Next run: x. Written to disk.' > "$t"
  run pending_wakes "$t" "$start" "$now"; assert_line --regexp $'^cron\t'
  cron_line 2026-11-15T10:00:00Z 'Scheduled recurring job d2d2d2d2 (Every hour at :17). Next run: x. Session-only (not written to disk, dies when Claude exits).' > "$t"
  run pending_wakes "$t" "$start" "$now"; refute_output --partial $'cron\t'
  run pending_wakes "$t" - "$now"; refute_output --partial $'cron\t'
  cron_line 2026-11-16T10:00:00Z 'Scheduled recurring job d2d2d2d2 (Every hour at :17). Next run: x. Session-only (not written to disk, dies when Claude exits).' > "$t"
  run pending_wakes "$t" "$start" "$now"; assert_line --regexp $'^cron\t'
}

@test "pending_wakes cron: a session-only job that fires after the claude start is live; one that fired only before is not (ar-2604)" {
  local t="$BATS_TEST_TMPDIR/f.jsonl" now start
  now="$(date -u -d 2026-11-17T12:00:00Z +%s)"; start="$(date -u -d 2026-11-16T17:18:00Z +%s)"
  {
    cron_line 2026-11-13T10:00:00Z 'Scheduled recurring job a6a8114f (Every hour at :17). Next run: x. Session-only (not written to disk, dies when Claude exits).'
    fire_line 2026-11-16T10:36:32.100Z a6a8114f
  } > "$t"
  run pending_wakes "$t" "$start" "$now"; refute_output --partial $'cron\t'
  fire_line 2026-11-16T17:36:32.100Z a6a8114f >> "$t"
  run pending_wakes "$t" "$start" "$now"; assert_line --regexp $'^cron\t'
  # an unknown claude start still counts no session-only job, fired or not
  run pending_wakes "$t" - "$now"; refute_output --partial $'cron\t'
  # a fire of another id does not revive it, and a cancel after the fire ends it
  { cron_line 2026-11-13T10:00:00Z 'Scheduled recurring job a6a8114f (Every hour at :17). Next run: x. Session-only.'; fire_line 2026-11-16T17:36:00Z ffffffff; } > "$t"
  run pending_wakes "$t" "$start" "$now"; refute_output --partial $'cron\t'
  { cron_line 2026-11-13T10:00:00Z 'Scheduled recurring job a6a8114f (Every hour at :17). Next run: x. Session-only.'; fire_line 2026-11-16T17:36:00Z a6a8114f
    cron_line 2026-11-16T18:00:00Z 'Cancelled job a6a8114f.'; } > "$t"
  run pending_wakes "$t" "$start" "$now"; refute_output --partial $'cron\t'
  # past the 7-day expiry of the job, fires or not
  { cron_line 2026-11-13T10:00:00Z 'Scheduled recurring job a6a8114f (Every hour at :17). Next run: x. Session-only.'; fire_line 2026-11-16T17:36:00Z a6a8114f; } > "$t"
  run pending_wakes "$t" "$start" "$(date -u -d 2026-11-21T00:00:00Z +%s)"; refute_output --partial $'cron\t'
}

@test "pending_wakes: a one-shot cron waits until it fires, is cancelled or its time passes (ar-3598)" {
  local t="$BATS_TEST_TMPDIR/w.jsonl" now start at
  now="$(date -u -d 2026-11-19T01:03:00Z +%s)"; start="$(date -u -d 2026-11-18T20:00:00Z +%s)"; at="$(date -u -d 2026-11-19T04:33:00Z +%s)"
  result_line 2026-11-18T22:00:00.5Z 'Scheduled one-shot task a31852b4 (33 4 19 11 *). Next run: Nov 19 4:33am. Session-only (not written to disk, dies when Claude exits). It will fire once then auto-delete.' \
    "{\"id\":\"a31852b4\",\"recurring\":false,\"durable\":false,\"nextFireAt\":${at}000}" > "$t"
  run pending_wakes "$t" "$start" "$now"; assert_output "$(printf 'once\ta31852b4\t%s' "$at")"
  # a one-shot is no recurring cron
  run pending_wakes "$t" "$start" "$now"; refute_output --partial $'cron\t'
  # past its time, fired, cancelled, or made before this claude started (session-only): nothing
  run pending_wakes "$t" "$start" "$((at + 1))"; assert_output ''
  run pending_wakes "$t" "$(date -u -d 2026-11-18T23:00:00Z +%s)" "$now"; assert_output ''
  run pending_wakes "$t" - "$now"; assert_output ''
  cp "$t" "$t.f"; fire_line 2026-11-19T00:00:00Z a31852b4 >> "$t.f"
  run pending_wakes "$t.f" "$start" "$now"; assert_output ''
  cp "$t" "$t.c"; cron_line 2026-11-19T00:00:00Z 'Cancelled job a31852b4.' >> "$t.c"
  run pending_wakes "$t.c" "$start" "$now"; assert_output ''
  # a recurring job reads as cron, beside the one-shot, the one with a known time first
  cron_line 2026-11-18T22:10:00Z 'Scheduled recurring job b7b7b7b7 (7,27,47 * * * *). Next run: x. Session-only.' >> "$t"
  run pending_wakes "$t" "$start" "$now"
  assert_output "$(printf 'once\ta31852b4\t%s\ncron\tb7b7b7b7\t-' "$at")"
}

@test "pending_wakes: the last ScheduleWakeup waits its delay; a stop ends it (ar-3598)" {
  local t="$BATS_TEST_TMPDIR/s.jsonl" start now
  start="$(date -u -d 2026-11-20T10:00:00Z +%s)"; now="$(date -u -d 2026-11-20T12:30:00Z +%s)"
  { wakeup_line 2026-11-20T11:00:00Z '{"delaySeconds": 600, "prompt": "p"}'
    wakeup_line 2026-11-20T12:10:00Z '{"delaySeconds": 1800, "prompt": "p"}'; } > "$t"
  run pending_wakes "$t" "$start" "$now"; assert_output "$(printf 'wakeup\t-\t%s' "$(date -u -d 2026-11-20T12:40:00Z +%s)")"
  # the runtime clamps the delay to 3600s
  wakeup_line 2026-11-20T12:20:00Z '{"delaySeconds": 99999, "prompt": "p"}' > "$t.l"
  run pending_wakes "$t.l" "$start" "$now"; assert_output "$(printf 'wakeup\t-\t%s' "$(date -u -d 2026-11-20T13:20:00Z +%s)")"
  wakeup_line 2026-11-20T12:20:00Z '{"stop": true}' >> "$t"
  run pending_wakes "$t" "$start" "$now"; assert_output ''
  # one already due, or one an earlier claude set, is nothing
  wakeup_line 2026-11-20T11:00:00Z '{"delaySeconds": 600}' > "$t.d"
  run pending_wakes "$t.d" "$start" "$now"; assert_output ''
  run pending_wakes "$t.l" "$(date -u -d 2026-11-20T12:25:00Z +%s)" "$now"; assert_output ''
  # the ScheduleWakeup schema an api-request line carries is no call
  printf '{"type":"api-request-blob","tools":[{"name":"ScheduleWakeup","input":{"delaySeconds":600}}]}\n' > "$t.b"
  run pending_wakes "$t.b" "$start" "$now"; assert_output ''
}

@test "pending_wakes: an armed Monitor waits until it expires or its task notification or TaskStop ends it (ar-3598, ar-4158)" {
  local t="$BATS_TEST_TMPDIR/m.jsonl" start now
  start="$(date -u -d 2026-11-20T10:00:00Z +%s)"; now="$(date -u -d 2026-11-20T12:10:00Z +%s)"
  result_line 2026-11-20T12:00:00Z 'Monitor started (task blf2qpuvu, expires in 30m unless the source ends first).' \
    '{"taskId":"blf2qpuvu","timeoutMs":1800000,"persistent":false}' > "$t"
  run pending_wakes "$t" "$start" "$now"; assert_output "$(printf 'monitor\tblf2qpuvu\t%s' "$(date -u -d 2026-11-20T12:30:00Z +%s)")"
  run pending_wakes "$t" "$start" "$(date -u -d 2026-11-20T12:31:00Z +%s)"; assert_output ''
  # a running notice is an event, not the end; a completed one, or another task's, as named
  cp "$t" "$t.r"; notice_line 2026-11-20T12:05:00Z blf2qpuvu running >> "$t.r"; notice_line 2026-11-20T12:05:00Z other completed >> "$t.r"
  run pending_wakes "$t.r" "$start" "$now"; assert_output --partial 'monitor	blf2qpuvu'
  notice_line 2026-11-20T12:06:00Z blf2qpuvu completed >> "$t.r"
  run pending_wakes "$t.r" "$start" "$now"; assert_output ''
  # Claude Code can write the end notice before the "Monitor started" line (a source that ends at once)
  { notice_line 2026-11-20T12:00:00.725Z blf2qpuvu completed; cat "$t"; } > "$t.o"
  run pending_wakes "$t.o" "$start" "$now"; assert_output ''
  # a TaskStop result ends it with no notification: the JSON tool_result Claude Code writes, or the bare text; a
  # stop of another task, or the words inside some other output, do not (ar-4158)
  cp "$t" "$t.s"; result_line 2026-11-20T12:03:00Z '{"message":"Successfully stopped task: other (sleep 9)","task_id":"other"}' '{"task_id":"other"}' >> "$t.s"
  result_line 2026-11-20T12:03:30Z 'grep says: Successfully stopped task: blf2qpuvu' '{}' >> "$t.s"
  run pending_wakes "$t.s" "$start" "$now"; assert_output --partial 'monitor	blf2qpuvu'
  result_line 2026-11-20T12:04:00Z '{"message":"Successfully stopped task: blf2qpuvu (tail -f x)","task_id":"blf2qpuvu"}' '{"task_id":"blf2qpuvu"}' >> "$t.s"
  run pending_wakes "$t.s" "$start" "$now"; assert_output ''
  cp "$t" "$t.b"; result_line 2026-11-20T12:04:00Z 'Successfully stopped task: blf2qpuvu' '{}' >> "$t.b"
  run pending_wakes "$t.b" "$start" "$now"; assert_output ''
  # a persistent Monitor has no expiry, so it holds 7 days, as a recurring cron does
  result_line 2026-11-20T12:00:00Z 'Monitor started (task p1p1p1p1, persistent).' '{"taskId":"p1p1p1p1","timeoutMs":1800000,"persistent":true}' > "$t.p"
  run pending_wakes "$t.p" "$start" "$(date -u -d 2026-11-20T18:00:00Z +%s)"; assert_output "$(printf 'monitor\tp1p1p1p1\t-')"
  run pending_wakes "$t.p" "$start" "$(date -u -d 2026-11-27T13:00:00Z +%s)"; assert_output ''
  # a fire row with no taskId is skipped, not a jq error that blanks every wake
  echo '{"type":"system","subtype":"scheduled_task_fire","timestamp":"2026-11-20T12:30:00Z"}' >> "$t.p"
  run pending_wakes "$t.p" "$start" "$(date -u -d 2026-11-20T18:00:00Z +%s)"; assert_output "$(printf 'monitor\tp1p1p1p1\t-')"
}

@test "wake_facts: the wake for any session, the plan's cron only for an idle one with a phase no item holds (ar-3598)" {
  local t="$BATS_TEST_TMPDIR/c.jsonl" start now
  start="$(date -u -d 2026-11-15T00:00:00Z +%s)"; now="$(date -u -d 2026-11-15T12:00:00Z +%s)"
  cron_line 2026-11-15T10:00:00Z 'Scheduled recurring job b7b7b7b7 (Every hour at :17). Next run: x. Session-only.' > "$t"
  run wake_facts "$t" "$start" "$now" 30 1/3 1 3 -; assert_output "$(printf 'a recurring cron b7b7b7b7\tyes')"
  # mid-turn (close --self), no plan, a finished plan or a queued phase: the wake alone
  run wake_facts "$t" "$start" "$now" 0 1/3 1 3 -; assert_output "$(printf 'a recurring cron b7b7b7b7\t-')"
  run wake_facts "$t" "$start" "$now" 30 - - - -; assert_output "$(printf 'a recurring cron b7b7b7b7\t-')"
  run wake_facts "$t" "$start" "$now" 30 3/3 3 3 -; assert_output "$(printf 'a recurring cron b7b7b7b7\t-')"
  run wake_facts "$t" "$start" "$now" 30 1/3 1 3 queued:x; assert_output "$(printf 'a recurring cron b7b7b7b7\t-')"
  run wake_facts "$BATS_TEST_TMPDIR/none.jsonl" "$start" "$now" 30 1/3 1 3 -; assert_output "$(printf -- '-\t-')"
}

@test "wake_phrase names the soonest wake in words and counts the rest (ar-3598)" {
  local at; at="$(date -u -d 2026-11-19T04:33:00Z +%s)"
  export TZ=UTC
  run wake_phrase < <(printf 'once\ta318\t%s\ncron\tb7b7\t-\n' "$at"); assert_output 'a one-shot cron a318 at Thu 04:33, +1 more'
  run wake_phrase < <(printf 'monitor\tm1\t%s\n' "$at"); assert_output 'a Monitor m1 until Thu 04:33'
  run wake_phrase < <(printf 'wakeup\t-\t%s\n' "$at"); assert_output 'a ScheduleWakeup at Thu 04:33'
  run wake_phrase < <(printf 'cron\tb7b7\t-\n'); assert_output 'a recurring cron b7b7'
  run wake_phrase </dev/null; assert_output ''
}
