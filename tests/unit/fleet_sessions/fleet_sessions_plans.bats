#!/usr/bin/env bats
# fleet-sessions plans (src/sessions/items.rs, bucket.rs): plan_phases, the phases a queue item holds, a plan stub or a missing plan,
# and what the plan decides when nothing is left to land.
# The end-to-end cases left are command-line proofs: plan mode in the row, a symlinked plan, the planner chat read DONE, the
# checklist in --json and --fresh, and three chains no Rust test joins (ar-475 sessions: to the phase hold, ar-3121 a gated board row, ar-3918 plan mode with no plan file).
# The other verdicts are Rust's: .local/src/fleet/src/sessions/{bucket.rs,bucket/classifier_tests.rs,plan_items.rs,items.rs,own_prs.rs,proof.rs,close.rs,tick.rs}.
# The setup and fixtures every fleet_sessions_*.bats loads are in fleet_sessions/common.bash.
# shard-seconds: 20 (estimate after the P3b deletions; was 57 share of fleet_sessions.bats and fleet_sessions_part2.bats, 313.1 s and 150.7 s in main run 46508954763; tests/shard.sh reads it until main's table lists this file)

load 'common'

@test "a phase the session marked [-] counts as done: every phase done or queued holds the item open (ar-2244)" {
  # 2026-11-13 agent-32, fuzzy-napping-music-p3: the session parked its phase with [-] under a board row.
  cat > "$SANDBOX/plan.md" <<'MD'
## Phases

- [x] Phase 1: core night (#2337)
- [-] Phase 2: prove: blocked on ucp-1949, queue item p3
MD
  run plan_phases "$SANDBOX/plan.md"
  assert_output "$(printf '2\t2\t-')"
  # the bucket that reading gives is classifier_tests.rs's
  # a_deferred_phase_counts_as_done_every_phase_done_or_queued_holds_the_item_open
}

@test "plan_phases and plan_phase_list read a failed store call as no checklist, never as all done" {
  printf '# A plan\n\n## Phases\n\n- [ ] P1 one\n- [ ] P2 two\n' > "$SANDBOX/plan.md"
  for aq in /nonexistent "$SANDBOX/stale-aq"; do
    printf '#!/bin/sh\nexit 0\n' > "$SANDBOX/stale-aq"; chmod +x "$SANDBOX/stale-aq"
    [ "$(_PP_AQ=$aq plan_phases "$SANDBOX/plan.md" 2>/dev/null)" = "$(printf -- '-\t-\t-')" ]
    [ "$(_PP_AQ=$aq plan_left "$SANDBOX/plan.md" 2>/dev/null)" = - ]
    [ "$(_PP_AQ=$aq plan_phase_list "$SANDBOX/plan.md" 2>/dev/null)" = '[]' ]
  done
  # a yes/no op that cannot run says so on stderr and exits above 1: no answer, not a plain "no"
  for aq in /nonexistent; do
    run bash -c '. "$1"; _PP_AQ=$2 plan_superseded "$3" 2>&1 >/dev/null; echo "rc=$?"' _ "$REPO_ROOT/.local/lib/plan-phases.sh" "$aq" "$SANDBOX/plan.md"
    assert_output --partial 'the plan op plan-superseded failed'
    assert_output --partial 'rc=127'
  done
}

@test "plan_phases counts the ## Phases checklist: [x] and [-] done, the first [ ] is next" {
  cat > "$SANDBOX/plan.md" <<'MD'
# A plan

## Context

- [ ] not a phase: outside the section

## Phases

- [x] Phase 1: fleet-sessions (#519)
- [-] Phase 2: dashboard: deferred by the human, board row "fleet dashboard"
- [ ] Phase 3: rollout
  - [ ] a step inside phase 3, not a phase
- [ ] Phase 4: cleanup

## Results

- [ ] not a phase either
MD
  run plan_phases "$SANDBOX/plan.md"
  assert_output "$(printf '2	4	Phase 3: rollout')"

  sed -i 's/^- \[ \] Phase/- [x] Phase/' "$SANDBOX/plan.md"
  run plan_phases "$SANDBOX/plan.md"
  assert_output "$(printf '4	4	-')"

  printf '# A plan\n\n## Steps\n\n- [ ] one\n' > "$SANDBOX/plan.md"
  run plan_phases "$SANDBOX/plan.md"
  assert_output "$(printf -- '-	-	-')"
  printf '## Phases\n\nprose, no checklist\n' > "$SANDBOX/plan.md"
  run plan_phases "$SANDBOX/plan.md"
  assert_output "$(printf -- '-	-	-')"
  run plan_phases "$SANDBOX/missing.md"
  assert_output "$(printf -- '-	-	-')"
}

@test "a superseded plan reports every phase closed through plan_phases, plan_phase_list and plan_left (ar-3466)" {
  printf '# A plan\n\nSuperseded by #9\n\n## Phases\n\n- [x] one (#1)\n- [ ] two\n- [ ] three\n' > "$SANDBOX/plan.md"
  run plan_phases "$SANDBOX/plan.md"
  assert_output "$(printf '3	3	-')"
  run plan_left "$SANDBOX/plan.md"
  assert_output 0
  run plan_phase_list "$SANDBOX/plan.md"
  assert_output '[{"state":"done","name":"one (#1)","n":1},{"state":"deferred","name":"two","n":2},{"state":"deferred","name":"three","n":3}]'
  # Negative control: the same checklist without the line is open work.
  sed -i '/^Superseded/d' "$SANDBOX/plan.md"
  run plan_left "$SANDBOX/plan.md"
  assert_output 2
  run plan_left "$SANDBOX/missing.md"
  [ "$output" = - ]
}

@test "plan_phase_list names every phase in order with its state, from the same parse" {
  cat > "$SANDBOX/plan.md" <<'MD'
## Phases

- [x] Phase 1: sessions (#519)
- [-] Phase 2: dashboard: deferred
- [ ] Phase 3: rollout
  - [ ] a step, not a phase
- [ ] Phase 4: cleanup

## Results

- [ ] not a phase
MD
  run plan_phase_list "$SANDBOX/plan.md"
  assert_output '[{"state":"done","name":"Phase 1: sessions (#519)","n":1},{"state":"deferred","name":"Phase 2: dashboard: deferred","n":2},{"state":"open","name":"Phase 3: rollout","n":3},{"state":"open","name":"Phase 4: cleanup","n":4}]'
  run plan_phase_list "$SANDBOX/missing.md"
  assert_output '[]'
}

@test "the store's plan-facts reads a plan as plan_phases and plan_phase_list do (one parse, crate::plans)" {
  mkdir -p "$SANDBOX/c"
  local f="$SANDBOX/plan.md" p done total next _word plist plj
  for body in \
    '## Phases\n\n- [x] P1 one (#5)\n- [X] 1b. sub\n- [-] P2b two: deferred\n- [ ] P3 three (o/r#5, #6)\n  - [ ] a step\n* [ ] four\n\n## Results\n- [ ] not one\n' \
    '# A plan\n\nSuperseded by #9\n\n## Phases\n\n- [x] one (#1)\n- [ ] two\n' \
    '## Phases\n\nprose, no checklist\n' \
    '# A plan\n\n## Steps\n\n- [ ] one\n'; do
    printf "$body" > "$f"
    IFS=$'\037' read -r p done total next _word plist plj \
      < <(fs store plan-facts --store "$SANDBOX/s" --cache "$SANDBOX/c" -- lab - - "$f" 0)
    assert_equal "$p $plist" "$f $f"
    assert_equal "$(printf '%s\t%s\t%s' "$done" "$total" "$next")" "$(plan_phases "$f")"
    assert_equal "$plj" "$(plan_phase_list "$f")"
  done
}

@test "end to end: plan mode with no approval dialog open is not NEEDS plan awaiting approval" {
  landed_fixture
  PANEL_PLAN_MODE=true panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = LANDED ]
  # The mode still keeps it open: the row carries it, and the close verdict reads it (ask 4RSfMg).
  [ "$(jq -r '"\(.in_plan_mode) \(.close.verdict): \(.close.why)"' <<<"$output")" = "true keep: plan mode: the human approves or ends it" ]
  # a rejected plan leaves ExitPlanMode as the last tool call, but the session is idle: no dialog
  PANEL_PLAN_MODE=true PANEL_DOING=ExitPlanMode panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = LANDED ]
  # the dialog open: waiting, ExitPlanMode the last call
  PANEL_STATUS=waiting PANEL_PLAN_MODE=true PANEL_DOING=ExitPlanMode panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = NEEDS ]
  [ "$(jq -r .reason <<<"$output")" = 'plan awaiting approval' ]
  # waiting on some other prompt in plan mode keeps the generic reason
  PANEL_STATUS=waiting PANEL_PLAN_MODE=true PANEL_DOING='Bash: ls' panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'waiting on a prompt or permission' ]
}

