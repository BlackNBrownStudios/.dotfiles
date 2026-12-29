#!/usr/bin/env bats
# fleet-bench, canary lanes (src/fleet/src/bench/canary_cmd; the queue and top-up are fleet-triage canary-queue.sh): queue, release, retire, lane top-up, per-lane score and the matrix.
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.
# shard-seconds: 18 (estimated at 0.9 s a test, the rate the old fleet_bench_reports.bats measured; tests/shard.sh reads it until main's table lists this file)

load 'common'
bats_require_minimum_version 1.5.0

@test "canary queue: one canary item per task a week, from canary with its own brief; a second pass queues nothing" {
  canary_fixture
  QLOG="$SANDBOX/q.log"; export BENCH_CANARY_QUEUE_CMD=aq-stub
  printf '#!/usr/bin/env bash\nL=%q\n' "$QLOG" > "$SANDBOX/bin/aq-stub"
  cat >> "$SANDBOX/bin/aq-stub" <<'STUB'
case "$1" in
  list) [ ! -e "$L.titles" ] || jq -Rc '{title: .}' "$L.titles" ;;
  add) printf '%s\n' "$@" >> "$L"; while [ $# -gt 0 ]; do [ "$1" = --title ] && echo "$2" >> "$L.titles"; shift; done ;;
esac
STUB
  chmod +x "$SANDBOX/bin/aq-stub"
  week=$(date -d "@$T0" +%Gw%V)
  run "$SUBJECT_TRIAGE" canary queue
  assert_success
  assert_output "fleet-bench: canary: 1 queued, 0 already queued for $week"
  run cat "$QLOG"
  assert_line 'canary'
  assert_line "canary-greet-$week"
  assert_line --partial 'Run `fleet-bench canary start greet` here'
  # a failed start closes the item cancelled for the week's re-queue; the run asked the human instead (2026-12-15)
  assert_line --partial "If it fails, run \`fleet-dispatch canary-close canary-greet-$week --no-start"
  assert_line --partial "fleet-dispatch canary-close canary-greet-$week"
  # ar-5878: a score that recorded no row is not the one score, so the brief allows its re-run
  assert_line --partial 'a run that ends without recording one did not score, so run it again'
  refute_output --partial 'Its result is final'
  refute_output --partial "agent-queue move canary-greet-$week done"
  refute_output --partial '/one-shot'
  run "$SUBJECT_TRIAGE" canary queue
  assert_output "fleet-bench: canary: 0 queued, 1 already queued for $week"
  # No task set: a retro pass says nothing about canaries.
  rm "$BENCH_CANARY_DIR"/*.json
  run "$SUBJECT_TRIAGE" canary queue
  assert_success
  assert_output ''
}

# ar-3457: 148 week-47 canaries a session cancelled (a queue-cap plan) were never queued again in their week.
@test "canary queue: a canary a session cancelled is queued again in its week, once; a hand cancel, the queue step's own cancel, a finished or queued one is not" {
  canary_fixture
  QLOG="$SANDBOX/q.log"; export BENCH_CANARY_QUEUE_CMD=aq-stub
  printf '#!/usr/bin/env bash\nL=%q\n' "$QLOG" > "$SANDBOX/bin/aq-stub"
  cat >> "$SANDBOX/bin/aq-stub" <<'STUB'
case "$1" in
  list) cat "$L.list" ;;
  add) printf '%s\n' "$@" >> "$L" ;;
esac
STUB
  chmod +x "$SANDBOX/bin/aq-stub"
  week=$(date -d "@$T0" +%Gw%V)
  title="check(canary): greet $week" slug="canary-greet-$week"
  item() { jq -nc --arg t "$title" --arg s "$slug" --argjson x "$1" '{title: $t, slug: $s} + $x'; }
  by='{"state":"done","status":"cancelled","cancelled_by":"sess-1","cancel_why":"queue cap plan x: canaries trickle"}'
  # Cancelled once by a session: not held, queued again.
  item "$by" > "$QLOG.list"
  run "$SUBJECT_TRIAGE" canary queue
  assert_success
  assert_output "fleet-bench: canary: 1 queued, 0 already queued for $week"
  run cat "$QLOG"
  assert_line "$slug"
  # Cancelled again after that retry (two cancels, BENCH_CANARY_RETRIES=1): held, so no loop.
  rm -f "$QLOG"
  { item "$by"; item "$by"; } > "$QLOG.list"
  run "$SUBJECT_TRIAGE" canary queue
  assert_output "fleet-bench: canary: 0 queued, 1 already queued for $week"
  [ ! -e "$QLOG" ] || fail "queued a third time: $(cat "$QLOG")"
  # Negative controls: a hand cancel (no cancelled_by), finished ok, still queued, and the queue step's own cancel stay held.
  for st in '{"state":"done","status":"cancelled","cancel_why":"by hand"}' '{"state":"done","status":"ok"}' '{"state":"queued"}' \
    '{"state":"done","status":"cancelled","cancelled_by":"sess-1","cancel_why":"canary: its model and canary id could not be set"}'; do
    rm -f "$QLOG"
    item "$st" > "$QLOG.list"
    run "$SUBJECT_TRIAGE" canary queue
    assert_success
    assert_output "fleet-bench: canary: 0 queued, 1 already queued for $week"
    [ ! -e "$QLOG" ] || fail "queued again: $(cat "$QLOG")"
  done
}

# 2026-11-29 (ar-4554): three agy-claude canaries sat queued 14-19.5h behind their own source's weekly pace.
@test "canary release: cancels a queued canary as sent back to its lane, which queues it again in its week however often; refuses a non-canary and a bad call" {
  canary_fixture
  QLOG="$SANDBOX/q.log"; export BENCH_CANARY_QUEUE_CMD=aq-stub
  printf '#!/usr/bin/env bash\nL=%q\n' "$QLOG" > "$SANDBOX/bin/aq-stub"
  cat >> "$SANDBOX/bin/aq-stub" <<'STUB'
case "$1" in
  list) cat "$L.list" ;;
  show) cat "$L.show.$2" 2>/dev/null || exit 1 ;;
  drop|add) printf '%s\n' "$*" >> "$L" ;;
esac
STUB
  chmod +x "$SANDBOX/bin/aq-stub"
  week=$(date -d "@$T0" +%Gw%V)
  title="check(canary): greet $week" slug="canary-greet-$week"
  echo '{"slug":"'"$slug"'","from":"canary","state":"queued"}' > "$QLOG.show.$slug"
  run "$SUBJECT" canary release "$slug" --why "held by its source: agy-claude: agy-3p: 4 points over its weekly pace"
  assert_success
  run cat "$QLOG"
  assert_output "drop $slug --why canary: back to its lane: held by its source: agy-claude: agy-3p: 4 points over its weekly pace"
  # Released twice, past BENCH_CANARY_RETRIES=1: a release spends no retry, so the lane queues it again.
  rel='{"state":"done","status":"cancelled","cancel_why":"canary: back to its lane: held by its source"}'
  jq -nc --arg t "$title" --arg s "$slug" --argjson x "$rel" '{title: $t, slug: $s} + $x, {title: $t, slug: $s} + $x' > "$QLOG.list"
  rm -f "$QLOG"
  run "$SUBJECT_TRIAGE" canary queue
  assert_success
  assert_output "fleet-bench: canary: 1 queued, 0 already queued for $week"
  run grep -c "^add " "$QLOG"
  assert_output 1
  # Refused, nothing cancelled: a board item, a running canary, no such item, no --why, no slug.
  rm -f "$QLOG"
  echo '{"slug":"fix-x","from":"board:game:gm-1","state":"queued"}' > "$QLOG.show.fix-x"
  echo '{"slug":"c-run","from":"canary","state":"running"}' > "$QLOG.show.c-run"
  for s in fix-x c-run gone; do
    run "$SUBJECT" canary release "$s" --why x
    assert_failure 1
  done
  run "$SUBJECT" canary release "$slug"
  assert_failure 2
  run "$SUBJECT" canary release --why x
  assert_failure 2
  [ ! -e "$QLOG" ] || fail "a refused release cancelled: $(cat "$QLOG")"
}

# 2026-11-17: 22 week-46 codex canaries were still queued beside the week-47 set (ar-2774).
@test "canary retire: cancels the queued canaries of an earlier week, keeps this week's and every other item; the top-up runs it, retro does not" {
  canary_fixture
  QLOG="$SANDBOX/q.log"; export BENCH_CANARY_QUEUE_CMD=aq-stub
  printf '#!/usr/bin/env bash\nL=%q\n' "$QLOG" > "$SANDBOX/bin/aq-stub"
  cat >> "$SANDBOX/bin/aq-stub" <<'STUB'
case "$1" in
  list) cat "$L.list" ;;
  drop) printf '%s\n' "$*" >> "$L" ;;
  show) grep -qx "slug $2" "$L.slugs" 2>/dev/null ;;
  add) while [ $# -gt 0 ]; do [ "$1" = --slug ] && echo "slug $2" >> "$L.slugs"; shift; done ;;
esac
STUB
  chmod +x "$SANDBOX/bin/aq-stub"
  week=$(date -d "@$T0" +%Gw%V) old=$(date -d "@$(( T0 - 7 * 86400 ))" +%Gw%V)
  jq -nc --arg w "$week" --arg o "$old" '
    {slug: "c-old", from: "canary", title: "check(canary): greet \($o)"},
    {slug: "c-old-lane", from: "canary", title: "check(canary): greet \($o) codex/sol@high"},
    {slug: "c-now", from: "canary", title: "check(canary): greet \($w)"},
    {slug: "h-old", from: "human", title: "check(canary): greet \($o)"},
    {slug: "c-noweek", from: "canary", title: "check(canary): greet"}' > "$QLOG.list"
  run "$SUBJECT_TRIAGE" canary retire
  assert_success
  assert_output "fleet-bench: canary: retired 2 queued item(s) of an earlier week than $week"
  run cat "$QLOG"
  assert_output "drop c-old --why canary: superseded by the $week set
drop c-old-lane --why canary: superseded by the $week set"
  # Negative control: with only this week's set queued, nothing is cancelled and nothing said.
  rm "$QLOG"
  jq -nc --arg w "$week" '{slug: "c-now", from: "canary", title: "check(canary): greet \($w)"}' > "$QLOG.list"
  run "$SUBJECT_TRIAGE" canary retire
  assert_success; assert_output ''
  [ ! -e "$QLOG" ] || fail "cancelled: $(cat "$QLOG")"
  # Retro neither retires nor queues a canary: the top-up does both, so an earlier week's item never holds a floor slot.
  rm -f "$QLOG"
  jq -nc --arg o "$old" '{slug: "c-old", from: "canary", title: "check(canary): greet \($o)"}' > "$QLOG.list"
  run "$SUBJECT_TRIAGE" retro
  refute_output --partial 'canary:'
  [ ! -s "$QLOG.slugs" ] || fail "retro queued: $(cat "$QLOG.slugs")"
  [ ! -e "$QLOG" ] || fail "retro cancelled: $(cat "$QLOG")"
  run "$SUBJECT_TRIAGE" canary queue --max 1
  assert_output --partial "canary: retired 1 queued item(s) of an earlier week than $week"
  assert_equal "$(cat "$QLOG")" "drop c-old --why canary: superseded by the $week set"
  # An unreadable queue is said, never read as nothing to retire.
  BENCH_CANARY_QUEUE_CMD=false run "$SUBJECT_TRIAGE" canary retire
  assert_failure
  assert_output --partial 'the queue is unreadable'
}

@test "canary lanes: queue --harness makes a lane of its own beside the weekly claude one, carrying agent and model" {
  canary_fixture
  week=$(date -d "@$T0" +%Gw%V)
  run "$SUBJECT_TRIAGE" canary queue --harness codex --model sol
  assert_success
  assert_output "fleet-bench: canary: 1 queued, 0 already queued for $week (codex/sol)"
  assert_equal "$(jq -c '[.slug, .agent, .model]' "$CQ/canary-greet-$week-codex-sol.json")" "[\"canary-greet-$week-codex-sol\",\"codex\",\"sol\"]"
  run "$SUBJECT_TRIAGE" canary queue --harness codex --model sol
  assert_output "fleet-bench: canary: 0 queued, 1 already queued for $week (codex/sol)"
  # The claude lane is not held by the codex one, and keeps its slug and agent.
  run "$SUBJECT_TRIAGE" canary queue
  assert_output "fleet-bench: canary: 1 queued, 0 already queued for $week"
  assert_equal "$(jq -c '[.agent, .model]' "$CQ/canary-greet-$week.json")" '["claude",null]'
  run grep -c -- --agent "$CQ/add.log"
  assert_output 1
  grep -q 'in any other harness, end the session' "$CQ/add.log"
  # Every lane queues at low, a Claude one too: a canary is a check, never high work (ar-4349).
  run "$SUBJECT_TRIAGE" canary queue --harness claude --model haiku --effort max
  assert_success
  assert_equal "$(jq -r .priority "$CQ/canary-greet-$week-codex-sol.json")" low
  assert_equal "$(jq -r .priority "$CQ/canary-greet-$week.json")" low
  assert_equal "$(jq -r .priority "$CQ/canary-greet-$week-haiku-ma.json")" low
  # A long id still fits: agent-queue cuts slugs at 40, so the id is shortened, ends in a hash of the
  # whole id, and the lane is kept whole.
  jq '.id = "dispatch-requested-night"' "$BENCH_CANARY_DIR/greet.json" > "$BENCH_CANARY_DIR/long.json"
  run "$SUBJECT_TRIAGE" canary queue --harness codex --model gpt-5.6-sol
  assert_success
  assert_output "fleet-bench: canary: 2 queued, 0 already queued for $week (codex/gpt-5.6-sol)"
  long="canary-di-$(printf dispatch-requested-night | sha1sum | cut -c1-4)-$week-codex-gpt-5-6-sol"
  assert_equal "${#long}" 40
  assert_equal "$(jq -r .model "$CQ/$long.json")" gpt-5.6-sol
  grep -q "fleet-dispatch canary-close $long" "$CQ/add.log"
  run "$SUBJECT_TRIAGE" canary queue --harness codex --model gpt-5.6-sol
  assert_output "fleet-bench: canary: 0 queued, 2 already queued for $week (codex/gpt-5.6-sol)"
  # Two ids that shorten to one prefix keep two slugs: in 2026w47 dispatch-load-hold and
  # dispatch-requested-night both cut to "dispatch" on the go lane, which refused the whole lane each pass.
  jq '.id = "dispatch-requested-day"' "$BENCH_CANARY_DIR/greet.json" > "$BENCH_CANARY_DIR/long2.json"
  run "$SUBJECT_TRIAGE" canary queue --harness codex --model gpt-5.6-sol
  assert_success
  assert_output "fleet-bench: canary: 1 queued, 2 already queued for $week (codex/gpt-5.6-sol)"
  long2="canary-di-$(printf dispatch-requested-day | sha1sum | cut -c1-4)-$week-codex-gpt-5-6-sol"
  [ "$long2" != "$long" ] && [ -f "$CQ/$long2.json" ] || fail "no item of its own: $(ls "$CQ")"
  # An item is known by its title, whatever its slug was cut to: one queued under an older slug is not queued twice.
  rm "$CQ/$long2.json"
  jq -n --arg w "$week" '{slug: "canary-dispatch-old-slug", title: "check(canary): dispatch-requested-day \($w) codex/gpt-5.6-sol"}' > "$CQ/canary-dispatch-old-slug.json"
  run "$SUBJECT_TRIAGE" canary queue --harness codex --model gpt-5.6-sol
  assert_output "fleet-bench: canary: 0 queued, 3 already queued for $week (codex/gpt-5.6-sol)"
  # A lane that leaves the id 4 to 6 letters names it by the hash alone, rather than refusing the lane.
  run "$SUBJECT_TRIAGE" canary queue --harness codex --model gpt-5.6-sol --effort high
  assert_success
  assert_output "fleet-bench: canary: 3 queued, 0 already queued for $week (codex/gpt-5.6-sol@high)"
  tiny="canary-$(printf greet | sha1sum | cut -c1-4)-$week-codex-gpt-5-6-sol-hi"
  assert_equal "${#tiny}" 40
  [ -f "$CQ/$tiny.json" ] || fail "no $tiny: $(ls "$CQ")"
  rm "$CQ"/*-codex-gpt-5-6-sol-hi.json
  # Negative control: an unreadable queue queues nothing, never every task again.
  BENCH_CANARY_QUEUE_CMD=false run "$SUBJECT_TRIAGE" canary queue --harness codex --model gpt-5.6-sol
  assert_failure 1
  assert_output --partial 'the queue is unreadable'
  rm "$BENCH_CANARY_DIR/long2.json" "$CQ/canary-dispatch-old-slug.json"
  # An effort is a lane of its own: its slug ends in the effort's first two letters, and the item carries it.
  rm "$BENCH_CANARY_DIR/long.json"
  run "$SUBJECT_TRIAGE" canary queue --harness codex --model sol --effort high
  assert_success
  assert_output "fleet-bench: canary: 1 queued, 0 already queued for $week (codex/sol@high)"
  assert_equal "$(jq -c '[.agent, .model, .effort]' "$CQ/canary-greet-$week-codex-sol-hi.json")" '["codex","sol","high"]'
  grep -q 'codex/sol@high' "$CQ/add.log"
  run "$SUBJECT_TRIAGE" canary queue --harness codex --effort high
  assert_failure 2
  # A claude lane with a model and no effort would score as the claude baseline itself.
  run "$SUBJECT_TRIAGE" canary queue --harness claude --model haiku
  assert_failure 2
  assert_output --partial "a claude lane needs --effort"
  run "$SUBJECT_TRIAGE" canary queue --model sol
  assert_failure 2
  run "$SUBJECT_TRIAGE" canary queue --bogus
  assert_failure 2
}

@test "canary lanes: a harness with a projects allowlist queues only those projects' tasks, and one whose list is malformed queues none" {
  canary_fixture
  week=$(date -d "@$T0" +%Gw%V)
  export BENCH_HARNESSES="$SANDBOX/harnesses.json"
  jq '.id = "pub" | .project = "dotfiles"' "$BENCH_CANARY_DIR/greet.json" > "$BENCH_CANARY_DIR/pub.json"
  echo '{"harnesses":{"ocfree":{"source":"ocfree","projects":["dotfiles"]}}}' > "$BENCH_HARNESSES"
  run "$SUBJECT_TRIAGE" canary queue --harness ocfree --model beam
  assert_success
  assert_output "fleet-bench: canary: 1 queued, 0 already queued, 1 outside ocfree's projects for $week (ocfree/beam)"
  [ -f "$CQ/canary-pub-$week-ocfree-beam.json" ]
  [ ! -f "$CQ/canary-greet-$week-ocfree-beam.json" ] || fail "a private-project canary was queued on ocfree"
  # The claude lane is never held by a list.
  run "$SUBJECT_TRIAGE" canary queue
  assert_output "fleet-bench: canary: 2 queued, 0 already queued for $week"
  # A harness the map does not have is not filtered here: fleet-dispatch refuses it at start.
  run "$SUBJECT_TRIAGE" canary queue --harness ghost --model x
  assert_output "fleet-bench: canary: 2 queued, 0 already queued for $week (ghost/x)"
  # A malformed list queues nothing (fail closed), and says why.
  echo '{"harnesses":{"ocfree":{"source":"ocfree","projects":"dotfiles"}}}' > "$BENCH_HARNESSES"
  run "$SUBJECT_TRIAGE" canary queue --harness ocfree --model longcat
  assert_failure 1
  assert_output --partial 'queues nothing: its projects in'
  [ -z "$(ls "$CQ" | grep -e '-longcat')" ] || fail "a lane whose list cannot be read queued a canary"
}

@test "canary lanes: --task and --pts queue only the named tasks and sizes of a lane, and need a lane" {
  canary_fixture
  week=$(date -d "@$T0" +%Gw%V)
  jq '.id = "small" | .pts = 1' "$BENCH_CANARY_DIR/greet.json" > "$BENCH_CANARY_DIR/small.json"
  jq '.id = "big" | .pts = 3' "$BENCH_CANARY_DIR/greet.json" > "$BENCH_CANARY_DIR/big.json"
  run "$SUBJECT_TRIAGE" canary queue --harness codex --model sol --pts 2,3
  assert_success
  assert_output "fleet-bench: canary: 2 queued, 0 already queued for $week (codex/sol)"
  [ ! -f "$CQ/canary-small-$week-codex-sol.json" ] || fail "a 1-point task was queued by --pts 2,3"
  [ -f "$CQ/canary-big-$week-codex-sol.json" ]
  # A named id is queued whatever its size alone; with --pts the two filters intersect.
  run "$SUBJECT_TRIAGE" canary queue --harness codex --model sol --task small
  assert_output "fleet-bench: canary: 1 queued, 0 already queued for $week (codex/sol)"
  [ -f "$CQ/canary-small-$week-codex-sol.json" ]
  run "$SUBJECT_TRIAGE" canary queue --harness codex --model sol --task greet,big --pts 3
  assert_output "fleet-bench: canary: 0 queued, 1 already queued for $week (codex/sol)"
  # An unknown id, a bad size and a filter with no lane are refused, never read as "all".
  run "$SUBJECT_TRIAGE" canary queue --harness codex --model sol --task ghost
  assert_failure 2
  run "$SUBJECT_TRIAGE" canary queue --harness codex --model sol --pts two
  assert_failure 2
  for bad in , ' ' ../x 'a/b'; do
    run "$SUBJECT_TRIAGE" canary queue --harness codex --model sol --task "$bad"
    assert_failure 2
  done
  run "$SUBJECT_TRIAGE" canary queue --harness codex --model sol --pts 9
  assert_failure 2
  assert_output --partial 'no task matches --pts 9'
  run "$SUBJECT_TRIAGE" canary queue --pts 2
  assert_failure 2
  assert_output --partial 'need --harness'
}

@test "canary lanes: a harness in its own lane sandbox gets a brief of the task alone and the item's canary id; fleet-dispatch runs the steps" {
  canary_fixture
  week=$(date -d "@$T0" +%Gw%V)
  export BENCH_HARNESSES="$SANDBOX/harnesses.json"
  jq '.id = "pub" | .project = "dotfiles"' "$BENCH_CANARY_DIR/greet.json" > "$BENCH_CANARY_DIR/pub.json"
  echo '{"harnesses":{"ocfree":{"source":"ocfree","projects":["dotfiles"],"sandbox":"ocfree"}}}' > "$BENCH_HARNESSES"
  run "$SUBJECT_TRIAGE" canary queue --harness ocfree --model beam
  assert_success
  f="$CQ/canary-pub-$week-ocfree-beam.json"
  assert_equal "$(jq -c '[.canary, .model]' "$f")" '["pub","beam"]'
  run cat "$CQ/add.log"
  assert_output --partial 'Your shell sees this worktree and nothing else of the machine.'
  refute_output --partial 'fleet-bench canary start'
  refute_output --partial 'agent-queue move'
  # Control: the same lane unsandboxed carries the steps itself and no canary id.
  rm "$f" "$CQ/add.log"
  echo '{"harnesses":{"ocfree":{"source":"ocfree","projects":["dotfiles"]}}}' > "$BENCH_HARNESSES"
  run "$SUBJECT_TRIAGE" canary queue --harness ocfree --model beam
  assert_equal "$(jq -r '.canary // "none"' "$f")" none
  run cat "$CQ/add.log"
  assert_output --partial 'fleet-bench canary start pub'
}

@test "canary lanes: queue --max tops up each lane in canary-lanes whose source has room, and says why it skips one with no room or no source" {
  kpi_setup; kpi_fixture; canary_fixture
  week=$(date -d "@$T0" +%Gw%V)
  export BENCH_CANARY_LANES="$SANDBOX/canary-lanes" BENCH_HARNESSES="$SANDBOX/harnesses.json" BENCH_ROOM_CMD=room-stub
  printf '# lanes\ncodex sol\ncodex sol high\ncodex sol higher\n\nopencode-go glm\nghost x' > "$BENCH_CANARY_LANES"   # no final newline: the last lane still reads
  echo '{"harnesses":{"codex":{"source":"codex"},"opencode-go":{"source":"go"}}}' > "$BENCH_HARNESSES"
  printf '#!/usr/bin/env bash\necho "$2" >> "%s"\n[ "$2" = codex ] && { echo "codex: room"; exit 0; }\necho "$2: past its pace line"; exit 1\n' "$SANDBOX/room.log" > "$SANDBOX/bin/room-stub"
  chmod +x "$SANDBOX/bin/room-stub"
  run "$SUBJECT_TRIAGE" canary queue --max 9
  assert_success
  assert_line "fleet-bench: canary: 1 queued for $week"
  assert_line "fleet-bench: canary: 1 queued for $week (codex/sol)"
  assert_line "fleet-bench: canary: 1 queued for $week (codex/sol@high)"
  assert_line "fleet-bench: canary: codex/sol@higher not queued, its slug is codex/sol@high's"
  assert_line "fleet-bench: canary: opencode-go/glm not queued, go: past its pace line"
  assert_line --partial "fleet-bench: canary: ghost/x not queued, ghost has no source"
  [ -f "$CQ/canary-greet-$week-codex-sol.json" ]
  assert_equal "$(jq -r .effort "$CQ/canary-greet-$week-codex-sol-hi.json")" high
  [ ! -f "$CQ/canary-greet-$week-opencode-go-glm.json" ]
  assert_equal "$(tr '\n' ' ' < "$SANDBOX/room.log")" 'codex codex go '
  # no lanes file: the top-up queues the claude lane alone
  rm "$BENCH_CANARY_LANES" "$CQ"/*.json
  run "$SUBJECT_TRIAGE" canary queue --max 9
  assert_success
  refute_output --partial 'codex/sol'
  [ -f "$CQ/canary-greet-$week.json" ]
}

@test "canary lanes: a lane's room check names its model's gateway route, so a spent route queues nothing though its source has room (ar-4601)" {
  kpi_setup; kpi_fixture; canary_fixture
  week=$(date -d "@$T0" +%Gw%V)
  export BENCH_CANARY_LANES="$SANDBOX/canary-lanes" BENCH_HARNESSES="$SANDBOX/harnesses.json" BENCH_ROOM_CMD=room-stub
  printf 'ocfree beam
opencode-go glm
' > "$BENCH_CANARY_LANES"
  echo '{"harnesses":{"ocfree":{"source":"ocfree","launcher":"opencode","models":{"beam":"litellm/beam-free"}},"opencode-go":{"source":"go","launcher":"opencode","models":{"glm":"litellm/glm-go"}}}}' > "$BENCH_HARNESSES"
  printf '#!/usr/bin/env bash
echo "$*" >> "%s"
[ "${4:-}" = beam-free ] && { echo "ocfree: route beam-free answers 429"; exit 1; }
echo "$2: room"; exit 0
' "$SANDBOX/room.log" > "$SANDBOX/bin/room-stub"
  chmod +x "$SANDBOX/bin/room-stub"
  run "$SUBJECT_TRIAGE" canary queue --max 9
  assert_success
  assert_line "fleet-bench: canary: ocfree/beam not queued, ocfree: route beam-free answers 429"
  [ ! -f "$CQ/canary-greet-$week-ocfree-beam.json" ]
  [ -f "$CQ/canary-greet-$week-opencode-go-glm.json" ]
  assert_equal "$(tr '\n' '|' < "$SANDBOX/room.log")" '--source ocfree --model beam-free|--source go --model glm-go|'
}

@test "canary lanes: a lane whose source a provider hold holds queues nothing, though it has room, so a canary sent back to its lane is not queued again while the hold stands (ar-4554)" {
  kpi_setup; kpi_fixture; canary_fixture
  week=$(date -d "@$T0" +%Gw%V)
  export BENCH_CANARY_LANES="$SANDBOX/canary-lanes" BENCH_HARNESSES="$SANDBOX/harnesses.json" BENCH_ROOM_CMD=true
  printf 'agy-claude sonnet\ncodex sol\n' > "$BENCH_CANARY_LANES"
  echo '{"harnesses":{"agy-claude":{"source":"agy-3p"},"codex":{"source":"codex"}}}' > "$BENCH_HARNESSES"
  printf '#!/usr/bin/env bash\necho x >> "%s"\necho '"'"'{"agy-3p":"a run on agy-3p ended on a provider refusal"}'"'"'\n' "$SANDBOX/holds.log" > "$SANDBOX/bin/holds-stub"
  chmod +x "$SANDBOX/bin/holds-stub"
  BENCH_HOLDS_CMD=holds-stub run "$SUBJECT_TRIAGE" canary queue --max 9
  assert_success
  assert_line "fleet-bench: canary: agy-claude/sonnet not queued, agy-3p: a run on agy-3p ended on a provider refusal"
  [ ! -f "$CQ/canary-greet-$week-agy-claude-sonnet.json" ]
  [ -f "$CQ/canary-greet-$week-codex-sol.json" ]
  assert_equal "$(wc -l < "$SANDBOX/holds.log")" 1   # read once a top-up, not once a lane
  # negative control: no hold stands (an unreadable holds read counts as none), so the lane queues
  rm "$CQ"/*.json
  BENCH_HOLDS_CMD=false run "$SUBJECT_TRIAGE" canary queue --max 9
  assert_success
  [ -f "$CQ/canary-greet-$week-agy-claude-sonnet.json" ]
}

@test "canary top-up: --max N queues at most N, one task a lane a round, so lanes run together; a rerun queues the rest and a full week queues nothing" {
  kpi_setup; kpi_fixture; canary_fixture
  week=$(date -d "@$T0" +%Gw%V)
  jq '.id = "greet2" | .task = "fix(greet): say hello twice"' "$BENCH_CANARY_DIR/greet.json" > "$BENCH_CANARY_DIR/greet2.json"
  export BENCH_CANARY_LANES="$SANDBOX/canary-lanes" BENCH_HARNESSES="$SANDBOX/harnesses.json" BENCH_ROOM_CMD=room-stub
  printf 'codex sol\n' > "$BENCH_CANARY_LANES"
  echo '{"harnesses":{"codex":{"source":"codex"}}}' > "$BENCH_HARNESSES"
  printf '#!/usr/bin/env bash\necho room\n' > "$SANDBOX/bin/room-stub"; chmod +x "$SANDBOX/bin/room-stub"
  run "$SUBJECT_TRIAGE" canary queue --max 2
  assert_success
  assert_line "fleet-bench: canary: 1 queued for $week"
  assert_line "fleet-bench: canary: 1 queued for $week (codex/sol)"
  assert_equal "$(ls "$CQ"/*.json | wc -l)" 2
  # Negative control: the claude baseline lane alone would have taken both of the two.
  [ ! -f "$CQ/canary-greet2-$week.json" ]
  run "$SUBJECT_TRIAGE" canary queue --max 9
  assert_success
  assert_equal "$(ls "$CQ"/*.json | wc -l)" 4
  run "$SUBJECT_TRIAGE" canary queue --max 9
  assert_success; assert_output ''
  assert_equal "$(ls "$CQ"/*.json | wc -l)" 4
  # A lane with --max stops at it; --max alone needs a whole number.
  rm "$CQ"/*.json
  run "$SUBJECT_TRIAGE" canary queue --harness codex --model sol --max 1
  assert_success
  assert_equal "$(ls "$CQ"/*.json | wc -l)" 1
  run "$SUBJECT_TRIAGE" canary queue --max 0
  assert_failure 2
  run "$SUBJECT_TRIAGE" canary queue --max two
  assert_failure 2
}

@test "canary lanes: a claude lane needs no source, is topped up while a Claude account has room and skipped while none has" {
  kpi_setup; kpi_fixture; canary_fixture
  week=$(date -d "@$T0" +%Gw%V)
  export BENCH_CANARY_LANES="$SANDBOX/canary-lanes" BENCH_HARNESSES="$SANDBOX/harnesses.json" BENCH_ROOM_CMD=room-stub
  printf 'claude haiku max\n' > "$BENCH_CANARY_LANES"
  echo '{"harnesses":{}}' > "$BENCH_HARNESSES"
  # Room for any account is asked with no --source; ROOM is what the stub says this run.
  printf '#!/usr/bin/env bash\necho "room $*" >> "%s"\n[ "$ROOM" = yes ] && { echo /home/u/.claude; exit 0; }\necho "every account is past its pace line" >&2; exit 1\n' "$SANDBOX/room.log" > "$SANDBOX/bin/room-stub"
  chmod +x "$SANDBOX/bin/room-stub"
  ROOM=no run "$SUBJECT_TRIAGE" canary queue --max 9
  assert_success
  assert_line "fleet-bench: canary: claude/haiku@max not queued, no Claude account has room: every account is past its pace line"
  [ ! -f "$CQ/canary-greet-$week-haiku-ma.json" ]
  ROOM=yes run "$SUBJECT_TRIAGE" canary queue --max 9
  assert_success
  assert_line "fleet-bench: canary: 1 queued for $week (claude/haiku@max)"
  # The slug names the model alone, so the id keeps letters to tell tasks apart; the item pins all three.
  assert_equal "$(jq -c '[.agent, .model, .effort]' "$CQ/canary-greet-$week-haiku-ma.json")" '["claude","haiku","max"]'
  assert_equal "$(sort -u "$SANDBOX/room.log")" 'room '
}

@test "canary lanes: score takes harness, model and session from the queue item; one lane scores once, another lane on the same task and week is its own run" {
  canary_fixture
  git -C "$CREPO" worktree add -q --detach "$SANDBOX/wt" "$CBASE"
  cd "$SANDBOX/wt"; echo 'echo hello' > greet.sh
  jq -n '{slug: "cx", agent: "codex", model: "sol", sessions: "claude-claimer cx-thread"}' > "$CQ/cx.json"
  # A Claude id leaking in from the launching shell is not the codex session's.
  CLAUDE_CODE_SESSION_ID=leak AGENT_QUEUE_ITEM=cx run "$SUBJECT" canary score greet
  assert_success
  CODEX_THREAD_ID=cx-own AGENT_QUEUE_ITEM=cx run "$SUBJECT" canary score greet
  assert_failure 3
  jq -n '{slug: "cx2", agent: "codex", model: "sol"}' > "$CQ/cx2.json"
  # Each score puts the tree back at base, so each lane's run redoes the edit.
  echo 'echo hello' > greet.sh
  CODEX_THREAD_ID=cx-own AGENT_QUEUE_ITEM=cx2 run "$SUBJECT" canary score greet
  assert_success
  echo 'echo hello' > greet.sh
  CLAUDE_CODE_SESSION_ID=cl1 AGENT_QUEUE_ITEM=cl run "$SUBJECT" canary score greet
  assert_success
  jq -n '{slug: "cx3", agent: "codex", model: "sol", effort: "high"}' > "$CQ/cx3.json"
  echo 'echo hello' > greet.sh
  CODEX_THREAD_ID=cx-hi AGENT_QUEUE_ITEM=cx3 run "$SUBJECT" canary score greet
  assert_success
  run jq -c '[.run, .session_id, .harness, .model, .effort, .pass]' "$FLEET_BENCH_DIR/canary.jsonl"
  assert_output $'["cx","cx-thread","codex","sol",null,true]\n["cx2","cx-own","codex","sol",null,true]\n["cl","cl1","claude","opus",null,true]\n["cx3","cx-hi","codex","sol","high",true]'
  # Each effort is its own lane in the comparison.
  run "$SUBJECT" canary list --by harness,model --json
  assert_success
  run jq -sc 'map([.harness, .model, .effort, .runs])' <<<"$output"
  assert_output '[["claude","opus",null,1],["codex","sol",null,2],["codex","sol","high",1]]'
  run "$SUBJECT" canary list --by harness,model
  assert_line --partial $'codex/sol@high\t1 runs'
}

@test "canary lanes: list --by harness,model compares lanes on outcome rows and with claude on their shared tasks, and the canary_ KPIs read the claude lane alone" {
  kpi_setup; kpi_fixture; canary_fixture
  out_row game '{session_id: "c1", project: "game", updated_epoch: ($t - 86400), cost_usd: 3, duration_s: 600, activity: {api_messages: 40}}'
  out_row game '{session_id: "x1", project: "game", updated_epoch: ($t - 86400), duration_s: 1200, tokens_total: 3000000, activity: {api_messages: 90}}'
  jq -cn --argjson t "$T0" '{epoch: ($t - 86000), run: "a", id: "greet", session_id: "c1", pass: true},
    {epoch: ($t - 86000), run: "b", id: "greet", session_id: "x1", harness: "codex", model: "sol", pass: false},
    {epoch: ($t - 86000), run: "c", id: "greet", session_id: "x9", harness: "codex", model: "sol", pass: true},
    {epoch: ($t - 86000), run: "d", id: "solo", session_id: "x8", harness: "codex", model: "sol", pass: true},
    {epoch: ($t - 86000), run: "h", id: "greet", session_id: "hk", harness: "claude", model: "haiku", effort: "max", pass: true},
    {epoch: ($t - 2592000), run: "e", id: "wk", pass: false}, {epoch: ($t - 2592000), run: "f", id: "wk", pass: false},
    {epoch: ($t - 2592000), run: "g", id: "wk", harness: "codex", model: "sol", pass: true}' > "$FLEET_BENCH_DIR/canary.jsonl"
  run "$SUBJECT" canary list --by harness,model --json
  assert_success
  # same: codex's "solo" has no claude run beside it, so greet and wk compare, each task weighing one:
  # codex (1/2 + 1/1) / 2 = 0.75, claude (1/1 + 0/2) / 2 = 0.5, where claude's three runs would read 0.333
  assert_output $'{"harness":"claude","model":null,"effort":null,"runs":3,"not_run":0,"instrument":0,"tasks":2,"pass_rate":0.333,"pass_ci":{"lo":0.06,"hi":0.79},"same_tasks":null,"pass_rate_same":null,"pass_same_ci":null,"claude_pass_rate_same":null,"claude_same_ci":null,"vs_claude":null,"joined":1,"min_per_run":10,"turns_per_run":40,"cost_per_run":3,"tokens_per_run":null}\n{"harness":"claude","model":"haiku","effort":"max","runs":1,"not_run":0,"instrument":0,"tasks":1,"pass_rate":1,"pass_ci":{"lo":0.21,"hi":1},"same_tasks":1,"pass_rate_same":1,"pass_same_ci":{"lo":0.21,"hi":1},"claude_pass_rate_same":1,"claude_same_ci":{"lo":0.21,"hi":1},"vs_claude":"overlap","joined":0,"min_per_run":null,"turns_per_run":null,"cost_per_run":null,"tokens_per_run":null}\n{"harness":"codex","model":"sol","effort":null,"runs":4,"not_run":0,"instrument":0,"tasks":3,"pass_rate":0.75,"pass_ci":{"lo":0.3,"hi":0.95},"same_tasks":2,"pass_rate_same":0.75,"pass_same_ci":{"lo":0.2,"hi":0.97},"claude_pass_rate_same":0.5,"claude_same_ci":{"lo":0.09,"hi":0.91},"vs_claude":"overlap","joined":1,"min_per_run":20,"turns_per_run":90,"cost_per_run":null,"tokens_per_run":3000000}'
  run "$SUBJECT" canary list --by harness,model
  assert_line --index 0 $'claude/-\t3 runs\t2 tasks\tpass 0.333 (0.06-0.79, n 3)\t1 joined\t10 min\t40 turns\t$3\t- tokens'
  assert_line --index 2 $'codex/sol\t4 runs\t3 tasks\tpass 0.75 (0.3-0.95, n 4)\tsame 2: pass 0.75 (0.2-0.97, n 2) vs claude 0.5 (0.09-0.91, n 2), overlap\t1 joined\t20 min\t90 turns\t$-\t3000000 tokens'
  run "$SUBJECT" canary list --by model
  assert_failure 2
  # By version: a lane splits by the Claude Code version each run recorded; a run from before score recorded it is cc -.
  cp "$FLEET_BENCH_DIR/canary.jsonl" "$SANDBOX/canary.nover"
  jq -cn --argjson t "$T0" '{epoch: ($t - 86000), run: "v1", id: "greet", session_id: "hv1", harness: "claude", model: "haiku", effort: "max", pass: false, cc_version: "2.1.357"}' >> "$FLEET_BENCH_DIR/canary.jsonl"
  run "$SUBJECT" canary list --by harness,model,version --json
  assert_success
  run jq -sc 'map([.model, .cc_version, .runs])' <<<"$output"
  assert_output '[[null,null,3],["haiku",null,1],["haiku","2.1.357",1],["sol",null,4]]'
  run "$SUBJECT" canary list --by harness,model,version
  assert_line --index 0 --partial $'claude/-\tcc -\t3 runs'
  assert_line --index 2 --partial $'claude/haiku@max\tcc 2.1.357\t1 runs'
  mv "$SANDBOX/canary.nover" "$FLEET_BENCH_DIR/canary.jsonl"
  # By size: each lane splits by its tasks' pts, read from the task files; a score whose task file is
  # gone (solo, wk) or that names none has pts null. Same-task stays inside the size: codex at 5 pts shares big with claude.
  jq '.id = "big" | .pts = 5' "$BENCH_CANARY_DIR/greet.json" > "$BENCH_CANARY_DIR/big.json"
  cp "$FLEET_BENCH_DIR/canary.jsonl" "$SANDBOX/canary.before"
  jq -cn --argjson t "$T0" '{epoch: ($t - 86000), run: "i", id: "big", session_id: "c2", pass: false},
    {epoch: ($t - 86000), run: "j", id: "big", session_id: "x2", harness: "codex", model: "sol", pass: true},
    {epoch: ($t - 86000), run: "k", session_id: "x3", harness: "codex", model: "sol", pass: false}' >> "$FLEET_BENCH_DIR/canary.jsonl"
  run "$SUBJECT" canary list --by harness,model,pts --json
  assert_success
  run jq -sc 'map([.harness, .model, .pts, .runs, .same_tasks, .pass_rate_same, .claude_pass_rate_same])' <<<"$output"
  assert_output '[["claude",null,null,2,null,null,null],["claude",null,2,1,null,null,null],["claude",null,5,1,null,null,null],["claude","haiku",2,1,1,1,1],["codex","sol",null,3,1,1,0],["codex","sol",2,2,1,0.5,1],["codex","sol",5,1,1,1,0]]'
  run "$SUBJECT" canary list --by harness,model,pts
  assert_line --partial $'codex/sol\t5 pts\t1 runs'
  # A task file without its size is not a task.
  jq 'del(.pts)' "$BENCH_CANARY_DIR/greet.json" > "$BENCH_CANARY_DIR/nopts.json"
  run "$SUBJECT" canary list --by harness,model,pts
  assert_failure 2
  assert_output --partial 'is not a task (id, project, base, merge or oracle.script with oracle.answer, task, pts,'
  rm "$BENCH_CANARY_DIR/big.json" "$BENCH_CANARY_DIR/nopts.json"
  mv "$SANDBOX/canary.before" "$FLEET_BENCH_DIR/canary.jsonl"
  # Both codex sessions leave the human KPIs too (an eval is not work), but only the claude baseline scores canary_:
  # the haiku lane pins an effort, so it is a lane beside claude, not a claude run; so is a claude run on a context
  # condition, whose failed run moves no canary_ KPI and lists as a lane of its own.
  jq -cn --argjson t "$T0" '{epoch: ($t - 86000), run: "m", id: "greet", session_id: "c9", context: "minimal", pass: false}' >> "$FLEET_BENCH_DIR/canary.jsonl"
  run "$SUBJECT" canary list --by harness,model
  assert_line --partial $'claude/-#minimal\t'
  run "$SUBJECT" kpi --json
  run jq -c '[.sessions["7d"], .canary_runs["7d"], .canary_pass_rate["7d"], .canary_cost_per_task["7d"]]' <<<"$output"
  assert_output '[1,1,1,3]'
}

@test "canary score: an item whose first run scored not run scores again when it is queued again; a run that scored is refused a second score" {
  kpi_setup; kpi_fixture; canary_fixture
  git -C "$CREPO" worktree add -q --detach "$SANDBOX/wt" "$CBASE"
  cd "$SANDBOX/wt"
  jq -n '{slug: "q1", agent: "go", model: "glm", sessions: "ses_q1", end_reason: "timeout"}' > "$CQ/q1.json"
  AGENT_QUEUE_ITEM=q1 run "$SUBJECT" canary score greet
  assert_output --partial 'canary greet: not run (the session ended: timeout)'
  # The item runs again and ends in the model: its score is taken, not refused as already scored.
  jq -n '{slug: "q1", agent: "go", model: "glm", sessions: "ses_q1 ses_q1b", end_reason: "stopped"}' > "$CQ/q1.json"
  echo 'echo hello' > greet.sh
  AGENT_QUEUE_ITEM=q1 run "$SUBJECT" canary score greet
  assert_success
  assert_output --partial 'canary greet: pass (exit 0)'
  # Negative control: a run that scored is scored once.
  AGENT_QUEUE_ITEM=q1 run "$SUBJECT" canary score greet
  assert_failure 3
  assert_output --partial 'q1 is already scored'
  run jq -c '[.run, .pass]' "$FLEET_BENCH_DIR/canary.jsonl"
  assert_output $'["q1",null]\n["q1",true]'
}

@test "canary score: the row records the item's end_reason; a provider, timeout or other unrated end scores not run, out of list, lanes and the KPI pass rate" {
  kpi_setup; kpi_fixture; canary_fixture
  git -C "$CREPO" worktree add -q --detach "$SANDBOX/wt" "$CBASE"
  cd "$SANDBOX/wt"
  for s in g1:provider g2:timeout g3:stopped g4:none g5:; do
    jq -n --arg s "${s%%:*}" --arg e "${s#*:}" '{slug: $s, agent: "go", model: "glm", sessions: "ses_\($s)"} + (if $e == "" or $e == "none" then {} else {end_reason: $e} end)' > "$CQ/${s%%:*}.json"
  done
  # A provider refusal with no diff is not run, not a fail, though the oracle failed.
  AGENT_QUEUE_ITEM=g1 run "$SUBJECT" canary score greet
  assert_success
  assert_output --partial 'canary greet: not run (the session ended: provider) (exit 1)'
  # A timeout is not run even when the tree it left would pass.
  echo 'echo hello' > greet.sh
  AGENT_QUEUE_ITEM=g2 run "$SUBJECT" canary score greet
  assert_output --partial 'canary greet: not run (the session ended: timeout) (exit 0)'
  # Negative control: a model that finished its turn (stopped) and failed is a fail, its end kept.
  AGENT_QUEUE_ITEM=g3 run "$SUBJECT" canary score greet
  assert_output --partial 'canary greet: fail (exit 1)'
  # An item with no end_reason is said (the record had nothing) and scores on the oracle alone.
  echo 'echo hello' > greet.sh
  AGENT_QUEUE_ITEM=g4 run "$SUBJECT" canary score greet
  assert_success
  assert_output --partial "the session's end is unknown"
  assert_output --partial 'canary greet: pass (exit 0)'
  # The end is the item's, so a flag for it is gone: there is one record.
  AGENT_QUEUE_ITEM=g5 run "$SUBJECT" canary score greet --end provider
  assert_failure 2
  run jq -c '[.run, .pass, .rc, .end_reason]' "$FLEET_BENCH_DIR/canary.jsonl"
  assert_output $'["g1",null,1,"provider"]\n["g2",null,0,"timeout"]\n["g3",false,1,"stopped"]\n["g4",true,0,null]'
  # Readers: the go lane rates on its two runs that ran; its two not run are counted apart.
  jq -cn --argjson t "$T0" '{epoch: ($t - 86000), run: "a", id: "greet", session_id: "c1", pass: true},
    {epoch: ($t - 85000), run: "b", id: "greet", session_id: "c2", pass: null, end_reason: "cut"},
    {epoch: ($t - 84000), run: "g1", id: "greet", harness: "go", model: "glm", pass: true},
    {epoch: ($t - 83000), run: "g2", id: "greet", harness: "go", model: "glm", pass: false, end_reason: "stopped"},
    {epoch: ($t - 82000), run: "g3", id: "greet", harness: "go", model: "glm", pass: null, end_reason: "provider"},
    {epoch: ($t - 81000), run: "g4", id: "greet", harness: "go", model: "glm", pass: null, end_reason: "timeout"}' > "$FLEET_BENCH_DIR/canary.jsonl"
  run "$SUBJECT" canary list --by harness,model --json
  assert_success
  run jq -sc 'map([.harness, .runs, .not_run, .pass_rate, .pass_rate_same, .claude_pass_rate_same])' <<<"$output"
  assert_output '[["claude",1,1,1,null,null],["go",2,2,0.5,0.5,1]]'
  run "$SUBJECT" canary list --by harness,model
  assert_line --partial $'go/glm\t2 runs (+2 not run)\t1 tasks\tpass 0.5'
  run "$SUBJECT" canary list
  assert_output $'greet\to/r#7\t6 runs\tg4: not run (timeout)\t2 pts'
  run "$SUBJECT" kpi --json
  run jq -c '[.canary_runs["7d"], .canary_pass_rate["7d"]]' <<<"$output"
  assert_output '[1,1]'
}

@test "canary score: a queue item's row records its harness and model, the launcher's own when the item has none yet; an item with no model is refused before the oracle runs; verdict reads the run's row" {
  kpi_setup; kpi_fixture; canary_fixture
  git -C "$CREPO" worktree add -q --detach "$SANDBOX/wt" "$CBASE"
  cd "$SANDBOX/wt"
  # A run that ended in seconds scores before the start records agent and model on its item: the tail's own are the row's.
  jq -n '{slug: "r1"}' > "$CQ/r1.json"
  echo 'echo hello' > greet.sh
  BENCH_CANARY_HARNESS=go BENCH_CANARY_MODEL=glm AGENT_QUEUE_ITEM=r1 run "$SUBJECT" canary score greet
  assert_success
  # Negative control: an item that names no model, with no launcher, is refused with the tree as the run left it.
  jq -n '{slug: "r2", agent: "go"}' > "$CQ/r2.json"
  echo 'echo hello' > greet.sh
  AGENT_QUEUE_ITEM=r2 run "$SUBJECT" canary score greet
  assert_failure 1
  assert_output --partial 'r2 records no model'
  assert_equal "$(cat greet.sh)" 'echo hello'
  run jq -c '[.run, .harness, .model]' "$FLEET_BENCH_DIR/canary.jsonl"
  assert_output '["r1","go","glm"]'
  # Once the item has a model the same run scores.
  jq -n '{slug: "r2", agent: "go", model: "kimi"}' > "$CQ/r2.json"
  AGENT_QUEUE_ITEM=r2 run "$SUBJECT" canary score greet
  assert_success
  # verdict: what the run came to, graded as every reader does; no row is a failure, not a pass.
  run "$SUBJECT" canary verdict r2
  assert_output pass
  jq -cn --argjson t "$T0" '{epoch: $t, run: "v-fail", id: "greet", harness: "go", model: "glm", rc: 1, pass: false},
    {epoch: $t, run: "v-nr", id: "greet", harness: "go", model: "glm", rc: 1, pass: null, end_reason: "provider"},
    {epoch: $t, run: "v-127", id: "greet", harness: "go", model: "glm", rc: 127, pass: false}' >> "$FLEET_BENCH_DIR/canary.jsonl"
  run "$SUBJECT" canary verdict v-fail; assert_output fail
  run "$SUBJECT" canary verdict v-nr; assert_output not-run
  run "$SUBJECT" canary verdict v-127; assert_output instrument
  run "$SUBJECT" canary verdict nope
  assert_failure 1
  assert_output --partial 'nope has no score'
}

@test "canary matrix: each kind by stack and each mode for one harness, from canary scores, its own items and its unclaimed sessions; unrated ends do not fail a cell" {
  kpi_setup; canary_fixture
  export BENCH_MATRIX="$SANDBOX/matrix.json" BENCH_DONE_ITEMS_CMD=done-stub ITEMS="$SANDBOX/done.jsonl"
  jq -n '{kinds: ["fix", "docs", "ci", "perf"], stacks: {shell: {projects: ["game"]}, rust: {projects: [], scopes: ["panel"]}},
    modes: ["oneshot", "ask-resume", "forgejo", "interactive", "fan-out", "lane-sandbox"],
    excluded: [{kind: "ci", why: "ci needs a runner"}, {mode: "lane-sandbox", why: "no sandbox profile"}, {kind: "release", why: "human-gated"},
      {kind: "editor", stack: "rust", why: "needs the editor"}]}' > "$BENCH_MATRIX"
  printf '#!/usr/bin/env bash\n[ "$1" = --keys ] && shift 2; [ "$1" = --since ] && echo "$2" > "%s.since" && cat "%s"\n' "$ITEMS" "$ITEMS" > "$SANDBOX/bin/done-stub"; chmod +x "$SANDBOX/bin/done-stub"
  mkdir -p "$SANDBOX/fj/.forgejo/workflows" "$FLEET_BENCH_DIR"; touch "$SANDBOX/fj/.forgejo/workflows/mirror-to-github.yml"
  jq --arg d "$SANDBOX/fj" '.paths[$d] = "fj"' "$BENCH_PROJECT_MAP" > "$BENCH_PROJECT_MAP.t" && mv "$BENCH_PROJECT_MAP.t" "$BENCH_PROJECT_MAP"
  # greet is fix(greet) on game: a codex pass proves fix/shell; claude's fail is another harness's.
  parses 'fix(greet): say hello' fix greet 'say hello'
  jq -cn --argjson t "$T0" '{epoch: ($t - 86000), run: "r1", id: "greet", harness: "codex", model: "sol", pass: true}, {epoch: ($t - 86000), run: "r2", id: "greet", pass: false},
    {epoch: ($t - 86000), run: "r3", id: "greet", harness: "codex", model: "sol", pass: null, end_reason: "provider"},   # not run: no fail
    {epoch: ($t - 40 * 86400), run: "r0", id: "greet", harness: "codex", model: "sol", pass: false}' > "$FLEET_BENCH_DIR/canary.jsonl"   # r0 is older than --days
  jq -cn '{slug: "a", agent: "codex", type: "docs", project: "game", mode: "oneshot", status: "failed", end_reason: "limit", finished: "2026-10-26"},
    {slug: "b", agent: "codex", title: "fix(panel): gaps", type: "fix", area: "panel", project: "other", mode: "oneshot", status: "failed", tags: "ask:q1=a", sessions: "x2", finished: "2026-10-26"},
    {slug: "c", title: "docs(panel): readme", type: "docs", area: "panel", project: "other", mode: "oneshot", status: "ok", finished: "2026-10-26"},
    {slug: "d", agent: "codex", type: "chore", project: "fj", mode: "oneshot", status: "ok", sessions: "x3", finished: "2026-10-27"},
    {slug: "e", agent: "codex", from: "canary", type: "perf", project: "game", status: "ok", finished: "2026-10-27"}' > "$ITEMS"
  # x2 is item b's session and spawned subagents; x5 no item claims and it merged; c9 is claude's.
  out_row game '{session_id: "x2", harness: "codex", updated: "2026-10-26T10:00:00Z", uses: {subagents: {explorer: 1}}}'
  out_row game '{session_id: "x5", harness: "codex", updated: "2026-10-26T10:00:00Z", prs_merged: 1}'
  out_row game '{session_id: "c9", harness: "claude", updated: "2026-10-26T10:00:00Z", prs_merged: 1}'
  run "$SUBJECT" canary matrix --json
  assert_success
  assert_equal "$(cat "$ITEMS.since")" 2026-09-28
  run jq -c '[.cells[] | [.kind, .stack, .status, .pass, .fail]]' <<<"$output"
  # docs/shell: item a hit its limit, which says nothing of the model, so the cell stays empty, not failing;
  # docs/rust: only claude touched it; perf: the canary item is counted by its score, not its item.
  assert_output '[["fix","shell","proven",1,0],["fix","rust","failing",0,1],["docs","shell","empty",0,0],["docs","rust","empty",0,0],["ci","shell","excluded",0,0],["ci","rust","excluded",0,0],["perf","shell","no work",0,0],["perf","rust","no work",0,0]]'
  run "$SUBJECT" canary matrix --json
  run jq -c '[.modes[] | [.mode, .status, .pass, .fail, .evidence]], .excluded' <<<"$output"
  assert_output $'[["oneshot","proven",1,1,"d"],["ask-resume","failing",0,1,"b"],["forgejo","proven",1,0,"d"],["interactive","proven",1,0,"x5"],["fan-out","failing",0,1,"b"],["lane-sandbox","excluded",0,0,null]]\n[{"mode":"lane-sandbox","why":"no sandbox profile"},{"kind":"release","why":"human-gated"},{"kind":"editor","stack":"rust","why":"needs the editor"}]'
  run "$SUBJECT" canary matrix
  assert_success
  assert_line $'kind\tshell\trust'
  assert_line $'fix\tP 1/1\tF 0/1'
  assert_line $'ci\tX\tX'
  assert_line --partial $'mode lane-sandbox\texcluded'
  assert_line 'empty: 2'
  run "$SUBJECT" canary matrix --harness claude --json
  run jq -c '[.cells[] | select(.kind == "docs") | .status]' <<<"$output"
  assert_output '["empty","proven"]'
  # A mode entry naming a harness holds that one alone; a sandboxed harness's map entry adds its own
  # refusals: shell (game) is outside its projects allowlist, rust names no project, and it takes no plan.
  # codex (no allowlist, resumes) gains none; nim (an empty allowlist) loses shell; a plan item with no
  # resume key is refused as with resume false, as route()'s takes_plan does.
  jq '.modes += ["plan"] | .excluded[1].harness = "codex"' "$BENCH_MATRIX" > "$BENCH_MATRIX.t" && mv "$BENCH_MATRIX.t" "$BENCH_MATRIX"
  echo '{"harnesses":{"agy":{"source":"agy","headless":true,"resume":false,"projects":["dotfiles"]},"codex":{"headless":true,"resume":true},
    "nim":{"headless":true,"projects":[]},"bad":{"projects":["game",""]},"str":"agy"}}' > "$SANDBOX/harnesses.json"
  export BENCH_HARNESSES="$SANDBOX/harnesses.json"
  run "$SUBJECT" canary matrix --harness agy --json
  assert_success
  run jq -c '[.cells[] | select(.kind == "fix") | [.stack, .status]], [.modes[] | select(.status == "excluded") | .mode], [.excluded[] | .mode // .kind // .stack]' <<<"$output"
  assert_output $'[["shell","excluded"],["rust","empty"]]\n["plan"]\n["release","editor","shell","plan"]'
  run "$SUBJECT" canary matrix --harness agy
  assert_line $'excluded shell\tagy: none of its projects is in its projects allowlist (harnesses.json)'
  run "$SUBJECT" canary matrix --json
  run jq -c '[.modes[] | select(.status == "excluded") | .mode], [.cells[] | select(.status == "excluded") | .stack] | unique' <<<"$output"
  assert_output $'["lane-sandbox"]\n["rust","shell"]'
  run "$SUBJECT" canary matrix --harness nim --json
  run jq -c '[.cells[] | select(.kind == "fix") | .status], [.modes[] | select(.status == "excluded") | .mode]' <<<"$output"
  assert_output $'["excluded","empty"]\n["plan"]'
  # A malformed allowlist fails closed, as route() refuses every item on it; so does an entry that is no object.
  run "$SUBJECT" canary matrix --harness bad
  assert_failure 2
  assert_output --partial 'is not a list of project names'
  run "$SUBJECT" canary matrix --harness str
  assert_failure 2
  assert_output --partial 'its str entry is no object'
  # A capability of the map's vocabulary that a harness leaves out excludes its mode, and its stack's PR-opening
  # kinds (a kind whose kinds.json exit is not pr, or that it does not register, stays open), as routing.rs needs_why refuses them.
  echo '{"capabilities":{"lane_sandbox":{"mode":"lane-sandbox","why":"no profile"},"rust_gate":{"stack":"rust","why":"needs the gate"}},
    "harnesses":{"bare":{"capabilities":[]},"full":{"capabilities":["lane_sandbox","rust_gate"]}}}' > "$BENCH_HARNESSES"
  echo '{"fix":{"exit":"pr"},"ci":{"exit":"pr"},"perf":{},"docs":{"exit":"report"}}' > "$SANDBOX/kinds.json"; export BENCH_KINDS="$SANDBOX/kinds.json"
  run "$SUBJECT" canary matrix --harness bare --json
  assert_success
  run jq -c '[.cells[] | select(.stack == "rust") | [.kind, .status]], [.modes[] | select(.status == "excluded") | .mode], [.cells[] | select(.kind == "fix" and .stack == "rust") | .why]' <<<"$output"
  assert_output $'[["fix","excluded"],["docs","empty"],["ci","excluded"],["perf","excluded"]]\n["lane-sandbox"]\n["bare lacks the rust_gate capability (harnesses.json): needs the gate"]'
  run "$SUBJECT" canary matrix --harness full --json
  run jq -c '[.cells[] | select(.stack == "rust") | [.kind, .status]], [.modes[] | select(.status == "excluded") | .mode]' <<<"$output"
  assert_output $'[["fix","empty"],["docs","empty"],["ci","excluded"],["perf","no work"]]\n[]'
  echo 'not json' > "$BENCH_HARNESSES"
  run "$SUBJECT" canary matrix
  assert_failure 2
  assert_output --partial 'is unreadable'
  echo '{}' > "$BENCH_MATRIX"
  run "$SUBJECT" canary matrix
  assert_failure 2
  run "$SUBJECT" canary matrix --days x
  assert_failure 2
}

@test "canary lanes: queue --context makes a claude lane of the condition, its item carries the context and its brief ends the session; full is the plain lane" {
  canary_fixture
  week=$(date -d "@$T0" +%Gw%V)
  run "$SUBJECT_TRIAGE" canary queue --harness claude --context minimal
  assert_success
  assert_output "fleet-bench: canary: 1 queued, 0 already queued for $week (claude#minimal)"
  assert_equal "$(jq -c '[.agent, .context, .title]' "$CQ/canary-greet-$week-claude-min.json")" "[\"claude\",\"minimal\",\"check(canary): greet $week claude#minimal\"]"
  grep -q "canary-close canary-greet-$week-claude-min (it closes the item by the score: ok when the oracle passed, failed when it did not), then end the session." "$CQ/add.log"
  run grep -c 'the wind-down skill' "$CQ/add.log"
  assert_output 0
  # A second condition is a lane of its own; full adds no condition, so it is the plain claude lane.
  run "$SUBJECT_TRIAGE" canary queue --harness claude --model opus --effort high --context domain
  assert_success
  assert_equal "$(jq -c '[.model, .effort, .context]' "$CQ/canary-greet-$week-opus-hi-dom.json")" '["opus","high","domain"]'
  run "$SUBJECT_TRIAGE" canary queue --harness claude --context full
  assert_success
  assert_equal "$(jq -c '.context' "$CQ/canary-greet-$week-claude.json")" null
  # Refusals: another harness has no flag for it, and only the three conditions are one.
  run "$SUBJECT_TRIAGE" canary queue --harness codex --model sol --context minimal
  assert_failure 2
  assert_output --partial '--context needs --harness claude'
  run "$SUBJECT_TRIAGE" canary queue --harness claude --context bare
  assert_failure 2
  assert_output --partial '--context takes full, domain or minimal'
}

# The after-deploy run of #5869's queue verb (a session) was sent to the board: only dispatch's pull adds a canary, so its top-up is the ablation's door.
@test "canary ablate: dispatch's top-up queues each due cell under full, domain and minimal as one lane after the baseline, a cell a round, at low priority; a cell with its graded runs is not due" {
  kpi_setup; kpi_fixture; canary_fixture
  week=$(date -d "@$T0" +%Gw%V)
  export BENCH_CANARY_ABLATION="$SANDBOX/ablation.json" BENCH_CANARY_LANES="$SANDBOX/no-lanes" BENCH_ROOM_CMD=room-stub
  printf '#!/usr/bin/env bash\necho room\n' > "$SANDBOX/bin/room-stub"; chmod +x "$SANDBOX/bin/room-stub"
  echo '{"tasks":["greet"],"reps":2,"min_gain_pts":10}' > "$BENCH_CANARY_ABLATION"
  run "$SUBJECT_TRIAGE" canary queue --max 2
  assert_success
  assert_line "fleet-bench: canary: 1 queued for $week"
  assert_line "fleet-bench: canary: 1 queued for $week (ablation)"
  assert_equal "$(jq -c '[.context, .priority]' "$CQ/canary-greet-$week-claude-ful.json")" '["full","low"]'
  run "$SUBJECT_TRIAGE" canary queue --max 9
  assert_success
  assert_line "fleet-bench: canary: 5 queued for $week (ablation)"
  assert_equal "$(ls "$CQ"/*.json | wc -l)" 7
  assert_equal "$(jq -c '.context' "$CQ/canary-greet-$week-claude-dom.json")" '"domain"'
  assert_equal "$(jq -c '.context' "$CQ/canary-greet-$week-claude-min-r2.json")" '"minimal"'
  assert_equal "$(jq -r '.title' "$CQ/canary-greet-$week-claude-ful-r2.json")" "check(canary): greet $week claude#full~2"
  run "$SUBJECT_TRIAGE" canary queue --max 9
  assert_success; assert_output ''
  # Due by graded runs: domain has its 2, minimal 1 of 2 (a fail is a run), and full only a fault (not run), so it owes both.
  rm "$CQ"/*.json
  ablate_rows domain 1 2 100; ablate_rows minimal 0 1 200
  jq -cn '{epoch: 300, run: "f", id: "greet", harness: "claude", pass: false, rc: 127, context: "full"}' >> "$FLEET_BENCH_DIR/canary.jsonl"
  run "$SUBJECT_TRIAGE" canary queue --max 9
  assert_success
  assert_equal "$(cd "$CQ" && ls *.json | LC_ALL=C sort | tr '\n' ' ')" "canary-greet-$week-claude-ful-r2.json canary-greet-$week-claude-ful.json canary-greet-$week-claude-min-r2.json canary-greet-$week.json "
  # The ablation is one lane: a cell a round, so a configured lane still gets its share of a small top-up.
  rm "$CQ"/*.json; : > "$FLEET_BENCH_DIR/canary.jsonl"
  export BENCH_HARNESSES="$SANDBOX/harnesses.json"; printf 'codex sol\n' > "$BENCH_CANARY_LANES"
  echo '{"harnesses":{"codex":{"source":"codex"}}}' > "$BENCH_HARNESSES"
  run "$SUBJECT_TRIAGE" canary queue --max 3
  assert_success
  assert_equal "$(cd "$CQ" && ls *.json | LC_ALL=C sort | tr '\n' ' ')" "canary-greet-$week-claude-ful.json canary-greet-$week-codex-sol.json canary-greet-$week.json "
  rm "$BENCH_CANARY_LANES"
  # No Claude room: the cells wait and the baseline still queues; a malformed set is said and fails no other lane, so
  # dispatch's idle stamp still holds (a failed top-up is asked again every pass).
  rm "$CQ"/*.json
  BENCH_ROOM_CMD=false run "$SUBJECT_TRIAGE" canary queue --max 9
  assert_success
  assert_line "fleet-bench: canary: the ablation not queued, no Claude account has room"
  assert_equal "$(ls "$CQ"/*.json | wc -l)" 1
  echo '{"tasks":["a b"],"reps":2}' > "$BENCH_CANARY_ABLATION"
  run "$SUBJECT_TRIAGE" canary queue --max 9
  assert_success
  assert_output --partial 'needs tasks (ids) and reps (a whole number), so no ablation cell is queued'
  # The queue verb is gone: a session's add would go to the board.
  run "$SUBJECT_TRIAGE" canary ablate
  assert_failure 2
}

@test "canary pairs: dispatch's top-up queues each model of the pair set on its tasks under the installed Claude Code version, a lane a model; a run under that version (a fail too) owes no more, and a new version owes every model again" {
  canary_fixture
  week=$(date -d "@$T0" +%Gw%V)
  export BENCH_CANARY_PAIRS="$SANDBOX/pairs.json" BENCH_CANARY_LANES="$SANDBOX/no-lanes" BENCH_ROOM_CMD=room-stub BENCH_CLAUDE_VERSION_CMD=version-stub
  printf '#!/usr/bin/env bash\necho room\n' > "$SANDBOX/bin/room-stub"; chmod +x "$SANDBOX/bin/room-stub"
  printf '#!/usr/bin/env bash\necho "${CC_V:-2.1.357} (Claude Code)"\n' > "$SANDBOX/bin/version-stub"; chmod +x "$SANDBOX/bin/version-stub"
  echo '{"sets":[{"effort":"medium","models":["claude-opus-5-5","claude-opus-5-6"],"tasks":["greet"]}]}' > "$BENCH_CANARY_PAIRS"
  lane() { jq -c --arg t "check(canary): greet $week claude/$1@medium" 'select(.title == $t) | [.model, .effort, .priority]' "$CQ"/*.json; }
  run "$SUBJECT_TRIAGE" canary queue --max 9
  assert_success
  assert_line "fleet-bench: canary: 1 queued for $week (claude/claude-opus-5-5@medium)"
  assert_line "fleet-bench: canary: 1 queued for $week (claude/claude-opus-5-6@medium)"
  assert_equal "$(lane claude-opus-5-6)" '["claude-opus-5-6","medium","low"]'
  assert_equal "$(ls "$CQ"/*.json | wc -l)" 3
  run "$SUBJECT_TRIAGE" canary queue --max 9
  assert_success; assert_output ''
  # 5-5 failed under 2.1.357, which is a run; 5-6 ran only under 2.1.356, so it alone still owes one.
  rm "$CQ"/*.json
  mkdir -p "$FLEET_BENCH_DIR"
  jq -cn '{epoch: 300, run: "p1", id: "greet", harness: "claude", model: "claude-opus-5-5", effort: "medium", pass: false, rc: 1, cc_version: "2.1.357"},
    {epoch: 310, run: "p2", id: "greet", harness: "claude", model: "claude-opus-5-6", effort: "medium", pass: true, rc: 0, cc_version: "2.1.356"}' >> "$FLEET_BENCH_DIR/canary.jsonl"
  run "$SUBJECT_TRIAGE" canary queue --max 9
  assert_success
  refute_output --partial 'claude-opus-5-5'
  assert_equal "$(lane claude-opus-5-6)" '["claude-opus-5-6","medium","low"]'
  assert_equal "$(ls "$CQ"/*.json | wc -l)" 2
  # A new version owes both models again.
  rm "$CQ"/*.json
  CC_V=2.1.358 run "$SUBJECT_TRIAGE" canary queue --max 9
  assert_success
  assert_equal "$(lane claude-opus-5-5)" '["claude-opus-5-5","medium","low"]'
  assert_equal "$(lane claude-opus-5-6)" '["claude-opus-5-6","medium","low"]'
  # A run whose version is unknown (no transcript) or later than the installed one owes no more, so neither re-queues
  # weekly; a row scored before cc_version existed is no run under any version.
  rm "$CQ"/*.json
  jq -cn '{epoch: 320, run: "p3", id: "greet", harness: "claude", model: "claude-opus-5-5", effort: "medium", pass: true, rc: 0, cc_version: null},
    {epoch: 330, run: "p4", id: "greet", harness: "claude", model: "claude-opus-5-6", effort: "medium", pass: true, rc: 0, cc_version: "2.1.360"}' >> "$FLEET_BENCH_DIR/canary.jsonl"
  CC_V=2.1.358 run "$SUBJECT_TRIAGE" canary queue --max 9
  assert_success
  refute_output --partial 'claude/claude-opus'
  echo '{"sets":[{"effort":"medium","models":["claude-sonnet-5-5"],"tasks":["greet"]}]}' > "$BENCH_CANARY_PAIRS"
  jq -cn '{epoch: 340, run: "p5", id: "greet", harness: "claude", model: "claude-sonnet-5-5", effort: "medium", pass: true, rc: 0}' >> "$FLEET_BENCH_DIR/canary.jsonl"
  run "$SUBJECT_TRIAGE" canary queue --max 9
  assert_success
  assert_equal "$(lane claude-sonnet-5-5)" '["claude-sonnet-5-5","medium","low"]'
  echo '{"sets":[{"effort":"medium","models":["claude-opus-5-5","claude-opus-5-6"],"tasks":["greet"]}]}' > "$BENCH_CANARY_PAIRS"
  # An unknown version or a model named by alias is said, queues no pair, and fails no other lane.
  rm "$CQ"/*.json
  BENCH_CLAUDE_VERSION_CMD=false run "$SUBJECT_TRIAGE" canary queue --max 9
  assert_success
  assert_line "fleet-bench: canary: the Claude Code version is unknown (false printed none), so no pair run is queued"
  assert_equal "$(ls "$CQ"/*.json | wc -l)" 1
  rm "$CQ"/*.json
  echo '{"sets":[{"effort":"medium","models":["opus"],"tasks":["greet"]}]}' > "$BENCH_CANARY_PAIRS"
  run "$SUBJECT_TRIAGE" canary queue --max 9
  assert_success
  assert_output --partial 'needs sets, each with models (full Claude ids), tasks (ids) and an effort, so no pair run is queued'
  assert_equal "$(ls "$CQ"/*.json | wc -l)" 1
  # A pair lane that cannot be queued (a task with no file) is said and fails no pass, as a bad ablation set does.
  rm "$CQ"/*.json
  echo '{"sets":[{"effort":"medium","models":["claude-opus-5-6"],"tasks":["nosuch"]}]}' > "$BENCH_CANARY_PAIRS"
  run "$SUBJECT_TRIAGE" canary queue --max 9
  assert_success
  assert_output --partial 'nosuch'
  assert_equal "$(ls "$CQ"/*.json | wc -l)" 1
}

# The week's titles went to jq as one --arg: past 128 KB it never started, and every top-up from 2026-12-18 to 12-21 queued no cell (ar-9760).
@test "canary ablate: a week of titles past the 128 KB argument cap still queues the due cells and holds the queued one" {
  canary_fixture
  week=$(date -d "@$T0" +%Gw%V)
  export BENCH_CANARY_ABLATION="$SANDBOX/ablation.json" BENCH_CANARY_LANES="$SANDBOX/no-lanes" BENCH_ROOM_CMD=room-stub
  printf '#!/usr/bin/env bash\necho room\n' > "$SANDBOX/bin/room-stub"; chmod +x "$SANDBOX/bin/room-stub"
  echo '{"tasks":["greet"],"reps":1,"min_gain_pts":10}' > "$BENCH_CANARY_ABLATION"
  jq -nc --arg w "$week" '{slug: "held", title: "check(canary): greet \($w) claude#full"}, (range(3000) | {slug: "other-item-\(.)", title: "fix(other): a queue item of the last ten days, number \(.)"})' > "$CQ/window.json"
  [ "$(jq -r '.title, .slug' "$CQ/window.json" | wc -c)" -gt 131072 ] || fail "the fixture never passed the argument cap"
  run "$SUBJECT_TRIAGE" canary queue --max 9
  assert_success
  refute_output --partial 'no ablation cell is queued'
  assert_line "fleet-bench: canary: 2 queued for $week (ablation)"
  assert_equal "$(cd "$CQ" && ls canary-*.json | LC_ALL=C sort | tr '\n' ' ')" "canary-greet-$week-claude-dom.json canary-greet-$week-claude-min.json canary-greet-$week.json "
}

@test "canary ablate: a queued cell survives the week rollover and a later week's top-up queues only still-missing cells" {
  canary_fixture
  week=$(date -d "@$T0" +%Gw%V)
  later=$(date -d "@$((T0 + 7 * 86400))" +%Gw%V)
  export BENCH_CANARY_ABLATION="$SANDBOX/ablation.json" BENCH_CANARY_LANES="$SANDBOX/no-lanes" BENCH_ROOM_CMD=room-stub
  printf '#!/usr/bin/env bash\necho room\n' > "$SANDBOX/bin/room-stub"; chmod +x "$SANDBOX/bin/room-stub"
  echo '{"tasks":["greet"],"reps":1,"min_gain_pts":10}' > "$BENCH_CANARY_ABLATION"
  # Week W: the baseline and one cell per condition.
  BENCH_NOW=$T0 run "$SUBJECT_TRIAGE" canary queue --max 9
  assert_success
  assert_line "fleet-bench: canary: 3 queued for $week (ablation)"
  assert_equal "$(ls "$CQ" | grep -c -- '-claude-')" 3
  # Roll canary_week on: a top-up retires earlier weeks, but not the context cells, so they stay queued and
  # none is queued again for the later week. The stub keeps no from:, which the real queue stamps and canary_retire selects on.
  for f in "$CQ"/canary-greet-$week*.json; do jq '.from = "canary"' "$f" > "$f.t" && mv "$f.t" "$f"; done
  BENCH_NOW=$((T0 + 7 * 86400)) run "$SUBJECT_TRIAGE" canary queue --max 9
  assert_success
  assert_line "fleet-bench: canary: retired 1 queued item(s) of an earlier week than $later"
  refute_output --partial '(ablation)'
  run jq -r '.title' "$CQ"/canary-greet-$week-*.json
  assert_line "check(canary): greet $week claude#full"
  assert_line "check(canary): greet $week claude#domain"
  assert_line "check(canary): greet $week claude#minimal"
  [ -z "$(ls "$CQ"/canary-greet-$later-claude-*.json 2>/dev/null)" ] || fail "a later-week ablation cell was queued"
}

# ablate_rows <condition> <passes> <runs> <epoch0>: score rows of the task greet under a context condition
ablate_rows() {
  local i
  for ((i = 0; i < $3; i++)); do
    jq -cn --arg c "$1" --argjson p "$([ "$i" -lt "$2" ] && echo true || echo false)" --argjson e "$(($4 + i))" \
      '{epoch: $e, run: "r\($c)\($e)", id: "greet", harness: "claude", pass: $p, rc: 0, context: $c, opened: ["docs/a.md"]}' >> "$FLEET_BENCH_DIR/canary.jsonl"
  done
}

@test "canary ablate: the registered rule walks up from minimal, a larger condition needs the registered gain, ties go to less text, a short condition leaves the verdict pending" {
  export BENCH_CANARY_ABLATION="$SANDBOX/ablation.json"
  echo '{"tasks":["greet"],"reps":2,"min_gain_pts":50}' > "$BENCH_CANARY_ABLATION"
  mkdir -p "$FLEET_BENCH_DIR"
  # Full beats domain by 50 points, domain ties minimal: the walk keeps minimal until full, which is 50 above it.
  ablate_rows minimal 1 2 100; ablate_rows domain 1 2 200; ablate_rows full 2 2 300
  jq -cn '{epoch: 1, run: "base", id: "greet", harness: "claude", pass: false, rc: 0}' >> "$FLEET_BENCH_DIR/canary.jsonl"   # a plain weekly run is in no condition
  run "$SUBJECT" canary ablate --json
  assert_success
  assert_equal "$(jq -c '[.verdict, .complete, (.conditions | map(.runs))]' <<<"$output")" '["full",true,[2,2,2]]'
  run "$SUBJECT" canary ablate
  assert_output --partial 'full	2/2 of 2 runs	pass 100%'
  assert_output --partial 'verdict: keep full'
  # A gain just under the registered one keeps the smaller condition.
  echo '{"tasks":["greet"],"reps":2,"min_gain_pts":51}' > "$BENCH_CANARY_ABLATION"
  run "$SUBJECT" canary ablate --json
  assert_equal "$(jq -r '.verdict' <<<"$output")" minimal
  # Runs past the registered reps are not counted: the first two stand.
  ablate_rows minimal 2 2 400
  run "$SUBJECT" canary ablate --json
  assert_equal "$(jq -c '.conditions[0] | [.runs, .passes]' <<<"$output")" '[2,1]'
  # A condition short of its runs leaves the verdict pending, with the walk's answer so far.
  echo '{"tasks":["greet"],"reps":2,"min_gain_pts":50}' > "$BENCH_CANARY_ABLATION"
  : > "$FLEET_BENCH_DIR/canary.jsonl"; ablate_rows minimal 1 2 100; ablate_rows domain 2 1 200
  run "$SUBJECT" canary ablate --json
  assert_equal "$(jq -c '[.verdict, .complete, .provisional]' <<<"$output")" '["pending",false,"domain"]'
  run "$SUBJECT" canary ablate
  assert_output --partial 'verdict: pending (provisional domain)'
  run "$SUBJECT" canary ablate --bogus
  assert_failure 2
  rm "$BENCH_CANARY_ABLATION"
  run "$SUBJECT" canary ablate
  assert_failure 2
  assert_output --partial 'no task set'
}
