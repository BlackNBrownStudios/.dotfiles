#!/usr/bin/env bats
# fleet-bench, the chain's intake and plan links (src/bench/native/chain_run.rs, plan_links.rs): requested_unstarted_h, plans_unqueued, plan_rows_loose.
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.

load 'common'
bats_require_minimum_version 1.5.0

@test "chain: the table names the oldest open #requested row behind requested_unstarted_h" {
  chain_fixture
  jq -cn '{rows: [
    {project: "game", id: "g-2", owner: "agent", state: "open", requested: true, since: "2026-10-30", tags: []},
    {project: "game", id: "g-5", owner: "agent", state: "open", requested: true, since: "2026-10-20", tags: []},
    {project: "game", id: "g-6", owner: "agent", state: "doing", requested: true, since: "2020-01-01", tags: []}]}' > "$BJSON"
  run "$SUBJECT" chain
  assert_success
  assert_line --regexp '^requested_unstarted_h: oldest is game:g-5, open since 2026-10-20 \([0-9]+h\)$'
  # the same row is the gauge's subject, so Home's Outcome line can name it
  run bench_gauges
  assert_line 'agent_bench_kpi_subject{kpi="requested_unstarted_h",subject="game:g-5"} 1'
  # the control: no #requested row open, no subject series
  jq -cn '{rows: []}' > "$BJSON"
  run bench_gauges
  refute_line --partial 'agent_bench_kpi_subject{'
}

@test "chain: routes_unresolved counts the watches and runners with no route line" {
  chain_fixture
  coverage_setup
  sed -i '/standing/d' "$TRIAGE_ROUTES"
  run "$SUBJECT" chain --json
  assert_success
  assert_equal "$(jq -r '.routes_unresolved["7d"]' <<<"$output")" 1
}

@test "chain: plans_unqueued counts an approved plan with open phases and no session or item; unreadable sessions read ?" {
  chain_fixture
  export PLAN_LEDGER="$SANDBOX/approved.jsonl"
  printf '## Phases\n\n- [x] one\n- [ ] two\n' > "$SANDBOX/open.md"
  printf '## Phases\n\n- [x] one\n- [-] two\n' > "$SANDBOX/closed.md"
  jq -nc --arg p "$SANDBOX/open.md" --argjson e "$(date +%s)" '{epoch: $e, plan: $p, project: "game", session: "gone"}' >> "$PLAN_LEDGER"
  jq -nc --arg p "$SANDBOX/closed.md" --argjson e "$(date +%s)" '{epoch: $e, plan: $p, project: "game", session: "gone"}' >> "$PLAN_LEDGER"
  printf '#!/usr/bin/env bash\nexit 0\n' > "$SANDBOX/bin/agent-queue"
  chmod +x "$SANDBOX/bin/agent-queue"
  run "$SUBJECT" chain --json
  assert_success
  assert_equal "$(jq -r '.plans_unqueued["7d"]' <<<"$output")" 1
  mkdir -p "$HOME/.claude/sessions"; chmod 000 "$HOME/.claude/sessions"   # a registry that cannot be listed
  run "$SUBJECT" chain --json
  chmod 755 "$HOME/.claude/sessions"
  assert_success
  assert_equal "$(jq -r '.plans_unqueued["7d"]' <<<"$output")" null
}

