#!/usr/bin/env bats
# A part of fleet_dispatch_launch_route.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 132 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'main'
bats_require_minimum_version 1.5.0


@test "route_place keeps a fleet worker's item on a harness the worker runs, and a sandboxed one on claude" {
  route_ready
  HARNESSES=$DISPATCH_HARNESSES   # the sourced script read it before route_ready set it
  local it='{"slug":"x","project":"game","mode":"oneshot","title":"fix the menu"}' v ACCT_RC=1 ACCT_DIR='' DISPATCH_SANDBOX_PROFILE='' PLACE_HOST=''
  v='{"candidates":[{"harness":"claude","model":"sonnet","fit":0},{"harness":"codex","model":"sol","fit":0}]}'
  ACCT_ROWS='{"accounts":[],"sources":[{"name":"codex","rank":1,"room":{"ok":true,"why":"it has room"}}]}'
  route_place "$it" "$v" || fail "nothing set: codex with room did not take it ($ROUTE_WHY)"
  assert_equal "$ROUTE_HARNESS $ROUTE_MODEL" 'codex sol'
  # route weighs cost alone and places nothing: the worker it was placed on is route_place's to check.
  PLACE_HOST=razer-laptop HOST_KIT[razer-laptop]=claude   # the worker has claude, and lists no codex
  route "$it" "$v" || fail "route checked the machine ($ROUTE_WHY)"
  ! route_place "$it" "$v" || fail "a worker's item routed to $ROUTE_HARNESS"
  assert_equal "$ROUTE_WHY" 'claude: no account has room; codex: placed on razer-laptop, which does not run it (its kit and fleet_harnesses, fleet-dispatch hosts)'
  # With an account's room the worker takes the claude pick; a worker whose kit has no claude takes neither.
  ACCT_RC=0
  route_place "$it" "$v" || fail "the worker runs claude, and the item did not route to it ($ROUTE_WHY)"
  assert_equal "$ROUTE_HARNESS $ROUTE_HOST" 'claude razer-laptop'
  HOST_KIT[razer-laptop]=''
  ! route_place "$it" "$v" || fail "a kit-less worker's item routed to $ROUTE_HARNESS"
  assert_equal "$ROUTE_WHY" 'codex: placed on razer-laptop, which does not run it (its kit and fleet_harnesses, fleet-dispatch hosts); claude: placed on razer-laptop, which does not run it (its kit and fleet_harnesses, fleet-dispatch hosts)'
  ACCT_RC=1 PLACE_HOST='' DISPATCH_SANDBOX_PROFILE=lane
  ! route_place "$it" "$v" || fail "a sandboxed item routed to $ROUTE_HARNESS"
  assert_equal "$ROUTE_WHY" "codex: it lacks the lane_sandbox capability (capabilities in $HARNESSES): no launcher applies a lane profile; claude: no account has room"
}


# A capability the map declares gates what route() hands a harness: a stack-bound one (unity_gate) gates the
# PR-opening kinds of that stack's projects, so a harness lacking it is refused and one listing it is not;
# adding a harness or a capability is a map entry, never code.
@test "route refuses a PR item of a capability's stack to a harness that lacks it, and takes it once the map lists it" {
  route_ready
  HARNESSES=$DISPATCH_HARNESSES   # the sourced script read it before route_ready set it
  local it='{"slug":"x","project":"arena","mode":"oneshot","title":"fix the arena menu"}' v ACCT_RC=1 ACCT_DIR='' DISPATCH_SANDBOX_PROFILE='' PLACE_HOST=''
  v='{"candidates":[{"harness":"codex","model":"sol","fit":0},{"harness":"lazer-reserve","model":"sonnet","fit":1}]}'
  ACCT_ROWS='{"accounts":[],"sources":[{"name":"codex","rank":1,"room":{"ok":true,"why":"it has room"}},{"name":"reserve","rank":2,"room":{"ok":true,"why":"it has room"}}]}'
  route_place "$it" "$v" || fail "lazer-reserve lists unity_gate and was refused ($ROUTE_WHY)"
  assert_equal "$ROUTE_HARNESS" lazer-reserve
  # codex lists none: it is refused with the map's why, and lazer-reserve takes it.
  assert_equal "$(harness_needs_why codex "$it" 1 0 || true)" "it lacks the unity_gate capability (capabilities in $HARNESSES): a unity PR needs the CI gate line"
  # A harness map entry is all it takes: listing it there lets codex take the item.
  harness_set '.harnesses.codex.capabilities = ["unity_gate"]'
  route_place "$it" "$v" || fail "codex lists unity_gate and was refused ($ROUTE_WHY)"
  assert_equal "$ROUTE_HARNESS" codex
  # A project outside the stack needs nothing.
  harness_set '.harnesses.codex.capabilities = []'
  harness_needs_why codex '{"slug":"x","project":"game","mode":"oneshot","title":"fix the menu"}' 1 0
  # A verify row only reports (kinds.json does not register it), so it needs no gate either.
  harness_needs_why codex '{"slug":"x","project":"arena","type":"verify","mode":"oneshot","title":"verify the arena menu"}' 1 0
  # A canary replays a merged PR and opens none, so it needs no gate.
  harness_needs_why codex '{"slug":"x","project":"arena","mode":"oneshot","title":"canary","from":"canary","tags":"canary","canary":"c1"}' 1 0
}


