#!/usr/bin/env bats
# fleet-triage lib/canary-queue.sh: the slug, lane name, lane check, title and known-item helpers, and the queue's refusals and failed writes.
# The weekly queue, the lanes and the top-up end to end are in fleet_bench_canary_lanes.bats; the setup and canary_fixture are in common.bash beside it.
# shard-seconds: 8 (an estimate, never measured)

load 'common'

lib() {
  # shellcheck source=../../../.local/src/fleet-triage/lib/canary-queue.sh
  . "$REPO_ROOT/.local/src/fleet-triage/lib/canary-queue.sh"
}

# nope <cmd>...: fails the test when <cmd> succeeds (a bare `! cmd` never fails a bats test).
nope() { if "$@"; then echo "succeeded: $*" >&2; return 1; fi; }

@test "canary_slug: lowercase, punctuation to one dash; a long id is cut to a prefix and a hash of the whole id, then the hash alone, so the slug stays at 40" {
  lib
  run canary_slug greet 2026w49
  assert_success; assert_output canary-greet-2026w49
  run canary_slug 'Fix_Menu..Bug' 2026w49 Codex-GPT
  assert_output canary-fix-menu-bug-2026w49-codex-gpt
  run canary_slug '-lead' 2026w49
  assert_output canary-lead-2026w49
  # Room 15: a 10-letter prefix and 4 of the hash.
  long=dispatch-requested-night h=$(printf '%s' "$long" | sha1sum | cut -c1-5)
  run canary_slug "$long" 2026w49 codex-sol
  assert_output "canary-dispatch-r-${h:0:4}-2026w49-codex-sol"
  [ "${#output}" -eq 40 ]
  # Two ids with the same prefix keep apart by the hash.
  a=$output
  run canary_slug dispatch-requested-day 2026w49 codex-sol
  [ "$output" != "$a" ]
  # A cut that ends on a dash drops it.
  run canary_slug "$long" 2026w49 codex-sola
  assert_output "canary-dispatch-${h:0:4}-2026w49-codex-sola"
  # Room 5: too little for a prefix, so the hash alone.
  run canary_slug "$long" 2026w49 codex-gpt-5-6-sol-x
  assert_output "canary-$h-2026w49-codex-gpt-5-6-sol-x"
  [ "${#output}" -eq 40 ]
  # Room 2: a short id still fits whole; a longer one has no room and fails.
  run canary_slug ab 2026w49 codex-gpt-5-6-sol-x-yz
  assert_success; assert_output canary-ab-2026w49-codex-gpt-5-6-sol-x-yz
  run canary_slug greet 2026w49 codex-gpt-5-6-sol-x-yz
  assert_failure; assert_output ''
  # An id with no letter or digit is no slug.
  run canary_slug '--' 2026w49
  assert_failure; assert_output ''
}

@test "canary_lane_name and canary_title: a claude lane with a model is named by the model, effort by its first two letters; the title carries the lane label" {
  lib
  assert_equal "$(canary_lane_name '' '' '')" ''
  assert_equal "$(canary_lane_name claude '' '')" claude
  assert_equal "$(canary_lane_name claude opus high)" opus-hi
  assert_equal "$(canary_lane_name codex '' '')" codex
  assert_equal "$(canary_lane_name codex gpt-5 '')" codex-gpt-5
  assert_equal "$(canary_lane_name codex gpt-5 medium)" codex-gpt-5-me
  # A context condition adds its first three letters, after any effort.
  assert_equal "$(canary_lane_name claude '' '' minimal)" claude-min
  assert_equal "$(canary_lane_name claude opus high domain)" opus-hi-dom
  assert_equal "$(canary_lane_label claude '' '' minimal)" 'claude#minimal'
  assert_equal "$(canary_lane_label codex sol high)" 'codex/sol@high'
  assert_equal "$(canary_lane_label '' '' '')" ''
  assert_equal "$(canary_title greet 2026w49)" 'check(canary): greet 2026w49'
  assert_equal "$(canary_title greet 2026w49 codex/sol@high)" 'check(canary): greet 2026w49 codex/sol@high'
}

@test "canary_lane_why: a model needs a harness, an effort a model, and a claude lane with a model an effort; any other lane passes silent" {
  lib
  for ok in '|||' 'codex|||' 'codex|sol||' 'codex|sol|high|' 'claude|||' 'claude|opus|high|'; do
    IFS='|' read -r h m e _ <<<"$ok"
    run canary_lane_why "$h" "$m" "$e"
    assert_success; assert_output ''
  done
  run canary_lane_why '' sol ''
  assert_failure; assert_output -- '--model needs --harness'
  run canary_lane_why codex '' high
  assert_failure; assert_output -- '--effort needs --model'
  run canary_lane_why claude opus ''
  assert_failure; assert_output --partial 'a claude lane needs --effort'
  # A context is a claude launch's alone, and only the three conditions are one.
  for ok in 'claude|||domain' 'claude|opus|high|minimal'; do
    IFS='|' read -r h m e c <<<"$ok"
    run canary_lane_why "$h" "$m" "$e" "$c"
    assert_success; assert_output ''
  done
  run canary_lane_why codex sol '' minimal
  assert_failure; assert_output -- '--context needs --harness claude (the other launchers have no flag for it)'
  run canary_lane_why claude '' '' bare
  assert_failure; assert_output -- '--context takes full, domain or minimal'
}