@test "chain: plans_unqueued leaves out a plan an open row carries, and counts one only an old filing record covers (ar-6523, ar-12389 P11)" {
  chain_fixture
  export PLAN_LEDGER="$SANDBOX/approved.jsonl" FLEET_DISPATCH_DIR="$SANDBOX/dispatch"
  for p in rowed filed partial; do
    printf '## Phases\n\n- [x] one\n- [ ] two\n- [ ] three\n' > "$SANDBOX/$p.md"
    # one plan approved from two account dirs is one plan: both copies link one file
    for d in .claude .claude-x; do
      jq -nc --arg p "$HOME/$d/plans/$p.md" --argjson e "$(date +%s)" '{epoch: $e, plan: $p, project: "game", session: "gone"}' >> "$PLAN_LEDGER"
    done
    mkdir -p "$HOME/.claude/plans" "$HOME/.claude-x/plans"
    ln -sf "$SANDBOX/$p.md" "$HOME/.claude/plans/$p.md"; ln -sf "$SANDBOX/$p.md" "$HOME/.claude-x/plans/$p.md"
  done
  printf '#!/usr/bin/env bash\nexit 0\n' > "$SANDBOX/bin/agent-queue"
  chmod +x "$SANDBOX/bin/agent-queue"
  jq -cn '{rows: [{type: "chore", state: "open", raw: "- [ ] chore(x): two", details: ["Phase 2 of the plan /p/rowed.md: two"]}]}' > "$SANDBOX/plan-board.json"
  printf '#!/usr/bin/env bash\ncat %q\n' "$SANDBOX/plan-board.json" > "$SANDBOX/bin/plan-board"
  chmod +x "$SANDBOX/bin/plan-board"
  mkdir -p "$FLEET_DISPATCH_DIR"
  # NEGATIVE CONTROL: partial's record filed phase 2 alone, so its open phase 3 is carried by nothing
  printf '%s\t2,3\n%s\t2\n' "$HOME/.claude/plans/filed.md" "$HOME/.claude/plans/partial.md" > "$FLEET_DISPATCH_DIR/plans-filed"
  BENCH_BOARD_CMD=plan-board run "$SUBJECT" chain --json
  assert_success
  # rowed is carried by its open row; filed (record only) and partial (phase 3 unfiled) both count
  assert_equal "$(jq -r '.plans_unqueued["7d"]' <<<"$output")" 2
  BENCH_BOARD_CMD=plan-board run "$SUBJECT" chain
  assert_line --partial "plans_unqueued: filed.md (game, approved $(date +%F)): filed once, but no live task, row or session holds it now"
  refute_output --partial 'rowed.md'
  # a board that cannot be read carries nothing it can show: unreadable, not 3
  BENCH_BOARD_CMD=false run "$SUBJECT" chain --json
  assert_equal "$(jq -r '.plans_unqueued["7d"]' <<<"$output")" null
}

# ar-12392: no cutover and no window, so an approved plan counts until its phases close or drop, at any age, and the
# chain names each with why its filing failed (fleet-dispatch's plans-unfiled/<plan name> note), or that no pass tried it.
@test "chain: plans_unqueued counts a 40-day-old plan, names each plan with why its filing failed, and a Waiting row carries one" {
  chain_fixture
  export PLAN_LEDGER="$SANDBOX/approved.jsonl" FLEET_DISPATCH_DIR="$SANDBOX/dispatch"
  printf '%s\n' plans_unqueued_max=0 >> "$KPI_THRESHOLDS"
  for p in old failed waiting; do printf '## Phases\n\n- [x] one\n- [ ] two\n' > "$SANDBOX/$p.md"; done
  jq -nc --arg p "$SANDBOX/old.md" --argjson e "$(( $(date +%s) - 40 * 86400 ))" '{epoch: $e, plan: $p, project: "game", session: "gone"}' >> "$PLAN_LEDGER"
  for p in failed waiting; do
    jq -nc --arg p "$SANDBOX/$p.md" --argjson e "$(date +%s)" '{epoch: $e, plan: $p, project: "game", session: "gone"}' >> "$PLAN_LEDGER"
  done
  printf '#!/usr/bin/env bash\nexit 0\n' > "$SANDBOX/bin/agent-queue"
  chmod +x "$SANDBOX/bin/agent-queue"
  # a phase row under ## Waiting is in the feed's waiting array, never its rows
  jq -cn '{rows: [], waiting: [{type: "chore", state: "open", raw: "- [ ] chore(x): two", details: ["Phase 2 of the plan /p/waiting.md: two"]}]}' > "$SANDBOX/plan-board.json"
  printf '#!/usr/bin/env bash\ncat %q\n' "$SANDBOX/plan-board.json" > "$SANDBOX/bin/plan-board"
  chmod +x "$SANDBOX/bin/plan-board"
  # NEGATIVE CONTROL: the filing of failed.md is made to fail, and the record says why
  mkdir -p "$FLEET_DISPATCH_DIR/plans-unfiled"
  printf '%s\t%s\n' "$(date +%s)" 'agent-queue add --plan exited 3: no such project' > "$FLEET_DISPATCH_DIR/plans-unfiled/failed.md"
  BENCH_BOARD_CMD=plan-board run "$SUBJECT" chain --check --kpi plans_unqueued
  assert_failure 1
  assert_output 'plans_unqueued 2 (max 0)'
  BENCH_BOARD_CMD=plan-board run "$SUBJECT" chain
  assert_line "plans_unqueued: old.md (game, approved $(date -d "@$(( $(date +%s) - 40 * 86400 ))" +%F)): no filing tried: no fleet-dispatch pass has reached it (dispatch held, or its board read failed)"
  assert_line "plans_unqueued: failed.md (game, approved $(date +%F)): agent-queue add --plan exited 3: no such project ($(date +%F))"
  refute_output --partial 'waiting.md'
}