@test "an unreadable stack list fails the capability check closed" {
  route_ready
  HARNESSES=$DISPATCH_HARNESSES
  local it='{"slug":"x","project":"arena","mode":"oneshot","title":"fix the arena menu"}' rc=0 out
  printf 'not json\n' > "$HOME/.config/fleet-bench/matrix.json"
  out=$(harness_needs_why codex "$it" 1 0) || rc=$?
  assert_equal "$rc" 2
  assert_equal "$out" "the stack list $MATRIX is unreadable, so what arena needs is unknown"
}


@test "fill-codex: a codex trial pick runs on codex:sol while Claude has room or none, and falls to claude only when the Codex source is full" {
  route_ready
  HARNESSES=$DISPATCH_HARNESSES
  local it='{"slug":"x","project":"game","mode":"oneshot","title":"fix the menu"}' v ACCT_RC=0 ACCT_DIR='' DISPATCH_SANDBOX_PROFILE='' PLACE_HOST=''
  v='{"lane":"sonnet","by":"llm","trial":"codex:sol","candidates":[{"harness":"codex","model":"sol","fit":0},{"harness":"claude","model":"sonnet","fit":1}]}'
  # Codex behind its week's pace (model-lane's fill target made it the trial pick) and a Claude account with room: codex still takes it.
  ACCT_ROWS='{"accounts":[{"dir":"/home/u/.claude-personal","rank":1}],"sources":[{"name":"codex","rank":1,"room":{"ok":true,"why":"it has room"}}]}'
  route_place "$it" "$v" || fail "the codex trial pick was refused with Claude open ($ROUTE_WHY)"
  assert_equal "$ROUTE_HARNESS $ROUTE_MODEL" 'codex sol'
  # Every Claude account full: the same.
  ACCT_RC=1
  route_place "$it" "$v" || fail "the codex trial pick was refused with Claude full ($ROUTE_WHY)"
  assert_equal "$ROUTE_HARNESS $ROUTE_MODEL" 'codex sol'
  # Negative control: the Codex source out of room (its reserve, rpm cap or pace) sends the item to claude, never past the source's own cap.
  ACCT_RC=0
  ACCT_ROWS='{"accounts":[{"dir":"/home/u/.claude-personal","rank":1}],"sources":[{"name":"codex","rank":1,"room":{"ok":false,"reasons":["reserve"],"why":"inside its reserve"}}]}'
  route_place "$it" "$v" || fail "claude with room did not take it when codex was full ($ROUTE_WHY)"
  assert_equal "$ROUTE_HARNESS" claude
}


@test "fill-codex: the dispatch codex source keeps at most 20 percent of its week back, so a week can end at 80 percent used" {
  run grep -E '^codex +codex ' "$REPO_ROOT/.config/claude-acct/sources"
  assert_success
  [[ $output =~ (^| )reserve=([0-9]+) ]] || fail "the codex row names no reserve: $output"
  [ "${BASH_REMATCH[2]}" -le 20 ] || fail "the codex dispatch reserve is ${BASH_REMATCH[2]} percent: dispatch stops at $((100 - BASH_REMATCH[2])) percent used, short of the 80 percent a filled week reaches"
}


