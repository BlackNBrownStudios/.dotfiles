#!/usr/bin/env bats
# fleet-dispatch, a `run` pass on the trainee floor: its gates, the gateway, its ladder slots, batch reviews and trainee landers.
# One of six files (fleet_dispatch_run_trainee.bats, _part2 to _part6), split so CI shards can spread them, each under ci.md's
# 220 s per-file ceiling (ar-8050, ar-5740; _part2 weighed 381 s until it was split into _part2 and _part5). The setup and
# fixtures all six use are in fleet_dispatch_run_trainee.bash beside them.
# shard-seconds: 160 (main run 48349454627's per-test JUnit times for these tests, after the ar-8486 split; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_trainee'


@test "trainee floor: a diff waiting past DISPATCH_TRAINEE_REVIEW_HOURS files the batch short of review_batch; one under it, or 0, does not" {
  trainee_ready
  acct "main:ok"
  export ACCT_FLEET_CAP=6 DISPATCH_TRAINEE_REVIEW_HOURS=6
  fleet_state 8
  d="$HOME/.local/state/agentctl/dispatch/trainee"; mkdir -p "$d"
  local lane='{"candidates":[{"harness":"gotrain","model":"glm"}],"points":1,"max_waiting":5,"review_batch":5,"reviewer":"opus","reviewer_model":"opus"}'
  for s in w-1 w-2; do
    agent-queue add --project game --slug "$s" --tags tier1 "Fix the $s label #pts/1" >/dev/null
    agent-queue set "$s" agent=gotrain trainee=gotrain:glm >/dev/null
    agent-queue move "$s" running >/dev/null; agent-queue move "$s" review >/dev/null
    printf 'diff --git a/x b/x\n' > "$d/$s.patch"; echo base0 > "$d/$s.base"
  done
  batches() { agent-queue list --json | jq -r 'select(.slug | startswith("trainee-batch-")) | .slug'; }
  # Under the age: nothing is filed, and the pass says how old the oldest is.
  agent-queue set w-1 "review=$(date -u -d '5 hours ago' +%Y-%m-%dT%H:%M:%SZ)" >/dev/null
  TRAINEE_LANE=$lane run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'trainee floor: 2 of review_batch 5 diffs wait, the oldest 5h of DISPATCH_TRAINEE_REVIEW_HOURS=6'
  [ -z "$(batches)" ] || fail "a batch was filed under the age"
  # Past it, with the age trigger off (0): still nothing.
  agent-queue set w-1 "review=$(date -u -d '7 hours ago' +%Y-%m-%dT%H:%M:%SZ)" >/dev/null
  DISPATCH_TRAINEE_REVIEW_HOURS=0 TRAINEE_LANE=$lane run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ -z "$(batches)" ] || fail "a batch was filed with the age trigger off"
  # Past it: one batch of both diffs, started on the floor, naming the age.
  TRAINEE_LANE=$lane run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --regexp 'trainee floor: trainee-batch-[0-9-]+ reviews 2 diff\(s\), as the oldest has waited 7h \(DISPATCH_TRAINEE_REVIEW_HOURS=6\)'
  assert_output --regexp 'started queue item trainee-batch-[0-9-]+ on the trainee floor: a batch review of the waiting trainee diffs'
  [ "$(batches | grep -c .)" = 1 ] || fail "not one batch: $(batches)"
}


@test "trainee floor: a trainee PR's queued lander starts past the pace target, one trainee review live at a time" {
  trainee_ready
  acct "main:ok"
  export ACCT_FLEET_CAP=6
  fleet_state 8
  d="$HOME/.local/state/agentctl/dispatch/trainee"; mkdir -p "$d"
  local s lane='{"candidates":[{"harness":"gotrain","model":"glm"}],"points":1,"max_waiting":5,"review_batch":1,"reviewer":"opus","reviewer_model":"opus"}'
  trainee_lander() {
    agent-queue add --project game --slug "$1" --tags tier1 "Fix the $1 label #pts/1" >/dev/null
    agent-queue set "$1" trainee=gotrain:glm "pr=o/game#1$1" pr_owner=land mode=oneshot >/dev/null
  }
  trainee_lander l-1
  # A diff waiting for review too: the batch would be due at review_batch 1.
  agent-queue add --project game --slug w-1 --tags tier1 "Fix the w-1 label #pts/1" >/dev/null
  agent-queue set w-1 agent=gotrain trainee=gotrain:glm >/dev/null
  agent-queue move w-1 running >/dev/null; agent-queue move w-1 review >/dev/null
  printf 'diff --git a/x b/x\n' > "$d/w-1.patch"; echo base0 > "$d/w-1.base"
  TRAINEE_LANE=$lane run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial "started queue item l-1 on the trainee floor: the land session of a trainee's PR"
  assert_equal "$(agent-queue show l-1 --json | jq -r .state)" running
  # While it runs, neither a second lander (filed now: a pass starts every item the gates allow, so a lander
  # queued beside l-1 would also take the ordinary start) nor the batch review starts.
  trainee_lander l-2
  TRAINEE_LANE=$lane run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial "trainee floor: 1 trainee PR session(s) wait while l-1, the trainee review running, finishes"
  assert_output --partial 'trainee floor: 1 diff(s) wait while l-1, the trainee review running, finishes'
  refute_output --partial 'started queue item l-2 on the trainee floor'
  [ -z "$(agent-queue list --json | jq -r 'select(.slug | startswith("trainee-batch-")) | .slug')" ] || fail "a batch was filed while l-1 ran"
  # A plain queued item with a PR owner but no trainee is no trainee review: the floor leaves it alone.
  agent-queue cancel l-1 >/dev/null; agent-queue cancel l-2 >/dev/null
  agent-queue add --project game --slug p-1 --tags tier1 "Fix the p-1 label" >/dev/null
  agent-queue set p-1 "pr=o/game#9" pr_owner=land mode=oneshot >/dev/null
  TRAINEE_LANE=$lane run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'started queue item p-1 on the trainee floor'
}
