#!/usr/bin/env bats
# fleet-bench, asks and the ledger (lib/ledger.sh): asks in hub Home's order, and the worktrees_held and lesson_held_share KPIs.
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.
# shard-seconds: 8 (estimated at 0.9 s a test, the rate the old fleet_bench_reports.bats measured; tests/shard.sh reads it until main's table lists this file)

load 'common'
bats_require_minimum_version 1.5.0

# stub_needs: BENCH_NEEDS_CMD prints {needs, errors} from needs.jsonl (one need per line) and
# errors.json; needs.fail makes it exit 1, as a hub that cannot run
stub_needs() {
  export BENCH_NEEDS_CMD=needs-stub BENCH_SCORECARD_DIR="$HOME/lab/bench"
  printf '#!/usr/bin/env bash
[ -e "%s/needs.fail" ] && exit 1
jq -cs --slurpfile e "%s/errors.json" "{needs: ., errors: \$e[0]}" "%s/needs.jsonl"
' \
    "$SANDBOX" "$SANDBOX" "$SANDBOX" > "$SANDBOX/bin/needs-stub"
  printf '#!/usr/bin/env bash\necho "notify $*" >> "%s"\n' "$SANDBOX/pages" > "$SANDBOX/bin/agent-notify"
  chmod +x "$SANDBOX/bin/needs-stub" "$SANDBOX/bin/agent-notify"
  : > "$SANDBOX/needs.jsonl"; echo '[]' > "$SANDBOX/errors.json"
}

asks_order() { bash -c '. "$1"; ask_rows | jq -r "map(.id) | join(\" \")"' _ "$SUBJECT_SRC"; }

@test "asks keep hub Home's ranked order and list the ones holding a live session first" {
  stub_needs
  {
    need x lab/game-agent-1:1 4 "" 3
    need z "" 100
    need y lab/other:1 8 land
    # a session row is Home's, not an ask
    jq -nc '{kind: "session", id: "lab/s:1", project: "game", text: "dialog", score: {session: true, phases: 0, holds: "session", age_min: 5}}'
  } > "$SANDBOX/needs.jsonl"
  run asks_order
  # negative control: by age alone z (100h) would lead and y (8h) would beat x (4h)
  assert_output 'x z y'
  BENCH_NOW=$T0 run "$SUBJECT" asks
  assert_success
  assert_output --partial '| x | lab/game-agent-1:1 | 4h | session, 3 phases | - | x question |'
  assert_output --partial '| y | lab/other:1 | 8h | session | land | y question |'
  assert_output --partial '| z | game | 4d | - | - | z question |'
  refute_output --partial 'dialog'
  [ ! -e "$BENCH_SCORECARD_DIR/asks.md" ]        # the bare verb only prints
}

@test "asks --write writes asks.md and prints the top one, with no page and no verdict of its own" {
  stub_needs
  { need p lab/game-agent-1:1 1 go; need old "" 72; } > "$SANDBOX/needs.jsonl"
  AGENTCTL_NAME=briefing BENCH_NOW=$T0 run "$SUBJECT" asks --write
  assert_success
  assert_output '2 questions wait on you, 1 holding up a session. Top: p question (1h, recommend go). List: fleet-bench asks.'
  [ ! -e "$SANDBOX/pages" ]
  [ ! -e "$AGENTCTL_STATE_DIR/briefing/last-outcome" ]
  run grep -c '^| old | game |' "$BENCH_SCORECARD_DIR/asks.md"
  assert_output 1
}

@test "asks quotes a question's first sentence whole, and names one too long instead of cutting it" {
  stub_needs
  q() { need a "" 2 "" 0 "$1" > "$SANDBOX/needs.jsonl"; }
  q 'Real money: which US state do you live in? It decides whether the bot may trade at all.'
  AGENTCTL_NAME=briefing BENCH_NOW=$T0 run "$SUBJECT" asks --write
  assert_output '1 question waits on you, none holding up a session. Top: Real money: which US state do you live in? (2h). List: fleet-bench asks.'
  q 'Should the nightly retry every red shard on the spare runner pool before it pages anyone about it'
  AGENTCTL_NAME=briefing BENCH_NOW=$T0 run "$SUBJECT" asks --write
  assert_output '1 question waits on you, none holding up a session. Top: a game question, ask a (2h). List: fleet-bench asks.'
  q 'Nightly retries: should the nightly retry every red shard on the spare runner pool before it pages anyone'
  AGENTCTL_NAME=briefing BENCH_NOW=$T0 run "$SUBJECT" asks --write
  assert_output '1 question waits on you, none holding up a session. Top: Nightly retries, ask a (2h). List: fleet-bench asks.'
  refute_output --partial '...'
}