@test "a metered harness is overflow: only a promoted class or its trial pick, only with no account room, only tier 1" {
  route_ready
  HARNESSES=$DISPATCH_HARNESSES   # the sourced script read it before route_ready set it
  local it='{"slug":"x","project":"game","mode":"oneshot","title":"fix the menu"}' v ACCT_RC=1 ACCT_DIR='' DISPATCH_SANDBOX_PROFILE='' PLACE_HOST=''
  ACCT_ROWS='{"accounts":[{"dir":"/home/u/.claude-personal","rank":1}],"sources":[{"name":"paid","rank":0.5,"room":{"ok":true,"why":"it has room"}}]}'
  # A plain fallback fit: paid has room and ranks first, but no score put it there.
  v='{"candidates":[{"harness":"claude","model":"opus","fit":0},{"harness":"paid","model":"glm","fit":1}]}'
  ! route_place "$it" "$v" || fail "an unscored paid fallback took the item"
  assert_equal "$ROUTE_WHY" 'claude: no account has room; paid: pay-per-use, so it takes only a class it was promoted for or its trial pick'
  # Promoted for the class, with no account room: the overflow takes it.
  v='{"promoted":["paid:glm"],"candidates":[{"harness":"paid","model":"glm","fit":0},{"harness":"claude","model":"opus","fit":0}]}'
  route_place "$it" "$v" || fail "a promoted paid with room did not take the item ($ROUTE_WHY)"
  assert_equal "$ROUTE_HARNESS $ROUTE_MODEL" 'paid glm'
  # The trial pick counts the same.
  v='{"trial":"paid:glm","candidates":[{"harness":"paid","model":"glm","fit":0},{"harness":"claude","model":"opus","fit":1}]}'
  route_place "$it" "$v" || fail "the paid trial pick did not take the item ($ROUTE_WHY)"
  assert_equal "$ROUTE_HARNESS" paid
  # Negative control: an account with room takes it, though paid ranks first at the same fit.
  ACCT_RC=0
  v='{"promoted":["paid:glm"],"candidates":[{"harness":"paid","model":"glm","fit":0},{"harness":"claude","model":"opus","fit":0}]}'
  route_place "$it" "$v" || fail "nothing set: claude with room did not take it ($ROUTE_WHY)"
  assert_equal "$ROUTE_HARNESS" claude
  # Past tier 1 it waits rather than spend.
  ACCT_RC=1 it='{"slug":"x","project":"game","mode":"oneshot","title":"fix the menu","tags":"tier2"}'
  ! route_place "$it" "$v" || fail "a tier-2 item went to paid"
  assert_equal "$ROUTE_WHY" 'paid: pay-per-use takes tier-1 work only, and this is tier 2; claude: no account has room'
  # A pinned item (a canary) is the human's pairing: none of this applies.
  it='{"slug":"x","project":"game","mode":"oneshot","title":"canary","agent":"paid","model":"glm","tags":"tier2"}'
  route_place "$it" '' || fail "a pinned paid item was refused ($ROUTE_WHY)"
  assert_equal "$ROUTE_HARNESS" paid
}


@test "routing never lifts another gate: load holds it" {
  route_ready
  srcs codex:ok:5
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  refuses 'over the'
  assert_not_called 'agent-codex'
}


@test "the gate opens on another source's room, and with none says so" {
  route_ready
  HARNESSES=$DISPATCH_HARNESSES
  refuses 'no account has room; alt is the closest, 4 points over its weekly pace, and no other source has room'
  srcs codex:ok:5
  run gate
  refute_output --partial 'no account has room'
  # A source no harness spends opens nothing.
  srcs lazer:ok:5
  run gate
  assert_output --partial 'and no other source has room'
}


