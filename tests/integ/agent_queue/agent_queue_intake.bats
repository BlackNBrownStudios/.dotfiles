#!/usr/bin/env bats
# agent-queue intake: who adds straight in and who is filed on the board (pull_ok), the admission log and
# report, and the adds that go in from a session (land steps, plans, a session's follow-ups). The queue has no cap
# (ar-7863). Everything lives in the sandbox HOME; tmux is the recording stub. The setup and fixtures are in
# common.bash beside it.

load 'common'

@test "a board-only add files its row with the whole brief: a short task under a different --title keeps its words" {
  story_notes
  unset AGENT_CALLER_FAKE
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --project level --from shepherd --slug titled --title "feat(menu): the title" "the real wording of the task"
  assert_failure 5
  assert_called "--detail=the real wording of the task -- "
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/*-titled.md 2>/dev/null)" ] || fail "a board-only add wrote an item"
}

@test "a board-only add that is #requested files its row with --want, so it ranks first on the board" {
  story_notes
  unset AGENT_CALLER_FAKE
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --project level --from shepherd --tags '#requested' --slug asked "feat(menu): asked"
  assert_failure 5
  assert_called "ptask level --owner agent add --want human -- feat(menu): asked #high"
}

@test "return with AQ_RETURN_QUEUED (fleet-dispatch's settle) sends back only an item still queued, never one that started" {
  "$AQ" add --project game --from shepherd --priority low --slug c "c" >/dev/null
  "$AQ" set c row=game:gm-c >/dev/null
  "$AQ" move c running >/dev/null
  AQ_RETURN_QUEUED=1 run "$AQ" return c --why "back to its row"
  assert_failure
  assert_output --partial "c is running now, not queued: not returned"
  [ -n "$(item running c)" ]
}

# ar-5865: agent-land's after-merge apply, added from a dispatched session as item:<landed>, went board-only to
# the outbox 17 times and never ran, so ConvergenceDrift fired on 8 hosts.
@test "agent-land's merge-owed step (a land caller) goes in from an item's session; without the pull it is board-only" {
  # NEGATIVE CONTROL: the same add with no pull is an item's follow-up, and the queue does not take it
  run env -u AGENT_CALLER_FAKE AGENT_QUEUE_ITEM='' "$AQ" add --project game --priority high --from item:ship --slug after-merge-a-1-game "check(deploy): apply (left by o/game#1)"
  assert_failure
  assert_output --partial "only the board fills the queue"
  run env AGENT_CALLER_FAKE='{"kind":"land"}' AGENT_QUEUE_ITEM='' "$AQ" add --project game --priority high --from item:ship --slug after-merge-a-2-game "check(deploy): apply (left by o/game#2)"
  assert_success
  [ "$(field "$(item queued after-merge-a-2-game)" from)" = item:ship ]
}

# ar-7743: with intake closed, a queue item's session filing the landing of its open PR went board-only, and notes
# refused the kept row at the gate, so the landing was lost (20 times, 2026-12-05).
@test "on a board paused for intake, a queue item's landing of an open PR goes in, logged under-way; its follow-up and a merged PR's landing are refused" {
  story_notes
  "$AQ" add --project level --slug one "feat(menu): one" >/dev/null
  "$AQ" add --project level --slug ship --running "feat(menu): the item's own work" >/dev/null
  "$AQ" set ship open_pr=o/level#5 >/dev/null
  export AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache"; mkdir -p "$AGENT_QUEUE_PR_CACHE"
  echo OPEN > "$AGENT_QUEUE_PR_CACHE/o_level_5"; echo OPEN > "$AGENT_QUEUE_PR_CACHE/o_level_6"; echo OPEN > "$AGENT_QUEUE_PR_CACHE/o_level_9"; echo MERGED > "$AGENT_QUEUE_PR_CACHE/o_level_7"
  # A paused board, as notes enforces it: an add naming no origin is refused (EXIT_GATED).
  mv "$SANDBOX/bin/notes" "$SANDBOX/bin/notes-story"
  cat > "$SANDBOX/bin/notes" <<'STUB'
#!/usr/bin/env bash
case " $* " in
*' add '*) [[ " $* " == *' --origin '* ]] || { printf 'notes %s\n' "$*" >> "$NOTES_FIXTURE/calls.log"; echo "level is paused for intake (#intake/paused on its project page)" >&2; exit 6; } ;;
esac
exec notes-story "$@"
STUB
  chmod +x "$SANDBOX/bin/notes"
  export AGENT_CALLER_FAKE='{"kind":"session","item":"ship"}'
  : > "$NOTES_FIXTURE/calls.log"
  # A PR the line names, typed or not, and one --pr names.
  run "$AQ" add --project level --priority high --slug land-5 "Land PR o/level#5 once p1 closes"
  assert_success
  [ "$(field "$(item queued land-5)" from)" = item:ship ]
  assert_called "--origin agent-queue -- Land PR o/level#5 once p1 closes"
  run "$AQ" add --project level --priority high --slug land-6 "chore(menu): land o/level#6"
  assert_success
  run "$AQ" add --project level --priority high --pr o/level#6 --slug land-8 "Land the menu fix"
  assert_success
  run jq -r 'select(.why == "under-way") | .slug' "$AGENT_QUEUE_DIR/admission.jsonl"
  assert_output $'land-5\nland-6\nland-8'
  assert_equal "$("$AQ" admission --json | jq .underway_7d)" 3
  # NEGATIVE CONTROLS: a land that names no PR (the item's own open_pr: is not read for it), a bare #7 beside
  # an open --pr, and a title that only says landing are no step.
  run "$AQ" add --project level --priority high --slug land-none "Land the menu work"
  assert_failure 6
  run "$AQ" add --project level --priority high --pr o/level#9 --slug land-bare "Land #7"
  assert_failure 6
  run "$AQ" add --project level --priority high --slug landing "feat(menu): landing page for o/level#5"
  assert_failure 6
  # NEGATIVE CONTROLS: the same session's follow-up, and the landing of a PR already merged, are new work:
  # board-only, and the held intake refuses their rows.
  run "$AQ" add --project level --priority high --slug idea "fix(menu): a new idea"
  assert_failure 6
  assert_output --partial "only the board fills the queue"
  run "$AQ" add --project level --priority high --slug land-7 "Land o/level#7"
  assert_failure 6
  # NEGATIVE CONTROL: the admission.json row aq-pull-land-step is what lets it in; turned off, it is refused as before.
  jq '(.exemptions[] | select(.id == "aq-pull-land-step") | .active) = false' "$AGENT_ADMISSION_FILE" > "$SANDBOX/admission-off.json"
  AGENT_ADMISSION_FILE="$SANDBOX/admission-off.json" run "$AQ" add --project level --priority high --slug land-6b "Land o/level#6"
  assert_failure 6
  run bash -c "'$AQ' list --state active --json | jq -r .slug | sort | paste -sd,"
  assert_output "land-5,land-6,land-8,one,ship"
}

@test "only the board fills the queue: an agent's or a filer's add is filed as a board row, the human's and dispatch's go in" {
  story_notes
  unset AGENT_CALLER_FAKE
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --project level --from shepherd --slug nudge "fix(menu): a filer's follow-up"
  assert_failure 5
  assert_output --partial "only the board fills the queue"
  assert_called "ptask level --owner agent add -- fix(menu): a filer's follow-up #high"
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/*-nudge.md 2>/dev/null)" ] || fail "a filer's add wrote an item"
  run jq -r 'select(.slug == "nudge") | .why' "$AGENT_QUEUE_DIR/admission.jsonl"
  assert_output board-only
  # The row it filed is on stdout, the one line a filer reads; stderr is prose for the log.
  rc=0; out=$("$AQ" add --project level --from shepherd --slug nudge2 "fix(menu): a second follow-up" 2>/dev/null) || rc=$?
  assert_equal "$rc" 5
  assert_equal "$out" "held nudge2 -> level:lv-10"
  # A board origin without dispatch's pull files no second row: the row it names stays put.
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --project level --from board:level:lv-7 --slug lv-7 "feat(menu): seven"
  assert_failure 5
  assert_output --partial "its row level:lv-7 is left where it is"
  run grep -c ' ptask level --owner agent add ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # A dispatch-run agent (its item not opened by the human) is held the same, even on --after.
  AGENT_CALLER_FAKE='{"kind":"dispatch"}' "$AQ" add --project level --slug agent-item "agent item" >/dev/null
  run env AGENT_QUEUE_ITEM=agent-item "$AQ" add --project level --priority low --after agent-item --slug next "fix(menu): next phase"
  assert_failure 5
  # The human: at a terminal, in a session they started (no item, or an item they opened), or --running.
  "$AQ" add --project level --slug by-hand "feat(menu): by hand" >/dev/null
  "$AQ" set agent-item origin=hand >/dev/null
  AGENT_QUEUE_ITEM=agent-item "$AQ" add --project level --priority low --slug from-hand "feat(menu): from a hand session" >/dev/null
  AGENT_QUEUE_ITEM=agent-item "$AQ" add --project level --from shepherd --running --session s9 --slug own "own work" >/dev/null
  AGENT_CALLER_FAKE='{"kind":"dispatch"}' "$AQ" add --project level --from board:level:lv-8 --slug lv-8 "feat(menu): eight" >/dev/null
  run bash -c "'$AQ' list --state active --json | jq -r .slug | sort | paste -sd,"
  assert_output "agent-item,by-hand,from-hand,lv-8,own"
  # admission counts them as sent to the board
  run "$AQ" admission --json
  assert_equal "$(jq .boarded_7d <<<"$output")" 4
  # A project with no board to file on: nothing was written, so the add fails rather than reads as filed.
  run "$AQ" add --project game --from shepherd --slug lost "fix(x): no board"
  assert_failure 1
  assert_output --partial "game has no board row to file this on"
}

# ar-5605: a filer's plan used to go to the board as one "run the open phases of plan X" row, which sat
# beside the phase rows or for plans nobody ran (97 rows, 93 dropped). NEGATIVE CONTROL: that row's
# brief, "Run the open phases of the approved plan", is filed no more. The first phase is queued as an
# item; a later one is its own board row gated #after/ the row before (ar-10518), filed at once by the
# admission row notes-admit-plan-phase so the next can gate on its id.
@test "a filer's --plan queues the first open phase as an item on its story row and files the later one as a row gated after it; no plan row" {
  story_notes
  "$AQ" add --project level --slug full "feat(menu): one already queued" >/dev/null
  unset AGENT_CALLER_FAKE
  echo 20 > "$NOTES_FIXTURE/story.seq"
  printf '# P\n\n## Phases\n\n- [ ] one\n- [ ] two (after 1; needs one)\n' > "$SANDBOX/orphan.md"
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/orphan.md" --project level --from auto:plans
  assert_success
  refute_output --partial "only the board fills the queue"
  assert_equal "$("$AQ" list --state queued,held --json | jq -rs 'map(select(.slug | startswith("orphan-")) | "\(.slug)=\(.row)=\(.hold // "")") | join(" ")')" "orphan-p1=level:lv-20="
  assert_line "held orphan-p2 -> level:lv-21 (#after/lv-20)"
  # full and the first phase can start; the held second phase is a row, not an item.
  assert_equal "$("$AQ" admission --json | jq -r .runnable)" 2
  assert_called "ptask level --owner agent add --detail=Phase 1 of the plan $SANDBOX/orphan.md: one."
  assert_called "--detail=item: orphan-p1 --origin plan --why epic-turn -- one (P1, P)"
  assert_called "--origin plan --why epic-turn -- two (P2, P) #normal #after/lv-20"
  assert_not_called "Run the open phases"
  # A filer that names no priority files its phases at normal; NEGATIVE CONTROL: the add default (high) tagged them before.
  run grep -e '-- one (P1, P)' "$NOTES_FIXTURE/calls.log"
  assert_output --partial '#normal'
  refute_output --regexp '#(urgent|high|low)'
  # NEGATIVE CONTROL: the admission.json row aq-pull-plan is what lets it in; turned off, the add is board-only.
  jq '(.exemptions[] | select(.id == "aq-pull-plan") | .active) = false' "$AGENT_ADMISSION_FILE" > "$SANDBOX/admission-off.json"
  printf '# Q\n\n## Phases\n\n- [ ] three\n' > "$SANDBOX/off.md"
  AGENT_ADMISSION_FILE="$SANDBOX/admission-off.json" AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/off.md" --project level --from auto:plans
  assert_output --partial "only the board fills the queue"
  [ -z "$("$AQ" list --state queued,held --json | jq -r 'select(.slug | startswith("off-")) | .slug')" ]
}

@test "add --plan from a session whose own plan is another file turns that file into a pointer at the queued plan (ar-5445)" {
  story_notes
  unset AGENT_CALLER_FAKE
  printf '# P\n\n## Phases\n\n- [x] one\n- [ ] two\n- [ ] three\n' > "$SANDBOX/proj-plan.md"
  local own="$HOME/.claude/plans/sess-1.md" canon
  canon="$(realpath "$SANDBOX/proj-plan.md")"
  mkdir -p "${own%/*}"
  printf '# mine\n\n## Phases\n- [ ] do it all\n' > "$own"
  # The session's item names the plan it queues (one-shot step 1a); one that queues some other plan keeps its own.
  mkdir -p "$AGENT_QUEUE_DIR/running"
  for s in sess-1 sess-3; do printf 'slug: %s\nproject: level\n---\nqueue the plan proj-plan.md as a chain\n' "$s" > "$AGENT_QUEUE_DIR/running/20260101-000000-$s.md"; done
  printf 'slug: sess-4\nproject: level\nstarted: 2099-01-01T00:00:00Z\n---\nfix the menu, then queue a follow-up plan\n' > "$AGENT_QUEUE_DIR/running/20260101-000000-sess-4.md"
  # A dispatched session's plan is queued as items, as any plan's phases are.
  AGENT_QUEUE_START=0 AGENT_QUEUE_ITEM=sess-1 run "$AQ" add --plan "$SANDBOX/proj-plan.md" --project level --from auto:plans
  assert_success
  assert_output --partial "$own now points at phase 2 of $canon"
  assert_equal "$("$AQ" store plan-pointer -- "$own")" "$canon	2"
  grep -qxF -- '- [ ] do it all' "$own.queued"
  # NEGATIVE CONTROL: a stub already is left as it is, and so is a session whose own plan is the one queued.
  cp "$own" "$SANDBOX/stub-before"
  AGENT_QUEUE_ITEM=sess-1 run "$AQ" add --plan "$SANDBOX/proj-plan.md" --project level --from auto:plans
  cmp -s "$own" "$SANDBOX/stub-before"
  cp "$SANDBOX/proj-plan.md" "$HOME/.claude/plans/sess-2.md"
  AGENT_QUEUE_ITEM=sess-2 run "$AQ" add --plan "$HOME/.claude/plans/sess-2.md" --project level --from auto:plans
  [ ! -e "$HOME/.claude/plans/sess-2.md.queued" ]
  refute_output --partial 'now points at'
  # A dispatched session's add and the human's write it alike: cancel sess-1's chain so sess-3 may queue the plan.
  for s in proj-plan-p2 proj-plan-p3; do "$AQ" drop "$s" >/dev/null; done
  printf '# mine\n\n## Phases\n- [ ] do it all\n' > "$HOME/.claude/plans/sess-3.md"
  AGENT_CALLER_FAKE='{"kind":"dispatch","claude":true}' AGENT_QUEUE_ITEM=sess-3 run "$AQ" add --plan "$SANDBOX/proj-plan.md" --project level --priority low
  assert_success
  assert_equal "$("$AQ" store plan-pointer -- "$HOME/.claude/plans/sess-3.md")" "$canon	2"
  # NEGATIVE CONTROL: a session whose task does not name the plan it queues keeps its own plan.
  printf '# O\n\n## Phases\n\n- [ ] alpha\n- [ ] beta\n' > "$SANDBOX/other-plan.md"
  printf '# mine\n\n## Phases\n- [ ] fix the menu\n' > "$HOME/.claude/plans/sess-4.md"
  AGENT_QUEUE_ITEM=sess-4 run "$AQ" add --plan "$SANDBOX/other-plan.md" --project level --from auto:plans
  refute_output --partial 'now points at'
  [ ! -e "$HOME/.claude/plans/sess-4.md.queued" ]
  grep -qxF -- '- [ ] fix the menu' "$HOME/.claude/plans/sess-4.md"
  # NEGATIVE CONTROL: a plan phase's session keeps its own plan byte for byte, though its task names the plan
  # it queues: wind-down reads its later phases there (ar-12133: phase 236c queued P40 of another plan).
  printf '# A\n\n## Phases\n\n- [x] one\n- [ ] two\n' > "$SANDBOX/phase-plan.md"
  printf 'slug: sess-6\nproject: level\nplan: %s\nphases: 2\n---\nPhase 2 of the plan %s: two, then queue other-plan.md\n' "$SANDBOX/phase-plan.md" "$SANDBOX/phase-plan.md" > "$AGENT_QUEUE_DIR/running/20260101-000000-sess-6.md"
  printf '# my part\n\n## Phases\n- [ ] build two\n- [ ] check two live\n' > "$HOME/.claude/plans/sess-6.md"
  cp "$HOME/.claude/plans/sess-6.md" "$SANDBOX/sess-6-before"
  for s in other-plan-p1 other-plan-p2; do "$AQ" drop "$s" >/dev/null 2>&1 || true; done
  AGENT_QUEUE_ITEM=sess-6 run "$AQ" add --plan "$SANDBOX/other-plan.md" --project level --from auto:plans
  refute_output --partial 'now points at'
  cmp "$HOME/.claude/plans/sess-6.md" "$SANDBOX/sess-6-before"
  [ "$("$AQ" store plan-phase-list -- "$HOME/.claude/plans/sess-6.md" | jq -c '[.[] | select(.state == "open") | .name]')" = '["build two","check two live"]' ]
  [ ! -e "$HOME/.claude/plans/sess-6.md.queued" ]
  # A plan the session wrote after its item started is its task, named in the task or not.
  printf 'slug: sess-5\nproject: level\nstarted: 2001-01-01T00:00:00Z\n---\nwrite and queue a plan for the menu rework\n' > "$AGENT_QUEUE_DIR/running/20260101-000000-sess-5.md"
  printf '# mine\n\n## Phases\n- [ ] write the plan\n' > "$HOME/.claude/plans/sess-5.md"
  printf '# N\n\n## Phases\n\n- [ ] alpha\n- [ ] beta\n' > "$SANDBOX/new-plan.md"
  AGENT_QUEUE_ITEM=sess-5 run "$AQ" add --plan "$SANDBOX/new-plan.md" --project level --from auto:plans
  assert_output --partial 'now points at phase 1'
  [ -e "$HOME/.claude/plans/sess-5.md.queued" ]
}

# fleet-dispatch promote turns that row into the chain (ar-3262). NEGATIVE CONTROL: before it, --from
# board: on a --plan was refused as no filer, and promote queued the row as one item for every phase.
@test "dispatch's --plan --from board: queues the chain from auto:plan-row and puts the row on the plan's rows: line" {
  story_notes
  printf '# pp\n\n## Phases\n\n- [ ] P1 one\n- [ ] P2 two (after 1; needs one)\n' > "$SANDBOX/pp.md"
  cp "$SANDBOX/pp.md" "$SANDBOX/pp.orig"
  # Without dispatch's pull the row stays where it is and nothing is written.
  run env -u AGENT_CALLER_FAKE "$AQ" add --plan "$SANDBOX/pp.md" --project level --priority low --from board:level:lv-5
  assert_failure 5
  assert_output --partial "its row lv-5 is left where it is"
  cmp "$SANDBOX/pp.md" "$SANDBOX/pp.orig" || fail "a held add wrote the plan"
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/ 2>/dev/null)" ] || fail "a held add queued a phase"
  # A plan file that is gone is refused by name.
  run env AGENT_CALLER_FAKE='{"kind":"dispatch"}' "$AQ" add --plan "$SANDBOX/gone.md" --project level --from board:level:lv-5
  assert_failure
  assert_output --partial "no such file"
  run env AGENT_CALLER_FAKE='{"kind":"dispatch"}' "$AQ" add --plan "$SANDBOX/pp.md" --project level --priority low --from board:level:lv-5 --slug pp
  assert_success
  f=$(ls "$AGENT_QUEUE_DIR"/queued/*-pp-p1.md)
  assert_line --regexp "^held pp-p2 -> level:lv-[0-9]+ \(#after/$(sed -n 's/^row: level://p' "$f")\)$"
  assert_equal "$(sed -n 's/^from: //p' "$f")" auto:plan-row
  assert_equal "$(grep -x 'rows: lv-5' "$SANDBOX/pp.md")" 'rows: lv-5'
  assert_equal "$(sed -n 2p "$SANDBOX/pp.md")" 'rows: lv-5'
  ! grep -rq '^from: board:' "$AGENT_QUEUE_DIR"/queued/ || fail "a phase carries the plan row as its own row"
  # A plan whose every phase already landed queues nothing and leaves its rows: line alone.
  printf '# one\n\n## Phases\n\n- [ ] P1 one\n' > "$SANDBOX/one.md"
  AGENT_QUEUE_START=0 "$AQ" add --plan "$SANDBOX/one.md" --project level --slug one >/dev/null
  AQ_PR_PROVEN=1 "$AQ" set one-p1 pr=o/r#1 merged=abc1 >/dev/null
  AGENT_QUEUE_START=0 "$AQ" move one-p1 done --status ok >/dev/null
  # The close ticked the only box: still finished (4), never a plain failure, on which dispatch would put the row
  # back and promote it again every pass (ar-10505).
  run grep -c '^- \[x\] P1 one' "$SANDBOX/one.md"
  assert_output 1
  # Then the same with the box left open (a lost tick): the done item answers for it.
  for box in x ' '; do
    sed -i "s/^- \[.\] P1 one/- [$box] P1 one/" "$SANDBOX/one.md"
    cp "$SANDBOX/one.md" "$SANDBOX/one.orig"
    run env AGENT_CALLER_FAKE='{"kind":"dispatch"}' "$AQ" add --plan "$SANDBOX/one.md" --project level --from board:level:lv-6 --slug one
    assert_failure 4
    assert_output --partial "every phase of $SANDBOX/one.md already landed"
    cmp "$SANDBOX/one.md" "$SANDBOX/one.orig" || fail "an all-landed plan got a rows: line"
  done
}

# The project is resolved as every add resolves it: a repo whose work counts on its owner (tools ->
# cockpit, as dotfiles -> agent-runtime) files on the owner's board. NEGATIVE CONTROL: unresolved,
# tools had no board, the add failed, and reap retried every dotfiles plan each pass (ar-2787).
@test "a filer's --plan for a repo with an owner files its phases' story rows on the owner's board" {
  story_notes
  jq '.trackers.cockpit.lab = "bnb" | .trackers.cockpit.code = "ck"' "$AGENT_QUEUE_PROJECT_MAP" > "$SANDBOX/m.json" && mv "$SANDBOX/m.json" "$AGENT_QUEUE_PROJECT_MAP"
  unset AGENT_CALLER_FAKE
  printf '# P\n\n## Phases\n\n- [ ] one\n' > "$SANDBOX/owned.md"
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/owned.md" --project tools --from auto:plans --priority low
  assert_success
  assert_called "ptask cockpit --owner agent add --detail=Phase 1 of the plan $SANDBOX/owned.md: one."
}

@test "a queued item held to a time of day or a date waits uncounted; admission counts what can start now" {
  # A held item waits in the queue (hold_for) and counts once its hold clears, as dispatch starts it then.
  legacy n1 "tags: at:20:00" --project game "evening one"
  legacy dated "tags: at:2099-01-01T09:00" --project game "dated"
  "$AQ" add --project game --slug free "free" >/dev/null
  run "$AQ" add --project game --slug day "day"
  assert_success
  assert_equal "$("$AQ" admission --json | jq -r .runnable)" 2
}

@test "a queue item's session adding without --from files item:<its slug>, urgent or not, and so does its --running record" {
  export AGENT_QUEUE_ITEM=parent AGENT_CALLER_FAKE='{"kind":"dispatch","item":"parent","claude":true}'
  run "$AQ" add --project game --priority low --slug first "first follow-up"
  assert_success
  [ "$(field "$(item queued first)" from)" = item:parent ]
  run "$AQ" add --project game --slug now --priority urgent "urgent for the human"
  assert_success
  [ "$(field "$(item queued now)" from)" = item:parent ]
  # The session's record of its own work is from its item too (ar-4154), never the human's.
  "$AQ" add --project game --slug own --running --session s1 "own work" >/dev/null
  [ "$(field "$(item running own)" from)" = item:parent ]
}

@test "admission --json counts what can start and the adds sent to the board in 7 days; a filer's retry counts once and old lines drop" {
  story_notes
  "$AQ" add --project level --slug one "feat(menu): one" >/dev/null
  unset AGENT_CALLER_FAKE
  run "$AQ" add --project level --from shepherd --slug nudge "fix(menu): a follow-up"
  assert_failure 5
  printf '{"at":"2000-01-01T00:00:00Z","from":"shepherd","project":"level","slug":"old","title":"old","why":"board-only"}\n' >> "$AGENT_QUEUE_DIR/admission.jsonl"
  run "$AQ" admission --json
  assert_output '{"runnable":1,"boarded_7d":1,"underway_7d":0}'
  run "$AQ" admission
  assert_output --partial "admission: 1 can start now; 1 adds sent to the board and 0 land steps let in as work under way in "
  # A filer retrying the same add counts once, and the next write drops lines past the window.
  run "$AQ" add --project level --from shepherd --slug nudge "fix(menu): a follow-up"
  assert_failure 5
  assert_equal "$("$AQ" admission --json | jq .boarded_7d)" 1
  run jq -r .slug "$AGENT_QUEUE_DIR/admission.jsonl"
  assert_output "$(printf 'nudge\nnudge')"
}

@test "an add of a slug already queued says so, and logs nothing to admission" {
  "$AQ" add --project game --slug one "one" >/dev/null
  run "$AQ" add --project game --from auto:x --slug one "one again"
  assert_failure 1
  assert_output --partial "already in the queue: one"
  [ ! -e "$AGENT_QUEUE_DIR/admission.jsonl" ]
}

@test "--row, a row move and --plan check the queue for a row or plan without deriving a hold (ar-2544)" {
  story_notes
  export AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache"
  gh_script "echo \"gh \$*\" >> \"$SANDBOX/gh.log\"; echo OPEN"
  legacy held "tags: pr:Org/game#7" --project game "a"
  : > "$SANDBOX/gh.log"
  run "$AQ" add --running --project game --row lv-2 --slug by-row "feat(menu): the row's work"
  assert_success
  run "$AQ" add --running --project game --row lv-2 --slug twice "y"
  assert_failure; assert_output --partial "by-row already works that row"
  printf '# p\n\n## Phases\n- [ ] one\n' > "$SANDBOX/p.md"
  run "$AQ" add --project game --plan "$SANDBOX/p.md"
  assert_success
  run "$AQ" add --project game --plan "$SANDBOX/p.md"
  assert_failure 9; assert_output --partial "are on the board or in the queue already"
  [ ! -s "$SANDBOX/gh.log" ] || fail "a writer asked gh: $(cat "$SANDBOX/gh.log")"
}

# ar-10197, the human 2026-12-18: nothing enters the queue unless it can start now. Each writer that could queue
# a held item is run here, and fleet-bench pipeline --check held must read zero after it.
@test "nothing held enters the queue: the human's held add files its gated row, a return files a row for an item with none, and --check held reads zero after each (ar-10197, ar-10535)" {
  story_notes
  # fleet-bench reads the queue through `agent-queue` on PATH: this checkout's, on the sandbox's store.
  mkdir -p "$SANDBOX/fb-bin"; ln -s "$AQ" "$SANDBOX/fb-bin/agent-queue"
  fb() { PATH="$SANDBOX/fb-bin:$PATH" "$REPO_ROOT/.local/bin/fleet-bench" "$@"; }
  "$AQ" add --project level --slug up "feat(menu): up" >/dev/null
  unset AGENT_CALLER_FAKE
  # The writer: the human's add held on another item, then on a time.
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --project level --after up --slug after-up "feat(menu): after up"
  assert_failure 5
  assert_called "#after/lv-9"
  run "$AQ" add --project level --tags at:2099-01-01T00:00 --slug later "feat(menu): later"
  assert_failure 5
  assert_called "#at/2099-01-01/0000"
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/*-after-up.md "$AGENT_QUEUE_DIR"/queued/*-later.md 2>/dev/null)" ] || fail "a held add wrote an item"
  run fb pipeline --check held
  assert_success
  # A dispatch add may queue a held item (its own machinery releases it); with a row, the reap returns it, so the check names it.
  AGENT_CALLER_FAKE='{"kind":"dispatch"}' "$AQ" add --project level --after up --slug held-d "feat(menu): held by dispatch" >/dev/null
  "$AQ" set held-d row=level:lv-10 >/dev/null
  run fb pipeline --check held
  assert_failure 1
  assert_output --partial "held-d (after up)"
  # With no row, no reap step moves it, and the check names it all the same (ar-12146).
  "$AQ" set held-d row= >/dev/null
  run fb pipeline --check held
  assert_failure 1
  assert_output --partial "held-d (after up)"
  # The writer: a return of an item with no row files its row, gated on what it waits on, and the
  # returned item names that row, so the row's promote reopens it with its work (ar-12003).
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" return held-d --why "back to the board"
  assert_success
  assert_output --partial "held-d is returned to its new board row"
  assert_called "#after/lv-9"
  grep -qE '^row: [^ :]+:[^ ]+$' "$AGENT_QUEUE_DIR"/done/*/*-held-d.md || fail "the returned item does not name its new row"
  run fb pipeline --check held
  assert_success
  # ar-13416: dotfiles-private#903's adopt-prs item, parked by its session with an after: and requeued to land, sat
  # queued with no row: the check named it and every return was refused.
  adopt=pr-kblack0610-game-903
  AGENT_CALLER_FAKE='{"kind":"dispatch"}' "$AQ" add --project level --from auto:adopt --tags adopt --slug "$adopt" "chore(review): land PR 903" >/dev/null
  AQ_PR_PROVEN=1 "$AQ" set "$adopt" row= pr=kblack0610/game#903 after=up >/dev/null
  run fb pipeline --check held
  assert_failure 1
  assert_output --partial "$adopt (after up)"
  # NEGATIVE CONTROL: a filer that files its item again when due gets no row, so its gated return is refused.
  "$AQ" set "$adopt" from=auto:sweep >/dev/null
  run "$AQ" return "$adopt" --gate at/2099-01-01/0000 --why "waits"
  assert_failure
  assert_output --partial "it has no board row to carry a gate"
  "$AQ" set "$adopt" from=auto:adopt >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  # As the reap's held-rows step returns it.
  AQ_RETURN_QUEUED=1 run "$AQ" return "$adopt" --class wait --why "held in the queue (waits after up)"
  assert_success
  assert_output --partial "$adopt is returned to its new board row"
  assert_called "#after/lv-9"
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-"$adopt".md)
  grep -qE '^row: [^ :]+:[^ ]+$' "$f" || fail "the returned adopt item does not name its new row"
  grep -qx 'pr: kblack0610/game#903' "$f" || fail "the returned adopt item lost its PR"
  run fb pipeline --check held
  assert_success
}