@test "canary_known: an item held by its exact title or slug, never by a part of one" {
  lib
  CANARY_KNOWN=$'check(canary): greet 2026w49\ncanary-greet-2026w49'
  canary_known 'check(canary): greet 2026w49' canary-other
  canary_known 'check(canary): other' canary-greet-2026w49
  nope canary_known 'check(canary): greet 2026w4' canary-greet
  nope canary_known 'check(canary): greet 2026w49 codex/sol' canary-greet-2026w49-codex-sol
}

@test "canary queue: an unknown flag prints the usage, --off-claude goes with --max alone, a model needs a harness; each is refused with 2 before the queue is read" {
  canary_fixture
  # Every queue call is logged, so a refusal that read the queue first shows.
  mv "$SANDBOX/bin/cq-stub" "$SANDBOX/bin/cq-real"
  printf '#!/usr/bin/env bash\nprintf "%%s\\n" "$*" >> "$CQ/calls.log"\nexec cq-real "$@"\n' > "$SANDBOX/bin/cq-stub"
  chmod +x "$SANDBOX/bin/cq-stub"
  run "$SUBJECT_TRIAGE" canary queue --bogus
  assert_failure 2
  assert_output --partial 'usage: fleet-triage canary queue'
  for args in '--off-claude game' '--off-claude game --harness codex --max 2' '--model sol' '--harness codex --effort high'; do
    # shellcheck disable=SC2086 # each case is a word list
    run "$SUBJECT_TRIAGE" canary queue $args
    assert_failure 2
  done
  run "$SUBJECT_TRIAGE" canary queue --off-claude game
  assert_output --partial 'goes with --max alone'
  run "$SUBJECT_TRIAGE" canary queue --model sol
  assert_output --partial '--model needs --harness'
  [ ! -e "$CQ/calls.log" ] || fail "the queue was called: $(cat "$CQ/calls.log")"
  # Negative control: a lane that passes the checks reads the queue.
  run "$SUBJECT_TRIAGE" canary queue --harness codex --model sol
  assert_success
  grep -qx 'list --json --state all --since 10d' "$CQ/calls.log"
}

@test "canary queue: a refused add stops the lane; a model that cannot be set cancels the item as the queue step's own, so it is not queued again that week" {
  canary_fixture
  week=$(date -d "@$T0" +%Gw%V)
  # The fixture's queue, with an add or a set that fails on demand and a cancel that is logged.
  mv "$SANDBOX/bin/cq-stub" "$SANDBOX/bin/cq-real"
  cat > "$SANDBOX/bin/cq-stub" <<'STUB'
#!/usr/bin/env bash
case "$1" in
  add) [ -z "${CQ_ADD_FAIL:-}" ] || exit 1 ;;
  set) [ -z "${CQ_SET_FAIL:-}" ] || exit 1 ;;
  cancel) printf '%s\n' "$@" >> "$CQ/cancel.log"; exit 0 ;;
esac
exec cq-real "$@"
STUB
  chmod +x "$SANDBOX/bin/cq-stub"
  CQ_ADD_FAIL=1 run "$SUBJECT_TRIAGE" canary queue --harness codex --model sol
  assert_failure 1
  assert_output "fleet-bench: canary: could not queue canary-greet-$week-codex-sol"
  CQ_SET_FAIL=1 run "$SUBJECT_TRIAGE" canary queue --harness codex --model sol
  assert_failure 1
  assert_output "fleet-bench: canary: could not set the model, context and canary id of canary-greet-$week-codex-sol, so it is cancelled and not queued again in its week"
  assert_equal "$(cat "$CQ/cancel.log")" "$(printf '%s\n' cancel "canary-greet-$week-codex-sol" --why 'canary: its model and canary id could not be set')"
  # Negative control: with set working, the same lane queues.
  rm "$CQ"/*.json
  run "$SUBJECT_TRIAGE" canary queue --harness codex --model sol
  assert_success
  assert_output "fleet-bench: canary: 1 queued, 0 already queued for $week (codex/sol)"
}

@test "canary queue: two task ids that make one slug are refused by name, never queued as one item" {
  canary_fixture
  week=$(date -d "@$T0" +%Gw%V)
  jq '.id = "Greet"' "$BENCH_CANARY_DIR/greet.json" > "$BENCH_CANARY_DIR/Greet.json"
  run "$SUBJECT_TRIAGE" canary queue
  assert_failure 1
  assert_output --regexp "canary: (greet and Greet|Greet and greet) share the slug canary-greet-$week\$"
}
