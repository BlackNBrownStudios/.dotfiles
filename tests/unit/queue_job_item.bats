#!/usr/bin/env bats
# fleet-dispatch, mode: job items (ar-3040): a queued item whose run: is an agentctl runner starts through agentctl with
# no model session, keeps every hold, and closes on the runner's own outcome word. agentctl, systemctl and claude are stubs.
# It loads the fleet_dispatch fixtures.

load 'fleet_dispatch/common'

# job_fixture: a runner conf, the stubs that record what would run, a past hour for at: holds, and nothing holding dispatch.
job_fixture() {
  mkdir -p "$SANDBOX/agents"
  printf 'NAME=game-build\nKIND=oneshot\nEFFECT=none\n' > "$SANDBOX/agents/game-build.conf"
  export AGENTCTL_CONF_DIR="$SANDBOX/agents" AGENT_QUEUE_NOW=12:00 DISPATCH_REAP_GRACE=60
  project game beta "$SANDBOX/repos/game"
  export FLEET_TOOL_STUBS="$SANDBOX/bin"   # start-jobs lists the queue in its own process, whose holds must read this file's agent-hold
  # busy is agentctl's own rule (tests/integ/agentctl_start_args.bats); here it reads the stub unit's state.
  stub agentctl 'if [ "$1" = busy ]; then case "$(cat "$NOTES_FIXTURE/unit.state" 2>/dev/null)" in active | activating | reloading | deactivating) exit 0 ;; esac; exit 1; fi
echo "agentctl $*" >> "$NOTES_FIXTURE/calls.log"; [ ! -e "$NOTES_FIXTURE/agentctl.refuse" ] || { echo "game-build: already running" >&2; exit 1; }'
  stub claude 'echo "claude $*" >> "$NOTES_FIXTURE/calls.log"'
  stub systemctl '[ "$2" != reset-failed ] || { echo "systemctl $*" >> "$NOTES_FIXTURE/calls.log"; exit 0; }; cat "$NOTES_FIXTURE/unit.state" 2>/dev/null || echo inactive'
  stub agent-hold '[ ! -e "$NOTES_FIXTURE/dispatch.held" ] || [ "$2" != dispatch ] || exit 1
if [ "$1 $2" = "check unity" ] && [ ! -e "$NOTES_FIXTURE/unity.free" ]; then echo "held: unity (since 11:00 by unity-agent-1: a build)"; exit 1; fi; exit 0'
}

# job_add <slug> [tags]: the item the human queues, as agent-queue add --mode job.
job_add() {
  case "${2:-}" in
    *hold:*) agent-queue add --project game --mode job --run "game-build all beta" --slug "$1" >/dev/null || return
      legacy_hold "$1" "tags: $2" ;;   # add files an item with a hold: tag on its board row, which a fixture has none of
    *) agent-queue add --project game --mode job --run "game-build all beta" ${2:+--tags "$2"} --slug "$1" >/dev/null ;;
  esac
}

# job_run_line <outcome> <started epoch>: a finished run in the ledger agentctl writes.
job_run_line() {
  local sd="${AGENTCTL_STATE_DIR:-$HOME/.local/state/agentctl}"
  mkdir -p "$sd"
  printf '{"name":"game-build","invocation":"x","started":%s,"finished":%s,"result":"success","exit":"0","outcome":"%s","out":[0,0],"err":[0,0]}\n' \
    "$2" "$(($2 + 5))" "$1" >> "$sd/runs.jsonl"
}

# job_running <slug> <seconds ago>: the item as dispatch's start left it, started that long ago.
job_running() {
  agent-queue move "$1" running >/dev/null
  agent-queue set "$1" "started=$(date -u -d "-$2 seconds" +%Y-%m-%dT%H:%M:%SZ)" >/dev/null
}

# reap_jobs_once -- the reap's job step over the active items (reaploop.rs reap_steps, jobs.rs reap_job)
reap_jobs_once() { agent-queue list --json --state active | dispatch_store reap-jobs --grace "$DISPATCH_REAP_GRACE"; }