@test "names_plan reads an item's plan field or a task that cites the plan, and a canary's replay names none (ar-8853)" {
  . "$REPO_ROOT/.local/lib/plan-phases.sh"
  local items='[{plan:"/a/p.md"},{task:"Phase 2 of /a/p.md"},{task:"Phases 2 and 3 of the plan ~/x/p.md: go"},{from:"canary",task:"Phase 1 of /a/p.md"},
    {task:"Execute /a/p.md"},{task:"phase 2: see /a/p.md"},{plan:""},{task:"Phase 2 of /a/q.md"}]'
  # which of these hold a plan's phases (holds_plan, holds_any_plan) is owners.rs's, tested there
  # names_plan; the epics join reads it in Rust (Item::names_base, ar-8853)
  assert_equal "$(jq -nc "$PLAN_ITEMS_JQ $items"' | map(names_plan("/b/p.md"))')" '[true,true,true,false,true,true,false,false]'
}

@test "end to end: a session plan symlinked to the plan its phases were queued under reads them as queued" {
  # 2026-11-13 binks-front-doors: plan mode wrote id-liek-...md, a symlink to binks-front-doors.md,
  # whose phases 2 to 5 were queue items; the row read keep, next phase, because names differed.
  landed_fixture
  phases_plan '- [x] Phase 1: fleet-sessions (#875)' '- [ ] Phase 2: rollout'
  ln -s plan.md "$SANDBOX/alias.md"
  panel "$SANDBOX/wt" "$SANDBOX/alias.md"
  mkdir -p "$HOME/.agent/queue/queued"
  printf 'slug: rollout\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-03T10:00:00Z\nplan: %s\nphases: 2\n---\nphase of the plan\n' \
    "$SANDBOX/plan.md" > "$HOME/.agent/queue/queued/20261103-100000-rollout.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, its next phases are queue items: rollout' ]
  # the row still reports the plan by the name the pane wrote
  [ "$(jq -r .plan_file <<<"$output")" = "$SANDBOX/alias.md" ]
  # an item that names the alias matches too
  sed -i "s|^plan: .*|plan: $SANDBOX/alias.md|" "$HOME/.agent/queue/queued/20261103-100000-rollout.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
}

