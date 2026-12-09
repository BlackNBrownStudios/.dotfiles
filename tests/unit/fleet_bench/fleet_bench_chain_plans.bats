#!/usr/bin/env bats
# fleet-bench, the chain's intake and plan links (lib/chain.sh, chain-plans.sh): requested_unstarted_h, wants_unstamped, plans_unqueued, plan_rows_loose.
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.
# shard-seconds: 14 (estimated at 0.9 s a test, the rate the old fleet_bench_reports.bats measured; tests/shard.sh reads it until main's table lists this file)

load 'common'
bats_require_minimum_version 1.5.0

@test "chain: requested_unstarted_h is the oldest open #requested agent row; started and unrequested rows do not count" {
  chain_fixture
  local old new
  old=$(date -u -d "@$((T0 - 3 * 86400))" +%F) new=$(date -u -d "@$((T0 - 86400))" +%F)
  jq -cn --arg old "$old" --arg new "$new" '{rows: [
    {project: "game", id: "g-2", lane: "agent", state: "open", requested: true, since: $new, tags: []},
    {project: "game", id: "g-3", lane: "agent", state: "doing", requested: true, since: "2020-01-01", tags: []},
    {project: "game", id: "g-4", lane: "agent", state: "open", requested: false, since: "2020-01-01", tags: []},
    {project: "game", id: "g-5", lane: "agent", state: "open", requested: true, since: $old, tags: []}]}' > "$BJSON"
  run "$SUBJECT" chain --json
  assert_success
  local h; h=$(jq -r '.requested_unstarted_h["7d"]' <<<"$output")
  [ "$h" -ge 72 ] && [ "$h" -lt 96 ] || fail "oldest open requested row reads $h hours"
}

@test "chain: wants_unstamped is the share of human-channel adds in the window with no #requested (an event naming its channel was stamped by the writer); session, sheet-lane and old events do not count" {
  chain_fixture
  local day old; day=$(date -d "@$((T0 - 86400))" +%F) old=$(date -d "@$((T0 - 20 * 86400))" +%F)
  jq -cn --arg d "$day" --arg o "$old" '
    {ts: "\($d)T10:00:00.1-08:00", lane: "agent", action: "added", from: "game", by: "human", text: "fix(a): one #requested"},
    {ts: "\($d)T10:01:00.1-08:00", lane: "agent", action: "added", from: "game", by: "human", text: "fix(a): two"},
    {ts: "\($d)T10:02:00.1-08:00", lane: "agent", action: "filed", from: "tools", text: "fix(a): three"},
    {ts: "\($d)T10:02:30.1-08:00", lane: "agent", action: "filed", from: "tools", want: "outbox", text: "the raw words, stamped by the writer"},
    {ts: "\($d)T10:03:30.1-08:00", lane: "human", action: "filed", from: "tools", text: "a sheet row can never be stamped"},
    {ts: "\($d)T10:03:00.1-08:00", action: "moved", from: "outbox", by: "human", text: "fix(a): moved is not an add"},
    {ts: "\($d)T10:04:00.1-08:00", lane: "agent", action: "added", from: "game", by: "abc123", text: "fix(a): a session follow-up"},
    {ts: "\($o)T10:00:00.1-08:00", lane: "agent", action: "added", from: "game", by: "human", text: "fix(a): outside the window"}' > "$BENCH_INGEST"
  run "$SUBJECT" chain --json
  assert_success
  assert_equal "$(jq -r '.wants_unstamped["7d"]' <<<"$output")" 0.5
  run "$SUBJECT" chain
  assert_success
  assert_line 'wants_unstamped: 2 of 4 human-channel agent rows added in 7d carry no #requested, by project (game 1/2, tools 1/2)'
  # SENTINEL_SINCE (a watch's fix) starts the window at the fix: only the stamped add after it counts
  SENTINEL_SINCE=$(date -d "${day}T10:02:15-08:00" +%s) run "$SUBJECT" chain --json
  assert_success
  assert_equal "$(jq -r '.wants_unstamped["7d"]' <<<"$output")" 0
  # NEGATIVE CONTROL: a fix before the 10:02 unstamped add leaves it counted
  SENTINEL_SINCE=$(date -d "${day}T10:01:30-08:00" +%s) run "$SUBJECT" chain --json
  assert_equal "$(jq -r '.wants_unstamped["7d"]' <<<"$output")" 0.5
  # a row whose time cannot be read is never hidden by a watermark: it counts
  jq -cn --arg d "$day" '{ts: "\($d) late", lane: "agent", action: "added", from: "game", by: "human", text: "fix(a): no readable time"}' >> "$BENCH_INGEST"
  SENTINEL_SINCE=$(date -d "${day}T10:02:15-08:00" +%s) run "$SUBJECT" chain --json
  assert_equal "$(jq -r '.wants_unstamped["7d"]' <<<"$output")" 0.5
}

