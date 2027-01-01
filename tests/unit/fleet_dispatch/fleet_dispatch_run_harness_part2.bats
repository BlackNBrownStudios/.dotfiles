#!/usr/bin/env bats
# A part of fleet_dispatch_run_harness.bats (see its header): what a pass places on a worker, and what a worker's kit says.

load 'common'


# 2026-12-09: with no Claude account in room and codex in room, passes placed unpinned items on hp-victus, a roomy
# claude-only worker, and route refused codex there 447 times while codex ran none (whats-slowign-down-the-calm-russell P1).
@test "with no account room, an unpinned item whose verdict lists codex is placed here, not on a claude-only worker, and runs on codex" {
  route_ready
  srcs codex:ok:5
  # The fixture board row is not under test: the early promote would queue it and start it with the item, so the board starts empty.
  : > "$NOTES_FIXTURE/rows.game.human"
  worker '0.5 16 1 50' true '[]' 'claude srt'
  # The first pick has no verdict to place by: the worker takes it, route refuses codex there and caches the verdict.
  # The pass's next pick places it by that verdict's route, codex, which runs here and not on the worker.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'queue item fix-menu moves from razer-laptop to state: its lane verdict runs it on codex'
  assert_output --partial 'started queue item fix-menu on codex (sol), routed by model-lane while no account has room'
  assert_not_called 'wt new --host'
  assert_called 'agent-codex run -m gpt-6.1-sol'
  # ar-9852: the start went off Claude while no account had room, so its pass record says Claude was paced, and
  # agent-queue stats takes those minutes out of a chain handoff (the start with room writes false: run_holds_part13).
  assert_equal "$(jq -c 'select(.outcome == "WORKED") | .paced' "$HOME/.local/state/agentctl/fleet-dispatch/passes.jsonl" | tail -n 1)" true
}