@test "end to end: a planner chat with no PR whose symlinked plan's phases are all items reads DONE, never LANDED (ar-1429 hub/dotfiles:15)" {
  # 2026-11-10 hub/dotfiles:15 opened no PR; its plan-mode file was a symlink to the plan its phases were
  # queued under (db-tune-speed-p1..p5, p1 running elsewhere). Read by file name only, phase 1 was free:
  # LANDED "queue phase 1", which the session took for a merge it never made. #2091 (the symlink) and
  # #2259 (plan_copy_of) each fixed it alone; this pins the row.
  clean_fixture
  mkdir -p "$SANDBOX/canon"
  phases_plan '- [ ] Phase 1: tunable data' '- [ ] Phase 2: throw numbers' '- [ ] Phase 3: sim speed'
  mv "$SANDBOX/plan.md" "$SANDBOX/canon/tune-speed.md"
  ln -s "$SANDBOX/canon/tune-speed.md" "$SANDBOX/bubbly-rocket.md"
  panel "$SANDBOX/wt" "$SANDBOX/bubbly-rocket.md"
  phase_item running tune-p1 "$SANDBOX/canon/tune-speed.md" "Phase 1 of the plan $SANDBOX/canon/tune-speed.md: tunable data" $'phases: 1\nsession: lab:ucp-agent-10\n'
  phase_item queued tune-p2 "$SANDBOX/canon/tune-speed.md" "Phase 2 of the plan $SANDBOX/canon/tune-speed.md: throw numbers" $'phases: 2\n'
  phase_item queued tune-p3 "$SANDBOX/canon/tune-speed.md" "Phase 3 of the plan $SANDBOX/canon/tune-speed.md: sim speed" $'phases: 3\n'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  [[ "$(jq -r .reason <<<"$output")" == 'clean, nothing on the branch, its next phases are queue items: '* ]]
  [ "$(jq -r .finished <<<"$output")" = true ]
  due_has_no_landed_line
}