@test "chain: wants_unstamped counts a named runner's want-stamped filing as a human channel; a runner's own row is no channel" {
  chain_fixture
  local day; day=$(date -d "@$((T0 - 86400))" +%F)
  jq -cn --arg d "$day" '
    {ts: "\($d)T10:00:00.1-08:00", lane: "agent", action: "added", from: "game", by: "human", text: "fix(a): typed by hand"},
    {ts: "\($d)T10:01:00.1-08:00", lane: "agent", action: "filed", from: "game", by: "inbox-triage", want: "outbox", text: "an outbox line"},
    {ts: "\($d)T10:02:00.1-08:00", lane: "agent", action: "added", from: "game", by: "ask-sweep", want: "ask", text: "an answered ask"},
    {ts: "\($d)T10:03:00.1-08:00", lane: "agent", action: "added", from: "game", by: "fleet-bench", text: "check(watch): a runner row"},
    {ts: "\($d)T10:04:00.1-08:00", lane: "agent", action: "added", from: "game", by: "fleet-bench", want: "", text: "an empty want is no channel"},
    {ts: "\($d)T10:05:00.1-08:00", lane: "human", action: "filed", from: "game", by: "inbox-triage", want: "outbox", text: "a sheet row is never counted"}' > "$BENCH_INGEST"
  run "$SUBJECT" chain
  assert_success
  assert_line 'wants_unstamped: 1 of 3 human-channel agent rows added in 7d carry no #requested, by project (game 1/3)'
}

@test "chain: the table names the oldest open #requested row behind requested_unstarted_h" {
  chain_fixture
  jq -cn '{rows: [
    {project: "game", id: "g-2", lane: "agent", state: "open", requested: true, since: "2026-10-30", tags: []},
    {project: "game", id: "g-5", lane: "agent", state: "open", requested: true, since: "2026-10-20", tags: []},
    {project: "game", id: "g-6", lane: "agent", state: "doing", requested: true, since: "2020-01-01", tags: []}]}' > "$BJSON"
  run "$SUBJECT" chain
  assert_success
  assert_line --regexp '^requested_unstarted_h: oldest is game:g-5, open since 2026-10-20 \([0-9]+h\)$'
  # the same row is the gauge's subject, so Home's Outcome line can name it
  source "$SUBJECT"
  run bench_prom "$T0" '{"steps": []}'
  assert_line 'agent_bench_kpi_subject{kpi="requested_unstarted_h",subject="game:g-5"} 1'
  # the control: no #requested row open, no subject series
  jq -cn '{rows: []}' > "$BJSON"
  run bench_prom "$T0" '{"steps": []}'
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
  printf '#!/usr/bin/env bash\necho some-other-session\n' > "$SANDBOX/bin/agent-ask"
  printf '#!/usr/bin/env bash\nexit 0\n' > "$SANDBOX/bin/agent-queue"
  chmod +x "$SANDBOX/bin/agent-ask" "$SANDBOX/bin/agent-queue"
  run "$SUBJECT" chain --json
  assert_success
  assert_equal "$(jq -r '.plans_unqueued["7d"]' <<<"$output")" 1
  printf '#!/usr/bin/env bash\nexit 1\n' > "$SANDBOX/bin/agent-ask"
  run "$SUBJECT" chain --json
  assert_success
  assert_equal "$(jq -r '.plans_unqueued["7d"]' <<<"$output")" null
}

