#!/usr/bin/env bats
# fleet-dispatch, a `run` pass on the trainee floor: its gates, the gateway, its ladder slots, batch reviews and trainee landers.
# One of six files (fleet_dispatch_run_trainee.bats, _part2 to _part6), split so CI shards can spread them, each under ci.md's
# 220 s per-file ceiling (ar-8050, ar-5740; _part2 weighed 381 s until it was split into _part2 and _part5). The setup and
# fixtures all five use are in fleet_dispatch_run_trainee.bash beside them.
# shard-seconds: 140 (measured, PR run 47779928209 scaled to the 422 s main table; main's table replaces it once it lists this file)

load 'fleet_dispatch_run_trainee'

@test "trainee floor: with no fleet worker a trainee start reads this machine's pace itself, and the batch review waits on it; under the pace both start" {
  trainee_ready
  acct main:ok
  export ACCT_FLEET_CAP=6
  export TRAINEE_LANE='{"candidates":[{"harness":"gotrain","model":"glm"}],"points":1,"max_waiting":5,"review_batch":1,"reviewer":"opus","reviewer_model":"opus"}'
  fleet_state 8
  d="$HOME/.local/state/agentctl/dispatch/trainee"; mkdir -p "$d"
  agent-queue add --project game --slug w-1 --tags tier1 "Fix the w-1 label #pts/1" >/dev/null
  agent-queue set w-1 agent=gotrain trainee=gotrain:glm >/dev/null
  agent-queue move w-1 running >/dev/null; agent-queue move w-1 review >/dev/null
  printf 'diff --git a/x b/x\n' > "$d/w-1.patch"; echo base0 > "$d/w-1.base"
  agent-queue add --project game --slug t-one --priority low --tags tier1 "Fix the menu title #pts/1" >/dev/null
  # Over the pace: the floor is open, yet neither the batch review nor the trainee row starts here.
  over_pace_here
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'trainee floor: shut'
  assert_output --regexp 'trainee floor: the batch review and a trainee PR.s owner \(claude\) wait: load [0-9.]+ .*over the [0-9.]+ pace.*; the trainee slots still fill'
  assert_output --regexp 'machine pace: t-one \(load [0-9.]+ .*, and no fleet worker takes it\), the trainee floor.s item waits'
  refute_output --partial 'started queue item'
  assert_not_called 'opencode run'
  # The journal (logger stubbed to FLEET_DISPATCH_JOURNAL) holds it too, not only the pass's stdout (ar-10581).
  run grep -c "trainee floor: the batch review and a trainee PR's owner (claude) wait: load" "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  # The store keeps the cause without the load figure a pass changes, so a steady wait is one line a day.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  run jq -r .why "$FLEET_DISPATCH_DIR/trainee-floor.jsonl"
  assert_line "the batch review and a trainee PR's owner (claude) wait on this machine's pace"
  floor_once_a_day "wait on this machine's pace"
  # Under it with Claude usage unreadable, the trainee row starts and the batch review waits, never a BLOCKED pass.
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  acct main:unread
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'trainee floor: the batch review and a trainee PR'"'"'s owner (claude) wait: account usage unreadable'
  refute_output --partial 'waits: account usage unreadable'
  assert_output --regexp 'started queue item t-one on gotrain \(glm\), a trainee run .*, on the trainee floor'
  refute_output --regexp 'started queue item trainee-batch'
  # With room, the batch review starts too.
  acct main:ok
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --regexp 'started queue item trainee-batch-[0-9-]+ on the trainee floor: a batch review of the waiting trainee diffs'
}

