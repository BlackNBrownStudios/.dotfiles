#!/usr/bin/env bats
# A part of fleet_dispatch_run_harness.bats (see its header), split so each part fits one shard (ar-8486).

load 'fleet_dispatch_run_harness'
load 'fleet_dispatch_refused'


# 2026-11-21: trader tr-109 ran on razer-laptop with only the schedules-sync kubeconfig and failed Forbidden on freqtrade jobs (ar-5944).
@test "needs:cluster: an item tagged for the cluster login, or a research row of a cluster project, stays off every worker; the same item untagged is placed" {
  route_ready
  acct main:ok
  agent-queue move fix-menu done --status ok >/dev/null   # route_ready's claude item would take the worker's one session
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  worker '2.0 16 1 50' true '[]'
  agent-queue add --project game --slug tag-cl --tags needs:cluster --priority urgent "Read the freqtrade jobs" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'started queue item tag-cl on razer-laptop'
  [ -n "$(qitem queued tag-cl)" ] || fail "the needs:cluster item left the queue: $output"
  # The wait names the cause.
  assert_output --partial 'it needs the cluster login (needs:cluster), which only this machine, the tools lease holder, has'
  # A hand start on the worker is refused with the reason, and the item stays queued.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item tag-cl --host razer-laptop
  assert_output --partial 'tag-cl stays queued: it needs the cluster login (needs:cluster), which only this machine, the tools lease holder, has'
  [ -n "$(qitem queued tag-cl)" ] || fail "the refused hand start moved the item: $output"
  # Negative control: the same item without the tag is placed on the worker.
  agent-queue set tag-cl tags="size/s" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item tag-cl on razer-laptop'
  # A research row of a cluster project is the same without the tag.
  agent-queue move tag-cl done --status ok >/dev/null
  export DISPATCH_CLUSTER_PROJECTS=game
  agent-queue add --project game --slug res-cl --from research:retro --priority urgent "Retro the cluster" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'started queue item res-cl on razer-laptop'
  [ -n "$(qitem queued res-cl)" ] || fail "the cluster research row left the queue: $output"
  # Positive control: the same research row of a project that is not cluster work, and a plain item, are placed.
  export DISPATCH_CLUSTER_PROJECTS=home-config
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item res-cl on razer-laptop'
}


# 2026-12-10: tr-608 named kubectl and a trader-db port-forward, carried no tag, and started on hp-victus, which has no kube context (ar-8830).
@test "needs:cluster by title: an untagged item that names the cluster tools stays off every worker, a plain title is placed, and a worker with the login takes it" {
  route_ready
  acct main:ok
  agent-queue move fix-menu done --status ok >/dev/null   # route_ready's claude item would take the worker's one session
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  worker '2.0 16 1 50' true '[]'
  agent-queue add --project game --slug words-cl --priority urgent "Read the trader-db through kubectl --context home-k3s" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'started queue item words-cl on razer-laptop'
  [ -n "$(qitem queued words-cl)" ] || fail "the item that names the cluster tools left the queue: $output"
  assert_output --partial 'it needs the cluster login (needs:cluster), which only this machine, the tools lease holder, has'
  # Positive control: the same item with a plain title is placed on the worker.
  agent-queue move words-cl done --status ok >/dev/null
  agent-queue add --project game --slug plain-cl --priority urgent "Read the menu code" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item plain-cl on razer-laptop'
  # Another machine holds the login: the worker that is it takes the titled item.
  agent-queue move plain-cl done --status ok >/dev/null
  agent-queue add --project game --slug words-hl --priority urgent "Check the home-k3s ingress" >/dev/null
  export FLEET_LEASE_TOOLS_HOLDER=razer-laptop
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item words-hl on razer-laptop'
}


# 2026-12-20: hc-2068, "grep the mac-mini accelerator log", started on hp-victus, which no Mac trusts, and got
# Permission denied (publickey) from the mac-mini and the workstation (ar-10773).
@test "needs:fleet-ssh: an item that names the mac-mini, or carries the tag, stays off a worker no fleet_clients host trusts, and goes to the tools lease holder" {
  route_ready
  acct main:ok
  agent-queue move fix-menu done --status ok >/dev/null   # route_ready's claude item would take the worker's one session
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  worker '2.0 16 1 50' true '[]'
  agent-queue add --project game --slug mm-log --priority urgent "Grep the Mac mini accelerator log" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'started queue item mm-log on razer-laptop'
  [ -n "$(qitem queued mm-log)" ] || fail "the item that ssh-es to the mac-mini left the queue: $output"
  assert_output --partial 'it needs a host that trusts only fleet clients, such as the fleet lease holder, the mac-mini or the Android emulator host (needs:fleet-ssh), which only this machine, the tools lease holder, may log in to'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item mm-log --host razer-laptop
  assert_output --partial 'mm-log stays queued: it needs a host that trusts only fleet clients'
  [ -n "$(qitem queued mm-log)" ] || fail "the refused hand start moved the item: $output"
  # The tag alone holds it the same.
  agent-queue move mm-log done --status ok >/dev/null
  agent-queue add --project game --slug tag-fs --tags needs:fleet-ssh --priority urgent "Read the runner log" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'started queue item tag-fs on razer-laptop'
  [ -n "$(qitem queued tag-fs)" ] || fail "the needs:fleet-ssh item left the queue: $output"
  # Positive control: the worker that holds the tools lease takes it.
  export FLEET_LEASE_TOOLS_HOLDER=razer-laptop
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item tag-fs on razer-laptop'
}


