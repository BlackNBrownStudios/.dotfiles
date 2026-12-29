#!/usr/bin/env bats
# fleet-dispatch, a `run` pass on the trainee floor: its gates, the gateway, its ladder slots, batch reviews and trainee landers.
# One of six files (fleet_dispatch_run_trainee.bats, _part2 to _part6), split so CI shards can spread them, each under ci.md's
# 220 s per-file ceiling (ar-8050, ar-5740; _part2 weighed 381 s until it was split into _part2 and _part5). The setup and
# fixtures all six use are in fleet_dispatch_run_trainee.bash beside them.

load 'fleet_dispatch_run_trainee'


@test "trainee floor: a diff waiting past DISPATCH_TRAINEE_REVIEW_HOURS files the batch short of review_batch; one under it does not" {
  trainee_ready
  acct "main:ok"
  export ACCT_FLEET_CAP=6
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
  # Past it: one batch of both diffs, started on the floor, naming the age.
  agent-queue set w-1 "review=$(date -u -d '7 hours ago' +%Y-%m-%dT%H:%M:%SZ)" >/dev/null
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
  agent-queue drop l-1 >/dev/null; agent-queue drop l-2 >/dev/null
  agent-queue add --project game --slug p-1 --tags tier1 "Fix the p-1 label" >/dev/null
  agent-queue set p-1 "pr=o/game#9" pr_owner=land mode=oneshot >/dev/null
  TRAINEE_LANE=$lane run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'started queue item p-1 on the trainee floor'
}

@test "trainee floor: a waiting row whose fix landed on main since its trainee's base is dropped as done, not left in review (ar-9100)" {
  trainee_ready
  acct "main:ok"
  export ACCT_FLEET_CAP=6 GIT_ALLOW_PROTOCOL=file
  fleet_state 8
  local g="$SANDBOX/repos/game" d="$HOME/.local/state/agentctl/dispatch/trainee" base it b s t
  git init -q --bare "$SANDBOX/o/game.git"
  git -C "$g" remote add origin "$SANDBOX/o/game.git"
  # w-2's title landed before the trainee's base, so it is no fix since it: only commits after the base count.
  git -C "$g" -c user.name=t -c user.email=t@t commit -q --allow-empty -m "fix(game): fix the w-2 label on the menu (#40)"
  base=$(git -C "$g" rev-parse HEAD)
  git -C "$g" -c user.name=t -c user.email=t@t commit -q --allow-empty -m "fix(game): Fix the w-1 label on the menu (ar-77) (#41)"
  git -C "$g" -c user.name=t -c user.email=t@t commit -q --allow-empty -m "fix(game): an unrelated menu fix (#42)"
  # w-3's title, under TRAINEE_LANDED_WORDS, is shared by unrelated PRs, so its namesake after the base is no proof.
  git -C "$g" -c user.name=t -c user.email=t@t commit -q --allow-empty -m "docs: fix typo (#43)"
  git -C "$g" push -q origin HEAD:main
  mkdir -p "$d"
  for s in w-1 w-2 w-3; do
    t="Fix the $s label on the menu"; [ "$s" != w-3 ] || t="Fix typo"
    agent-queue add --project game --slug "$s" --tags tier1 "$t #pts/1" >/dev/null
    agent-queue set "$s" agent=gotrain trainee=gotrain:glm "lane_run=run-$s" >/dev/null
    agent-queue move "$s" running >/dev/null; agent-queue move "$s" review >/dev/null
    printf 'diff --git a/x b/x\n' > "$d/$s.patch"; echo "$base" > "$d/$s.base"
  done
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; echo MERGED'
  local ml="$SANDBOX/model-lane.real"; cp "$(command -v model-lane)" "$ml"
  # The pass reads the trainee lane from model-lane too, so only its outcome is caught.
  stub model-lane "[ \"\$1\" != outcome ] || { echo \"model-lane \$*\" >> \"\$NOTES_FIXTURE/calls.log\"; exit 0; }; exec $(printf %q "$ml") \"\$@\""
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial "trainee floor: dropped w-1: its fix landed on main by o/game#41 after trainee gotrain:glm's base, so its diff duplicates main"
  it=$(agent-queue show w-1 --json)
  assert_equal "$(jq -r '[.state, .status, .cancel_as] | join(" ")' <<<"$it")" 'done cancelled done'
  [ ! -e "$d/w-1.patch" ] && [ ! -e "$d/w-1.base" ] || fail "the dropped row's patch or base is still there"
  grep -qF 'model-lane outcome run-w-1 unrated --why its fix landed on main by o/game#41' "$NOTES_FIXTURE/calls.log" || fail "the dropped run was not filed unrated: $(cat "$NOTES_FIXTURE/calls.log")"
  grep -qF -- '--cause already-fixed' "$NOTES_FIXTURE/calls.log" || fail "the dropped run's cause is not already-fixed"
  # Negative controls: w-2, whose only matching commit predates its base, and w-3, whose title is too short to
  # prove anything, still wait, and the batch reviews them alone.
  assert_equal "$(jq -r .state <<<"$(agent-queue show w-2 --json)") $(jq -r .state <<<"$(agent-queue show w-3 --json)")" 'review review'
  assert_output --regexp 'trainee floor: trainee-batch-[0-9-]+ reviews 2 diff\(s\)'
  b=$(agent-queue list --json | jq -r 'select(.slug | startswith("trainee-batch-")) | .task')
  grep -q '## Queue item w-2' <<<"$b" && grep -q '## Queue item w-3' <<<"$b" || fail "the batch does not review w-2 and w-3"
  ! grep -q '## Queue item w-1' <<<"$b" || fail "the batch still reviews the dropped w-1"
}