@test "fleet_harnesses: a codex item starts on a worker whose codex reads ready while this machine is hot; one that resumes a thread here stays here" {
  route_ready
  acct main:ok
  srcs codex:ok:5
  agent-queue move fix-menu done --status ok >/dev/null   # route_ready's claude item would take the worker's one session
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  worker '2.0 16 1 50' true '[codex]'
  printf 'harnesses\ncodex\n' >> "$NOTES_FIXTURE/ssh.probe"
  # Negative control: its last thread's rollout is in this machine's ~/.codex, so no worker takes it.
  agent-queue add --project game --slug cx-resume --agent codex --priority urgent "Fix the map" >/dev/null
  codex_ran cx-resume 019a-thread
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'started queue item cx-resume on razer-laptop'
  refute_output --partial 'could not start queue item cx-resume'   # host_takers keeps it off; start --host is only the backstop
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/*/*-cx-resume.md)" host)" ''
  agent-queue move cx-resume done --status ok >/dev/null
  agent-queue add --project game --slug cx-new --agent codex --priority urgent "Fix the menu" >/dev/null
  agent-queue set cx-new model=sol >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item cx-new on razer-laptop'
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: "
  assert_called 'agent-codex run -m gpt-6.1-sol'
  assert_not_called 'claude-acct link'
}


# 2026-11-18: three nim rows waited behind a 96 C workstation while razer-laptop sat idle (ar-3222).
@test "fleet_harnesses: a free-harness trainee row starts on a worker that runs it ready while this machine is hot, and waits while the worker cannot" {
  route_ready; ocfree_ready
  harness_set '.harnesses.ocfree.projects = ["game"]'
  srcs ocfree:ok:0.1
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  worker '2.0 16 1 50' true '[ocfree]'
  stub fleet-dispatch "exec $(printf %q "$REPO_ROOT/.local/bin/fleet-dispatch") \"\$@\""   # the worker's own copy, over ssh
  agent-queue add --project game --slug pin-free --agent ocfree --priority urgent "Fix the free menu" >/dev/null
  agent-queue set pin-free model=beam >/dev/null
  trainee_item pin-free ocfree beam
  # Negative controls: a worker that says it cannot run ocfree, or an older one that says nothing, takes no ocfree item.
  printf 'harnesses\nocfree: its key file /k is not readable\n' >> "$NOTES_FIXTURE/ssh.probe"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ -n "$(qitem queued pin-free)" ] || fail "an item started though the worker cannot run ocfree: $output"
  assert_not_called 'wt new'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial 'cannot run ocfree: its key file /k is not readable'
  sed -i '/^harnesses$/,$d' "$NOTES_FIXTURE/ssh.probe"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ -n "$(qitem queued pin-free)" ] || fail "an item started on a worker that answered no harnesses: $output"
  assert_not_called 'wt new'
  # The worker runs it: the start goes there, its srt settings are made there (harness-prep over ssh).
  printf 'harnesses\nocfree\n' >> "$NOTES_FIXTURE/ssh.probe"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial 'runs ocfree'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item pin-free on razer-laptop'
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: "
  assert_called "exec env 'fleet-dispatch' 'harness-prep' 'ocfree' 'ses_"
  ls "$SANDBOX"/oc-ocfree/run/srt-ses_*.json >/dev/null || fail 'harness-prep wrote no srt settings'
  assert_called 'srt --settings'
  assert_not_called 'claude-acct link'
}


# ar-10376: a pick is placed before it is classified, by host_agent's cached verdict, which a routable item has none of,
# so codex:sol trial picks went to hp-victus (no codex) and route ran them on claude there; codex:sol ran only on the
# picks the workstation took. two_workers: razer-laptop runs claude only and comes first in the roster, hp-victus runs codex.
# state, this machine and the lease holder, is a row too: listed without codex, and `local` so no pick goes to it first.
two_workers() {
  worker '0.5 16 1 50' true '[]' 'claude codex srt'
  printf 'harnesses\ncodex\n' >> "$NOTES_FIXTURE/ssh.probe"
  cat > "$FLEET_INVENTORY" <<INV
all:
  children:
    desktops:
      hosts:
        state: {ansible_connection: local}
    laptops:
      hosts:
        razer-laptop: {ansible_host: 192.0.2.26, ansible_user: kb}
        hp-victus: {ansible_host: 192.0.2.27, ansible_user: kb}
    fleet_workers:
      vars:
        fleet_place: true
        fleet_repos:
          - dest: "$SANDBOX/repos/game"
            repo: game
      hosts:
        razer-laptop: {fleet_harnesses: []}
        hp-victus: {fleet_harnesses: $1}
        state: {fleet_harnesses: []}
INV
}

@test "a pick placed on a worker that does not run its fresh verdict's harness moves to one that does, and starts there" {
  route_ready
  acct main:ok
  srcs codex:ok:0   # ranked ahead of claude (main is rank 1), as a source behind its week is
  export LANE_PROMOTED=codex:sol
  # Negative control: no machine runs codex, so the pick stays where it was placed and says why route runs it on claude.
  two_workers '[]'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'queue item fix-menu stays on razer-laptop: its lane verdict runs it on codex, placed on razer-laptop, which does not run it'
  assert_output --partial 'started queue item fix-menu on razer-laptop'
  assert_not_called 'agent-codex run'
  agent-queue move fix-menu done --status ok >/dev/null
  agent-queue add --project game --slug fix-map "Fix the map" >/dev/null
  # hp-victus runs codex: the pick moves there before units are booked, and runs on codex.
  two_workers '[codex]'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'queue item fix-map moves from razer-laptop to hp-victus: its lane verdict runs it on codex'
  assert_output --partial 'started queue item fix-map on hp-victus'
  assert_called "wt new --host hp-victus --server lab --detach -c $SANDBOX/repos/game :: "
  assert_called 'agent-codex run -m gpt-6.1-sol'
}


# 2026-12-05: razer-laptop held the fleet lease with only the fleet-read kubeconfig and started a needs:cluster after-deploy item (ar-7584).
@test "needs:cluster where another machine holds the tools lease: it waits while no holder is known, a start here is refused, and a pass places it on the holder" {
  route_ready
  acct main:ok
  agent-queue move fix-menu done --status ok >/dev/null   # route_ready's claude item would take the worker's one session
  worker '2.0 16 1 50' true '[]'
  agent-queue add --project game --slug tag-cl --tags needs:cluster --priority urgent "Read the freqtrade jobs" >/dev/null
  export FLEET_LEASE_TOOLS_HOLDER=none
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'started queue item tag-cl'
  [ -n "$(qitem queued tag-cl)" ] || fail "the needs:cluster item left the queue with no tools lease holder: $output"
  assert_output --partial 'no machine is known to hold the tools lease'
  export FLEET_LEASE_TOOLS_HOLDER=razer-laptop
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item tag-cl
  assert_output --partial 'tag-cl stays queued: it needs the cluster login (needs:cluster), which only razer-laptop, the tools lease holder, has'
  [ -n "$(qitem queued tag-cl)" ] || fail "the refused start here moved the item: $output"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item tag-cl on razer-laptop'
}


# 2026-12-09: ar-8450 ran on hp-victus in kblack0610/asset-library, where the bot fleet-worker has read only; its push was refused and its PRs could not merge (ar-8912).
@test "a repo granting the forge bot read only: no worker takes its item; with write the worker takes it" {
  route_ready
  acct main:ok
  agent-queue move fix-menu done --status ok >/dev/null   # route_ready's claude item would take the worker's one session
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  worker '2.0 16 1 50' true '[]'
  # game stands for asset-library: its origin is on the fake forge, which answers the bot's grant from fj.grant.
  git -c init.defaultBranch=main init -q "$SANDBOX/repos/game"
  git -C "$SANDBOX/repos/game" remote add origin https://git.example.test/o/game.git
  export SO_CURL=curl-fj SO_FORGEJO_HOSTS=git.example.test
  printf 'sekret-token' > "$RBW_FIXTURE/forgejo_repo_admin"
  stub curl-fj 'url=${*: -1}; printf "%s\n" "$url" >> "$NOTES_FIXTURE/fj.urls"
case "$url" in */repos/o/game/collaborators/fleet-worker/permission) cat "$NOTES_FIXTURE/fj.grant" ;; *) exit 22 ;; esac'
  echo '{"permission": "read"}' > "$NOTES_FIXTURE/fj.grant"
  agent-queue add --project game --slug read-al --priority urgent "Fix the asset import" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'started queue item read-al on razer-laptop'
  [ -n "$(qitem queued read-al)" ] || fail "the item in a read-only repo left the queue: $output"
  assert_output --partial 'it lands on git.example.test/o/game, where the forge bot fleet-worker has read access only, so only this machine, the tools lease holder, may push there'
  # The pass read the grant once, not once a pick.
  [ "$(grep -c /permission "$NOTES_FIXTURE/fj.urls")" = 1 ] || fail "grant reads: $(cat "$NOTES_FIXTURE/fj.urls")"
  # Negative control: with write, a worker that does not hold the lease takes it.
  agent-queue move read-al done --status ok >/dev/null
  echo '{"permission": "write"}' > "$NOTES_FIXTURE/fj.grant"
  agent-queue add --project game --slug write-al --priority urgent "Fix the asset export" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item write-al on razer-laptop'
}