@test "hosts lists the roster with what a pass reads from each worker" {
  project game beta "$SANDBOX/repos/game"
  worker '2.0 16 1 50'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts --json
  assert_success
  assert_equal "$(jq -r '"\(.name) \(.dest) \(.free) \(.why)"' <<<"$output")" 'razer-laptop kb@192.0.2.26 47 '
  assert_called 'ssh -n -T -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=5 -o ServerAliveCountMax=2 -p 22 kb@192.0.2.26'
}


@test "hosts returns by the ssh deadline when a worker keeps its link up and never answers" {
  # ar-8767: hp-victus, out of memory, held its ssh link while no call returned, and hosts --json and every pass
  # waited on it. The caller's deadline (1 s here, a unit's in production) wins over fleet-dispatch's own.
  project game beta "$SANDBOX/repos/game"
  worker '2.0 16 1 50'
  stub ssh 'echo "ssh $*" >> "$NOTES_FIXTURE/calls.log"; exec sleep 30'
  SECONDS=0
  FLEET_SSH_DEADLINE=1 run --separate-stderr "$REPO_ROOT/.local/bin/fleet-dispatch" hosts --json
  assert_success
  [ "$SECONDS" -lt 15 ] || fail "hosts took ${SECONDS}s against a 1 s deadline"
  assert_equal "$(jq -r '"\(.name) \(.why)"' <<<"$output")" 'razer-laptop razer-laptop did not answer over ssh'
}


@test "hosts bounds each worker call by fleet-dispatch's own deadline when the caller set none, and leaves no scratch" {
  project game beta "$SANDBOX/repos/game"
  worker '2.0 16 1 50'
  stub timeout 'echo "timeout $*" >> "$NOTES_FIXTURE/calls.log"; shift 4; exec "$@"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts --json
  assert_success
  assert_called 'timeout --foreground -k 5 90 ssh -n -T -o BatchMode=yes'
  # The wedged dir and the run's scratch (scratch_open, where record_read shares) are this run's alone: both gone at
  # exit, each trap kept.
  assert_equal "$(compgen -G "${TMPDIR:-/tmp}/fleet-ssh-wedged.*" || :)" ''
  assert_equal "$(compgen -G "${TMPDIR:-/tmp}/fleet-dispatch.*" || :)" ''
}


@test "a start's wt new on a worker runs under the measured start deadline, never the pass's, and one here drops it" {
  two_items
  worker '2.0 16 1 50' true '[]' '[]'
  stub wt 'echo "wt $* deadline=${FLEET_SSH_DEADLINE:-none}" >> "$NOTES_FIXTURE/calls.log"; echo game-agent-1'
  # The pass's own bound (fleet_ssh_bound, SSH_DEADLINE 90) set 7 here: the start's wt new does not take it.
  FLEET_SSH_DEADLINE=7 run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-game --host razer-laptop
  assert_success
  run grep -c 'wt new --host razer-laptop .* deadline=300$' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  run grep -c 'deadline=7$' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # Negative control: the start here hands its wt new no deadline.
  FLEET_SSH_DEADLINE=7 run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-app
  assert_success
  assert_called 'deadline=none'
}