@test "chain: plans_unqueued counts every orphaned plan, since no daily cap holds a plan's phases" {
  chain_fixture
  export PLAN_LEDGER="$SANDBOX/approved.jsonl" FLEET_DISPATCH_DIR="$SANDBOX/dispatch"
  printf '%s\n' plans_unqueued_max=0 >> "$KPI_THRESHOLDS"
  printf '## Phases\n\n- [x] one\n- [ ] two\n' > "$SANDBOX/open.md"
  printf '## Phases\n\n- [ ] one\n' > "$SANDBOX/other.md"
  jq -nc --arg p "$SANDBOX/open.md" --argjson e "$(date +%s)" '{epoch: $e, plan: $p, project: "game", session: "gone"}' >> "$PLAN_LEDGER"
  jq -nc --arg p "$SANDBOX/other.md" --argjson e "$(date +%s)" '{epoch: $e, plan: $p, project: "site", session: "gone"}' >> "$PLAN_LEDGER"
  printf '#!/usr/bin/env bash\nexit 0\n' > "$SANDBOX/bin/agent-queue"
  chmod +x "$SANDBOX/bin/agent-queue"
  # the plans-capped record the old next-day hold wrote, still on disk with today's date for both boards:
  # it holds nothing now, so both plans count and no board is named
  mkdir -p "$FLEET_DISPATCH_DIR"
  printf 'game\t%s\nsite\t%s\n' "$(date +%F)" "$(date +%F)" > "$FLEET_DISPATCH_DIR/plans-capped"
  run "$SUBJECT" chain --check --kpi plans_unqueued
  assert_failure 1
  assert_line --partial 'plans_unqueued 2 (max 0)'
  run "$SUBJECT" chain
  refute_output --partial 'leaves out the plans'
}

# loose_fixture -- chain_fixture plus a ledger plan with one phase still open (a plan whose phases all landed claims no row of its epic, ar-6541), with epic ar-9, a board feed of two open rows
# (approved an hour ago, past the two reconcile passes a loose row is given; an #of/ar-9 leaf nothing takes, and one the plan's phase takes) and a readable, empty chain event log
loose_fixture() {
  chain_fixture
  export PLAN_LEDGER="$SANDBOX/approved.jsonl"
  printf '# Plan\n\nepic: ar-9\n\n## Phases\n\n- [x] P1 one\n- [x] P2 close out ar-92 (takes ar-92)\n- [ ] P4 later\n' > "$SANDBOX/done.md"
  jq -nc --arg p "$SANDBOX/done.md" --argjson e "$(( $(date +%s) - 3600 ))" '{epoch: $e, plan: $p, project: "game", session: "gone"}' >> "$PLAN_LEDGER"
  printf '#!/usr/bin/env bash\nexit 0\n' > "$SANDBOX/bin/agent-queue"
  mv "$SANDBOX/bin/notes" "$SANDBOX/bin/notes.orig"
  printf '#!/usr/bin/env bash\n[ "$1" != log ] || { [ ! -e %q ] || exit 2; cat %q 2>/dev/null; exit 0; }\nexec %q "$@"\n' \
    "$SANDBOX/log.fail" "$SANDBOX/notes.log.jsonl" "$SANDBOX/bin/notes.orig" > "$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/agent-queue" "$SANDBOX/bin/notes"
  jq -cn '{rows: [{project: "game", owner: "agent", state: "open", id: "ar-91", type: "fix", parent: "ar-9", text: "fix(x): nothing takes this", details: []},
                  {project: "game", owner: "agent", state: "open", id: "ar-92", type: "fix", parent: "ar-9", text: "fix(x): a phase takes this", details: []}]}' > "$BOARD.feed"
  : > "$SANDBOX/notes.log.jsonl"
  printf '%s\n' plan_rows_loose_max=0 >> "$KPI_THRESHOLDS"
}

