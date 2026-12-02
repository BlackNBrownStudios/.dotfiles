#!/usr/bin/env bats
# agent-queue and the filer's overlap report (ar-7421): `overlaps` names the live item that works a row, and an add
# whose row notes reports as like one (`overlaps <slug>`) waits after that item, or, run by hand, records it and tells
# the other. How notes scores two rows is its own unit test (notes-cli project_tasks/overlap.rs); here the notes stub
# reports an overlap from a fixture. Everything lives in the sandbox HOME; the setup is in common.bash beside it.
# shard-seconds: 10 (measured locally, 5 cases)

load 'common'

# overlap_notes: story_notes, plus what notes `ptask add` does before it files (overlap.rs): it asks
# `agent-queue overlaps` about the rows like the new one and prints `overlaps <slug> (...)` for the first held.
# Which rows are "like" it is $NOTES_FIXTURE/overlap.ids, one `<word> <row id>` a line: a row text holding
# <word> is like row <row id>.
overlap_notes() {
  story_notes
  mv "$SANDBOX/bin/notes" "$SANDBOX/bin/notes-story"
  cat > "$SANDBOX/bin/notes" <<'STUB'
#!/usr/bin/env bash
case " $* " in
*' ptask '*' add '*)
  if [ -s "$NOTES_FIXTURE/overlap.ids" ]; then
    mapfile -t ids < <(awk -v r="${*: -1}" 'index(r, $1) { print $2 }' "$NOTES_FIXTURE/overlap.ids")
    if [ "${#ids[@]}" -gt 0 ]; then
      hit="$("$AQ_UNDER_TEST" overlaps "${ids[@]}" | head -1)"
      [ -z "$hit" ] || printf 'overlaps %s (row %s, 30%% alike)\n' "$(cut -f2 <<<"$hit")" "$(cut -f1 <<<"$hit")" >&2
    fi
  fi ;;
esac
exec notes-story "$@"
STUB
  chmod +x "$SANDBOX/bin/notes"
  export AQ_UNDER_TEST="$AQ"
}

@test "overlaps names the live item that works a row; the item asking, a done item and an unknown row are none" {
  story_notes
  "$AQ" add --project game --slug base --running "a" >/dev/null
  "$AQ" set base row=level:lv-5 >/dev/null
  run "$AQ" overlaps lv-5 lv-6
  assert_success
  assert_output --regexp '^lv-5	base	running	'
  # NEGATIVE CONTROLS: the asker itself, by --self or by the add that files (file_story's AQ_OVERLAP_SELF).
  run "$AQ" overlaps --self base lv-5
  assert_success
  assert_output ""
  run env AQ_OVERLAP_SELF=base "$AQ" overlaps lv-5
  assert_output ""
  run "$AQ" overlaps lv-6
  assert_output ""
  "$AQ" move base done --status ok >/dev/null
  run "$AQ" overlaps lv-5
  assert_success
  assert_output ""
  run "$AQ" overlaps
  assert_failure
}

@test "a --running add like a queued plan phase's row records overlaps:, and the phase waits after it; unrelated text records nothing" {
  overlap_notes; echo 1 > "$NOTES_FIXTURE/story.seq"
  plan_fixture
  AGENT_QUEUE_START=0 "$AQ" add --plan "$SANDBOX/my-plan.md" --project level >/dev/null
  [ "$(field "$(item queued my-plan-p2)" row)" = level:lv-1 ]
  echo "Second lv-1" > "$NOTES_FIXTURE/overlap.ids"
  run "$AQ" add --project level --running --slug hand "feat(x): Second thing, done by hand"
  assert_success
  assert_output --partial "hand overlaps my-plan-p2"
  [ "$(field "$(item running hand)" overlaps)" = my-plan-p2 ]
  [ "$(field "$(item queued my-plan-p2)" after)" = hand ]
  assert_equal "$("$AQ" show my-plan-p2 --json | jq -r .hold)" "after hand"
  # NEGATIVE CONTROL: a row like no live item's records no overlap and holds nothing.
  run "$AQ" add --project level --running --slug other "fix(ci): the nightly reads its timings"
  assert_success
  refute_output --partial overlaps
  [ -z "$(field "$(item running other)" overlaps)" ]
  [ "$(field "$(item queued my-plan-p2)" after)" = hand ]
}