# ar-8968: hp-victus answered the pass's probe, a later call ran past 90s, and every item after it was placed there and failed.
@test "a worker whose ssh call ran past the deadline earlier in the run takes no more starts, though its probe answered (ar-8968)" {
  game_ready
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  worker '2.0 16 1 50'
  # NEGATIVE CONTROL: the probe answers and nothing marks the worker, so it takes the start.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  refute_output --partial 'earlier in this run'
  # The probe answers, then the run's marker for the worker's dest appears (host_ssh.rs, a call past the deadline).
  echo 'kb@192.0.2.26' > "$NOTES_FIXTURE/ssh.wedge"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial 'razer-laptop did not answer over ssh earlier in this run'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_not_called 'wt new'
  [ -n "$(qitem queued fix-menu)" ] || fail "the pass moved the item: $output"
}


@test "kit: it lists ghwf for a gh token whose scopes include workflow and keeps the answer past a failed gh call, and claude-lazer only with its key" {
  rm -f "$WORKFLOW_SCOPE_FILE"   # setup seeded a fresh "no"
  stub claude 'exit 1'
  stub gh 'printf "HTTP/2.0 200 OK\r\nX-OAuth-Scopes: gist, repo, workflow\r\n\r\n{}\n"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kit
  assert_output --partial ghwf
  # Kept: a second read spends no gh call.
  stub gh 'exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kit
  assert_output --partial ghwf
  # Past the TTL a failed gh call keeps the last answer and is not asked again until RETRY_S; a token that lists no scopes reads as none.
  DISPATCH_WORKFLOW_SCOPE_TTL_S=0 run "$REPO_ROOT/.local/bin/fleet-dispatch" kit
  assert_output --partial ghwf
  stub gh 'printf "HTTP/2.0 200 OK\r\n\r\n{}\n"'
  DISPATCH_WORKFLOW_SCOPE_TTL_S=0 run "$REPO_ROOT/.local/bin/fleet-dispatch" kit
  assert_output --partial ghwf   # inside the retry wait, so gh is not asked
  echo "1 yes" > "$WORKFLOW_SCOPE_FILE"   # the retry wait over
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kit
  refute_output --partial ghwf
  # claude-lazer is listed only where its key is readable.
  stub claude-lazer 'exit 0'
  printf 'sk-reserve\n' > "$SANDBOX/reserve.key"
  CLAUDE_LAZER_KEY="$SANDBOX/reserve.key" run "$REPO_ROOT/.local/bin/fleet-dispatch" kit
  assert_output --partial claude-lazer
  CLAUDE_LAZER_KEY="$SANDBOX/no.key" run "$REPO_ROOT/.local/bin/fleet-dispatch" kit
  refute_output --partial claude-lazer
}