@test "end to end: the plan's checklist decides DONE, LANDED with next_phase, or null phases" {
  landed_fixture
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = LANDED ]
  [ "$(jq -r .next_phase <<<"$output")" = 'Phase 2: rollout' ]
  [ "$(jq -c '[.phases_done, .phases_total]' <<<"$output")" = '[1,2]' ]

  phases_plan '- [x] Phase 1: fleet-sessions (#875)' '- [-] Phase 2: rollout: deferred, board row "rollout"'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, all 2 phases done' ]
  [ "$(jq -c '[.phases_done, .phases_total, .next_phase]' <<<"$output")" = '[2,2,null]' ]
  run "$REPO_ROOT/.local/bin/fleet-sessions" --fresh
  assert_line --index 0 DONE

  printf '# Plan\n\nNo checklist.\n' > "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  [ "$(jq -c '[.phases_done, .phases_total, .next_phase, .blockers]' <<<"$output")" = '[null,null,null,[]]' ]

  panel "$SANDBOX/wt" ""
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  [ "$(jq -r .phases_total <<<"$output")" = null ]
}

@test "phase_queued: a plan whose next phase is held only by queued items says so, one being worked does not (ar-528)" {
  landed_fixture
  mkdir -p "$HOME/.agent/queue/queued" "$HOME/.agent/queue/running"
  local f=20261103-100000-rollout.md
  printf 'slug: rollout\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-03T10:00:00Z\nafter: other-item\nplan: %s\nphases: 2\n---\nphase of the plan\n' \
    "$SANDBOX/plan.md" > "$HOME/.agent/queue/queued/$f"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .phase_queued <<<"$output")" = true ]
  # started: someone works the phase, so its age counts again
  sed 's/^after: other-item/session: lab:other-agent/' "$HOME/.agent/queue/queued/$f" > "$HOME/.agent/queue/running/$f"
  rm "$HOME/.agent/queue/queued/$f"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .phase_queued <<<"$output")" = false ]
  rm "$HOME/.agent/queue/running/$f"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .phase_queued <<<"$output")" = false ]   # no item holds it: the session's own phase
}

@test "plan_pointer: a stub is short, takes a zero-padded N, and ends the path at .md" {
  . "$REPO_ROOT/.local/lib/plan-phases.sh"
  printf '# canon\n' > "$SANDBOX/canon.md"
  printf 'Phase 02 of %s.\n\n## Phases\n\n- [ ] x\n' "$SANDBOX/canon.md" > "$SANDBOX/s.md"
  [ "$(plan_pointer "$SANDBOX/s.md")" = "$(printf '%s\t2' "$(realpath "$SANDBOX/canon.md")")" ]
  # a plan with a body of its own that opens the same way is not a stub
  { cat "$SANDBOX/s.md"; seq 1 60; } > "$SANDBOX/long.md"
  [ -z "$(plan_pointer "$SANDBOX/long.md")" ]
}

@test "plan_open and plan_headings read through the store ops with the old exit codes and lines" {
  . "$REPO_ROOT/.local/lib/plan-phases.sh"
  local d="$SANDBOX/rd"; mkdir -p "$d"
  printf '# done\nrows: ab-2, AB-1\n## Phases\n- [x] one\n' > "$d/done.md"
  printf '# open\nrows: ab-1\n## Phases\n- [x] one\n- [ ] two\n' > "$d/open.md"
  printf '# norows\n## Phases\n- [x] one\n' > "$d/norows.md"
  printf '# sup\n\nSuperseded by other.md\nrows: ab-1\n## Phases\n- [ ] one\n' > "$d/sup.md"
  printf '# def\nrows: ab-1\n## Phases\n- [x] one\n- [-] two\n' > "$d/def.md"
  printf 'Phase 2 of %s.\n' "$d/done.md" > "$d/stub.md"
  # a pointer stub is judged as the plan it names; a missing file and a superseded plan are not open
  run plan_open "$d/stub.md"; assert_failure 1
  printf 'Phase 2 of %s.\n' "$d/open.md" > "$d/stub2.md"
  run plan_open "$d/stub2.md"; assert_success
  run plan_open "$d/open.md"; assert_success
  run plan_open "$d/missing.md"; assert_failure 1
  run plan_open "$d/sup.md"; assert_failure 1
  printf '%s\0%s\0%s\0' "$d/open.md" "$d/missing.md" "$d/stub.md" > "$d/paths"
  run bash -c ". '$REPO_ROOT/.local/lib/plan-phases.sh'; plan_headings < '$d/paths'"
  assert_output "$d/open.md	open"
}