# ar-13420: the reap returned a chain of four rowless deploy steps. Its unit's rows go to the outbox (notes exits 4),
# which read as "got none", so only the first was filed and the three after it closed with no row.
@test "returning a chain of rowless items files a row for each, in the outbox or on the board, each waiting on the one before (ar-13420)" {
  story_notes
  # chain <p>: queued items <p>1 <- <p>2 <- <p>3 with no row, the first after the live item up; calls.log starts empty.
  chain() {
    local n prev=up
    for n in 1 2 3; do
      "$AQ" add --project level --from item:up --after "$prev" --slug "$1$n" "check(deploy): adopt log $1$n" >/dev/null
      "$AQ" set "$1$n" row= >/dev/null
      prev=$1$n
    done
    : > "$NOTES_FIXTURE/calls.log"
  }
  adds() { grep -c '^notes ptask level --owner agent add ' "$NOTES_FIXTURE/calls.log"; }
  "$AQ" add --project level --slug up "feat(menu): up" >/dev/null

  chain step
  echo 4 > "$NOTES_FIXTURE/story.rc"; echo 'inboxed: a line' > "$NOTES_FIXTURE/story.out"
  # As the reap's held-rows step returns it.
  AQ_RETURN_QUEUED=1 run "$AQ" return step1 --class wait --why "held in the queue (waits after up)"
  assert_success
  refute_output --partial "no board row was filed"
  for n in 1 2 3; do assert_output --partial "step$n is returned to the outbox"; done
  assert_equal "$(adds)" 3
  # Each line names its item, so triage links the row it files, and waits on the item before it.
  for n in 1 2 3; do assert_called "--detail=item: step$n"; done
  assert_called "#after/lv-9"; assert_called "#after/step1"; assert_called "#after/step2"
  # The wait holds while the line waits for triage. NEGATIVE CONTROL: once the line is gone with no row, it is dead.
  echo '{"rows":[],"inbox":{"lines":[{"raw":"- [ ] x","item":"step1"}]}}' > "$NOTES_FIXTURE/board.json"
  run "$AQ" gate after/step1 after/step2
  assert_line --regexp '^pending +after/step1'
  assert_line --regexp '^dead +after/step2'
  rm "$NOTES_FIXTURE/board.json"

  # A row notes files at once: each item names its own, and the next waits on that row's id.
  rm "$NOTES_FIXTURE/story.rc" "$NOTES_FIXTURE/story.out"
  chain row
  AQ_RETURN_QUEUED=1 run "$AQ" return row1 --class wait --why "held in the queue (waits after up)"
  assert_success
  assert_equal "$(adds)" 3
  prev=lv-9
  for n in 1 2 3; do
    assert_called "#after/$prev"
    prev=$(sed -n 's/^row: .*://p' "$AGENT_QUEUE_DIR"/done/*/*-row$n.md)
    [ -n "$prev" ] || fail "row$n names no row"
  done
}