@test "trainee floor: a batch review of the waiting diffs starts at review_batch, or when a trainee holds max_waiting diffs, and not before; one at a time" {
  trainee_ready
  acct "main:ok"
  export ACCT_FLEET_CAP=6
  fleet_state 8
  d="$HOME/.local/state/agentctl/dispatch/trainee"; mkdir -p "$d"
  local s lane='{"candidates":[{"harness":"gotrain","model":"glm"}],"points":1,"reviewer":"opus","reviewer_model":"opus"'
  for s in w-1 w-2; do
    agent-queue add --project game --slug "$s" --tags tier1 "Fix the $s label #pts/1" >/dev/null
    agent-queue set "$s" agent=gotrain trainee=gotrain:glm >/dev/null
    agent-queue move "$s" running >/dev/null; agent-queue move "$s" review >/dev/null
    printf 'diff --git a/x b/x\n' > "$d/$s.patch"; echo base0 > "$d/$s.base"
  done
  # An approved row whose PR has not merged yet is no waiting diff: it would make 3 below.
  agent-queue add --project game --slug w-pr --tags tier1 "Fix the w-pr label #pts/1" >/dev/null
  agent-queue set w-pr agent=gotrain trainee=gotrain:glm >/dev/null
  agent-queue move w-pr running >/dev/null; agent-queue move w-pr review >/dev/null
  agent-queue set w-pr pr=o/r#7 >/dev/null
  printf 'diff --git a/x b/x\n' > "$d/w-pr.patch"
  batches() { agent-queue list --json | jq -r 'select(.slug | startswith("trainee-batch-")) | .slug'; }
  # Under review_batch, and no trainee at max_waiting (5): nothing is filed.
  TRAINEE_LANE="$lane,\"max_waiting\":5,\"review_batch\":3}" run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --regexp 'trainee floor: 2 of review_batch 3 diffs wait, the oldest [0-9]+h of DISPATCH_TRAINEE_REVIEW_HOURS=[0-9]+, and no trainee holds its max_waiting diffs'
  [ -z "$(batches)" ] || fail "a batch was filed under review_batch"
  # At review_batch: one item, both rows in its brief, on the reviewer's model, started on the floor.
  TRAINEE_LANE="$lane,\"max_waiting\":5,\"review_batch\":2}" run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --regexp 'trainee floor: trainee-batch-[0-9-]+ reviews 2 diff\(s\)'
  assert_output --regexp 'started queue item trainee-batch-[0-9-]+ on the trainee floor: a batch review of the waiting trainee diffs'
  b=$(batches)
  [ "$(grep -c . <<<"$b")" = 1 ] || fail "not one batch item: $b"
  it=$(agent-queue show "$b" --json)
  assert_equal "$(jq -r .model <<<"$it")" opus
  [[ " $(jq -r .tags <<<"$it") " == *" trainee-batch "* ]] || fail "no trainee-batch tag: $it"
  # kind check (exit report): a batch ends in verdicts, so its clean close reads unrated, not no-pr (ar-8838)
  assert_equal "$(jq -r .type <<<"$it")" check
  run jq -r .task <<<"$it"
  assert_output --partial '## Queue item w-1'
  assert_output --partial '## Queue item w-2'
  # While it is open no second batch is filed.
  TRAINEE_LANE="$lane,\"max_waiting\":5,\"review_batch\":1}" run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'trainee floor: 2 diff(s) wait for the batch review already open'
  # Each reason no batch is filed reaches the journal, so a day with no batch review names why (ar-10581).
  run grep -cF 'trainee floor: 2 diff(s) wait for the batch review already open' "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  # The store holds that cause, and not the batch filed, which is no reason the floor started nothing.
  run jq -r .why "$FLEET_DISPATCH_DIR/trainee-floor.jsonl"
  assert_line '2 diff(s) wait for the batch review already open'
  refute_output --partial 'reviews 2 diff(s)'
  # Short of review_batch, a trainee at max_waiting (its 3 rows in review, w-pr counted) makes the batch due.
  agent-queue move "$b" done --status ok >/dev/null
  TRAINEE_LANE="$lane,\"max_waiting\":2,\"review_batch\":9}" run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --regexp 'reviews 2 diff\(s\), as gotrain holds its max_waiting diffs'
  # A batch that cannot be filed (the queue refuses the add) is logged, and the pass goes on.
  for b in $(batches); do agent-queue move "$b" done --status ok >/dev/null; done
  mkdir -p "$SANDBOX/aqfail"
  printf '#!/usr/bin/env bash\n[ "$1" != add ] || exit 1\nexec %q "$@"\n' "$SANDBOX/bin/agent-queue" > "$SANDBOX/aqfail/agent-queue"
  chmod +x "$SANDBOX/aqfail/agent-queue"
  PATH="$SANDBOX/aqfail:$PATH" TRAINEE_LANE="$lane,\"max_waiting\":5,\"review_batch\":1}" run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'trainee floor: the batch review did not file or start (rc 1); the trainee slots still fill'
}