@test "asks rejects --page, whose page is hub needs --page now (negative control)" {
  stub_needs
  run "$SUBJECT" asks --page
  assert_failure 2
  [ ! -e "$SANDBOX/pages" ]
}

@test "no pending ask writes None twice; a hub that fails or could not read agent-ask exits 1" {
  stub_needs
  BENCH_NOW=$T0 run "$SUBJECT" asks --write
  assert_success
  assert_output ''
  run grep -c '^None\.$' "$BENCH_SCORECARD_DIR/asks.md"
  assert_output 2
  echo '["agent-ask could not be read, so no asks are shown"]' > "$SANDBOX/errors.json"
  BENCH_NOW=$T0 run "$SUBJECT" asks --write
  assert_failure
  echo '[]' > "$SANDBOX/errors.json"; touch "$SANDBOX/needs.fail"
  BENCH_NOW=$T0 run "$SUBJECT" asks --write
  assert_failure
}

# roster_of NAME...: the fleet_workers the Rust `bench worktrees` op reads from the inventory, in place of a roster served as JSON.
roster_of() {
  export FLEET_INVENTORY="$SANDBOX/inventory.yml"
  { printf 'all:\n  children:\n    fleet_workers:\n      hosts:\n'; local n; for n in "$@"; do printf '        %s:\n          ansible_host: 192.0.2.1\n' "$n"; done; } > "$FLEET_INVENTORY"
}

@test "ledger: worktrees_held counts come from the newest fresh worktree-gc row; ? with no row, a stale one or a bad one" {
  kpi_setup
  export WORKTREE_GC_LOG="$SANDBOX/worktree-gc.jsonl"; roster_of a
  run "$SUBJECT" ledger
  assert_line 'worktrees_held=?'
  assert_line 'worktrees_held_over_7d=?'
  export BENCH_NOW=$(date +%s); now=$BENCH_NOW
  printf '%s\n' "{\"host\":\"a\",\"epoch\":$((now - 3 * 86400)),\"held\":50,\"held_over_7d\":40}" "{\"host\":\"a\",\"epoch\":$((now - 3600)),\"held\":36,\"held_over_7d\":17}" > "$WORKTREE_GC_LOG"
  run "$SUBJECT" ledger
  assert_line 'worktrees_held=36'
  assert_line 'worktrees_held_over_7d=17'
  printf '%s\n' "{\"host\":\"a\",\"epoch\":$((now - 3 * 86400)),\"held\":36,\"held_over_7d\":17}" > "$WORKTREE_GC_LOG"
  run "$SUBJECT" ledger
  assert_line 'worktrees_held=?'
  printf '%s\n' "{\"host\":\"a\",\"epoch\":$((now + 86400)),\"held\":36,\"held_over_7d\":17}" > "$WORKTREE_GC_LOG"
  run "$SUBJECT" ledger
  assert_line 'worktrees_held=?'
  printf 'not json\n' > "$WORKTREE_GC_LOG"
  run "$SUBJECT" ledger
  assert_line 'worktrees_held_over_7d=?'
}

@test "ledger: worktrees_held reads each host's newest worktree-gc row and the worst host, whichever wrote last" {
  kpi_setup
  export WORKTREE_GC_LOG="$SANDBOX/worktree-gc.jsonl"; roster_of a b c
  export BENCH_NOW=$(date +%s); now=$BENCH_NOW
  # a's older row (60) gives way to its newer 12; b's 49 and its newest 7d count stand; c's empty tree reads 0
  printf '%s\n' "{\"epoch\":$((now - 86400)),\"host\":\"a\",\"held\":60,\"held_over_7d\":30}" \
    "{\"epoch\":$((now - 240)),\"host\":\"b\",\"held\":49,\"held_over_7d\":6}" \
    "{\"epoch\":$((now - 300)),\"host\":\"a\",\"held\":12,\"held_over_7d\":9}" \
    "{\"epoch\":$((now - 60)),\"host\":\"c\",\"held\":0,\"held_over_7d\":0}" > "$WORKTREE_GC_LOG"
  run "$SUBJECT" ledger
  assert_line 'worktrees_held=49'
  assert_line 'worktrees_held_over_7d=9'
  # the same rows in another append order read the same
  tac "$WORKTREE_GC_LOG" > "$SANDBOX/rev" && mv "$SANDBOX/rev" "$WORKTREE_GC_LOG"
  run "$SUBJECT" ledger
  assert_line 'worktrees_held=49'
  assert_line 'worktrees_held_over_7d=9'
  # a fresh host whose row lacks a count reads ?, not the other hosts' number
  printf '%s\n' "{\"epoch\":$now,\"host\":\"c\",\"trees\":3}" >> "$WORKTREE_GC_LOG"
  run "$SUBJECT" ledger
  assert_line 'worktrees_held=?'
  refute_line --partial 'worktrees_gc_dark='
}