@test "trainee floor: a queued pick route refuses gives way to the next row the harness can start, and a queued row with an open PR is never offered (ar-11528)" {
  trainee_ready
  export ACCT_FLEET_CAP=6
  # One trainee pair, held from the menu class: route refuses it a menu row, as it refused nim ar-10762 46 times in 27 hours.
  export TRAINEE_LANE='{"candidates":[{"harness":"gotrain","model":"glm"}],"points":1,"reviewer":"opus","reviewer_model":"opus"}'
  export LANE_HELD=gotrain:glm LANE_HELD_WHEN=menu
  fleet_state 8
  # A land retry (its PR open) and three held rows lead the queue, more than any fixed count of tries; f-ok, last, is one the pair takes.
  # The queue orders one second's items by slug, so e-pr leads whether or not the clock ticks between the adds.
  agent-queue add --project game --slug e-pr --priority urgent --tags tier1 "Fix the save label #pts/1" >/dev/null
  agent-queue set e-pr "pr=o/game#9" pr_owner=land mode=oneshot >/dev/null
  for s in f-held f-held2 f-held3; do agent-queue add --project game --slug "$s" --priority urgent --tags tier1 "Fix the menu title of $s #pts/1" >/dev/null; done
  agent-queue add --project game --slug f-ok --priority low --tags tier1 "Fix the save border #pts/1" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --regexp 'started queue item f-ok on gotrain \(glm\), a trainee run .*, on the trainee floor'
  # The other-source pass may start these rows on codex; the trainee takes none of them.
  refute_output --regexp 'started queue item (e-pr|f-held[0-9]*) on gotrain'
  # The harness started a row, so the floor names neither row as a cause: no slug heads its line pass after pass.
  ! grep -qE '(e-pr|f-held[0-9]*)' "$FLEET_DISPATCH_DIR/trainee-floor.jsonl" 2>/dev/null || fail "the floor still names a row it passed over: $(cat "$FLEET_DISPATCH_DIR/trainee-floor.jsonl")"
}

# 2026-12-22: ar-11188 and ar-11156, approved and waiting on CI with open_pr: set, held agy-claude at max_waiting and
# their batch held the next one for 16 hours, so no free agent landed that UTC day (ar-11529).
@test "trainee floor: an approved diff whose PR waits on CI counts toward neither max_waiting nor the next batch, and its batch holds none" {
  trainee_ready
  acct "main:ok"
  export ACCT_FLEET_CAP=6
  fleet_state 8
  d="$HOME/.local/state/agentctl/dispatch/trainee"; mkdir -p "$d"
  local s b lane='{"candidates":[{"harness":"gotrain","model":"glm"}],"points":1,"max_waiting":3,"review_batch":1,"reviewer":"opus","reviewer_model":"opus"}'
  for s in a-1 w-2 w-3; do
    agent-queue add --project game --slug "$s" --tags tier1 "Fix the $s label #pts/1" >/dev/null
    agent-queue set "$s" agent=gotrain trainee=gotrain:glm >/dev/null
    agent-queue move "$s" running >/dev/null; agent-queue move "$s" review >/dev/null
    printf 'diff --git a/x b/x\n' > "$d/$s.patch"; echo base0 > "$d/$s.base"
  done
  # a-1 was approved by an earlier batch, whose session ended: its PR is open and waits on CI.
  AQ_PR_PROVEN=1 agent-queue set a-1 "open_pr=o/game#7" >/dev/null
  AGENT_QUEUE_START=0 agent-queue add --from trainee --project game --tags "trainee-review trainee-batch tier1" --slug trainee-batch-old \
    --title "check(trainee): review 1 trainee diff(s)" -- "$(printf 'Review.\n\n## Queue item a-1\n\nThe trainee ran it.')" >/dev/null
  agent-queue move trainee-batch-old running >/dev/null; agent-queue move trainee-batch-old review >/dev/null
  run ladder_counts gotrain
  assert_output 2
  TRAINEE_CONF=$lane run ladder_open_why gotrain
  assert_success
  run trainee_waiting
  refute_output --partial '"slug":"a-1"'
  TRAINEE_LANE=$lane run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'wait for the batch review already open'
  assert_output --regexp 'trainee floor: trainee-batch-[0-9-]+ reviews 2 diff\(s\)'
  b=$(agent-queue list --json | jq -r 'select((.slug | startswith("trainee-batch-")) and .slug != "trainee-batch-old") | .task')
  grep -q '## Queue item w-2' <<<"$b" && grep -q '## Queue item w-3' <<<"$b" || fail "the new batch does not review w-2 and w-3"
  ! grep -q '## Queue item a-1' <<<"$b" || fail "the new batch reviews the approved a-1"
  # NEGATIVE CONTROL: a batch that still names a waiting row holds the next one.
  for b in $(agent-queue list --json --state active | jq -r 'select(.slug | startswith("trainee-batch-")) | .slug'); do
    agent-queue move "$b" done --status ok --why "test: closed" >/dev/null
  done
  AGENT_QUEUE_START=0 agent-queue add --from trainee --project game --tags "trainee-review trainee-batch tier1" --slug trainee-batch-held \
    --title "check(trainee): review 1 trainee diff(s)" -- "$(printf 'Review.\n\n## Queue item w-2\n\nThe trainee ran it.')" >/dev/null
  agent-queue move trainee-batch-held running >/dev/null; agent-queue move trainee-batch-held review >/dev/null
  TRAINEE_LANE=$lane run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'trainee floor: 2 diff(s) wait for the batch review already open'
  # A merged pr: recorded counts toward max_waiting no more than an open one.
  AQ_PR_PROVEN=1 agent-queue set a-1 open_pr= "pr=o/game#7" >/dev/null
  run ladder_counts gotrain
  assert_output 2
}