@test "chain: plan_rows_loose counts an open row of an approved plan's epic that no phase takes, and names it (read-1-file-ctrl-o-jiggly-quasar P3)" {
  loose_fixture
  run "$SUBJECT" chain --check --kpi plan_rows_loose
  assert_failure 1
  assert_output 'plan_rows_loose 1 (max 0)'
  run "$SUBJECT" chain
  assert_line 'plan_rows_loose: no phase takes game:ar-91 (done.md)'
  # NEGATIVE CONTROL: the phase takes it, so none is loose
  printf -- '- [x] P3 close out ar-91 (takes ar-91)\n' >> "$SANDBOX/done.md"
  rm -f "$FLEET_BENCH_DIR"/chain.*.counts
  run "$SUBJECT" chain --check --kpi plan_rows_loose
  assert_success
  run "$SUBJECT" chain --json
  assert_equal "$(jq -r '.plan_rows_loose["7d"]' <<<"$output")" 0
}

@test "chain: plan_rows_loose counts a row only once reconcile_plans had two passes to take it (ar-13276)" {
  loose_fixture
  jq -nc --arg t "$(date -Is -d '2 minutes ago')" '{ts: $t, action: "filed", lane: "agent", id: "ar-91", text: "fix(x): found"}' > "$SANDBOX/notes.log.jsonl"
  run "$SUBJECT" chain --check --kpi plan_rows_loose
  assert_success
  # NEGATIVE CONTROL: the same row an hour old is one the passes failed to take
  jq -nc --arg t "$(date -Is -d '1 hour ago')" '{ts: $t, action: "filed", lane: "agent", id: "ar-91", text: "fix(x): found"}' > "$SANDBOX/notes.log.jsonl"
  rm -f "$FLEET_BENCH_DIR"/chain.*.counts
  run "$SUBJECT" chain --check --kpi plan_rows_loose
  assert_failure 1
  assert_output 'plan_rows_loose 1 (max 0)'
}

@test "chain: plan_rows_loose counts no row of the epic of a plan whose phases all landed (ar-6541)" {
  loose_fixture
  run "$SUBJECT" chain --check --kpi plan_rows_loose
  assert_failure 1
  # NEGATIVE CONTROL above: the open phase makes ar-91 loose; ticked, the epic's row is its own work
  sed -i 's/^- \[ \] P4 later$/- [x] P4 later/' "$SANDBOX/done.md"
  rm -f "$FLEET_BENCH_DIR"/chain.*.counts
  run "$SUBJECT" chain --check --kpi plan_rows_loose
  assert_success
}

@test "chain: plan_rows_loose counts no row of a standing epic a plan names, only the rows its items filed" {
  loose_fixture
  jq -c '.rows += [{project: "game", owner: "human", state: "open", id: "ar-9", type: "epic", parent: null, text: "epic(x): X to standard #c1109", details: []}]' \
    "$BOARD.feed" > "$BOARD.feed.new" && mv "$BOARD.feed.new" "$BOARD.feed"
  run "$SUBJECT" chain --check --kpi plan_rows_loose
  assert_success
  # NEGATIVE CONTROL: a feature epic of the same id makes its row loose again
  sed -i 's/X to standard/every X is fast/' "$BOARD.feed"
  rm -f "$FLEET_BENCH_DIR"/chain.*.counts
  run "$SUBJECT" chain --check --kpi plan_rows_loose
  assert_failure 1
  assert_output 'plan_rows_loose 1 (max 0)'
}