# 2026-12-22: pmp-528 started on razer-laptop, installed its own Android SDK there, and the emulator beside Gradle filled
# the user slice until oomd killed the session (ar-11404).
@test "needs:fleet-ssh: an item that asks for an Android emulator run stays off a worker; a CI row about the emulator job does not" {
  route_ready
  acct main:ok
  agent-queue move fix-menu done --status ok >/dev/null   # route_ready's claude item would take the worker's one session
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  worker '2.0 16 1 50' true '[]'
  agent-queue add --project game --slug emu-run --priority urgent "Walk the sign-in flow on the Android Emulator" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'started queue item emu-run on razer-laptop'
  [ -n "$(qitem queued emu-run)" ] || fail "the emulator item left the queue: $output"
  assert_output --partial 'the Android emulator host (needs:fleet-ssh), which only this machine, the tools lease holder'
  # Control: a CI row about the emulator job runs no emulator here, so the same worker takes it.
  agent-queue move emu-run done --status ok >/dev/null
  agent-queue add --project game --slug emu-ci --priority urgent "Android emulator SDK download fails on the runner, so the emulator job never boots the emulator" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item emu-ci on razer-laptop'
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



# adopt-prs and own_parked_pr queue a lander item; its PR can enter the merge queue before a pass starts it (ar-11443).
@test "a queued lander whose PR is in its merge queue is held as gate merge-queue; a conflict lander starts" {
  route_ready
  acct main:ok
  agent-queue move fix-menu done --status ok >/dev/null
  echo true > "${GH_FIXTURE:-$NOTES_FIXTURE}/gh.queue"
  agent-queue add --project game --slug land-pr --priority urgent "Land PR 12" >/dev/null
  agent-queue set land-pr pr=o/game#12 pr_owner=land "land_tries=1 abc" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'started queue item land-pr'
  [ -n "$(qitem queued land-pr)" ] || fail "the lander left the queue: $output"
  run grep -F -- '--item land-pr --why gate=merge-queue' "$NOTES_FIXTURE/calls.log"
  assert_success
  # NEGATIVE CONTROL: a PR in conflict cannot merge from the queue, so its lander starts.
  agent-queue set land-pr "land_tries=1 abc conflict" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item land-pr'
}

@test "a queued lander starts once its PR is out of the merge queue" {
  route_ready
  acct main:ok
  agent-queue move fix-menu done --status ok >/dev/null
  agent-queue add --project game --slug land-pr --priority urgent "Land PR 12" >/dev/null
  agent-queue set land-pr pr=o/game#12 pr_owner=land "land_tries=1 abc" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item land-pr'
}


@test "needs:workflow-scope: a worker whose kit lists ghwf takes the row" {
  route_ready
  acct main:ok
  agent-queue move fix-menu done --status ok >/dev/null   # route_ready's claude item would take the worker's one session
  export WORKFLOW_SCOPE_FILE="$SANDBOX/gh-workflow-scope"
  stub gh 'printf "HTTP/2.0 200 OK\r\nX-OAuth-Scopes: gist, read:org, repo\r\n\r\n{}\n"'
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"   # this machine is over its pace, so a worker that takes the row gets it
  worker '2.0 16 1 50' true '[]' 'claude codex opencode srt ghwf'
  agent-queue add --project game --slug wf-pr --tags needs:workflow-scope --priority urgent "Land the workflow PR" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item wf-pr on razer-laptop'
}


@test "workflow_scope_held: the kit lists ghwf for a gh token whose scopes include workflow, keeps the answer, and a failed gh call keeps the last one" {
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
}


@test "fleet_harnesses: an older fleet-dispatch on the worker, or a name that is no harness name, leaves the worker reachable and says why" {
  worker '2.0 16 1 50' true '[ocfree, Bad_Name]'
  # The probe runs for real here; the worker's fleet-dispatch predates harness-ready (its usage exit).
  stub ssh 'echo "ssh $*" >> "$NOTES_FIXTURE/calls.log"; eval "set -- ${*: -1}"; "$@"'
  stub fleet-dispatch 'echo "fleet-dispatch $*" >> "$NOTES_FIXTURE/calls.log"; exit 2'
  stub claude 'exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_success
  refute_output --partial 'did not answer over ssh'
  assert_output --partial 'ocfree: no answer from its fleet-dispatch harness-ready'
  assert_output --partial 'Bad_Name: not a harness name'
  assert_called 'fleet-dispatch harness-ready ocfree'
}
