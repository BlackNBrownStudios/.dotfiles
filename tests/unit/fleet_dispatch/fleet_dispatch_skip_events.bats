#!/usr/bin/env bats
# fleet-dispatch `skipped` events: each row or queue item that waits on a gate is one event on the chain log, its why
# "gate=<id>[ judge_call=<hex>]" with <id> from the closed list (.config/fleet-dispatch/gates.tsv), written when the
# gate changes and not on every pass (plan i-want-the-cleaneast-flickering-wave P2).
# One of the tests/unit/fleet_dispatch/*.bats files; the fixtures and setup they share are in main.bash beside it.

load 'main'

# skipped -- the skipped events this test wrote, one per line.
skipped() { grep -- '--action skipped' "$NOTES_FIXTURE/calls.log" 2>/dev/null || true; }

@test "every gate id a skipped event can name is in the closed list, and an id outside it writes no event" {
  cd "$REPO_ROOT"
  local ids id
  ids=$( {
    perl -0777 -ne 'print "$1\n" while /item_skip\(\s*pass,\s*[^,]+,\s*"([a-z-]+)"/g' .local/src/fleet/src/dispatch/*.rs
    perl -0777 -ne 'print "$1\n" while /head_skip\(\s*pass,\s*"([a-z-]+)"/g' .local/src/fleet/src/dispatch/*.rs
    sed -n '/^pub fn gate_id/,/^}/p' .local/src/fleet/src/dispatch/pace.rs | grep -oE '"[a-z-]+"' | tr -d '"'
    sed -n '/^fn state_gate/,/^}/p' .local/src/fleet/src/dispatch/rowstate.rs | grep -oE '=> "[a-z-]+"' | grep -oE '"[a-z-]+"' | tr -d '"'
  } | sort -u)
  # NEGATIVE CONTROL: the extraction finds ids from each source, so an empty match cannot pass.
  for id in judge unlisted hold room units usage hidden state; do grep -qx "$id" <<<"$ids" || fail "no $id found in the source"; done
  while read -r id; do
    awk -F'\t' -v g="$id" '!/^#/ && $1 == g { f = 1 } END { exit !f }' "$DISPATCH_GATES" || fail "gate id $id is not in $DISPATCH_GATES"
  done <<<"$ids"
  # A gate the list lacks writes no event and says so (kickprep.rs item_skip): a pass held on `hold` with it gone.
  cd "$SANDBOX"
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug mine --priority high "fix the game" >/dev/null
  stub agent-hold '[ "$2" = dispatch ] || exit 0; echo "held: dispatch since 2026-12-01T09:00:00Z by x: y"; exit 1'
  awk -F'\t' '$1 != "hold"' "$DISPATCH_GATES" > "$SANDBOX/gates.tsv"
  DISPATCH_GATES="$SANDBOX/gates.tsv" run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial "skipped: gate hold is not in $SANDBOX/gates.tsv, no event for mine"
  [ -z "$(skipped)" ] || fail "an unknown gate wrote an event: $(skipped)"
}

@test "a queue item held pass after pass by the same gate writes one skipped event, and a new gate writes one more" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug mine --priority high "fix the game" >/dev/null
  stub agent-hold '[ "$2" = dispatch ] || exit 0; echo "held: dispatch since 2026-12-01T09:00:00Z by x: y"; exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'held (agent-hold dispatch)'
  run skipped
  assert_output 'notes ingest record --stage dispatch --action skipped --from game --item mine --why gate=hold --by fleet-dispatch -- fix the game'
  # The hold lifts and load holds it instead: one more event, for the machine gate.
  stub agent-hold 'exit 0'
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ -n "$(qitem queued mine)" ] || fail "mine started; this step needs it held by load"
  run skipped
  assert_line --index 1 --partial '--item mine --why gate=machine --by fleet-dispatch'
  [ "${#lines[@]}" -eq 2 ] || fail "expected two skipped events, got: $output"
}

@test "a gated row writes one skipped event across passes; a judge skip names its judge_call and never its reason" {
  export DISPATCH_OFF_PROJECTS=arc
  project game beta "$SANDBOX/repos/game"
  project arc beta "$SANDBOX/repos/arc"
  row arc agent ar-1 "- [ ] fix(arc): the cabinet light $T <!-- id:ar-1 -->"
  row game agent go-13 "- [ ] fix(game): a judge skip $T <!-- id:go-13 -->"
  verdict game agent go-13 skip
  jq -c '.rule = "prod-write" | .reason = "writes prod data" | .judge_call = "0123456789ab"' "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" \
    && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  run row_state_write
  assert_success
  run row_state_write
  assert_success
  run skipped
  assert_line --partial '--from arc --id ar-1 --why gate=project-off --by fleet-dispatch -- fix(arc): the cabinet light'
  assert_line --partial '--from game --id go-13 --why gate=judge judge_call=0123456789ab --by fleet-dispatch -- fix(game): a judge skip'
  refute_output --partial 'writes prod data'
  [ "${#lines[@]}" -eq 2 ] || fail "expected one event per row over two passes, got: $output"
}

@test "a pass that cannot read the live count and an item hidden on this machine each write one skipped event with their gate" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug mine --priority high "fix the game" >/dev/null
  rm -f "$FLEET_STATE_FILE"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'live sessions unreadable'
  run skipped
  assert_output 'notes ingest record --stage dispatch --action skipped --from game --item mine --why gate=state --by fleet-dispatch -- fix the game'
  # The state reads again and the project is a client's, hidden here: one more event, for the hidden gate.
  fleet_state 0
  jq '. + {clients: {acme: {profile: "acmework"}}} | .trackers.game.client = "acme"' "$DISPATCH_PROJECT_MAP" > "$SANDBOX/m" && mv "$SANDBOX/m" "$DISPATCH_PROJECT_MAP"
  export PROJECT_MACHINE_PROFILE=personal
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  run skipped
  assert_line --index 1 --partial '--item mine --why gate=hidden --by fleet-dispatch -- mine'
  [ "${#lines[@]}" -eq 2 ] || fail "expected two skipped events, got: $output"
}

# 2026-12-15 (ar-9880): validate-ar-9120-19fe819e, queued for a new head of .dotfiles#5702, sat 3h behind the area rule
# (fixed by ar-9852) and no line named it, since runnable dropped it before any pick read it.
@test "a re-queued validate item for a new PR head is runnable; an item runnable holds is named once with its gate and holder (ar-9880)" {
  started_item validate-ar-9120-fa7575d0 '' '' validate auto:validate running agent-runtime
  started_item validate-ar-9120-19fe819e '' '' validate auto:validate queued agent-runtime
  # Both name their author, closed ok: a validate item with no after: is dead (ar-10087).
  started_item ar-9120 '' '' '' '' done/2026-11-03 agent-runtime
  sed -i '/^---$/i status: ok' "$AGENT_QUEUE_DIR"/done/2026-11-03/*-ar-9120.md
  sed -i '/^---$/i tags: validate\nreview_pr: o/x#5702\nafter: ar-9120' "$AGENT_QUEUE_DIR"/running/*-validate-ar-9120-fa7575d0.md "$AGENT_QUEUE_DIR"/queued/*-validate-ar-9120-19fe819e.md
  # The holder's open PR lists the file the waiter names (the run below reads it through gh, as dispatch does).
  stub gh 'case "$*" in "api repos/o/x/pulls/31/files "*) echo lib/views.sh ;; *) exit 1 ;; esac'
  started_item holder '' '' views '' running agent-runtime
  sed -i '/^---$/i open_pr: o/x#31' "$AGENT_QUEUE_DIR"/running/*-holder.md
  started_item waiter '' '' views '' queued agent-runtime
  sed -i '$s|.*|edit lib/views.sh|' "$AGENT_QUEUE_DIR"/queued/*-waiter.md
  started_item again '' '' '' '' queued agent-runtime
  sed -i '/^---$/i sessions: conv-live' "$AGENT_QUEUE_DIR"/queued/*-again.md
  mkdir -p "$HOME/.claude/sessions"
  printf '{"pid":%s,"sessionId":"conv-live"}' "$$" > "$HOME/.claude/sessions/$$.json"
  # A client's project, hidden here: its held item is named by slug alone, never by headline or area.
  project game beta "$SANDBOX/repos/game"
  started_item game-holder '' '' play '' running game
  sed -i '/^---$/i open_pr: o/x#32' "$AGENT_QUEUE_DIR"/running/*-game-holder.md
  stub gh 'case "$*" in "api repos/o/x/pulls/31/files "*) echo lib/views.sh ;; "api repos/o/x/pulls/32/files "*) echo lib/play.sh ;; *) exit 1 ;; esac'
  started_item game-waiter '' '' play '' queued game
  sed -i '$s|.*|edit lib/play.sh|' "$AGENT_QUEUE_DIR"/queued/*-game-waiter.md
  jq '. + {clients: {acme: {profile: "acmework"}}} | .trackers.game.client = "acme"' "$DISPATCH_PROJECT_MAP" > "$SANDBOX/m" && mv "$SANDBOX/m" "$DISPATCH_PROJECT_MAP"
  export PROJECT_MACHINE_PROFILE=personal
  run runnable
  assert_success
  assert_equal "$(jq -r .slug <<<"$output" | paste -sd,)" 'validate-ar-9120-19fe819e'
  # Two passes: each names what runnable held, and the second writes nothing new.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  run skipped
  assert_line 'notes ingest record --stage dispatch --action skipped --from agent-runtime --item waiter --why gate=files --by fleet-dispatch -- edit lib/views.sh (lock agent-runtime:lib/views.sh is held by holder)'
  assert_line 'notes ingest record --stage dispatch --action skipped --from agent-runtime --item again --why gate=live --by fleet-dispatch -- again (session conv-live is still live)'
  assert_line 'notes ingest record --stage dispatch --action skipped --from game --item game-waiter --why gate=hidden --by fleet-dispatch -- game-waiter'
  [ "${#lines[@]}" -eq 3 ] || fail "expected one event an item over two marks, got: $output"
  refute_output --partial 'game/play'
  # NEGATIVE CONTROL: the validate item runnable lists is not marked held.
  refute_output --partial validate-ar-9120
}