@test "a local wt new launch that hangs is killed at DISPATCH_START_WT_S and releases the dispatch lock (ar-9900)" {
  mkdir -p "$SANDBOX/repos/game"
  project game beta "$SANDBOX/repos/game"
  queued_item mine high "$(date -u +%FT%TZ)"
  mkfifo "$NOTES_FIXTURE/in.wt"
  # A local wt new that prints a line that names no session, then spawns a child holding stdout (as ar-9889's
  # git rev-list / git fetch did) and hangs: killed, its line is no start.
  stub wt 'echo $$ > "$NOTES_FIXTURE/wt.pid"
! flock -n "$FLEET_DISPATCH_DIR/.lock" true && echo held > "$NOTES_FIXTURE/lock.held"
echo bogus-session
sleep 60 &
echo $! > "$NOTES_FIXTURE/wt-child.pid"
echo in > "$NOTES_FIXTURE/in.wt"
wait'
  local kpid wt_pid child_pid srv_pid
  # Its own session, so a kick that never returns (the base, unbounded) dies whole: an orphaned child of it
  # (the wake inotifywait) holds bats's output open and the run hangs until its job guard.
  INVOCATION_ID=kick1 DISPATCH_START_WT_S=1 setsid "$REPO_ROOT/.local/bin/fleet-dispatch" kick > "$SANDBOX/kick.out" 2>&1 &
  kpid=$!
  timeout 30 cat "$NOTES_FIXTURE/in.wt" >/dev/null || { kill -9 -- -"$kpid" 2>/dev/null || true; wait "$kpid" 2>/dev/null || true; fail "kick never reached wt new: $(cat "$SANDBOX/kick.out")"; }
  wt_pid=$(cat "$NOTES_FIXTURE/wt.pid")
  child_pid=$(cat "$NOTES_FIXTURE/wt-child.pid")
  assert_equal "$(cat "$NOTES_FIXTURE/lock.held" 2>/dev/null)" held
  if ! timeout 10 tail --pid="$kpid" -f /dev/null; then
    kill -9 -- -"$kpid" "$wt_pid" "$child_pid" 2>/dev/null || true
    wait "$kpid" 2>/dev/null || true
    fail "wedged local wt new was not killed at DISPATCH_START_WT_S and held the dispatch lock: $(cat "$SANDBOX/kick.out")"
  fi
  wait "$kpid" || true
  dead() { ! kill -0 "$1" 2>/dev/null || grep -q '^State:[[:space:]]*Z' "/proc/$1/status" 2>/dev/null; }
  dead "$wt_pid" || { kill -9 "$wt_pid" 2>/dev/null || true; fail "wedged wt (pid $wt_pid) survived DISPATCH_START_WT_S"; }
  dead "$child_pid" || { kill -9 "$child_pid" 2>/dev/null || true; fail "wedged wt child (pid $child_pid) survived DISPATCH_START_WT_S"; }
  flock -n "$FLEET_DISPATCH_DIR/.lock" true || fail "dispatch pass lock is still held after kick ended"
  flock -n "$FLEET_DISPATCH_DIR/.start/mine.lock" true || fail "item start lock is still held after kick ended"
  [ ! -e "$FLEET_DISPATCH_DIR/.kick" ] || fail "kick left its .kick mark on the lock"
  [ -n "$(qitem queued mine)" ] || fail "wedged start moved mine out of queued: $(cat "$SANDBOX/kick.out")"
  run cat "$SANDBOX/kick.out"
  assert_output --partial 'did not finish in 1s, DISPATCH_START_WT_S'
  # Negative control: a local wt new that finishes within the bound and starts a setsid server (as tmux does)
  # succeeds and leaves that server alive.
  stub wt 'setsid sleep 60 </dev/null >/dev/null 2>&1 &
echo $! > "$NOTES_FIXTURE/srv.pid"
echo game-agent-1'
  DISPATCH_START_WT_S=5 run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  srv_pid=$(cat "$NOTES_FIXTURE/srv.pid" 2>/dev/null || true)
  [ -n "$srv_pid" ] && kill -0 "$srv_pid" 2>/dev/null || { [ -z "$srv_pid" ] || kill "$srv_pid" 2>/dev/null || true; fail "setsid server started by wt new did not survive the start: $output"; }
  kill "$srv_pid" 2>/dev/null || true
  assert_success
  [ -n "$(qitem running mine)" ] || fail "mine did not start within DISPATCH_START_WT_S: $output"
}