# 2026-12-02 had 0 trainee runs and the dispatch log no trainee line: the floor's why was said on the pass's
# stdout alone. Each reason a pass starts no trainee run goes to the journal too (ar-8512), and to trainee-floor.jsonl in the
# synced store once a cause or a day, so a day's cause outlives a lease move and a journal roll (ar-10582).
@test "trainee floor: a pass with no trainee run writes its why to the journal and the store's trainee-floor.jsonl, a dry pool and a shut floor, a steady cause once a day; a pass that starts one writes none (ar-8512, ar-10582)" {
  trainee_ready
  export ACCT_FLEET_CAP=6
  fleet_state 8
  r="$SANDBOX/repos/game"
  mkdir -p "$r/scripts"
  printf '#!/usr/bin/env bash\necho hi\n' > "$r/scripts/setup"
  git -C "$r" add -A && git -C "$r" -c user.name=t -c user.email=t@t commit -qm base
  # No eligible trainee row: the only one is over the trainee's points.
  row game agent tr-big "- [ ] fix(menu): fix scripts/setup #pts/8 #high $T <!-- id:tr-big -->"
  verdict game agent tr-big dispatch
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'trainee floor: gotrain has a slot, and no queued or board row is one it takes'
  run grep -c 'trainee floor: gotrain has a slot, and no queued or board row is one it takes' "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  floor="$FLEET_DISPATCH_DIR/trainee-floor.jsonl"
  run jq -c '{host, why}' "$floor"
  assert_output '{"host":"state","why":"gotrain has a slot, and no queued or board row is one it takes"}'
  # The same cause on the next pass: a second journal line, no second store line.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  run grep -c 'trainee floor: gotrain has a slot' "$FLEET_DISPATCH_JOURNAL"
  assert_output 2
  floor_once_a_day 'gotrain has a slot'
  run jq -sr 'map(.why) | unique[]' "$floor"
  assert_output 'gotrain has a slot, and no queued or board row is one it takes'
  # A new UTC day writes the steady cause again, so each day has its line.
  old=$(date -u -d yesterday +%FT%TZ)
  jq -sc --arg ts "$old" '.[0] | .ts = $ts' "$floor" > "$floor.new" && mv "$floor.new" "$floor"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  run jq -sr --arg ts "$old" '"\(length) \(.[0].ts == $ts) \(.[1].ts[0:10] > $ts[0:10])"' "$floor"
  assert_output '2 true true'
  # A row it takes starts: no trainee floor line.
  : > "$FLEET_DISPATCH_JOURNAL"
  row game agent tr-ok "- [ ] fix(menu): fix scripts/setup #pts/1 #low $T <!-- id:tr-ok -->"
  verdict game agent tr-ok dispatch
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item tr-ok on gotrain'
  run grep -c 'trainee floor:' "$FLEET_DISPATCH_JOURNAL"
  assert_output 0
  # A shut floor names its gate.
  stub fleet-shepherd 'echo "infra: k3s nodes red"'
  stub curl 'exit 7'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  run grep -c 'trainee floor: shut, infra: k3s nodes red' "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  run jq -r .why "$floor"
  assert_line --index 2 --partial 'shut, infra: k3s nodes red'
}
