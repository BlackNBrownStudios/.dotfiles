#!/usr/bin/env bats
# agent-queue and the filer's overlap report (ar-7421): `overlaps` names the live item that works a row, and an add
# whose row notes reports as like one (`overlaps <slug>`) records `overlaps: <slug>`, a fact and never an after: hold;
# a --running one also marks or tells the other. fleet-dispatch holds no start on it (fleet_dispatch_run_holds_part5.bats "overlaps:"). How notes scores two rows is its own unit test (notes-cli project_tasks/overlap.rs); here the notes stub
# reports an overlap from a fixture. Everything lives in the sandbox HOME; the setup is in common.bash beside it.
# shard-seconds: 11 (measured locally, 5 cases)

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

# ar-9810: `owner-check` is what the board door (notes `ptask add`, project_tasks/owner.rs) asks before it files a
# row with a --cause or --pr: exit 3 and the first owner when a live item owns one, exit 0 when none does.
@test "owner-check exits 3 naming the live item that owns a cause, PR or row; the asker, a closed owner and a free one exit 0" {
  story_notes
  "$AQ" add --project game --slug fix --running --tags "red cause:abc12345" "fix the red" >/dev/null
  "$AQ" set fix row=agent-runtime:ar-7 pr=o/game#7 >/dev/null
  run "$AQ" owner-check --cause abc12345
  [ "$status" -eq 3 ]
  assert_output --regexp '^cause:abc12345	fix	running	'
  run "$AQ" owner-check --pr o/game#7
  [ "$status" -eq 3 ]
  assert_output --regexp '^o/game#7	fix	running	'
  run "$AQ" owner-check --cause free --row agent-runtime:ar-7
  [ "$status" -eq 3 ]
  assert_output --regexp '^agent-runtime:ar-7	fix	running	'
  # NEGATIVE CONTROLS: another cause, PR or row; the asker itself; a closed owner; a malformed ask.
  run "$AQ" owner-check --cause abc1 --pr o/game#8 --row agent-runtime:ar-8
  assert_success
  assert_output ""
  run "$AQ" owner-check --self fix --cause abc12345 --pr o/game#7
  assert_success
  run "$AQ" owner-check --pr 7
  assert_failure
  [ "$status" -ne 3 ]
  run "$AQ" owner-check
  assert_failure
  [ "$status" -ne 3 ]
  "$AQ" move fix done --status cancelled >/dev/null
  run "$AQ" owner-check --cause abc12345 --pr o/game#7
  assert_success
  assert_output ""
}

@test "a --running add like a queued plan phase's row records overlaps:, and so does the phase, with no after:; unrelated text records nothing" {
  overlap_notes; echo 1 > "$NOTES_FIXTURE/story.seq"
  plan_fixture
  AGENT_QUEUE_START=0 "$AQ" add --plan "$SANDBOX/my-plan.md" --project level >/dev/null
  [ "$(field "$(item queued my-plan-p2)" row)" = level:lv-1 ]
  echo "Second lv-1" > "$NOTES_FIXTURE/overlap.ids"
  run "$AQ" add --project level --running --slug hand "feat(x): Second thing, done by hand"
  assert_success
  assert_output --partial "hand overlaps my-plan-p2"
  [ "$(field "$(item running hand)" overlaps)" = my-plan-p2 ]
  [ "$(field "$(item queued my-plan-p2)" overlaps)" = hand ]
  [ -z "$(field "$(item queued my-plan-p2)" after)" ]
  # NEGATIVE CONTROL: a row like no live item's records no overlap and holds nothing.
  run "$AQ" add --project level --running --slug other "fix(ci): the nightly reads its timings"
  assert_success
  refute_output --partial overlaps
  [ -z "$(field "$(item running other)" overlaps)" ]
  [ "$(field "$(item queued my-plan-p2)" overlaps)" = hand ]
  # A wrong match clears at once; a value that is no slug is refused.
  "$AQ" set my-plan-p2 overlaps= >/dev/null
  [ -z "$(field "$(item queued my-plan-p2)" overlaps)" ]
  run "$AQ" set my-plan-p2 "overlaps=two slugs"
  assert_failure
}

@test "a queued add like a running item's row records overlaps:, never after:, and the item's session is told of a --running one; unrelated text records nothing" {
  overlap_notes; echo 1 > "$NOTES_FIXTURE/story.seq"
  CLAUDE_CODE_SESSION_ID=s-live "$AQ" add --project level --running --slug live "feat(menu): live now" >/dev/null
  [ "$(field "$(item running live)" sessions)" = s-live ]
  echo "menu lv-1" > "$NOTES_FIXTURE/overlap.ids"
  AGENT_QUEUE_START=0 run "$AQ" add --project level --slug later "feat(menu): the menu again"
  assert_success
  assert_output --partial "later overlaps live"
  f="$(item queued later)"
  [ "$(field "$f" overlaps)" = live ]
  [ -z "$(field "$f" after)" ]
  assert_equal "$("$AQ" show later --json | jq -r '.hold // ""')" ""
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
  # NEGATIVE CONTROL: unrelated text records no overlaps:.
  AGENT_QUEUE_START=0 run "$AQ" add --project level --slug calm "fix(ci): the nightly reads its timings"
  assert_success
  [ -z "$(field "$(item queued calm)" overlaps)" ]
}

@test "the phases of one plan, all alike, never record each other: a plan's own items are never an overlap" {
  overlap_notes; echo 1 > "$NOTES_FIXTURE/story.seq"
  plan_fixture
  # Every phase's row says "thing", so each one filed is like every row filed before it.
  printf 'thing lv-1\nthing lv-2\nthing lv-3\n' > "$NOTES_FIXTURE/overlap.ids"
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/my-plan.md" --project level
  assert_success
  refute_output --partial overlaps
  # P2 is the one queued item; P4 and P6 are board rows gated #after/ the row before (ar-10518).
  [ -z "$(field "$(item queued my-plan-p2)" overlaps)" ] || fail "my-plan-p2 records an overlap with its own plan"
  assert_line --partial "held my-plan-p4 -> level:"
  assert_line --partial "held my-plan-p6 -> level:"
  # NEGATIVE CONTROL: an add of no plan, like the same rows, records the first held.
  AGENT_QUEUE_START=0 run "$AQ" add --project level --slug loose "chore: one more thing"
  assert_success
  [ "$(field "$(item queued loose)" overlaps)" = my-plan-p2 ]
}