@test "hosts names the queued items no worker could take, heavy and plan ones too, and why" {
  # 2026-11-19: Razer sat idle while the board's work was in repos it had not cloned. A heavy
  # item and a plan item are placeable since ar-2891, so a repo no worker clones is their gap too.
  mkdir -p "$SANDBOX/repos/game" "$SANDBOX/repos/site"
  project game beta "$SANDBOX/repos/game"
  project site beta "$SANDBOX/repos/site"
  worker '2.0 16 1 50'
  queued_item in-game low "$(date -u +%FT%TZ)"
  for s in site-a site-b site-heavy site-plan; do
    queued_item "$s" low "$(date -u +%FT%TZ)"
    sed -i 's/^project: game$/project: site/' "$(qitem queued "$s")"
  done
  sed -i 's/^mode: oneshot$/&\nweight: heavy/' "$(qitem queued site-heavy)"
  sed -i 's/^mode: oneshot$/&\nplan: p.md/' "$(qitem queued site-plan)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_success
  assert_output --partial "unplaceable: site, 4 queued items: no worker clones $SANDBOX/repos/site"
  # Negative control: the item in a repo the worker clones is placeable, so no line names game.
  refute_output --partial 'unplaceable: game'
  # A harness no worker runs is the other reason; --json stays one row per worker.
  sed -i 's/^agent: claude$/agent: codex/' "$(qitem queued in-game)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial 'unplaceable: game, 1 queued item: no worker runs codex ready'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts --json
  refute_output --partial unplaceable
  # A codex item that resumes its thread here (its rollout is in this machine's ~/.codex) stays
  # here by design, so it is no gap (host_agent).
  jq -n '{harnesses: {codex: {source: "codex", end_classifier: "codex", headless: true, resume: true, timeout_min: 120, models: {sol: "gpt-6.1-sol"}}}}' > "$SANDBOX/harnesses.json"
  export DISPATCH_HARNESSES="$SANDBOX/harnesses.json"
  codex_ran in-game th-1
  [ -f "$(qitem queued in-game)" ]
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_success
  refute_output --partial 'unplaceable: game'
  assert_output --partial 'unplaceable: site'
}


@test "hosts names the workflow scope for a needs:workflow-scope item when no worker lists ghwf, not the harness (ar-9058)" {
  mkdir -p "$SANDBOX/repos/game"
  project game beta "$SANDBOX/repos/game"
  worker '2.0 16 1 50'
  queued_item wf-item low "$(date -u +%FT%TZ)" needs:workflow-scope
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_success
  assert_output --partial 'unplaceable: game, 1 queued item: held for the workflow scope (needs:workflow-scope): no worker lists ghwf in its kit; run gh auth refresh -s workflow on a worker that takes game'
  refute_output --partial 'no worker runs'
  # Negative control: a worker whose kit lists ghwf takes it, so nothing is unplaceable.
  worker '2.0 16 1 50' true '[]' '[]' 'claude codex opencode srt ghwf'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_success
  refute_output --partial unplaceable
}

@test "a worker whose probe finds no checkout of a repo it lists takes no item of it, and hosts says so" {
  # 2026-11-24 (ar-5245): razer-laptop listed unity-core-playground but never cloned it, so every pass placed
  # an item there and its wt died with "not a directory", leaving the item queued for the next pass.
  mkdir -p "$SANDBOX/repos/game"
  project game beta "$SANDBOX/repos/game"
  worker '2.0 16 1 50'
  queued_item in-game low "$(date -u +%FT%TZ)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_success
  refute_output --partial unplaceable
  refute_output --partial 'no checkout'
  echo "$SANDBOX/repos/game" > "$NOTES_FIXTURE/ssh.missing"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_success
  assert_output --partial "unplaceable: game, 1 queued item: razer-laptop lists $SANDBOX/repos/game but has no checkout there"
  assert_output --partial "; no checkout of $SANDBOX/repos/game"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts --json
  assert_equal "$(jq -r '.missing[0]' <<<"$output")" "$SANDBOX/repos/game"
}