@test "ledger and kpi --check: a roster host whose worktree-gc stopped writing reads ?, named dark, never a clear count" {
  kpi_setup
  export WORKTREE_GC_LOG="$SANDBOX/worktree-gc.jsonl"; roster_of a b c
  export BENCH_NOW=$(date +%s); now=$BENCH_NOW
  printf '%s\n' worktrees_held_max=40 >> "$KPI_THRESHOLDS"
  # b wrote 3 days ago and stopped; a and c write each night; a row with no host or off the roster stands for none
  printf '%s\n' "{\"epoch\":$((now - 3 * 86400)),\"host\":\"b\",\"held\":49,\"held_over_7d\":30}" \
    "{\"epoch\":$((now - 600)),\"host\":\"a\",\"held\":12,\"held_over_7d\":2}" \
    "{\"epoch\":$((now - 300)),\"held\":49,\"held_over_7d\":30}" \
    "{\"epoch\":$((now - 300)),\"host\":\"gone\",\"held\":5,\"held_over_7d\":1}" \
    "{\"epoch\":$((now - 60)),\"host\":\"c\",\"held\":3,\"held_over_7d\":1}" > "$WORKTREE_GC_LOG"
  run "$SUBJECT" ledger
  assert_line 'worktrees_held=?'
  assert_line 'worktrees_held_over_7d=?'
  assert_line 'worktrees_gc_dark=b'
  run "$SUBJECT" kpi --check worktrees_held
  assert_failure 2
  assert_output --partial 'unreadable: worktrees_held: no worktree-gc row in 48h from b'
  # negative control: once b writes again the worst host reads, and the check is clear
  printf '%s\n' "{\"epoch\":$now,\"host\":\"b\",\"held\":20,\"held_over_7d\":4}" >> "$WORKTREE_GC_LOG"
  run "$SUBJECT" ledger
  assert_line 'worktrees_held=20'
  refute_line --partial 'worktrees_gc_dark='
  run "$SUBJECT" kpi --check worktrees_held
  assert_success
  # no roster read: ? and an unreadable check, never the log's own hosts standing in for it
  export FLEET_INVENTORY=/nonexistent/fleet-inventory.yml
  run "$SUBJECT" ledger
  assert_line 'worktrees_held=?'
  assert_line 'worktrees_gc_dark=?'
  run "$SUBJECT" kpi --check worktrees_held
  assert_failure 2
  assert_output --partial 'fleet_hosts read no roster'
}

@test "kpi: worktrees_held_over_7d trips past its --check bound" {
  kpi_setup
  export BENCH_NOW=$(date +%s)
  export WORKTREE_GC_LOG="$SANDBOX/worktree-gc.jsonl"; roster_of a
  printf '%s\n' worktrees_held_over_7d_max=10 >> "$KPI_THRESHOLDS"
  printf '%s\n' "{\"host\":\"a\",\"epoch\":$BENCH_NOW,\"held\":36,\"held_over_7d\":17}" > "$WORKTREE_GC_LOG"
  run "$SUBJECT" kpi --check worktrees_held
  assert_failure
  assert_output --partial 'worktrees_held_over_7d 17 (max 10)'
  printf '%s\n' "{\"host\":\"a\",\"epoch\":$BENCH_NOW,\"held\":9,\"held_over_7d\":2}" > "$WORKTREE_GC_LOG"
  run "$SUBJECT" kpi --check worktrees_held
  assert_success
}

@test "ledger: lesson_held_share is held over held plus recurring; - with no verdict yet, ? with no cache" {
  kpi_setup
  BENCH_LESSONS_CMD='echo {"held":3,"recurring":1,"no_baseline":2,"early":5}' run "$SUBJECT" ledger
  assert_success
  assert_line 'lesson_held_share=0.75'
  BENCH_LESSONS_CMD='echo {"held":0,"recurring":0,"no_baseline":2,"early":5}' run "$SUBJECT" ledger
  assert_line 'lesson_held_share=-'
  BENCH_LESSONS_CMD=false run "$SUBJECT" ledger
  assert_line 'lesson_held_share=?'
}

@test "ledger: the dropped insight_expired_share KPI is gone (dream writes no insights.md, ar-4460)" {
  kpi_setup
  run "$SUBJECT" ledger
  assert_success
  assert_line 'lesson_held_share=?'
  refute_output --partial insight_expired_share
}