@test "end to end: a running item the session owns by sessions: alone does not hold the plan's phase; another session's does (ar-475)" {
  # 2026-11-05 dotfiles-agent-4 read DONE while P4 was its own item credit-games-p4.
  landed_fixture
  mkdir -p "$HOME/.agent/queue/running"
  printf 'slug: own-p2\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-03T10:00:00Z\nsessions: sid-9\nplan: %s\nphases: 2\n---\nPhase 2 of the plan\n' \
    "$SANDBOX/plan.md" > "$HOME/.agent/queue/running/20261103-100000-own-p2.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = LANDED ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, next phase: Phase 2: rollout' ]
  # a second own item (own:a,b) holds nothing either; a foreign queued item holds the phase alone
  sed 's/^slug: own-p2/slug: own-p2b/' "$HOME/.agent/queue/running/20261103-100000-own-p2.md" > "$HOME/.agent/queue/running/20261103-100001-own-p2b.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = LANDED ]
  mkdir -p "$HOME/.agent/queue/queued"
  printf 'slug: foreign-p2\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-03T10:00:00Z\nplan: %s\nphases: 2\n---\nPhase 2 of the plan\n' \
    "$SANDBOX/plan.md" > "$HOME/.agent/queue/queued/20261103-100000-foreign-p2.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, its item own-p2 is still open with every phase done or queued' ]
  # negative control: the item running in another session holds the phase
  rm "$HOME/.agent/queue/running/20261103-100001-own-p2b.md" "$HOME/.agent/queue/queued/20261103-100000-foreign-p2.md"
  sed -i 's/^sessions: sid-9/session: lab:other\nsessions: sid-other/' "$HOME/.agent/queue/running/20261103-100000-own-p2.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, its next phases are queue items: own-p2' ]
}

@test "end to end: a session whose next phase add --plan filed on its board row behind a gate reads DONE; an ungated row is no phase (ar-3121)" {
  # A phase gated on a board row stays a row: add --plan files one that waits on another row's id as its
  # board row, gated #after/<row>, its brief naming the plan. A plan read through the queue alone read LANDED,
  # next phase, and the shepherd would have asked the session to queue it again.
  landed_fixture
  phases_plan '- [x] Phase 1: fleet-sessions (#875)' '- [ ] Phase 2: rollout'
  panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  printf '{"rows":[{"project":"apociseum","id":"apo-7","state":"open","tags":["after/apo-6"],"details":["Phase 2 of the plan %s: rollout."]}],"done":[]}\n' \
    "$SANDBOX/plan.md" > "$NOTES_FIXTURE/board.json"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, its next phases are queue items: apo-7' ]
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  # Negative control: the same row with no gate is an un-started return, not this plan's queued phase.
  sed -i 's|"after/apo-6"|"size/s"|' "$NOTES_FIXTURE/board.json"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = LANDED ]
}

@test "end to end: a plan-mode session with no plan written yet is not STALLED plan file missing (ar-3918)" {
  clean_fixture
  PANEL_PLAN_MODE=true panel "$SANDBOX/wt" "$SANDBOX/not-written-yet.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = CHAT ]
  [ "$(jq -r .reason <<<"$output")" = "clean, nothing on the branch, no plan file, no queue item: the human's conversation" ]
  [ "$(jq -r '"\(.in_plan_mode) \(.close.verdict): \(.close.why)"' <<<"$output")" = "true keep: plan mode: the human approves or ends it" ]
}