@test "hosts counts a worker's Claude items past the reap grace with no transcript as stuck at start" {
  # 2026-11-18: 27 sessions sat on razer-laptop's first-run screen for hours and nothing paged.
  project game beta "$SANDBOX/repos/game"
  worker '2.0 16 1 50'
  remote_item working; sed -i 's/^session: .*/&\nsessions: aaa-1 aaa-2\naccount: bnb/' "$(qitem running working)"
  remote_item picker;  sed -i 's/^session: .*/&\nsessions: bbb-1\naccount: main/' "$(qitem running picker)"
  remote_item booting; sed -i "s/^started: .*/started: $(date -u +%FT%TZ)/; s/^session: .*/&\nsessions: ccc-1/" "$(qitem running booting)"
  remote_item plain;   sed -i 's/^session: .*/&\nsessions: ddd-1/' "$(qitem running plain)"
  # The worker's home: the stub ssh runs each command here. claude-acct link makes an account's
  # projects a link to main's, so find must follow it. The item with no account has had its turn.
  mkdir -p "$HOME/.claude/projects/-w" "$HOME/.claude-bnb"
  ln -s "$HOME/.claude/projects" "$HOME/.claude-bnb/projects"
  : > "$HOME/.claude/projects/-w/aaa-2.jsonl"
  : > "$HOME/.claude/projects/-w/ddd-1.jsonl"
  cd "$HOME"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts --json
  assert_success
  assert_equal "$(jq -r .stuck <<<"$output")" 1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial '1 stuck at start'
  # Once it writes its transcript it is not stuck; a worker that does not answer is unknown, not 0.
  : > "$HOME/.claude/projects/-w/bbb-1.jsonl"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts --json
  assert_equal "$(jq -r .stuck <<<"$output")" 0
  echo 255 > "$NOTES_FIXTURE/ssh.rc"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts --json
  assert_equal "$(jq -r .stuck <<<"$output")" null
}


@test "a worker gone from the roster cannot answer for its item, so reap settles it by its PR" {
  project game beta "$SANDBOX/repos/game"
  worker '2.0 16 1 50'
  remote_item fix-crash
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  sed -i 's/^\( *\)razer-laptop:$/\1other-laptop:/' "$FLEET_INVENTORY"; unset FLEET_HOSTS_JSON
  run cmd_reap
  [ -z "$(qitem running fix-crash)" ] || fail "held an item whose host left the roster"
}


@test "focus: candidates keep every project's rows, and suggest names no focus hold" {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  row game agent 'game row' "- [ ] game row $T"
  row app agent 'app row' "- [ ] app row $T"
  row app agent 'app asked' "- [ ] app asked #requested $T"
  # Negative control: with no focus, every row is a candidate too.
  run cmd_candidates
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd,)" 'app asked,app row,game row'
  focus_on game
  run cmd_candidates
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd,)" 'app asked,app row,game row'
  SUGGEST=1 run cmd_candidates
  assert_equal "$(jq -r 'select(.key == "app row") | .off // ""' <<<"$output")" ''
}


@test "focus: a focus project ranks nothing: the more urgent row elsewhere goes first, and why names no project" {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  focus_on game
  row app agent 'app asked' "- [ ] app asked #requested #urgent $T"
  row game agent 'game row' "- [ ] game row #low $T"
  ranked app agent 'app asked' "$(fk 3 0 0)"
  ranked game agent 'game row' "$(fk 3 2 1)"
  run cmd_candidates
  assert_success
  run jq -sr "$RANK_JQ"'rank[] | "\(.key): \(.why)"' <<<"$output"
  assert_line --index 0 --partial 'app asked: '
  assert_line --index 1 --partial 'game row: '
  refute_output --partial 'project'
}


@test "focus: promote tags a #requested row's item requested, which puts it in the requested class" {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  row app human 'asked one' '- [ ] asked one #requested <!-- id:gm-7 -->'
  row app human 'plain one' '- [ ] plain one <!-- id:gm-8 -->'
  row app human 'asked two' '- [ ] asked two #requested <!-- id:gm-9 -->'
  focus_on game
  for k in 7 8; do
    run promote "$(jq -cn --arg k "gm-$k" '{profile: "bnb", project: "app", owner: "human", key: $k}')" "" task
    assert_success
  done
  run promote "$(jq -cn '{profile: "bnb", project: "app", owner: "human", key: "gm-9"}')" requested task
  assert_success
  assert_equal "$(qfield "$(qitem queued gm-7)" tags)" requested
  assert_equal "$(qfield "$(qitem queued gm-8)" tags)" ''
  assert_equal "$(qfield "$(qitem queued gm-9)" tags)" requested
  run agent-queue list --json --state queued
  assert_equal "$(jq -r 'select(.slug == "gm-8") | .hold // "none"' <<<"$output")" none
}