@test "a queued add like a running item's row waits after it (an urgent one or the person's only records it), and the item's session is told of a --running one; unrelated text waits on nothing" {
  overlap_notes; echo 1 > "$NOTES_FIXTURE/story.seq"
  CLAUDE_CODE_SESSION_ID=s-live "$AQ" add --project level --running --slug live "feat(menu): live now" >/dev/null
  [ "$(field "$(item running live)" sessions)" = s-live ]
  echo "menu lv-1" > "$NOTES_FIXTURE/overlap.ids"
  AGENT_QUEUE_START=0 run "$AQ" add --project level --slug later "feat(menu): the menu again"
  assert_success
  assert_output --partial "later waits after live"
  f="$(item queued later)"
  [ "$(field "$f" after)" = live ]
  [ -z "$(field "$f" overlaps)" ]
  assert_equal "$("$AQ" show later --json | jq -r .hold)" "after live"
  # An urgent add is never held behind other work: it records overlaps: and says so.
  AGENT_QUEUE_START=0 run "$AQ" add --project level --slug rush --priority urgent "feat(menu): the menu right now"
  assert_success
  assert_output --partial "rush overlaps live"
  [ -z "$(field "$(item queued rush)" after)" ]
  [ "$(field "$(item queued rush)" overlaps)" = live ]
  # The person at a terminal is told and never held either (admission row notes-similar-person, ar-7422).
  AGENT_CALLER_FAKE='{"kind":"human"}' AGENT_QUEUE_START=0 run "$AQ" add --project level --slug mine "feat(menu): the menu, my way"
  assert_success
  assert_output --partial "mine overlaps live"
  [ -z "$(field "$(item queued mine)" after)" ]
  [ "$(field "$(item queued mine)" overlaps)" = live ]
  # A --running add like it tells live's session, through its pane; a pane in a dialog is never sent to.
  printf '%s\n' '{"session_id":"s-live","pane":"%7","status":"idle"}' > "$NOTES_FIXTURE/agent-panel.list.json"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --project level --running --slug twin "feat(menu): the menu by hand"
  assert_success
  [ "$(field "$(item running twin)" overlaps)" = live ]
  run grep -c 'agent-panel send --wait 0 --pane %7 agent-queue: twin' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  printf '%s\n' '{"session_id":"s-live","pane":"%7","status":"waiting"}' > "$NOTES_FIXTURE/agent-panel.list.json"
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" add --project level --running --slug twin2 "feat(menu): the menu once more" >/dev/null
  [ "$(field "$(item running twin2)" overlaps)" = live ]
  ! grep -q 'agent-panel send' "$NOTES_FIXTURE/calls.log"
  # NEGATIVE CONTROL: unrelated text queues with no after:.
  AGENT_QUEUE_START=0 run "$AQ" add --project level --slug calm "fix(ci): the nightly reads its timings"
  assert_success
  [ -z "$(field "$(item queued calm)" after)" ]
}

@test "the phases of one plan, all alike, wait only on their chain: a plan's own items are never an overlap" {
  overlap_notes; echo 1 > "$NOTES_FIXTURE/story.seq"
  plan_fixture
  # Every phase's row says "thing", so each one filed is like every row filed before it.
  printf 'thing lv-1\nthing lv-2\nthing lv-3\n' > "$NOTES_FIXTURE/overlap.ids"
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/my-plan.md" --project level
  assert_success
  refute_output --partial overlaps
  [ -z "$(field "$(item queued my-plan-p2)" after)" ]
  [ "$(field "$(item queued my-plan-p4)" after)" = my-plan-p2 ]
  [ "$(field "$(item queued my-plan-p6)" after)" = my-plan-p4 ]
  # NEGATIVE CONTROL: an add of no plan, like the same rows, does wait after the first held.
  AGENT_QUEUE_START=0 run "$AQ" add --project level --slug loose "chore: one more thing"
  assert_success
  [ "$(field "$(item queued loose)" after)" = my-plan-p2 ]
}

@test "a plan phase after an item of another plan or of no plan, with an open PR, waits for its merge; after its own plan's item it stacks (ar-7421)" {
  stack_gh
  printf '# P\n' > "$SANDBOX/p.md"
  printf '# Q\n' > "$SANDBOX/q.md"
  "$AQ" add --project game --slug base --running "Phase 1 of the plan $SANDBOX/p.md: a" >/dev/null
  "$AQ" add --project game --slug plain --running "a, by hand" >/dev/null
  "$AQ" set base open_pr=Org/game#7 >/dev/null
  "$AQ" set plain open_pr=Org/game#7 >/dev/null
  legacy own "after: base" --project game "Phase 2 of the plan $SANDBOX/p.md: b"
  legacy cross "after: base" --project game "Phase 2 of the plan $SANDBOX/q.md: b"
  legacy loose "after: plain" --project game "Phase 3 of the plan $SANDBOX/p.md: c"
  st() { "$AQ" list --json | jq -r --arg s "$1" 'select(.slug == $s) | "[\(.hold // "")] \(.stacked_on // "none")"'; }
  assert_equal "$(st own)" "[] base=Org/game#7"
  assert_equal "$(st cross)" "[after base] none"
  assert_equal "$(st loose)" "[after plain] none"
}