@test "a job item with a past at: starts its runner through agentctl: no session, no worktree, no claude" {
  job_fixture
  job_add nightly "at:01:00"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial "started job nightly: game-build"
  assert_called "agentctl start game-build --no-block -- all beta"
  assert_not_called 'wt new'
  assert_not_called 'claude '
  [ -n "$(qitem running nightly)" ] || fail "the job item is not running"
  [ -z "$(qitem queued nightly)" ]
}

@test "negative control: the same job item under hold:unity, at: later today or the dispatch hold stays queued across a pass" {
  job_fixture
  job_add on-hold "at:01:00 hold:unity"
  job_add later "at:23:00"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_not_called 'agentctl start'
  [ -n "$(qitem queued on-hold)" ] || fail "hold:unity item left the queue"
  [ -n "$(qitem queued later)" ] || fail "at:23:00 item left the queue"
  # The dispatch hold stops a job start as it stops any start.
  job_add free "at:01:00"
  : > "$NOTES_FIXTURE/dispatch.held"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_not_called 'agentctl start'
  [ -n "$(qitem queued free)" ] || fail "a held dispatch started a job"
  # And the free item does start once nothing holds it.
  rm "$NOTES_FIXTURE/dispatch.held"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_called "agentctl start game-build --no-block -- all beta"
  [ -n "$(qitem running free)" ]
  [ -n "$(qitem queued on-hold)" ]
}

@test "a runner agentctl refuses to start (already running) leaves the item queued for the next pass" {
  job_fixture
  job_add busy "at:01:00"
  : > "$NOTES_FIXTURE/agentctl.refuse"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "agentctl start game-build"
  assert_output --partial "stays queued"
  [ -n "$(qitem queued busy)" ] || fail "a refused start did not requeue the item"
  [ -z "$(qitem running busy)" ]
}

@test "a runner mid-run is a wait decided before the claim: the item stays queued, agentctl is not asked" {
  job_fixture
  job_add waits "at:01:00"
  for st in active deactivating; do
    echo "$st" > "$NOTES_FIXTURE/unit.state"
    run "$REPO_ROOT/.local/bin/fleet-dispatch" run
    assert_success
    assert_output --partial "game-build is running, so it stays queued"
    [ -n "$(qitem queued waits)" ] || fail "a $st runner claimed the item"
  done
  assert_not_called "agentctl start"
}

@test "a kick with no run unit free starts a queued job whose runner is idle, and leaves it queued while the runner is live (ar-12166)" {
  job_fixture
  job_add deploy "at:01:00"
  run_room 0
  fleet_state 0
  echo active > "$NOTES_FIXTURE/unit.state"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial "game-build is running, so it stays queued"
  assert_output --partial "kick: run units full"
  assert_not_called "agentctl start"
  [ -n "$(qitem queued deploy)" ] || fail "a kick claimed a job whose runner is live"
  # The runner's stop wakes the next kick, which starts the job with every unit still full.
  echo inactive > "$NOTES_FIXTURE/unit.state"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial "kick: run units full"
  assert_output --partial "started job deploy: game-build"
  assert_called "agentctl start game-build --no-block -- all beta"
  [ -n "$(qitem running deploy)" ] || fail "the kick did not start the job"
}

@test "a refused start keeps the item's hold: tag, which the claim strips" {
  job_fixture
  job_add held "at:01:00 hold:unity"
  touch "$NOTES_FIXTURE/unity.free" "$NOTES_FIXTURE/agentctl.refuse"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "agentctl start game-build"
  [ -n "$(qitem queued held)" ] || fail "a refused start did not requeue the item"
  run agent-queue list --json --state queued,held
  assert_output --partial "hold/unity"
}

@test "a job item whose runner conf is gone is closed failed, not left to retry" {
  job_fixture
  job_add ghost "at:01:00"
  rm "$SANDBOX/agents/game-build.conf"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_not_called 'agentctl start'
  [ "$(agent-queue show ghost --json | jq -r '.state + " " + .status')" = "done failed" ]
}