@test "promote: a #needs/cluster row's item carries needs:cluster, a tag in its proof stamp does not" {
  project app beta "$SANDBOX/repos/app"
  row app agent 'login one' '- [ ] login one #needs/cluster <!-- id:gm-7 -->'
  row app agent 'plain one' '- [ ] plain one <!-- id:gm-8 note:#needs/cluster -->'
  for k in 7 8; do
    run promote "$(jq -cn --arg k "gm-$k" '{profile: "bnb", project: "app", owner: "agent", key: $k}')" "" task
    assert_success
  done
  assert_equal "$(qfield "$(qitem queued gm-7)" tags)" needs:cluster
  assert_equal "$(qfield "$(qitem queued gm-8)" tags)" ''
  row app agent 'tagged one' '- [ ] tagged one #needs/cluster <!-- id:gm-9 -->'
  run promote "$(jq -cn '{profile: "bnb", project: "app", owner: "agent", key: "gm-9"}')" needs:cluster task
  assert_success
  assert_equal "$(qfield "$(qitem queued gm-9)" tags)" needs:cluster
}


# ar-9651: a session's `agent-queue add --tags needs:workflow-scope` goes to the outbox; the line triage files
# carries #needs/workflow-scope (file_story), and the item promoted from that row must carry the tag again.
@test "promote: an inboxed add's #needs/workflow-scope row gives its item needs:workflow-scope" {
  project app beta "$SANDBOX/repos/app"
  row app agent 'scoped one' '- [ ] scoped one #high #needs/workflow-scope <!-- id:gm-7 -->'
  row app agent 'lease one' '- [ ] lease one #needs/lease <!-- id:gm-8 -->'
  for k in 7 8; do
    run promote "$(jq -cn --arg k "gm-$k" '{profile: "bnb", project: "app", owner: "agent", key: $k}')" "" task
    assert_success
  done
  assert_equal "$(qfield "$(qitem queued gm-7)" tags)" needs:workflow-scope
  assert_equal "$(qfield "$(qitem queued gm-8)" tags)" needs:lease
}

# 2026-12-12: hc-1553, "Run kubectl on the workstation", was a hand-filed row with no #needs/cluster; promoted, it
# started on hp-victus, which has no cluster login, as the word match needed kubectl --context (ar-9392).
@test "promote: a #needs/cluster row and a row with a bare kubectl or rbw get all need the cluster login, and neither may start on a worker" {
  project app beta "$SANDBOX/repos/app"
  row app agent 'login one' '- [ ] login one #needs/cluster <!-- id:gm-7 -->'
  row app agent 'Run kubectl on the workstation' '- [ ] Run kubectl on the workstation <!-- id:gm-8 -->'
  row app agent 'plain one' '- [ ] plain one <!-- id:gm-9 -->'
  # ucp-4655 (2026-12-18): a task that runs rbw started on razer-laptop, which has no rbw.
  row app agent 'Set the secret' '- [ ] Set the secret: rbw get github/x | gh secret set X <!-- id:gm-10 -->'
  for k in 7 8 9 10; do
    run promote "$(jq -cn --arg k "gm-$k" '{profile: "bnb", project: "app", owner: "agent", key: $k}')" "" task
    assert_success
  done
  assert_equal "$(qfield "$(qitem queued gm-7)" tags)" needs:cluster
  local it
  for k in 7 8 10; do
    it=$(agent-queue list --json --state queued | jq -c --arg s "gm-$k" 'select(.slug == $s)')
    [ -n "$it" ] || fail "gm-$k was not queued"
    cluster_login_item "$it" || fail "gm-$k does not read as needing the cluster login: $it"
    run lease_why "$it" hp-victus
    assert_output 'it needs the cluster login (needs:cluster), which only this machine, the tools lease holder, has'
  done
  # Negative control: a plain row's item may start on the worker.
  it=$(agent-queue list --json --state queued | jq -c 'select(.slug == "gm-9")')
  ! cluster_login_item "$it" || fail "a plain row reads as needing the cluster login: $it"
  run lease_why "$it" hp-victus
  assert_output ''
}


@test "focus: a focus with no work does not trip starved" {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  agent-queue add --project app --slug a1 --priority low "app work" >/dev/null
  focus_on game
  run cmd_starved
  assert_success
  refute_output --partial 'focus:'
}