@test "chain: plans_unqueued leaves out a plan an open row or a filing record carries; a record of other phases carries none (ar-6523)" {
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
  printf '#!/usr/bin/env bash\necho some-other-session\n' > "$SANDBOX/bin/agent-ask"
  printf '#!/usr/bin/env bash\nexit 0\n' > "$SANDBOX/bin/agent-queue"
  chmod +x "$SANDBOX/bin/agent-ask" "$SANDBOX/bin/agent-queue"
  jq -cn '{rows: [{type: "chore", state: "open", raw: "- [ ] chore(x): two", details: ["Phase 2 of the plan /p/rowed.md: two"]}]}' > "$SANDBOX/plan-board.json"
  printf '#!/usr/bin/env bash\ncat %q\n' "$SANDBOX/plan-board.json" > "$SANDBOX/bin/plan-board"
  chmod +x "$SANDBOX/bin/plan-board"
  mkdir -p "$FLEET_DISPATCH_DIR"
  # NEGATIVE CONTROL: partial's record filed phase 2 alone, so its open phase 3 is carried by nothing
  printf '%s\t2,3\n%s\t2\n' "$HOME/.claude/plans/filed.md" "$HOME/.claude/plans/partial.md" > "$FLEET_DISPATCH_DIR/plans-filed"
  BENCH_BOARD_CMD=plan-board run "$SUBJECT" chain --json
  assert_success
  assert_equal "$(jq -r '.plans_unqueued["7d"]' <<<"$output")" 1
  # a board that cannot be read carries nothing it can show: unreadable, not 3
  BENCH_BOARD_CMD=false run "$SUBJECT" chain --json
  assert_equal "$(jq -r '.plans_unqueued["7d"]' <<<"$output")" null
}

@test "chain: plans_unqueued leaves out every plan while reconcile_plans is switched off, and the table names them (ar-6523)" {
  chain_fixture
  export PLAN_LEDGER="$SANDBOX/approved.jsonl" BENCH_DISPATCH_CONF="$SANDBOX/fleet-dispatch.conf"
  printf '%s\n' plans_unqueued_max=0 >> "$KPI_THRESHOLDS"
  printf '## Phases\n\n- [x] one\n- [ ] two\n' > "$SANDBOX/open.md"
  jq -nc --arg p "$SANDBOX/open.md" --argjson e "$(date +%s)" '{epoch: $e, plan: $p, project: "game", session: "gone"}' >> "$PLAN_LEDGER"
  printf '#!/usr/bin/env bash\necho some-other-session\n' > "$SANDBOX/bin/agent-ask"
  printf '#!/usr/bin/env bash\nexit 0\n' > "$SANDBOX/bin/agent-queue"
  chmod +x "$SANDBOX/bin/agent-ask" "$SANDBOX/bin/agent-queue"
  printf '# off while intake is held\nDISPATCH_PLAN_RECONCILE=0\n' > "$BENCH_DISPATCH_CONF"
  run "$SUBJECT" chain --check --kpi plans_unqueued
  assert_success
  run "$SUBJECT" chain
  assert_line "plans_unqueued: leaves out 1 plans while reconcile_plans is off (DISPATCH_PLAN_RECONCILE=0 in fleet-dispatch.conf); turning it back on is the human's call: open.md"
  # reconcile_plans runs only on 1, so any other value is off
  printf "DISPATCH_PLAN_RECONCILE='no'\n" > "$BENCH_DISPATCH_CONF"
  rm -f "$FLEET_BENCH_DIR"/chain.*.counts
  run "$SUBJECT" chain --check --kpi plans_unqueued
  assert_success
  # NEGATIVE CONTROL: with reconcile_plans on, a plan it did not file is a link that broke: counted, no plan left out;
  # the first line of a repeated key is the one dispatch runs with (dispatch_conf_load), so a later 0 is not read
  printf 'DISPATCH_PLAN_RECONCILE=1\nDISPATCH_PLAN_RECONCILE=0\n' > "$BENCH_DISPATCH_CONF"
  rm -f "$FLEET_BENCH_DIR"/chain.*.counts
  run "$SUBJECT" chain --check --kpi plans_unqueued
  assert_failure 1
  assert_output 'plans_unqueued 1 (max 0)'
  run "$SUBJECT" chain
  refute_output --partial 'leaves out'
}