@test "chain: plan_rows_loose counts the row of a plan approved 40 days ago like a new one's: no age limit (ar-12392)" {
  loose_fixture
  jq -c '.epoch -= 40 * 86400' "$PLAN_LEDGER" > "$PLAN_LEDGER.new" && mv "$PLAN_LEDGER.new" "$PLAN_LEDGER"
  run "$SUBJECT" chain --check --kpi plan_rows_loose
  assert_failure 1
  assert_output 'plan_rows_loose 1 (max 0)'
}

# loose_from_item_fixture: every phase landed, and the one loose row is a row an item of the plan filed (an epic's row
# is the epic's own work once the plan is finished, ar-6541); the item is gone from the active queue, so the plan is orphaned for it alone
loose_from_item_fixture() {
  loose_fixture
  sed -i -e '/^epic:/d' -e 's/^- \[ \] P4 later$/- [x] P4 later/' "$SANDBOX/done.md"
  # done today, as agent-queue lists it: in every --state all listing, in no active one
  printf '#!/usr/bin/env bash\n[ "$1" != list ] || [[ " $* " != *" all "* ]] || echo %q\nexit 0\n' "{\"slug\":\"item-a\",\"plan\":\"/x/done.md\",\"row\":\"ar-90\",\"state\":\"done\",\"file\":\"/q/done/$(date +%F)/item-a.md\"}" > "$SANDBOX/bin/agent-queue"
  printf '%s\n' '{"action":"filed","lane":"agent","id":"ar-91","text":"#agent #from/item-a fix(x): found"}' > "$SANDBOX/notes.log.jsonl"
}

@test "chain: plans_unqueued leaves out a finished plan with loose rows; plan_rows_loose counts those (ar-6523)" {
  loose_from_item_fixture
  run "$SUBJECT" chain --json
  assert_success
  assert_equal "$(jq -r '.plan_rows_loose["7d"]' <<<"$output")" 1
  assert_equal "$(jq -r '.plans_unqueued["7d"]' <<<"$output")" 0
  # NEGATIVE CONTROL: an open phase nothing carries is unqueued work
  printf -- '- [ ] P3 three\n' >> "$SANDBOX/done.md"
  rm -f "$FLEET_BENCH_DIR"/chain.*.counts
  run "$SUBJECT" chain --json
  assert_success
  assert_equal "$(jq -r '.plans_unqueued["7d"]' <<<"$output")" 1
}

@test "chain: a ledger plan whose file is gone counts nothing and writes no error to the probe evidence (ar-6523)" {
  loose_from_item_fixture
  jq -nc --arg p "$SANDBOX/gone.md" --argjson e "$(date +%s)" '{epoch: $e, plan: $p, project: "game", session: "gone"}' >> "$PLAN_LEDGER"
  run --separate-stderr "$SUBJECT" chain --json
  assert_success
  assert_equal "$(jq -r '.plans_unqueued["7d"]' <<<"$output")" 0
  refute [ -n "$(grep -F gone.md <<<"$stderr")" ]
}

@test "chain: plan_rows_loose counts a row the plan's item filed, and reads ? when the chain event log cannot be read (P3)" {
  loose_fixture
  sed -i '/^epic:/d' "$SANDBOX/done.md"
  printf '#!/usr/bin/env bash\n[ "$1" != list ] || echo %q\nexit 0\n' '{"slug":"item-a","plan":"/x/done.md","row":"ar-90","state":"queued"}' > "$SANDBOX/bin/agent-queue"
  printf '%s\n' '{"action":"filed","lane":"agent","id":"ar-91","text":"#agent #from/item-a fix(x): found"}' > "$SANDBOX/notes.log.jsonl"
  run "$SUBJECT" chain --json
  assert_equal "$(jq -r '.plan_rows_loose["7d"]' <<<"$output")" 1
  touch "$SANDBOX/log.fail"
  rm -f "$FLEET_BENCH_DIR"/chain.*.counts
  run "$SUBJECT" chain --json
  assert_success
  assert_equal "$(jq -r '.plan_rows_loose["7d"]' <<<"$output")" null
}