@test "reap: a job item closes on its runner's outcome word: WORKED and NOOP ok, FAILED, STALLED and none failed" {
  job_fixture
  local w want
  for w in WORKED:ok NOOP:ok FAILED:failed STALLED:failed NONE:failed; do
    want=${w#*:}; w=${w%%:*}
    rm -f "$HOME/.local/state/agentctl/runs.jsonl"
    job_add "j-${w,,}"; job_running "j-${w,,}" 600
    job_run_line "$([ "$w" = NONE ] && echo '' || echo "$w")" "$(date -d '-300 seconds' +%s)"
    reap_jobs_once
    [ "$(agent-queue show "j-${w,,}" --json | jq -r '.state + " " + .status')" = "done $want" ] || fail "$w did not close $want"
  done
}

@test "reap: a job item names the runner's word in its note, and a run from before the item started is not its run" {
  job_fixture
  job_add old; job_running old 100
  echo active > "$NOTES_FIXTURE/unit.state"   # past the grace, so only a live unit keeps it until its run is written
  job_run_line FAILED "$(date -d '-900 seconds' +%s)"
  reap_jobs_once
  [ -n "$(qitem running old)" ] || fail "an earlier run closed the item"
  job_run_line WORKED "$(date -d '-50 seconds' +%s)"
  reap_jobs_once
  [ "$(agent-queue show old --json | jq -r '.state + " " + .status')" = "done ok" ]
  run agent-queue show old --json
  assert_output --partial "runner game-build ended WORKED"
}

@test "reap: a run whose ledger row and output were rotated out before the reap still closes its item (after-deploy-2962)" {
  job_fixture
  echo 'JOB_FAIL="session"' >> "$SANDBOX/agents/game-build.conf"
  local d="${AGENTCTL_STATE_DIR:-$HOME/.local/state/agentctl}"
  job_add moved; job_running moved 900
  job_run_line WORKED "$(date -d '-800 seconds' +%s)"
  gzip -c "$d/runs.jsonl" > "$d/runs.jsonl.1.gz"; : > "$d/runs.jsonl"   # logrotate's copytruncate and compress
  reap_jobs_once
  [ "$(agent-queue show moved --json | jq -r '.state + " " + .status')" = "done ok" ] || fail "the rotated run was not read"
  # A failed run's output is read from the rotation too.
  job_add spilt; job_running spilt 700
  printf 'step two ran\n' | gzip -c > "$d/game-build.stdout.log.1.gz"; : > "$d/game-build.stdout.log"
  printf '{"name":"game-build","started":%s,"finished":%s,"outcome":"FAILED","out":[0,13],"err":[0,0]}\n' \
    "$(date -d '-690 seconds' +%s)" "$(date -d '-680 seconds' +%s)" > "$d/runs.jsonl"
  reap_jobs_once
  [ "$(agent-queue show spilt --json | jq -r '.state + " " + .status')" = "done failed" ]
  grep -qF 'step two ran' <<<"$(agent-queue show spilt-fix --json | jq -r .task)" || fail "the rotated output is not in the task"
}

@test "reap: a rotation that does not read leaves the job item running, though a later run of its runner reads (after-deploy-2962)" {
  job_fixture
  local d="${AGENTCTL_STATE_DIR:-$HOME/.local/state/agentctl}"
  job_add torn; job_running torn 900
  job_run_line WORKED "$(date -d '-800 seconds' +%s)"
  gzip -c "$d/runs.jsonl" > "$SANDBOX/whole.gz"
  echo 'not gzip' > "$d/runs.jsonl.1.gz"; : > "$d/runs.jsonl"
  job_run_line FAILED "$(date -d '-100 seconds' +%s)"
  reap_jobs_once
  [ -n "$(qitem running torn)" ] || fail "a later run closed the item while its own run was unread"
  # Once the rotation reads, the item closes on its own run.
  cp "$SANDBOX/whole.gz" "$d/runs.jsonl.1.gz"
  reap_jobs_once
  [ "$(agent-queue show torn --json | jq -r '.state + " " + .status')" = "done ok" ]
}

@test "reap: no ledger line closes a job item failed only once the grace has passed and the unit is not live" {
  job_fixture
  job_add fresh; job_running fresh 10
  job_add lost; job_running lost 600
  reap_jobs_once
  [ -n "$(qitem running fresh)" ] || fail "a start inside the grace was closed"
  [ "$(agent-queue show lost --json | jq -r '.state + " " + .status')" = "done failed" ]
  # Negative control: a unit still running keeps the item, whatever its age.
  job_add live; job_running live 600
  echo active > "$NOTES_FIXTURE/unit.state"
  reap_jobs_once
  [ -n "$(qitem running live)" ] || fail "a live runner's item was closed"
}

@test "reap: a failed job of a JOB_FAIL=session runner files one session item with its run's output, once" {
  job_fixture
  echo 'JOB_FAIL="session"' >> "$SANDBOX/agents/game-build.conf"
  . "$HOME/.local/lib/agent-proof.sh"
  local d="${AGENTCTL_STATE_DIR:-$HOME/.local/state/agentctl}"; mkdir -p "$d/game-build"
  printf 'an earlier run\n' > "$d/game-build.stdout.log"
  printf 'step one ran\n' >> "$d/game-build.stdout.log"
  printf 'boom: exit 3\n' > "$d/game-build.stderr.log"
  job_add broke "at:01:00 #size/s"; job_running broke 600
  printf '{"name":"game-build","invocation":"x","started":%s,"finished":%s,"result":"failed","exit":"1","outcome":"FAILED","out":[15,28],"err":[0,13]}\n' \
    "$(date -d '-300 seconds' +%s)" "$(date -d '-290 seconds' +%s)" >> "$d/runs.jsonl"
  stub logger 'echo "logger $*" >> "$NOTES_FIXTURE/calls.log"'
  reap_jobs_once
  assert_called "filed broke-fix for a session"
  [ "$(agent-queue show broke --json | jq -r '.state + " " + .status')" = "done failed" ]
  run agent-queue show broke-fix --json
  assert_success
  [ "$(jq -r .mode <<<"$output")" != job ] || fail "the session item is a job: $output"
  [ "$(jq -r .run <<<"$output")" = null ] || [ -z "$(jq -r '.run // ""' <<<"$output")" ] || fail "the session item carries run:"
  grep -qF 'step one ran' <<<"$(jq -r .task <<<"$output")" || fail "no stdout in the task: $output"
  grep -qF 'boom: exit 3' <<<"$(jq -r .task <<<"$output")" || fail "no stderr in the task"
  ! grep -qF 'an earlier run' <<<"$(jq -r .task <<<"$output")" || fail "an earlier run's output leaked in"
  grep -qF 'at:' <<<"$(jq -r '.tags // ""' <<<"$output")" && fail "the job's at: hold carried over"
  # A second reap of the closed item files no second session.
  : > "$NOTES_FIXTURE/calls.log"
  reap_jobs_once
  assert_not_called "filed"
  # The run's finish time and its item are on file, so agentctl liveness leaves its FAILED to the item (ar-2940).
  local filed; filed=$(cat "$d/game-build/fail_filed")
  [[ "$filed" =~ ^[0-9]+\ .+-fix$ ]] || fail "fail_filed does not name the run and its item: $filed"
}

@test "reap: a filed session item resets the runner's failed unit, so triage files no second red for the run (ar-11926)" {
  job_fixture
  echo 'JOB_FAIL=session' >> "$SANDBOX/agents/game-build.conf"
  job_add owned; job_running owned 600
  job_run_line FAILED "$(date -d '-300 seconds' +%s)"
  mkdir -p "${AGENTCTL_STATE_DIR:-$HOME/.local/state/agentctl}/game-build"   # where fail_filed goes
  stub logger 'echo "logger $*" >> "$NOTES_FIXTURE/calls.log"'
  reap_jobs_once
  assert_called "filed owned-fix for a session"
  assert_called "systemctl --user reset-failed agentctl@game-build.service"
}

@test "reap: a later run of the runner in the ledger keeps the unit's failed state, which no item owns (ar-11926)" {
  job_fixture
  echo 'JOB_FAIL=session' >> "$SANDBOX/agents/game-build.conf"
  job_add first; job_running first 600
  job_run_line FAILED "$(date -d '-300 seconds' +%s)"
  job_run_line FAILED "$(date -d '-100 seconds' +%s)"
  mkdir -p "${AGENTCTL_STATE_DIR:-$HOME/.local/state/agentctl}/game-build"   # where fail_filed goes
  stub logger 'echo "logger $*" >> "$NOTES_FIXTURE/calls.log"'
  reap_jobs_once
  assert_called "filed first-fix for a session"
  [ -s "${AGENTCTL_STATE_DIR:-$HOME/.local/state/agentctl}/game-build/fail_filed" ] || fail "the filing was not recorded, so this proves nothing"
  assert_not_called "reset-failed"
}

@test "reap: a refused session item leaves no fail_filed, so fleet-liveness still pages the failed run" {
  job_fixture
  echo 'JOB_FAIL=session' >> "$SANDBOX/agents/game-build.conf"
  job_add refused; job_running refused 600
  job_run_line FAILED "$(date -d '-300 seconds' +%s)"
  local real="$SANDBOX/bin/agent-queue.real"
  mv "$SANDBOX/bin/agent-queue" "$real"   # the stub takes its path, so it would exec itself
  stub agent-queue '[ "$1" != add ] || exit 1; exec "'"$real"'" "$@"'
  stub logger 'echo "logger $*" >> "$NOTES_FIXTURE/calls.log"'
  reap_jobs_once
  assert_called "was refused; file it by hand"
  [ ! -e "$HOME/.local/state/agentctl/game-build/fail_filed" ] || fail "a refused filing was recorded as filed"
  assert_not_called "reset-failed"
}

@test "reap: a failed job files its -fix before the close, so an item waiting --after on it goes to the -fix with no ask (ar-11973)" {
  job_fixture
  echo 'JOB_FAIL=session' >> "$SANDBOX/agents/game-build.conf"
  job_add gated; job_running gated 600
  legacy waiter "after: gated" --project game "runs once the deploy step is done"
  job_run_line FAILED "$(date -d '-300 seconds' +%s)"
  reap_jobs_once
  [ "$(agent-queue show gated --json | jq -r '.state + " " + .status')" = "done failed" ] || fail "the job did not close failed"
  [ "$(agent-queue show gated-fix --json | jq -r .state)" = queued ] || fail "no -fix was filed"
  run agent-queue show waiter --json
  assert_success
  [ "$(jq -r .state <<<"$output")" = queued ] || fail "the waiting item left the queue: $output"
  [ "$(jq -r .after <<<"$output")" = gated-fix ] || fail "the waiting item was not re-gated onto the -fix: $output"
  [ -z "$(jq -r '.dead_ask // ""' <<<"$output")" ] || fail "an ask was stamped on the waiting item"
  [ -z "$(ls "$HOME"/.agent/asks/*/*.md 2>/dev/null)" ] || fail "settle-after filed an ask"
}

@test "reap: a re-queued job that fails again after its -fix closed ok files a session again" {
  job_fixture
  echo 'JOB_FAIL=session' >> "$SANDBOX/agents/game-build.conf"
  job_add again; job_running again 600
  job_run_line FAILED "$(date -d '-300 seconds' +%s)"
  reap_jobs_once
  agent-queue move again-fix done --status ok --why "fixed" >/dev/null
  [ "$(agent-queue show again-fix --json | jq -r '.state + " " + .status')" = "done ok" ] || fail "the first session item did not close ok"
  rm -f "$HOME/.local/state/agentctl/runs.jsonl"
  job_add again; job_running again 600
  job_run_line FAILED "$(date -d '-200 seconds' +%s)"
  reap_jobs_once
  run agent-queue show again-fix --json
  assert_success
  [ "$(jq -r .state <<<"$output")" = queued ] || fail "the second failure has no session item: $output"
}

@test "negative control: an ok job, and a failed one whose runner conf has no JOB_FAIL=session, file no session item" {
  job_fixture
  job_add fine; job_running fine 600
  job_run_line WORKED "$(date -d '-300 seconds' +%s)"
  echo 'JOB_FAIL=session' >> "$SANDBOX/agents/game-build.conf"
  reap_jobs_once
  run agent-queue show fine-fix --json
  assert_failure
  sed -i '/^JOB_FAIL=/d' "$SANDBOX/agents/game-build.conf"
  rm -f "$HOME/.local/state/agentctl/runs.jsonl"
  job_add plain; job_running plain 600
  job_run_line FAILED "$(date -d '-300 seconds' +%s)"
  reap_jobs_once
  [ "$(agent-queue show plain --json | jq -r '.state + " " + .status')" = "done failed" ]
  run agent-queue show plain-fix --json
  assert_failure
}

@test "a reap pass never settles a job item as a lost session" {
  job_fixture
  job_add sess; job_running sess 600
  # No ledger line yet, the unit is active: it is the runner's to close, not a gone session's.
  echo active > "$NOTES_FIXTURE/unit.state"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" reap
  [ -n "$(qitem running sess)" ] || fail "reap closed a job item that has a live run"
  refute_output --partial "session ended"
}

@test "start --item on a job item starts it by hand under the same holds, and refuses a session flag" {
  job_fixture
  job_add hand "hold:unity"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item hand
  assert_failure
  assert_output --partial "waits on hold:unity"
  assert_not_called 'agentctl start'
  job_add hand2 "at:01:00"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item hand2 --model opus
  assert_failure 2
  assert_not_called 'agentctl start'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item hand2
  assert_success
  assert_called "agentctl start game-build --no-block -- all beta"
  [ -n "$(qitem running hand2)" ]
}

# ar-10844: DRY is a pass's shell variable, never exported, so start_session hands it to the Rust start as --dry.
@test "a dry pass's start of a job item says what it would run and starts nothing; the same start for real runs it" {
  job_fixture
  job_add dryhand "at:01:00"
  DRY=1 run start_session --item dryhand
  assert_success
  assert_output --partial "would start job dryhand: agentctl start game-build -- all beta"
  assert_not_called 'agentctl start'
  [ -n "$(qitem queued dryhand)" ] || fail "a dry start moved the job item"
  # Negative control: DRY=0 starts it.
  DRY=0 run start_session --item dryhand
  assert_success
  assert_called "agentctl start game-build --no-block -- all beta"
  [ -n "$(qitem running dryhand)" ]
}

@test "reap: a running job item with no started time is left running and named, not read from midnight" {
  job_fixture
  job_add nostart; job_running nostart 600
  agent-queue set nostart "started=" >/dev/null
  job_run_line FAILED "$(date -d 'today 00:00' +%s)"
  reap_jobs_once
  [ -n "$(qitem running nostart)" ] || fail "a job item with no started time was closed from midnight's ledger line"
}

@test "a dry run never closes a job item: a missing runner conf says it would, and the queue is unchanged" {
  job_fixture
  job_add ghost "at:01:00"
  rm "$SANDBOX/agents/game-build.conf"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  assert_output --partial "would close job ghost failed"
  [ "$(agent-queue show ghost --json | jq -r .state)" = queued ] || fail "a dry run moved the job item"
  # Negative control: the same pass for real closes it.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ "$(agent-queue show ghost --json | jq -r '.state + " " + .status')" = "done failed" ]
}

@test "a running job item is no project session: the floor shortfall counts the plain item and not the job one" {
  job_fixture
  class_floors 0 0 2
  job_add gapjob; job_running gapjob 60
  DRY=1 JUDGE_RC='' run fill_day
  assert_output --partial 'game still 2 under its min_live' || fail "a running job item filled the project floor: $output"
  # Negative control: a plain running item of the project counts.
  agent-queue add --project game --slug plain "feat(menu): plain" >/dev/null
  agent-queue move plain running >/dev/null
  DRY=1 JUDGE_RC='' run fill_day
  assert_output --partial 'game still 1 under its min_live' || fail "the plain item did not count: $output"
}