@test "chain: plans_unqueued leaves out a plan reconcile_plans left for another day, and names it; a record older than yesterday holds nothing (ar-6523)" {
  chain_fixture
  export PLAN_LEDGER="$SANDBOX/approved.jsonl" BENCH_DISPATCH_CONF="$SANDBOX/fleet-dispatch.conf" FLEET_DISPATCH_DIR="$SANDBOX/dispatch"
  printf '%s\n' plans_unqueued_max=0 >> "$KPI_THRESHOLDS"
  printf 'DISPATCH_PLAN_RECONCILE=1\n' > "$BENCH_DISPATCH_CONF"
  for p in waits huge; do
    printf '## Phases\n\n- [ ] one\n- [ ] two\n' > "$SANDBOX/$p.md"
    jq -nc --arg p "$SANDBOX/$p.md" --argjson e "$(date +%s)" '{epoch: $e, plan: $p, project: "game", session: "gone"}' >> "$PLAN_LEDGER"
  done
  printf '#!/usr/bin/env bash\necho some-other-session\n' > "$SANDBOX/bin/agent-ask"
  printf '#!/usr/bin/env bash\nexit 0\n' > "$SANDBOX/bin/agent-queue"
  chmod +x "$SANDBOX/bin/agent-ask" "$SANDBOX/bin/agent-queue"
  mkdir -p "$FLEET_DISPATCH_DIR"
  printf '%s\t%s\tday\n%s\t%s\tbig\n' "$HOME/.claude/plans/waits.md" "$(date +%F)" "$SANDBOX/huge.md" "$(date +%F)" > "$FLEET_DISPATCH_DIR/plans-held"
  run "$SUBJECT" chain --check --kpi plans_unqueued
  assert_success
  run "$SUBJECT" chain
  assert_line "plans_unqueued: leaves out 1 plans reconcile_plans left for another day (DISPATCH_PLAN_RECONCILE_DAY): waits.md"
  assert_line "plans_unqueued: leaves out 1 plans with more open phases than a whole DISPATCH_PLAN_RECONCILE_DAY, which file only by hand (agent-queue add --plan): huge.md"
  # yesterday's record holds until the new day's first pass rewrites it, so midnight trips nothing
  sed -i "s/\t$(date +%F)\t/\t$(date -d yesterday +%F)\t/" "$FLEET_DISPATCH_DIR/plans-held"
  rm -f "$FLEET_BENCH_DIR"/chain.*.counts
  run "$SUBJECT" chain --check --kpi plans_unqueued
  assert_success
  # NEGATIVE CONTROL: an older record holds nothing, so both count
  sed -i "s/\t$(date -d yesterday +%F)\t/\t2000-01-01\t/" "$FLEET_DISPATCH_DIR/plans-held"
  rm -f "$FLEET_BENCH_DIR"/chain.*.counts
  run "$SUBJECT" chain --check --kpi plans_unqueued
  assert_failure 1
  assert_output 'plans_unqueued 2 (max 0)'
}

@test "chain: plans_unqueued counts every orphaned plan, since no daily cap holds a plan's phases" {
  chain_fixture
  export PLAN_LEDGER="$SANDBOX/approved.jsonl" FLEET_DISPATCH_DIR="$SANDBOX/dispatch"
  printf '%s\n' plans_unqueued_max=0 >> "$KPI_THRESHOLDS"
  printf '## Phases\n\n- [x] one\n- [ ] two\n' > "$SANDBOX/open.md"
  printf '## Phases\n\n- [ ] one\n' > "$SANDBOX/other.md"
  jq -nc --arg p "$SANDBOX/open.md" --argjson e "$(date +%s)" '{epoch: $e, plan: $p, project: "game", session: "gone"}' >> "$PLAN_LEDGER"
  jq -nc --arg p "$SANDBOX/other.md" --argjson e "$(date +%s)" '{epoch: $e, plan: $p, project: "site", session: "gone"}' >> "$PLAN_LEDGER"
  printf '#!/usr/bin/env bash\necho some-other-session\n' > "$SANDBOX/bin/agent-ask"
  printf '#!/usr/bin/env bash\nexit 0\n' > "$SANDBOX/bin/agent-queue"
  chmod +x "$SANDBOX/bin/agent-ask" "$SANDBOX/bin/agent-queue"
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
# (an #of/ar-9 leaf nothing takes, and one the plan's phase takes) and a readable, empty chain event log
loose_fixture() {
  chain_fixture
  export PLAN_LEDGER="$SANDBOX/approved.jsonl"
  printf '# Plan\n\nepic: ar-9\n\n## Phases\n\n- [x] P1 one\n- [x] P2 close out ar-92 (takes ar-92)\n- [ ] P4 later\n' > "$SANDBOX/done.md"
  jq -nc --arg p "$SANDBOX/done.md" --argjson e "$(date +%s)" '{epoch: $e, plan: $p, project: "game", session: "gone"}' >> "$PLAN_LEDGER"
  printf '#!/usr/bin/env bash\nexit 0\n' > "$SANDBOX/bin/agent-queue"
  mv "$SANDBOX/bin/notes" "$SANDBOX/bin/notes.orig"
  printf '#!/usr/bin/env bash\n[ "$1" != log ] || { [ ! -e %q ] || exit 2; cat %q 2>/dev/null; exit 0; }\nexec %q "$@"\n' \
    "$SANDBOX/log.fail" "$SANDBOX/notes.log.jsonl" "$SANDBOX/bin/notes.orig" > "$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/agent-queue" "$SANDBOX/bin/notes"
  jq -cn '{rows: [{project: "game", lane: "agent", state: "open", id: "ar-91", type: "fix", parent: "ar-9", text: "fix(x): nothing takes this", details: []},
                  {project: "game", lane: "agent", state: "open", id: "ar-92", type: "fix", parent: "ar-9", text: "fix(x): a phase takes this", details: []}]}' > "$BOARD.feed"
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

@test "chain: plan_rows_loose counts no row of the epic of a one-change plan with Results, and counts it before (plan_open)" {
  loose_fixture
  printf '# Plan\n\nepic: ar-9\n\nOne change.\n' > "$SANDBOX/done.md"
  run "$SUBJECT" chain --check --kpi plan_rows_loose
  # NEGATIVE CONTROL: no checklist and no Results yet is live work, so its epic's rows are loose
  assert_failure 1
  printf '\n## Results\n\nLanded.\n' >> "$SANDBOX/done.md"
  rm -f "$FLEET_BENCH_DIR"/chain.*.counts
  run "$SUBJECT" chain --check --kpi plan_rows_loose
  assert_success
}

@test "chain: plan_rows_loose counts no row of a standing epic a plan names, only the rows its items filed" {
  loose_fixture
  jq -c '.rows += [{project: "game", lane: "human", state: "open", id: "ar-9", type: "epic", parent: null, text: "epic(x): X to standard #c1109", details: []}]' \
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

# loose_from_item_fixture: every phase landed, and the one loose row is a row an item of the plan filed (an epic's row
# is the epic's own work once the plan is finished, ar-6541); the item is gone from the active queue, so the plan is orphaned for it alone
loose_from_item_fixture() {
  loose_fixture
  sed -i -e '/^epic:/d' -e 's/^- \[ \] P4 later$/- [x] P4 later/' "$SANDBOX/done.md"
  printf '#!/usr/bin/env bash\n[ "$1" != list ] || [[ " $* " != *" all "* ]] || echo %q\nexit 0\n' '{"slug":"item-a","plan":"/x/done.md","row":"ar-90"}' > "$SANDBOX/bin/agent-queue"
  printf '%s\n' '{"action":"filed","lane":"agent","id":"ar-91","text":"#agent #from/item-a fix(x): found"}' > "$SANDBOX/notes.log.jsonl"
}

@test "chain: plans_unqueued leaves out a plan orphaned for its loose rows alone; plan_rows_loose counts those (ar-6523)" {
  loose_from_item_fixture
  printf '#!/usr/bin/env bash\necho some-other-session\n' > "$SANDBOX/bin/agent-ask"
  chmod +x "$SANDBOX/bin/agent-ask"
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
  printf '#!/usr/bin/env bash\necho some-other-session\n' > "$SANDBOX/bin/agent-ask"
  chmod +x "$SANDBOX/bin/agent-ask"
  jq -nc --arg p "$SANDBOX/gone.md" --argjson e "$(date +%s)" '{epoch: $e, plan: $p, project: "game", session: "gone"}' >> "$PLAN_LEDGER"
  run --separate-stderr "$SUBJECT" chain --json
  assert_success
  assert_equal "$(jq -r '.plans_unqueued["7d"]' <<<"$output")" 0
  refute [ -n "$(grep -F gone.md <<<"$stderr")" ]
}

@test "chain: plan_rows_loose counts a row the plan's item filed, and reads ? when the chain event log cannot be read (P3)" {
  loose_fixture
  sed -i '/^epic:/d' "$SANDBOX/done.md"
  printf '#!/usr/bin/env bash\n[ "$1" != list ] || echo %q\nexit 0\n' '{"slug":"item-a","plan":"/x/done.md","row":"ar-90"}' > "$SANDBOX/bin/agent-queue"
  printf '%s\n' '{"action":"filed","lane":"agent","id":"ar-91","text":"#agent #from/item-a fix(x): found"}' > "$SANDBOX/notes.log.jsonl"
  run "$SUBJECT" chain --json
  assert_equal "$(jq -r '.plan_rows_loose["7d"]' <<<"$output")" 1
  touch "$SANDBOX/log.fail"
  rm -f "$FLEET_BENCH_DIR"/chain.*.counts
  run "$SUBJECT" chain --json
  assert_success
  assert_equal "$(jq -r '.plan_rows_loose["7d"]' <<<"$output")" null
}
