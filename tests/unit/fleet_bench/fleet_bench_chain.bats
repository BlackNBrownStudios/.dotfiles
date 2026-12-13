#!/usr/bin/env bats
# fleet-bench, the work chain (lib/chain.sh): every link's KPI and bound, chain --check and --kpi, request_to_live_h, prio_default, inflow and merged_open_rows.
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.
# shard-seconds: 20 (estimated at 0.9 s a test, the rate the old fleet_bench_reports.bats measured; tests/shard.sh reads it until main's table lists this file)

load 'common'
bats_require_minimum_version 1.5.0

@test "chain: queue_net_24h is the queued step's in minus out; an unreadable record reads null" {
  pipeline_fixture
  run "$SUBJECT" pipeline --json
  local want; want=$(jq -c '.steps[] | select(.step == "queued") | .in_24h - .out_24h' <<<"$output")
  run "$SUBJECT" chain --json
  assert_equal "$(jq -c '.queue_net_24h["7d"]' <<<"$output")" "$want"
  BENCH_STEPS_CMD=false run "$SUBJECT" chain --json
  assert_equal "$(jq -c '.queue_net_24h["7d"]' <<<"$output")" null
}

@test "chain: uncaused_close_share counts the failed closes in the window with no end_reason over every close, and a threshold trips it" {
  chain_fixture
  printf '%s\n' uncaused_close_share_max=0.02 >> "$KPI_THRESHOLDS"
  at() { date -u -d "@$((T0 - $1))" +%Y-%m-%dT%H:%M:%SZ; }
  {
    item ok1 done high board:game:g-2 "{\"status\":\"ok\",\"finished\":\"$(at 3600)\"}"
    item f1 done high board:game:g-3 "{\"status\":\"failed\",\"end_reason\":\"provider\",\"finished\":\"$(at 3600)\"}"
    item f2 done high board:game:g-4 "{\"status\":\"failed\",\"finished\":\"$(at 3600)\"}"
    item f3 done high board:game:g-5 "{\"status\":\"failed\",\"finished\":\"$(at 864000)\"}"
    item c1 done high canary "{\"status\":\"failed\",\"finished\":\"$(at 3600)\"}"
  } > "$DONE"
  run "$SUBJECT" chain --json
  assert_success
  # f2 is the one uncaused close of the four in the window (c1 is a canary failed by its oracle: a cause); f3 closed before it
  assert_equal "$(jq -r '.uncaused_close_share["7d"]' <<<"$output")" 0.25
  run "$SUBJECT" chain --check
  assert_failure
  assert_output --partial 'uncaused_close_share 0.25 (max 0.02)'
}

@test "chain --kpi: trips on its own KPI only, reads one count an hour, and refuses a key outside the chain" {
  chain_fixture
  printf '%s\n' uncaused_close_share_max=0.02 >> "$KPI_THRESHOLDS"
  at() { date -u -d "@$((T0 - $1))" +%Y-%m-%dT%H:%M:%SZ; }
  {
    item ok1 done high board:game:g-2 "{\"status\":\"ok\",\"finished\":\"$(at 3600)\"}"
    item f2 done high board:game:g-4 "{\"status\":\"failed\",\"finished\":\"$(at 3600)\"}"
  } > "$DONE"
  run "$SUBJECT" chain --check --kpi uncaused_close_share
  assert_failure 1
  assert_output 'uncaused_close_share 0.5 (max 0.02)'
  # negative control: another chain KPI's watch passes while this one is past
  run "$SUBJECT" chain --check --kpi doctor_fail
  assert_success
  assert_output ''
  run "$SUBJECT" chain --json --kpi uncaused_close_share
  assert_equal "$(jq -r 'keys | join(" ")' <<<"$output")" uncaused_close_share
  # the second probe of the hour reads the first one's count, not the sources
  : > "$DONE"
  BENCH_NOW=$((T0 + 3299)) run "$SUBJECT" chain --check --kpi uncaused_close_share
  assert_failure 1
  # the cache holds counts, not verdicts: a bound edited since grades the cached count at once
  printf '%s\n' uncaused_close_share_max=0.9 >> "$KPI_THRESHOLDS"
  BENCH_NOW=$((T0 + 3299)) run "$SUBJECT" chain --check --kpi uncaused_close_share
  assert_success
  printf '%s\n' uncaused_close_share_max=0.02 >> "$KPI_THRESHOLDS"
  # a watch with a fix watermark on a KPI that ignores one reads the hour's count: one count per resolved
  # chain-<key> watch held the pass lock an hour (ar-7458)
  SENTINEL_SINCE=$((T0 - 60)) run "$SUBJECT" chain --check --kpi uncaused_close_share
  assert_failure 1
  [ ! -e "$FLEET_BENCH_DIR/chain.$((T0 - 60)).counts" ] || fail "uncaused_close_share counted again under a watermark it ignores"
  # NEGATIVE CONTROL: each CHAIN_FIX_KEYS KPI reads its own count, never one taken without its watermark
  local k
  for k in ledger_coverage untracked_merged_prs merged_open_rows wants_unstamped reds_unfixed; do
    rm -f "$FLEET_BENCH_DIR/chain.$((T0 - 60)).counts"
    SENTINEL_SINCE=$((T0 - 60)) run "$SUBJECT" chain --check --kpi "$k"
    [ "$status" -le 2 ] || fail "$k: exit $status: $output"
    assert_equal "$(head -1 "$FLEET_BENCH_DIR/chain.$((T0 - 60)).counts" 2>/dev/null)" "$T0"
  done
  # past CHAIN_SNAPSHOT_MAX_S it counts again, and a count from the future is never reused
  BENCH_NOW=$((T0 + 3300)) run "$SUBJECT" chain --check --kpi uncaused_close_share
  assert_success
  assert_equal "$(head -1 "$FLEET_BENCH_DIR/chain.0.counts")" $((T0 + 3300))
  run "$SUBJECT" chain --check --kpi uncaused_close_share
  assert_success
  assert_equal "$(head -1 "$FLEET_BENCH_DIR/chain.0.counts")" "$T0"
  # a recheck reads the sources now, never a count taken before it started (ar-6517), and a later
  # watch of the same recheck reads the count it took; a daemon pass still reads the hour's count
  item f2 done high board:game:g-4 "{\"status\":\"failed\",\"finished\":\"$(at 3600)\"}" > "$DONE"
  BENCH_NOW=$((T0 + 60)) run "$SUBJECT" chain --check --kpi uncaused_close_share
  assert_success
  BENCH_NOW=$((T0 + 60)) SENTINEL_RECHECK_AT=$((T0 + 30)) run "$SUBJECT" chain --check --kpi uncaused_close_share
  assert_failure 1
  assert_equal "$(head -1 "$FLEET_BENCH_DIR/chain.0.counts")" $((T0 + 60))
  : > "$DONE"
  BENCH_NOW=$((T0 + 90)) SENTINEL_RECHECK_AT=$((T0 + 30)) run "$SUBJECT" chain --check --kpi uncaused_close_share
  assert_failure 1
  # a source that cannot be read leaves the KPI unknown, never past and never clear (ar-5413), and is
  # counted again on the next probe
  rm "$FLEET_BENCH_DIR/chain.0.counts"; mv "$BENCH_DOCTOR_LAST" "$BENCH_DOCTOR_LAST.off"
  run "$SUBJECT" chain --check --kpi doctor_fail
  assert_failure 2
  assert_output 'unreadable: doctor_fail could not be counted'
  # the whole chain exits 1 while any KPI is past its bound, and names the unreadable one only after
  run "$SUBJECT" chain --check
  assert_failure 1
  assert_output --partial 'untracked_merged_prs 1 (max 0)'
  refute_output --partial 'unreadable:'
  # with every chain KPI bounded and none past, it names each one the count could not read (this
  # fixture has no source for several), and only those
  cp "$KPI_THRESHOLDS" "$SANDBOX/thresholds"
  sed -n 's/^KPI_CHAIN="\(.*\)"$/\1/p' "$SUBJECT_SRC" | tr ' ' '\n' > "$SANDBOX/chain.keys"
  sed 's/$/_max=1000000/' "$SANDBOX/chain.keys" > "$KPI_THRESHOLDS"
  printf '%s\n' ledger_coverage_min=0 epic_linked_share_min=0 >> "$KPI_THRESHOLDS"
  run "$SUBJECT" chain --check
  assert_failure 2
  [[ "$output" =~ ^unreadable:\ (.*)\ could\ not\ be\ counted$ ]] || fail "$output"
  assert_equal "$(tr ' ' '\n' <<<"${BASH_REMATCH[1]}" | sort)" "$(sed -n 's/=?$//p' "$FLEET_BENCH_DIR/chain.0.counts" | grep -xFf "$SANDBOX/chain.keys" | sort)"
  [[ " ${BASH_REMATCH[1]} " == *" doctor_fail "* ]] || fail "$output"
  mv "$SANDBOX/thresholds" "$KPI_THRESHOLDS"
  # a count that cannot run (another probe holds the lock past the wait) is unreadable to a probe, and
  # a plain error to the table
  rm -f "$FLEET_BENCH_DIR/chain.0.counts"
  exec 9>"$FLEET_BENCH_DIR/chain.lock"; flock 9
  CHAIN_LOCK_WAIT_S=0 run "$SUBJECT" chain --check --kpi doctor_fail
  assert_failure 2
  assert_output 'unreadable: the chain count failed'
  CHAIN_LOCK_WAIT_S=0 run "$SUBJECT" chain --kpi doctor_fail
  assert_failure 1
  refute_output --partial 'unreadable:'
  exec 9>&-
  # an empty window is a share over nothing, read: it neither trips nor reads unreadable
  run "$SUBJECT" chain --check --kpi uncaused_close_share
  assert_success
  grep -qx 'uncaused_close_share=-' "$FLEET_BENCH_DIR/chain.0.counts" || fail "$(cat "$FLEET_BENCH_DIR/chain.0.counts")"
  # a stage-gate FAIL is a project short of its stage, owned by its gap rows: not counted (ar-6518)
  printf 'FAIL  lab project "shooter" fails 1 row(s) of #beta (at beta); see: project-stage-check shooter\n' > "$BENCH_DOCTOR_LAST"
  run "$SUBJECT" chain --check --kpi doctor_fail
  assert_success
  rm -f "$FLEET_BENCH_DIR/chain.0.counts"
  printf 'FAIL  line 4: an epic belongs on the human sheet\n' >> "$BENCH_DOCTOR_LAST"
  run "$SUBJECT" chain --check --kpi doctor_fail
  assert_failure 1
  assert_output 'doctor_fail 1 (max 0)'
  # negative control: a FAIL that only names the tool is still a doctor break
  rm -f "$FLEET_BENCH_DIR/chain.0.counts"
  printf 'FAIL  project-stage-check is missing, so no stage of "shooter" was read\n' >> "$BENCH_DOCTOR_LAST"
  run "$SUBJECT" chain --check --kpi doctor_fail
  assert_failure 1
  assert_output 'doctor_fail 2 (max 0)'
  run "$SUBJECT" chain --check --kpi not_a_kpi
  assert_failure 2
  assert_output --partial 'not_a_kpi is not a chain KPI'
  run "$SUBJECT" chain --check --kpi
  assert_failure 2
}

@test "kpi --check: reads the chain count the chain-<key> watches took, not a count of its own (ar-7464)" {
  chain_fixture
  printf '%s\n' uncaused_close_share_max=0.02 >> "$KPI_THRESHOLDS"
  at() { date -u -d "@$((T0 - $1))" +%Y-%m-%dT%H:%M:%SZ; }
  item f2 done high board:game:g-4 "{\"status\":\"failed\",\"finished\":\"$(at 3600)\"}" > "$DONE"
  run "$SUBJECT" chain --check --kpi uncaused_close_share
  assert_failure 1
  # the sources change, and the probe of a later watch in the same pass still grades the pass's count
  : > "$DONE"
  BENCH_NOW=$((T0 + 60)) run "$SUBJECT" kpi --check '^uncaused_close_share$'
  assert_failure 1
  assert_output --partial 'uncaused_close_share 1 '
  # negative control: the KPI table a person reads counts now
  BENCH_NOW=$((T0 + 60)) run "$SUBJECT" kpi --json
  assert_success
  [ "$(jq -c '.uncaused_close_share["7d"]' <<<"$output")" != 1 ] || fail "kpi --json read the cached count"
  # a recheck counts now
  BENCH_NOW=$((T0 + 60)) SENTINEL_RECHECK_AT=$((T0 + 30)) run "$SUBJECT" kpi --check '^uncaused_close_share$'
  assert_success
  # a scope that names no chain KPI takes no chain count, nor waits on another probe's
  rm "$FLEET_BENCH_DIR/chain.0.counts"
  BENCH_NOW=$((T0 + 90)) run "$SUBJECT" kpi --check '^unowned'
  [ ! -e "$FLEET_BENCH_DIR/chain.0.counts" ] || fail "a check that names no chain KPI counted the chain"
  # a chain count it could not take (here the lock cannot open) is UNKNOWN to Sentinel, never clear
  rm -f "$FLEET_BENCH_DIR/chain.lock" && mkdir "$FLEET_BENCH_DIR/chain.lock"
  BENCH_NOW=$((T0 + 90)) run "$SUBJECT" kpi --check '^uncaused_close_share$'
  assert_failure 2
  assert_output --partial 'unreadable: uncaused_close_share'
}

@test "chain: a Forgejo row (host/owner/repo) is covered by the item that names owner/repo#N" {
  chain_fixture
  jq -c 'if .number == 7 then .repo = "git.example.test/O/R" else . end' "$FLEET_BENCH_DIR/pr-ci.jsonl" > "$SANDBOX/ci" && mv "$SANDBOX/ci" "$FLEET_BENCH_DIR/pr-ci.jsonl"
  run "$SUBJECT" chain --check
  assert_success
  assert_output ''
}

@test "chain: a clean work chain has every link at its bound, and --check passes" {
  chain_fixture
  run "$SUBJECT" chain --check
  assert_success
  assert_output ''
  run "$SUBJECT" chain --json
  assert_success
  run jq -c 'with_entries(.value |= [.["7d"], .status])' <<<"$output"
  # the fixture has no chain record, so prio_default reads ?, never every row counted without filing times (ar-8982)
  assert_output '{"ledger_coverage":[1,"ok"],"untracked_merged_prs":[0,"ok"],"board_orphan_started":[0,"ok"],"merged_open_rows":[0,"ok"],"ownerless_running":[0,"ok"],"uncaused_close_share":[null,"-"],"epic_linked_share":[1,"ok"],"landed_unverified":[0,"ok"],"release_overdue":[0,"ok"],"version_tag_drift":[0,"ok"],"doctor_fail":[0,"ok"],"dup_pairs":[null,"-"],"copy_stock_over":[null,"-"],"fn_over_cap":[null,"-"],"plans_unqueued":[0,"-"],"plan_rows_loose":[0,"-"],"routes_unresolved":[0,"-"],"reds_unfixed":[0,"-"],"reds_spent":[null,"-"],"requested_unstarted_h":[0,"-"],"orphan_request_rows":[0,"ok"],"next_up_blocked":[0,"ok"],"stale_urgent_d":[0,"ok"],"urgent_per_board":[0,"ok"],"done_inline_old":[0,"ok"],"prio_default":[null,"-"],"request_to_live_h":[null,"-"],"wants_unstamped":[null,"-"],"chain_drift":[null,"-"],"chain_inbox_drift":[null,"-"],"step_age_p90_backlog":[0,"-"],"step_age_p90_queued":[0,"-"],"step_age_p90_running":[null,"-"],"step_age_p90_review":[0,"-"],"step_age_p90_waiting":[0,"-"],"queue_net_24h":[null,"-"],"estimated_token_share":[null,"-"]}'
  # the done items are read back a day past the window (8 days before T0, a local date), so an item
  # done before its PR merged counts; the pipeline reads the last day's
  run sort -u "$DONE.calls"
  # and request_to_live_h reads BENCH_LEAD_DAYS (28) back, so a merge released this week counts
  assert_output "$(printf -- '--since %s\n' "$(date -d "@$((T0 - 28 * 86400))" +%F)" "$(date -d "@$((T0 - 8 * 86400))" +%F)" "$(date -d "@$((T0 - 86400))" +%F)")"
}

@test "chain: every queue view filters one queue listing by agent-queue's rule, read once (ar-9440)" {
  chain_fixture
  run "$SUBJECT" chain --json
  assert_success
  local want=$output day="$SANDBOX/q/done/$(date -d "@$T0" +%F)" old="$SANDBOX/q/done/$(date -d "@$((T0 - 40 * 86400))" +%F)"
  # the same queue as agent-queue lists it, each done item in its day directory, and one done item from before
  # every view's day: failed in the window with no cause, it would make uncaused_close_share 1 if a view kept it
  { cat "$SANDBOX/items.jsonl"; jq -c --arg f "$day/fin.md" '. + {file: $f}' "$DONE"
    item old done high board:game:g-9 "{\"status\":\"failed\",\"finished\":\"$(date -u -d "@$((T0 - 3600))" +%FT%TZ)\",\"file\":\"$old/old.md\"}"
  } > "$SANDBOX/queue.jsonl"
  printf '#!/usr/bin/env bash\necho "$*" >> "%s.calls"\ncat "%s"\n' "$SANDBOX/queue.jsonl" "$SANDBOX/queue.jsonl" > "$SANDBOX/bin/list-stub"
  chmod +x "$SANDBOX/bin/list-stub"
  rm -f "$FLEET_BENCH_DIR"/chain.*.counts
  unset BENCH_ITEMS_CMD BENCH_DONE_ITEMS_CMD BENCH_ALL_ITEMS_CMD TRIAGE_ITEMS_CMD
  BENCH_QUEUE_LIST_CMD=list-stub run "$SUBJECT" chain --json
  assert_success
  assert_equal "$output" "$want"
  # one listing, back to request_to_live_h's BENCH_LEAD_DAYS (28), the oldest day a section reads
  run cat "$SANDBOX/queue.jsonl.calls"
  assert_output "--state all --since $(date -d "@$((T0 - 28 * 86400))" +%F)"
}

@test "chain: the release link counts a sheet project or a prod app its tag owns a day past its cut, and a sheet off its tag" {
  chain_fixture
  # tools ships v1.2.3 by tag; game has no tag, so its sheet counter owns it, typed game or not
  export PROJECT_NAME_LIB="$SANDBOX/project-name.sh"
  cat > "$PROJECT_NAME_LIB" <<LIB
. "$REPO_ROOT/.config/shared-hooks/project-name.sh"
project_release_version() { [ "\$1" != tools ] || cat "$SANDBOX/tag" 2>/dev/null; }
project_field() { case "\$1 \$2" in "game type") cat "$SANDBOX/type" 2>/dev/null ;; "tools type") cat "$SANDBOX/tools-type" 2>/dev/null ;; esac; return 0; }
LIB
  echo v1.2.3 > "$SANDBOX/tag"
  cp "$PJSON" "$PJSON.ok"
  rel() { # $1=game's due_on (- for not due) $2=tools' sheet version
    jq -c --arg d "$1" --arg v "$2" '(.[] | select(.name == "game")) += {profile: "bnb", version: "v0.3.0",
        release: (if $d == "-" then {due: false} else {due: true, due_on: $d} end)}
      | (.[] | select(.name == "tools")) += {profile: "bnb", version: $v}' "$PJSON.ok" > "$PJSON"
  }
  yesterday=$(date -d "@$((T0 - 86400))" +%F) today=$(date -d "@$T0" +%F)
  # due, and a pass has had all day to cut it; typed game counts the same (ar-3450: three focus
  # games sat uncut for weeks while this read skipped a game with no tag of its own)
  echo game > "$SANDBOX/type"; rel "$yesterday" v1.2.4
  run "$SUBJECT" chain --check
  assert_failure 1
  assert_output 'release_overdue 1 (max 0)'
  run "$SUBJECT" chain
  assert_line "release_overdue: bnb/game v0.3.0 due since $yesterday"
  rm "$SANDBOX/type"
  # a profile with automation = false is no fleet debt
  jq -c '(.[] | select(.name == "game")).automation = false' "$PJSON" > "$PJSON.x" && mv "$PJSON.x" "$PJSON"
  run "$SUBJECT" chain --check
  assert_success
  # due today, or not due: no count
  rel "$today" v1.2.4
  run "$SUBJECT" chain --check
  assert_success
  # the sheet behind its tag, or further ahead than its next release, is drift; at the tag (roll
  # pending), or a next open version above it (a patch, a minor, the next major), is not
  rel - v1.2.2
  run "$SUBJECT" chain --check
  assert_failure 1
  assert_output 'version_tag_drift 1 (max 0)'
  run "$SUBJECT" chain
  assert_line 'version_tag_drift: bnb/tools sheet v1.2.2, tag v1.2.3'
  rel - v1.5.0
  run "$SUBJECT" chain --check
  assert_failure 1
  for v in v1.2.3 v1.2.4 v1.3.0 v2.0.0; do
    rel - "$v"
    run "$SUBJECT" chain --check
    assert_success
  done
  # a tag that is not vX.Y.Z counts as nothing
  echo v0.0.1-dev-baseline > "$SANDBOX/tag"; rel - v1.3.0
  run "$SUBJECT" chain --check
  assert_success
  # a human target wins over the cadence: past it counts for any owner, a future one quiets a due cadence
  echo v1.2.3 > "$SANDBOX/tag"
  target() { jq -c --arg n "$1" --arg on "$2" '(.[] | select(.name == $n)) += {target_version: "v1.3.0", target_on: $on}' "$PJSON" > "$PJSON.x" && mv "$PJSON.x" "$PJSON"; }
  rel - v1.2.4; target tools "$yesterday"
  run "$SUBJECT" chain --check
  assert_failure 1
  assert_output 'release_overdue 1 (max 0)'
  run "$SUBJECT" chain
  assert_line "release_overdue: bnb/tools v1.3.0 targeted for $yesterday"
  rel - v1.2.4; target tools "$today"
  run "$SUBJECT" chain --check
  assert_success
  rel "$yesterday" v1.2.4; target game "$today"
  run "$SUBJECT" chain --check
  assert_success
  # a prod app its tag owns, due a day past its cadence with no tag, counts; the same project at
  # another stage, or of another type, does not (wave-roll cannot cut a tag-owned version)
  tagdue() { jq -c --arg d "$yesterday" --arg s "$1" '(.[] | select(.name == "tools")) += {stage: $s, release: {due: true, due_on: $d}}' "$PJSON" > "$PJSON.x" && mv "$PJSON.x" "$PJSON"; }
  rel - v1.2.4; tagdue beta; echo app > "$SANDBOX/tools-type"
  run "$SUBJECT" chain --check
  assert_success
  rel - v1.2.4; tagdue prod; echo game > "$SANDBOX/tools-type"
  run "$SUBJECT" chain --check
  assert_success
  rel - v1.2.4; tagdue prod; echo app > "$SANDBOX/tools-type"
  run "$SUBJECT" chain --check
  assert_failure 1
  assert_output 'release_overdue 1 (max 0)'
  run "$SUBJECT" chain
  assert_line "release_overdue: bnb/tools v1.2.4 untagged, due since $yesterday"
  # a tag that already ships the open version is a pending roll, not an untagged release
  rel - v1.2.3; tagdue prod
  run "$SUBJECT" chain --check
  assert_success
  # not due, or a human target still ahead, counts nothing
  rel - v1.2.4; jq -c '(.[] | select(.name == "tools")) += {stage: "prod", release: {due: false}}' "$PJSON" > "$PJSON.x" && mv "$PJSON.x" "$PJSON"
  run "$SUBJECT" chain --check
  assert_success
  rel - v1.2.4; tagdue prod; target tools "$today"
  run "$SUBJECT" chain --check
  assert_success
  rm "$SANDBOX/tools-type"
  # an unreadable project list reads ?, never 0
  BENCH_PROJECTS_CMD=false run "$SUBJECT" chain --json
  assert_equal "$(jq -c '[.release_overdue["7d"], .version_tag_drift["7d"]]' <<<"$output")" '[null,null]'
}

@test "chain: prio_default counts the open rows with no priority or no reason, and names the filer with the most" {
  chain_fixture
  printf '%s\n' prio_default_max=0 >> "$KPI_THRESHOLDS"
  # the fixture's rows all carry a priority and a reason; d-2 has a priority and no reason, d-3 no priority
  # (both agent-queue's: its first event wins over a later one), d-4 was filed by the human, d-5 has no
  # event; a closed row, a row of a project with automation off and an epic (notes
  # refuses it a priority: it ranks as its most urgent open row, ar-6525) never count
  jq -c '.rows |= map(. + {priority: "normal", prio_why: "upkeep"})' "$BJSON" > "$BJSON.reasoned"
  jq -c '.rows += [
    {project: "game", id: "d-2", lane: "agent", state: "open", priority: "high", tags: ["of/t-0"]},
    {project: "game", id: "d-3", lane: "agent", state: "open", untriaged: true, prio_why: "upkeep", tags: ["of/t-0"]},
    {project: "game", id: "d-4", lane: "human", state: "open", priority: "normal", tags: []},
    {project: "game", id: "d-5", lane: "agent", state: "open", priority: "low", tags: ["of/t-0"]},
    {project: "game", id: "d-6", lane: "agent", state: "done", tags: []},
    {project: "off", id: "o-1", lane: "agent", state: "open", automation: false, tags: []},
    {project: "game", id: "e-9", lane: "agent", state: "open", type: "epic", untriaged: true, tags: []}]' "$BJSON.reasoned" > "$BJSON"
  {
    jq -cn '{action: "added", id: "d-2", by: "s1", origin: "agent-queue"}'
    jq -cn '{action: "added", id: "d-3", by: "s1", origin: "agent-queue"}'
    jq -cn '{action: "added", id: "d-2", by: "s2", origin: "ask-sweep"}'
    jq -cn '{action: "filed", id: "d-4", by: ""}'
    jq -cn '{action: "added", id: "g-1", by: "s3", origin: "fleet-bench"}'
  } > "$BENCH_INGEST"
  run "$SUBJECT" chain
  assert_success
  assert_line 'prio_default: 4 open rows with no priority or no #why that the last priority pass missed, by filer: agent-queue 2, human 1, unrecorded 1'
  run "$SUBJECT" chain --check
  assert_failure 1
  assert_output 'prio_default 4 (max 0)'
  # the chain-prio_default watch's probe, the single-KPI read, counts what the table does (ar-8982)
  run "$SUBJECT" chain --check --kpi prio_default
  assert_failure 1
  assert_output 'prio_default 4 (max 0)'
  run "$SUBJECT" chain --kpi prio_default
  assert_success
  assert_line '| prio_default (now) | 4 | - | max 0 | past |'
  run "$SUBJECT" prio-defaults
  assert_success
  assert_output "$(printf '%s\n' 'prio_default 4' '  agent-queue 2  d-2 d-3' '  human 1  d-4' '  unrecorded 1  d-5')"
  run "$SUBJECT" prio-defaults --json
  run jq -c '[.total, .origins[0].origin]' <<<"$output"
  assert_output '[4,"agent-queue"]'
  # a record whose origins map is past the 128 KB one-argument limit still counts: passed by --argjson, jq
  # never started (E2BIG) and prio_default read ? (ar-6521, 3003 ids on 2026-12-01)
  { cat "$BENCH_INGEST"; jq -cn 'range(4000) | {action: "added", id: "x-\(.)", by: "s9", origin: "agent-queue"}'; } > "$SANDBOX/ingest.big"
  BENCH_INGEST="$SANDBOX/ingest.big" run "$SUBJECT" prio-defaults
  assert_success
  assert_line 'prio_default 4'
  # the gauge names the filer, so the front page can say whose default it is
  source "$SUBJECT_SRC"
  run bench_prom "$T0" '{"steps": []}'
  assert_line 'agent_bench_kpi_subject{kpi="prio_default",subject="agent-queue"} 1'
  # a row with no event is no filer, so a board that only has those names no subject
  : > "$BENCH_INGEST"
  run bench_prom "$T0" '{"steps": []}'
  refute_line --partial 'kpi="prio_default",subject='
  # negative control: every row carries a priority and a reason, so the KPI reads 0, passes and names no filer
  cp "$BJSON.reasoned" "$BJSON"
  run "$SUBJECT" chain --check
  assert_success
  assert_output ''
  run bench_prom "$T0" '{"steps": []}'
  refute_line --partial 'kpi="prio_default",subject='
}

@test "chain: prio_default counts only the rows filed before the last nightly priority pass, the ones it missed" {
  chain_fixture
  printf '%s\n' prio_default_max=0 >> "$KPI_THRESHOLDS"
  # the last pass tagged from 04:30Z to 04:36Z on the 30th, in the record's own form (nanoseconds, a local
  # offset); d-2 was added before it, d-3 while it ran (it read the board at the start, so never saw d-3);
  # d-4 has no event and was written on the 29th (a since day counts from its end, local time: UTC here),
  # d-5 on the 30th, d-6 says neither; d-7 moved here after the pass read this board (ar-6525), d-8 before;
  # d-9 was added before the pass and reopened after it (closed when it read the board; the record lists that
  # reopen before an older one, the latest wins), d-10 reopened before; d-11 and d-12 are `ptask split` children
  # with no added event and their parent's since day, d-11 split after the pass, d-12 before it, by ar-7000 (ar-6525);
  # d-13 was added before the pass and is also named by the split: its first filing event wins (the guard)
  jq -c '.rows |= map(. + {priority: "normal", prio_why: "upkeep"}) | .rows += [
    {project: "game", id: "d-2", lane: "agent", state: "open", priority: "high", tags: []},
    {project: "game", id: "d-3", lane: "agent", state: "open", priority: "high", tags: []},
    {project: "game", id: "d-4", lane: "human", state: "open", priority: "normal", since: "2026-11-29", tags: []},
    {project: "game", id: "d-5", lane: "human", state: "open", priority: "normal", since: "2026-11-30", tags: []},
    ("d-6", "d-7", "d-8", "d-9", "d-10" | {project: "game", id: ., lane: "agent", state: "open", untriaged: true, tags: []}),
    ("d-11", "d-12", "d-13" | {project: "game", id: ., lane: "agent", state: "open", untriaged: true, since: "2026-11-27", tags: []})]' "$BJSON" > "$BJSON.new" && mv "$BJSON.new" "$BJSON"
  {
    jq -cn '{ts: "2026-11-29T10:00:00.5Z", action: "added", id: "d-2", by: "s1", origin: "agent-queue"}'
    jq -cn '{ts: "2026-11-30T04:33:00Z", action: "added", id: "d-3", by: "s1", origin: "agent-queue"}'
    jq -cn '{ts: "2026-11-28T09:00:00Z", action: "added", id: "d-7", by: "s1", origin: "agent-queue"}, ({ts: "2026-11-30T05:00:00Z", id: "d-7"}, {ts: "2026-11-29T12:00:00Z", id: "d-8"} | . + {action: "rehomed", from: "other", to: "game", by: "s2"})'
    jq -cn '{ts: "2026-11-28T09:00:00Z", action: "added", id: "d-9", by: "s1", origin: "agent-queue"}'
    jq -cn '{ts: "2026-11-28T09:00:00Z", action: "added", id: "d-13", by: "s1", origin: "agent-queue"}'
    jq -cn '{ts: "2026-11-30T09:44:05Z", action: "split", id: "d-20", by: "ar-7923", why: "split -> d-11, d-13"}, {ts: "2026-11-29T12:00:00Z", action: "split", id: "d-21", by: "ar-7000", why: "split -> d-12"}'
    jq -cn '({ts: "2026-11-30T23:49:02.390554535-08:00", id: "d-9"}, {ts: "2026-11-29T12:00:00Z", id: "d-9"}, {ts: "2026-11-29T12:00:00Z", id: "d-10"}) | . + {action: "reopened", by: "ask-u0flgw"}'
    jq -cn '{ts: "2026-11-29T20:36:29.434861200-08:00", action: "tagged", id: "g-1", by: "inbox-triage", why: "+#why/fault +#normal"}'
    jq -cn '{ts: "2026-11-29T20:30:00.123456789-08:00", action: "tagged", id: "g-4", by: "inbox-priority", why: "+#why/fault +#normal"}'
    jq -cn '{ts: "2026-11-29T04:30:00Z", action: "tagged", id: "g-2", by: "inbox-triage", why: "+#why/fault +#normal"}'
    jq -cn '{ts: "2026-11-30T11:00:00Z", action: "tagged", id: "g-3", by: "inbox-size", why: "+#pts/3"}'
    # control: a later inbox-triage tag that sets no priority is no pass, so the pass start stays the one above
    jq -cn '{ts: "2026-11-30T12:00:00Z", action: "tagged", id: "g-5", by: "inbox-triage", why: "+#why/fault"}'
  } > "$BENCH_INGEST"
  TZ=UTC run "$SUBJECT" prio-defaults
  assert_success
  assert_output "$(printf '%s\n' 'prio_default 7' '  unrecorded 4  d-4 d-6 d-8' '  agent-queue 2  d-2 d-13' '  ar-7000 1  d-12')"
  # negative control: with no pass in the record every row counts, as before
  sed -i '/inbox-priority\|inbox-triage/d' "$BENCH_INGEST"
  TZ=UTC run "$SUBJECT" prio-defaults
  assert_success
  assert_output "$(printf '%s\n' 'prio_default 12' '  agent-queue 5  d-2 d-3 d-7' '  unrecorded 5  d-4 d-5 d-6' '  ar-7000 1  d-12' '  ar-7923 1  d-11')"
}

@test "chain: off the lease holder prio_default reads the holder's chain record, never this machine's partial one (ar-8982)" {
  chain_fixture
  printf '%s\n' prio_default_max=0 >> "$KPI_THRESHOLDS"
  export FLEET_HOST=peer FLEET_INVENTORY="$SANDBOX/inventory.yml" FLEET_LEASE=lease-stub
  printf 'all:\n  children:\n    fleet_workers:\n      hosts:\n        holder:\n          ansible_host: 192.0.2.1\n        peer:\n          ansible_host: 192.0.2.2\n' > "$FLEET_INVENTORY"
  printf '#!/usr/bin/env bash\n[ "$1" = holder ] && cat "%s/holder-name"\n' "$SANDBOX" > "$SANDBOX/bin/lease-stub"
  jq -c '.rows |= map(. + {priority: "normal", prio_why: "upkeep"}) | .rows += [
    ("d-2", "d-3" | {project: "game", id: ., lane: "agent", state: "open", untriaged: true, since: "2026-11-30", tags: []})]' "$BJSON" > "$BJSON.new" && mv "$BJSON.new" "$BJSON"
  # This machine's own record lacks every worker's lines: no filing event and no pass, so both rows count. The
  # holder's took them in: both were added after the last priority pass started, so neither is one it missed.
  # the record sits under the home, as notes keeps it, so its path crosses relative to the holder's home
  export BENCH_INGEST="$HOME/.local/state/notes/ingest.jsonl"
  mkdir -p "${BENCH_INGEST%/*}"
  : > "$BENCH_INGEST"
  {
    jq -cn '{ts: "2026-11-30T04:30:00Z", action: "tagged", id: "g-1", by: "inbox-triage", why: "+#why/fault +#normal"}'
    jq -cn '("d-2", "d-3") as $id | {ts: "2026-11-30T05:00:00Z", action: "added", id: $id, by: "s1", origin: "agent-queue"}'
  } > "$HOME/.local/state/notes/holder-ingest.jsonl"
  # ssh runs the command here, on the holder's record: the path it names, whether under the home or not, is the holder's
  cat > "$SANDBOX/bin/ssh" <<SH
#!/usr/bin/env bash
echo "\$*" >> "$SANDBOX/ssh.log"
while [ \$# -gt 0 ]; do case "\$1" in -o|-p) shift 2 ;; -*) shift ;; *) break ;; esac; done
shift
c="\$*"
exec bash -c "\${c//ingest.jsonl/holder-ingest.jsonl}"
SH
  chmod +x "$SANDBOX/bin/lease-stub" "$SANDBOX/bin/ssh"
  # NEGATIVE CONTROL: this machine holds the lease, so it reads its own record, both rows in it
  echo peer > "$SANDBOX/holder-name"
  TZ=UTC run "$SUBJECT" prio-defaults
  assert_success
  assert_line 'prio_default 2'
  [ ! -e "$SANDBOX/ssh.log" ]
  # another machine holds it: the holder's record, read over ssh, places both after the pass
  echo holder > "$SANDBOX/holder-name"
  TZ=UTC run "$SUBJECT" prio-defaults
  assert_success
  assert_output 'prio_default 0'
  run grep -c 192.0.2.1 "$SANDBOX/ssh.log"
  assert_output 1
  run grep -cF "$HOME/" "$SANDBOX/ssh.log"
  assert_output 0
  TZ=UTC run "$SUBJECT" chain --check --kpi prio_default
  assert_success
  assert_output ''
  # a holder that does not answer leaves prio_default unread, never this machine's 2
  printf '#!/usr/bin/env bash\nexit 255\n' > "$SANDBOX/bin/ssh"
  TZ=UTC run "$SUBJECT" prio-defaults
  assert_failure 1
  TZ=UTC run "$SUBJECT" chain --json
  assert_equal "$(jq -c '.prio_default["7d"]' <<<"$output")" null
}

@test "triage: every red row it files carries a reason of its own priority, so none is a prio_default" {
  local tsv="$REPO_ROOT/.config/inbox-triage/rules/priority-reasons.tsv" key pri why
  source "$SUBJECT_TRIAGE"
  # each kind of key at each priority triage files; the reason must exist and belong to that priority
  for key in 'check(watch): w tripped since' 'check(alert): a h firing' 'fix(hold): h went red' \
             'check(lesson): guard 0123abcd:' 'fix(runner): r is'; do
    for pri in '#high' '#normal' '#low'; do
      why=$(upsert_why "$key" "$pri")
      [ -n "$why" ] || fail "$key at $pri files with no reason (ar-6525: a #normal watch row was a default)"
      [ "$(awk -F'\t' -v w="$why" '$1 == w { print "#" $2 }' "$tsv")" = "$pri" ] || fail "$key at $pri: $why is not a $pri reason"
    done
  done
  run upsert_why 'check(alert): a h firing' '#high'
  assert_output firing-alert
  run upsert_why 'check(watch): w tripped since' '#normal'
  assert_output fault
  run upsert_why 'check(lesson): guard 0123abcd:' '#low'
  assert_output upkeep
  # negative control: a priority triage never writes gets no reason, so the pass judges the row
  run upsert_why 'check(watch): w tripped since' '#urgent'
  assert_output ''
}

@test "triage: a kept red row with a priority and no reason gets its own priority's reason, refreshed or reopened" {
  triage_setup
  watch drift TRIP -25200 normal
  watch load TRIP -25200 normal
  watch spend TRIP -25200 normal
  watch heat TRIP -25200 normal
  watch cold TRIP -25200 normal
  board_row ' ' 'check(watch): drift tripped since 2026-11-01, expected: old <!-- id:ar-91 -->'
  board_row ' ' 'check(watch): load tripped since 2026-11-01, expected: old <!-- id:ar-92 -->'
  board_row ' ' 'check(watch): heat tripped since 2026-11-01, expected: old <!-- id:ar-93 -->'
  board_row ' ' 'check(watch): cold tripped since 2026-11-01, expected: old <!-- id:ar-94 -->'
  # ar-91: a priority a person moved to #high and no reason; ar-92: a reason; ar-93: #urgent and no
  # reason; ar-94: a reason, refreshed, then current; ar-77: closed at #low with no reason; another
  # profile's ar-91 shares nothing
  jq -n '{rows: [
      {profile: "personal", project: "agent-runtime", lane: "agent", id: "ar-91", priority: "high", untriaged: false, prio_why: null},
      {profile: "personal", project: "agent-runtime", lane: "agent", id: "ar-92", priority: "normal", untriaged: false, prio_why: "fault"},
      {profile: "personal", project: "agent-runtime", lane: "agent", id: "ar-93", priority: "urgent", untriaged: false, prio_why: null},
      {profile: "personal", project: "agent-runtime", lane: "agent", id: "ar-94", priority: "normal", untriaged: false, prio_why: "fault"}],
    done: [
      {profile: "personal", project: "agent-runtime", lane: "agent", id: "ar-77", closed: "2026-11-14", priority: "low", untriaged: false, prio_why: null,
       text: "check(watch): spend tripped since 2026-11-13, expected: old"},
      {profile: "bnb", project: "agent-runtime", lane: "agent", id: "ar-91", closed: "2026-11-14", priority: "normal", untriaged: false, prio_why: null,
       text: "other"}]}' > "$SANDBOX/board.json"
  printf '#!/usr/bin/env bash\ncat %q\n' "$SANDBOX/board.json" > "$SANDBOX/bin/board-stub"
  chmod +x "$SANDBOX/bin/board-stub"
  export BENCH_BOARD_CMD=board-stub
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial '1 reopened'
  # each reason is the row's own priority's, typed in the refresh (ar-6525: a refresh or reopen never gave one)
  run grep -Ec -- '--agent edit ar-91 --text check\(watch\): drift tripped since [0-9-]+ #size/s #why/runtime-fault --detail expected: ' "$NLOG"
  assert_output 1
  run grep -Ec -- '--agent edit ar-77 --text check\(watch\): spend .* #size/s #why/minor-fault --detail ' "$NLOG"
  assert_output 1
  # negative control: a row with a reason, or an #urgent one triage has no reason for, is refreshed bare
  run grep -Ec -- '--agent edit ar-9[23] --text .*#why/' "$NLOG"
  assert_output 0
  run grep -Ec -- '--agent (add|tag)' "$NLOG"
  assert_output 0
  # a row whose text is current but for its reason is not edited again: the reason is no change
  run grep -c -- '--agent edit ar-94 ' "$NLOG"
  assert_output 1
  awk -F'\t' -v OFS='\t' 'index($4, "<!-- id:ar-94 ") { $3 = $3 " #why/fault"; sub(/ <!--/, " #why/fault <!--", $4) } 1' "$BOARD" > "$BOARD.new" && mv "$BOARD.new" "$BOARD"
  : > "$NLOG"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c -- '--agent edit ar-94 ' "$NLOG"
  assert_output 0
}

@test "inflow: every open row has a source, and each source's arrivals say how they ended" {
  local today d2 d3 ev
  today=$(date -d "@$T0" +%F); d2=$(date -d "@$((T0 - 86400))" +%F); d3=$(date -d "@$((T0 - 2 * 86400))" +%F)
  jq -c '.rows = [
    {project: "game", lane: "agent", state: "open", id: "g-5000", since: "'"$d2"'"},
    {project: "game", lane: "agent", state: "open", id: "g-5001", since: "'"$d3"'"},
    {project: "game", lane: "agent", state: "doing", id: "g-5002", since: "'"$today"'"},
    {project: "game", lane: "agent", state: "open", id: "g-100", since: "'"$d3"'"},
    {project: "game", lane: "agent", state: "open", id: "g-5004", since: ""},
    {project: "game", lane: "agent", state: "open", id: "g-5008", since: "'"$today"'"},
    {project: "other", lane: "agent", state: "open", id: "o-1", since: "'"$today"'"},
    {project: "game", lane: "human", state: "open", id: "g-5003", since: "'"$today"'"}]' <<<'{}' > "$SANDBOX/board.json"
  printf '#!/usr/bin/env bash\ncat %q\n' "$SANDBOX/board.json" > "$SANDBOX/bin/board-stub"
  chmod +x "$SANDBOX/bin/board-stub"
  export BENCH_BOARD_CMD=board-stub
  ev() { jq -cn --arg a "$1" --arg id "$2" --arg day "$3" --arg by "$4" --argjson x "$5" \
    '{action: $a, id: $id, from: "game", lane: "agent", ts: "\($day)T10:00:00-08:00", by: $by} + $x'; }
  {
    ev added g-5000 "$d2" s1 '{"origin": "agent-queue"}'
    ev filed g-5001 "$d3" inbox-triage '{"text": "#agent #from/dream fix(x): y"}'
    ev added g-5002 "$today" 3e2471be '{"why": "self-check"}'
    ev added g-5004 "$today" 3e2471be '{}'
    ev added g-5005 "$d2" s1 '{"origin": "plan"}'
    ev done g-5005 "$today" s1 '{"why": "pr:o/r#1", "pr": "o/r#1"}'
    ev added g-5006 "$d2" fleet-bench '{"origin": "fleet-bench"}'
    ev dropped g-5006 "$today" human '{"why": "dropped: dup"}'
    ev added g-5007 "$d3" s1 '{"origin": "plan"}'
    ev dropped g-5007 "$d2" human '{}'
    ev reopened g-5007 "$d2" human '{"ts": "'"$d2"'T11:00:00-08:00"}'
    ev done g-5007 "$today" s1 '{"why": "pr:o/r#2"}'
    ev added g-5008 "$today" s1 '{"origin": "plan"}'
    ev added g-5009 "$d2" s1 '{"origin": "plan"}'
    ev settled g-5009 "$today" fleet-dispatch '{"pr": "o/r#3", "why": "row closed on merge proof"}'
    ev added g-5010 "$d2" s1 '{"origin": "fleet-bench"}'
    ev settled g-5010 "$today" fleet-dispatch '{"why": "row un-started: item ended failed"}'
    ev added g-5011 "$(date -d "@$((T0 - 20 * 86400))" +%F)" s1 '{"origin": "plan"}'
    ev filed g-5011 "$today" inbox-triage '{}'
    jq -cn '{action: "added", id: "g-4999", from: "game", lane: "agent", ts: "2000-01-01T10:00:00-08:00", by: "s1", origin: "plan"}'
    jq -cn '{action: "added", id: "o-1", from: "other", lane: "agent", ts: "'"$today"'T10:00:00-08:00", by: "s1", origin: "ask-sweep"}'
  } > "$BENCH_INGEST"
  BENCH_NOW=$T0 run "$SUBJECT" inflow --project game --json
  assert_success
  # every open agent row of the project is attributed; a human row and another project's row are not
  run jq -c '[.open_rows, .attributed]' <<<"$output"
  assert_output '[6,6]'
  BENCH_NOW=$T0 run "$SUBJECT" inflow --project game --json
  run jq -cS '[.sources[] | select(.open > 0) | {(.source): .open}] | add' <<<"$output"
  assert_output '{"agent-queue":1,"from: dream":1,"plan":1,"pre-log":1,"self-check":1,"session":1}'
  # --json names each source's open rows, so a ledger can carry the source per row
  BENCH_NOW=$T0 run "$SUBJECT" inflow --project game --json
  run jq -cS '[.sources[] | select(.source == "pre-log" or .source == "from: dream") | {(.source): .open_ids}] | add' <<<"$output"
  assert_output '{"from: dream":["g-5001"],"pre-log":["g-100"]}'
  # known origins come back as written (the negative control), and each arrival's end is the last close after its last reopen
  BENCH_NOW=$T0 run "$SUBJECT" inflow --project game --json
  run jq -c '.sources[] | select(.source == "plan") | [.arrived, .closed_by_pr, .dropped, .still_open]' <<<"$output"
  assert_output '[4,3,0,1]'
  BENCH_NOW=$T0 run "$SUBJECT" inflow --project game --json
  run jq -c '.sources[] | select(.source == "fleet-bench") | [.arrived, .dropped, .gone, (.daily | add)]' <<<"$output"
  assert_output '[2,1,1,2]'
  # a settled event closes a row only with a PR (g-5009; g-5010 was un-started), a row re-filed in the window arrived
  # before it (g-5011), and the 2000 arrival is outside the window; the window reads from the record's first event in it
  BENCH_NOW=$T0 run "$SUBJECT" inflow --project game --days 3 --json
  run jq -c '[.covered_days, ([.sources[].arrived] | add)]' <<<"$output"
  assert_output '[3,10]'
  BENCH_NOW=$T0 run "$SUBJECT" inflow --project game
  assert_success
  assert_line --partial 'inflow game: 6 open agent rows, 6 attributed to a source'
  # an unreadable record or board is an error, never an empty table
  BENCH_INGEST="$SANDBOX/none" run "$SUBJECT" inflow --project game
  assert_failure 1
  BENCH_BOARD_CMD=false run "$SUBJECT" inflow --project game
  assert_failure 1
  run "$SUBJECT" inflow --days 0
  assert_failure 2
}

@test "chain: each KPI goes past its bound on a fixture that breaks its link, and only that one" {
  chain_fixture
  cp "$SANDBOX/items.jsonl" "$SANDBOX/items.ok"; cp "$DONE" "$DONE.ok"; cp "$BJSON" "$BJSON.ok"; cp "$PJSON" "$PJSON.ok"
  restore() { cp "$SANDBOX/items.ok" "$SANDBOX/items.jsonl"; cp "$DONE.ok" "$DONE"; cp "$BJSON.ok" "$BJSON"; cp "$PJSON.ok" "$PJSON"
              printf 'PASS  map is valid JSON\n' > "$BENCH_DOCTOR_LAST"; }
  check() { run "$SUBJECT" chain --check; assert_failure 1; assert_output "$1"; restore; }
  # a merged PR no item names: coverage drops and it counts as untracked
  ci_row '{repo: "o/r", number: 8, session_id: "h1", merged_epoch: ($t - 3600), ci_red: 0}'
  check "$(printf '%s\n' 'ledger_coverage 0.667 (min 0.95)' 'untracked_merged_prs 1 (max 0)')"
  sed -i '$d' "$FLEET_BENCH_DIR/pr-ci.jsonl"
  # a bare number names no repo, so it credits nothing
  sed -i 's|o/other#9|9|' "$DONE"
  check "$(printf '%s\n' 'ledger_coverage 0.5 (min 0.95)' 'untracked_merged_prs 1 (max 0)')"
  # a started row no active item names
  jq -c '.rows += [{project: "game", lane: "agent", state: "doing", id: "g-5", type: "fix", tags: ["of/g-0"]}]' "$BJSON.ok" > "$BJSON"
  check 'board_orphan_started 1 (max 0)'
  # under the orphan pass's DISPATCH_REAP_GRACE a row counts only once seen orphaned on every count for the grace, the
  # pass's own first-sighting rule: one read of the queue and the board can catch a row between two writes (an item done
  # before agent-land closes its row, a start before its add, a gated owner missing from one board read; ar-6517, 8 fixes
  # that each carved out one window). With no grace in the conf it is the strict count, as above.
  g5() { jq -c '.rows += [{project: "game", lane: "agent", state: "doing", id: "g-5", type: "fix", tags: ["of/g-0"]}]' "$BJSON.ok" > "$BJSON"; }
  seen="$FLEET_BENCH_DIR/chain.orphans.tsv"
  printf 'DISPATCH_REAP_GRACE=600\n' > "$BENCH_DISPATCH_CONF"
  rm -f "$seen"; g5
  run "$SUBJECT" chain --check
  assert_success
  assert_equal "$(cat "$seen")" "$(printf '%s\ngame:g-5\t%s' "$T0" "$T0")"
  BENCH_NOW=$((T0 + 300)) run "$SUBJECT" chain --check
  assert_success
  BENCH_NOW=$((T0 + 600)) run "$SUBJECT" chain --check
  assert_failure 1
  assert_output 'board_orphan_started 1 (max 0)'
  # the table names the row it counts, so the watch's next fixer reads it, not a bare count
  BENCH_NOW=$((T0 + 600)) run "$SUBJECT" chain
  assert_line 'board_orphan_started: game:g-5'
  # a count that reads it owned drops the sighting, so an orphan read after that starts over
  restore
  BENCH_NOW=$((T0 + 700)) run "$SUBJECT" chain --check
  assert_success
  assert_equal "$(cat "$seen")" $((T0 + 700))
  g5
  BENCH_NOW=$((T0 + 900)) run "$SUBJECT" chain --check
  assert_success
  # a sighting from a count CHAIN_ORPHAN_GAP_S (2h) or more ago restarts: the counts between say nothing of the row;
  # under it, the sighting holds (negative control)
  printf '%s\ngame:g-5\t%s\n' $((T0 - 7200)) $((T0 - 7200)) > "$seen"
  run "$SUBJECT" chain --check
  assert_success
  printf '%s\ngame:g-5\t%s\n' $((T0 - 3600)) $((T0 - 7200)) > "$seen"
  check 'board_orphan_started 1 (max 0)'
  rm -f "$BENCH_DISPATCH_CONF"; g5
  check 'board_orphan_started 1 (max 0)'
  rm -f "$BENCH_INGEST"
  # while a store sync is behind (store-sync-fresh's probe fails), a row closed on another host reads as an orphan here,
  # so the KPI is unreadable, never a trip, and says which sync (ar-6517: razer-laptop's notes stalled 11:08 to 16:54)
  jq -c '.rows += [{project: "game", lane: "agent", state: "doing", id: "g-5", type: "fix", tags: ["of/g-0"]}]' "$BJSON.ok" > "$BJSON"
  printf '#!/usr/bin/env bash\necho "this machine: store sync current: last COMPLETE 0 min ago (limit 30)"\necho "notes store sync stuck: a merge conflict"\nexit 1\n' > "$SANDBOX/bin/sync-stub"
  chmod +x "$SANDBOX/bin/sync-stub"
  BENCH_SYNC_CMD=sync-stub run "$SUBJECT" chain --check
  assert_failure 2
  assert_output --partial 'board_orphan_started: not counted while a store sync is behind (store-sync-fresh): notes store sync stuck: a merge conflict'
  assert_output --partial 'unreadable: board_orphan_started '
  refute_output --partial 'board_orphan_started 1'
  BENCH_SYNC_CMD=sync-stub run "$SUBJECT" chain
  assert_line 'board_orphan_started: not counted while a store sync is behind (store-sync-fresh): notes store sync stuck: a merge conflict'
  # a probe that cannot say (only unreadable, or it did not run) is no proof of a sync behind: the row still counts
  printf '#!/usr/bin/env bash\necho "unreadable: /x/sync.log is missing"\nexit 1\n' > "$SANDBOX/bin/sync-stub"
  for probe in sync-stub no-such-probe; do
    BENCH_SYNC_CMD=$probe run "$SUBJECT" chain --check
    assert_failure 1
    assert_line 'board_orphan_started 1 (max 0)'
    assert_line --partial "board_orphan_started: counted, the store sync probe could not say ($probe exit"
  done
  # current again, the same row counts
  check 'board_orphan_started 1 (max 0)'
  # a plan row an active item's plan owns (dispatch queued it as the plan's chain) and a row an item takes are
  # owned, as the orphan pass reads them (row_owned); the same plan row with no item on its plan is an orphan (ar-6517)
  plan_row='{project: "game", lane: "agent", state: "doing", id: "g-6", type: "feat", tags: ["of/g-0"],
             details: ["Run the open phases of the approved plan /p/x.md in order, one PR each."]}'
  jq -c ".rows += [$plan_row, {project: \"game\", lane: \"agent\", state: \"doing\", id: \"g-7\", type: \"fix\", tags: [\"of/g-0\"]}]" "$BJSON.ok" > "$BJSON"
  item x-p2 queued normal auto:plan-row '{"plan": "/p/x.md", "row": "game:g-8", "takes": "game:g-7"}' >> "$SANDBOX/items.jsonl"
  run "$SUBJECT" chain --check
  assert_success
  restore
  # a gated board row holding a phase of that plan (plan_gated_rows) owns it too
  jq -c ".rows += [$plan_row, {project: \"game\", lane: \"agent\", state: \"open\", id: \"g-9\", type: \"fix\", tags: [\"of/g-0\", \"after/g-6\"],
                   details: [\"Phase 3 of the plan /p/x.md: the last step.\"]}]" "$BJSON.ok" > "$BJSON"
  run "$SUBJECT" chain --check
  assert_success
  restore
  jq -c ".rows += [$plan_row]" "$BJSON.ok" > "$BJSON"
  check 'board_orphan_started 1 (max 0)'
  # a merged item whose row is still open
  jq -c '.rows += [{project: "game", lane: "agent", state: "open", id: "g-2", type: "fix", tags: ["of/g-0"]}]' "$BJSON.ok" > "$BJSON"
  check 'merged_open_rows 1 (max 0)'
  # that row reopened after the item finished is a new open (a watch row's next trip), not a lost close;
  # one reopened before it still counts, and a cancelled item never closes its row (ar-6521)
  open_g2() { jq -c '.rows += [{project: "game", lane: "agent", state: "open", id: "g-2", type: "fix", tags: ["of/g-0"]}]' "$BJSON.ok" > "$BJSON"; }
  reopened() { printf '{"ts":"%s","action":"reopened","from":"game","lane":"agent","id":"g-2"}\n' "$1" > "$BENCH_INGEST"; }
  open_g2; jq -c '.finished = "2026-10-27T12:00:00Z"' "$DONE.ok" > "$DONE"; reopened 2026-10-27T05:00:00.25-08:00
  run "$SUBJECT" chain --check
  assert_success
  open_g2; jq -c '.finished = "2026-10-27T12:00:00Z"' "$DONE.ok" > "$DONE"; reopened 2026-10-27T03:00:00-08:00
  check 'merged_open_rows 1 (max 0)'
  rm -f "$BENCH_INGEST"
  # a reopen another host wrote is not in this host's record: the row's reopened: marker token says it (ar-6521:
  # the workstation reopened ar-4272, razer-laptop's count read a lost close); one stamped before the finish counts
  stamped() { jq -c --arg m "id:g-2 reopened:$1" '.rows += [{project: "game", lane: "agent", state: "open", id: "g-2", type: "fix", tags: ["of/g-0"], marker: $m}]' "$BJSON.ok" > "$BJSON"; }
  stamped 2026-10-27T12:00:30Z; jq -c '.finished = "2026-10-27T12:00:00Z"' "$DONE.ok" > "$DONE"
  run "$SUBJECT" chain --check
  assert_success
  stamped 2026-10-27T11:59:59Z; jq -c '.finished = "2026-10-27T12:00:00Z"' "$DONE.ok" > "$DONE"
  check 'merged_open_rows 1 (max 0)'
  open_g2; jq -c '.status = "cancelled" | .outcome = "cancelled"' "$DONE.ok" > "$DONE"
  run "$SUBJECT" chain --check
  assert_success
  # an item finished before the watch's fix watermark is the fixed red's, not a new lost close (ar-6521: ar-5591,
  # reopened on razer-laptop before reopen stamped, re-tripped the watch when the lease moved to the workstation)
  open_g2; jq -c '.finished = "2026-10-27T12:00:00Z"' "$DONE.ok" > "$DONE"
  SENTINEL_SINCE=$(date -d 2026-10-27T12:00:01Z +%s) run "$SUBJECT" chain --check
  assert_success
  # the watch's own probe (--kpi, through chain_snapshot) counts under its watermark too, beside an hour's count without one
  run "$SUBJECT" chain --check --kpi merged_open_rows
  assert_failure 1
  SENTINEL_SINCE=$(date -d 2026-10-27T12:00:01Z +%s) run "$SUBJECT" chain --check --kpi merged_open_rows
  assert_success
  # NEGATIVE CONTROL: one finished at or after the watermark still counts
  SENTINEL_SINCE=$(date -d 2026-10-27T12:00:00Z +%s) run "$SUBJECT" chain --check
  assert_failure 1
  assert_output 'merged_open_rows 1 (max 0)'
  SENTINEL_SINCE=$(date -d 2026-10-27T12:00:00Z +%s) run "$SUBJECT" chain --check --kpi merged_open_rows
  assert_failure 1
  rm -f "$FLEET_BENCH_DIR"/chain.*.counts
  # an item finished within the reap's grace (DISPATCH_REAP_GRACE, 600 here) is a landing still running: agent-land closes
  # its row just after the move to done (ar-6521: ar-7720 done 04:24:45Z, row closed 04:24:59Z, a count at 04:24:51Z read 1)
  fin_at() { open_g2; jq -c --arg f "$(date -u -d "@$((T0 - $1))" +%FT%TZ)" '.finished = $f' "$DONE.ok" > "$DONE"; }
  printf 'DISPATCH_REAP_GRACE=600\n' > "$BENCH_DISPATCH_CONF"
  fin_at 599
  run "$SUBJECT" chain --check
  assert_success
  # NEGATIVE CONTROL: one finished the whole grace ago is a lost close
  fin_at 600
  check 'merged_open_rows 1 (max 0)'
  rm -f "$BENCH_DISPATCH_CONF"
  # with no grace in the conf it is the strict count: one finished a second ago counts
  fin_at 1
  check 'merged_open_rows 1 (max 0)'
  # a row another active item still works is that item's to close: agent-land leaves it open for that
  # landing (row_worker); once that item is gone the row counts again (ar-6521: ar-7212, #4377)
  restore; open_g2; item g2-again running high human '{"row":"game:g-2","session":"lab:s2"}' >> "$SANDBOX/items.jsonl"
  run "$SUBJECT" chain --check
  assert_success
  # so is one another item takes (row_worker reads takes: too), matched without case
  restore; open_g2; item g9 waiting high human '{"row":"game:g-9","takes":"Game:G-2","session":"lab:s9"}' >> "$SANDBOX/items.jsonl"
  run "$SUBJECT" chain --check
  assert_success
  restore; open_g2
  check 'merged_open_rows 1 (max 0)'
  # a row an open child names as its #of/ parent waits on that child: ptask done refuses its close (ar-6771).
  # The feed's open_of counts the child in any release, while .rows holds only the open one (ar-6521: ar-5600 in
  # #v0.3.1 held ar-1836 open); a child of another row frees nothing
  jq -c '.rows += [{project: "game", lane: "agent", state: "open", id: "g-2", type: "fix", tags: ["of/g-0"]}] | .open_of = {"g-2": 1}' "$BJSON.ok" > "$BJSON"
  run "$SUBJECT" chain --check
  assert_success
  jq -c '.rows += [{project: "game", lane: "agent", state: "open", id: "g-2", type: "fix", tags: ["of/g-0"]}] | .open_of = {"g-3": 1}' "$BJSON.ok" > "$BJSON"
  check 'merged_open_rows 1 (max 0)'
  # a feed with no open_of (a notes built before it) knows no parent: unreadable, never a guess either way
  jq -c '.rows += [{project: "game", lane: "agent", state: "open", id: "g-2", type: "fix", tags: ["of/g-0"]},
    {project: "game", lane: "agent", state: "open", id: "g-9", type: "fix", tags: ["of/g-2"]}] | del(.open_of)' "$BJSON.ok" > "$BJSON"
  run "$SUBJECT" chain --check
  assert_failure 2
  assert_output 'unreadable: merged_open_rows could not be counted'
  restore
  # a running item no session owns
  item lost running high human '{"pr":"o/r#7"}' >> "$SANDBOX/items.jsonl"
  check 'ownerless_running 1 (max 0)'
  # one parked in waiting/ on its open PR counts too, and the table names it (#909, #910)
  item parked waiting high human '{"pr":"o/r#8"}' >> "$SANDBOX/items.jsonl"
  run "$SUBJECT" chain
  assert_line 'ownerless_running: parked'
  check 'ownerless_running 1 (max 0)'
  # agent rows filed under no epic, in a project with an open epic or in one with none yet;
  # a project automation does not manage is left out
  jq -c '.rows += [{project: "game", lane: "agent", state: "open", id: "g-6", type: "fix", tags: []},
                   {project: "new", lane: "agent", state: "open", id: "n-1", type: "fix", tags: []},
                   {project: "new", lane: "agent", state: "open", id: "n-2", type: "fix", tags: []},
                   {project: "off", lane: "agent", state: "open", id: "o-1", type: "fix", tags: [], automation: false}]' "$BJSON.ok" > "$BJSON"
  check 'epic_linked_share 0.4 (min 0.5)'
  # an open epic whose every leaf is done, waiting on proof of its outcome
  jq -c '.[0].epics[0].open = 0' "$PJSON.ok" > "$PJSON"
  check 'landed_unverified 1 (max 0)'
  # one a second rollup lists too (the playground's lists each game epic it holds leaves of) counts once (ar-8037)
  jq -c '.[0].epics[0].open = 0 | . + [{name: "playground", epics: [.[0].epics[0] | .done = 1]}]' "$PJSON.ok" > "$PJSON"
  check 'landed_unverified 1 (max 0)'
  # negative controls (ar-6771): a standing epic stays open by design, and an open leaf in another project
  # is one the per-project rollup cannot see
  jq -c '.[0].epics[0] += {open: 0, standing: true}' "$PJSON.ok" > "$PJSON"
  run "$SUBJECT" chain --check
  assert_success
  jq -c '.[0].epics[0].open = 0' "$PJSON.ok" > "$PJSON"
  jq -c '.rows += [{project: "tools", lane: "agent", state: "open", id: "t-8", parent: "g-0", tags: ["of/g-0"]}]' "$BJSON.ok" > "$BJSON"
  run "$SUBJECT" chain --check
  assert_success
  restore
  # the doctor failed a check
  printf 'PASS  map is valid JSON\nFAIL  line 4: an epic belongs on the human sheet\n' > "$BENCH_DOCTOR_LAST"
  check 'doctor_fail 1 (max 0)'
  # an open row whose #of/ parent is no open row
  jq -c '.rows += [{project: "game", lane: "agent", state: "open", id: "g-8", parent: "g-9", tags: ["of/g-9"]}]' "$BJSON.ok" > "$BJSON"
  check 'orphan_request_rows 1 (max 0)'
  # negative control: a parent open in another project is a link, ptask keeps it as written (ar-6771: ar-2487)
  jq -c '.rows += [{project: "tools", lane: "agent", state: "open", id: "t-8", parent: "g-0", tags: ["of/g-0"]}]' "$BJSON.ok" > "$BJSON"
  run "$SUBJECT" chain --check
  assert_success
  restore
  # negative control: a parent the open-version feed lacks but a later release holds open is a link (ar-6747)
  jq -c '.rows += [{project: "game", lane: "agent", state: "open", id: "g-8", parent: "g-9", tags: ["of/g-9"]}]' "$BJSON.ok" > "$BJSON"
  printf '{"rows":[{"project":"game","id":"g-9","state":"open","version":"v9.0.0"}]}\n' > "$SANDBOX/ids.json"
  run "$SUBJECT" chain --check
  assert_success
  # an unreadable lookup is no count, never a guess
  BENCH_BOARD_IDS_CMD=false run "$SUBJECT" chain --json
  run jq -c '.orphan_request_rows["7d"]' <<<"$output"
  assert_output 'null'
  printf '{"rows":[]}\n' > "$SANDBOX/ids.json"
  restore
  # an open row a merged item names as its subject while it worked another row
  jq -c '.rows += [{project: "game", lane: "agent", state: "open", id: "ga-3", tags: ["of/g-0"]}]' "$BJSON.ok" > "$BJSON"
  item fin3 done high board:game:g-4 '{"title":"ga-3: the fix","merged":"def456"}' >> "$DONE"
  run "$SUBJECT" chain
  assert_line 'orphan_request_rows: game:ga-3 (fin3 landed it)'
  check 'orphan_request_rows 1 (max 0)'
  # negative control: an id the title only mentions is no subject
  jq -c '.rows += [{project: "game", lane: "agent", state: "open", id: "ga-3", tags: ["of/g-0"]}]' "$BJSON.ok" > "$BJSON"
  item fin3 done high board:game:g-4 '{"title":"fix: the part after ga-3","merged":"def456"}' >> "$DONE"
  run "$SUBJECT" chain --check
  assert_success
  restore
  # negative control: an id in brackets mid-title only mentions it too, as agent-queue named_row reads it (ar-5461)
  jq -c '.rows += [{project: "game", lane: "agent", state: "open", id: "ga-3", tags: ["of/g-0"]}]' "$BJSON.ok" > "$BJSON"
  item fin3 done high board:game:g-4 '{"title":"fix: move (ga-3) aside and more","merged":"def456"}' >> "$DONE"
  run "$SUBJECT" chain --check
  assert_success
  restore
  # and one that ends the title is its subject
  jq -c '.rows += [{project: "game", lane: "agent", state: "open", id: "ga-3", tags: ["of/g-0"]}]' "$BJSON.ok" > "$BJSON"
  item fin3 done high board:game:g-4 '{"title":"fix: the part [ga-3].","merged":"def456"}' >> "$DONE"
  run "$SUBJECT" chain
  assert_line 'orphan_request_rows: game:ga-3 (fin3 landed it)'
  restore
  # negative control: an epic named in brackets closes on its leaves, and `<id> P<n>:` is one phase
  # of that row's plan, so neither is a row the item landed (ar-6522: hc-183, ucp-2145)
  jq -c '.rows += [{project: "game", lane: "human", state: "open", id: "ga-5", type: "epic", tags: []}]' "$BJSON.ok" > "$BJSON"
  item fin3 done high board:game:g-4 '{"title":"fix: the part (ga-5)","merged":"def456"}' >> "$DONE"
  run "$SUBJECT" chain --check
  assert_success
  restore
  jq -c '.rows += [{project: "game", lane: "agent", state: "open", id: "ga-3", tags: ["of/g-0"]}]' "$BJSON.ok" > "$BJSON"
  item fin4 done high board:game:g-4 '{"title":"ga-3 P3: one phase","merged":"def456"}' >> "$DONE"
  run "$SUBJECT" chain --check
  assert_success
  restore
  # and a first word with no phase colon after it is still the subject
  jq -c '.rows += [{project: "game", lane: "agent", state: "open", id: "ga-3", tags: ["of/g-0"]}]' "$BJSON.ok" > "$BJSON"
  item fin4 done high board:game:g-4 '{"title":"ga-3 p95 latency fix","merged":"def456"}' >> "$DONE"
  run "$SUBJECT" chain
  assert_line 'orphan_request_rows: game:ga-3 (fin4 landed it)'
  restore
  # an empty title falls through to the task's first line, as agent-queue named_row does
  jq -c '.rows += [{project: "game", lane: "agent", state: "open", id: "ga-3", tags: ["of/g-0"]}]' "$BJSON.ok" > "$BJSON"
  item fin3 done high board:game:g-4 '{"title":"","task":"ga-3: the fix\nthe rest","merged":"def456"}' >> "$DONE"
  run "$SUBJECT" chain
  assert_line 'orphan_request_rows: game:ga-3 (fin3 landed it)'
  # negative control: a row an active item works is that item's to move, no orphan (apo-119, 2026-11-11)
  item ga3 waiting high human '{"row":"game:ga-3","session":"s1"}' >> "$SANDBOX/items.jsonl"
  run "$SUBJECT" chain --check
  assert_success
  restore
  # the judge skipped an open row for a split over 24h ago, and nothing split it
  jq -cn --arg at "$(date -d "@$((T0 - 90000))" +%FT%T%:z)" '{project: "tools", lane: "agent", key: "t-1", verdict: "skip", rule: "too-big", plan: true, at: $at}' > "$VERDICTS"
  run "$SUBJECT" chain
  assert_line --partial 'next_up_blocked: skipped for a split over 24h ago, oldest first: tools:t-1 (too-big '
  check 'next_up_blocked 1 (max 0)'
  # negative control: a skip that waits on the human is no split dispatch could take
  jq -cn --arg at "$(date -d "@$((T0 - 90000))" +%FT%T%:z)" '{project: "tools", lane: "agent", key: "t-1", verdict: "skip", rule: "needs-person", plan: false, at: $at}' > "$VERDICTS"
  run "$SUBJECT" chain --check
  assert_success
  # and verdicts that cannot be read are ?, never 0
  BENCH_VERDICTS_CMD=false run "$SUBJECT" chain --json
  run jq -c '.next_up_blocked["7d"]' <<<"$output"
  assert_output 'null'
  # a triaged #urgent agent row filed five days ago and not yet started
  jq -c --arg d "$(date -u -d "@$((T0 - 5 * 86400))" +%F)" '.rows += [{project: "tools", lane: "agent", state: "open", id: "t-2", priority: "urgent", since: $d, tags: []},
     {project: "tools", lane: "agent", state: "open", id: "t-3", priority: "urgent", untriaged: true, since: "2026-01-01", tags: []}]' "$BJSON.ok" > "$BJSON"
  run "$SUBJECT" chain
  assert_line --partial 'stale_urgent_d: oldest is tools:t-2, filed '
  check 'stale_urgent_d 5 (max 3)'
  # six triaged #urgent rows live on one board, past the cap of five (ar-2943)
  jq -c '.rows += [range(1; 7) | {project: "tools", lane: "agent", state: "open", id: "u-\(.)", priority: "urgent", tags: ["of/t-0"]}]
     + [{project: "game", lane: "agent", state: "open", id: "gu-1", priority: "urgent", tags: ["of/g-0"]}]' "$BJSON.ok" > "$BJSON"
  run "$SUBJECT" chain
  assert_line 'urgent_per_board: tools 6, game 1'
  check 'urgent_per_board 6 (max 5)'
  # negative control: five on a board is the cap, and an untriaged or a closed row is not counted
  jq -c '.rows += [range(1; 6) | {project: "tools", lane: "agent", state: "open", id: "u-\(.)", priority: "urgent", tags: ["of/t-0"]}]
     + [{project: "tools", lane: "agent", state: "open", id: "u-6", priority: "urgent", untriaged: true, tags: ["of/t-0"]},
        {project: "tools", lane: "agent", state: "done", id: "u-7", priority: "urgent", tags: []}]' "$BJSON.ok" > "$BJSON"
  run "$SUBJECT" chain --check
  assert_success
  restore
  # closed rows past the Done window in a project the sweep manages
  jq -c '.projects[0].done_old = 2' "$BJSON.ok" > "$BJSON"
  check 'done_inline_old 2 (max 0)'
  # and a feed from a notes that predates done_old reads ?, never 0
  jq -c 'del(.projects[].done_old)' "$BJSON.ok" > "$BJSON"
  run "$SUBJECT" chain --json
  run jq -c '.done_inline_old["7d"]' <<<"$output"
  assert_output 'null'
}

@test "chain: resolved chain-<key> watches with their own fix watermarks run no full chain count each, only the sections that read the watermark (ar-8221)" {
  chain_fixture
  rm -f "$FLEET_BENCH_DIR"/chain.*.counts
  local w k
  for w in 60 120 180; do
    for k in ledger_coverage untracked_merged_prs merged_open_rows wants_unstamped reds_unfixed; do
      SENTINEL_SINCE=$((T0 - w)) run "$SUBJECT" chain --check --kpi "$k"
      [ "$status" -le 2 ] || fail "$k: exit $status: $output"
    done
    # the watermark's file holds the sections that read it and nothing else: no lead-time, pipeline or local section ran
    assert_equal "$(head -1 "$FLEET_BENCH_DIR/chain.$((T0 - w)).counts")" "$T0"
    grep -q '^ledger_coverage=' "$FLEET_BENCH_DIR/chain.$((T0 - w)).counts" || fail "no ledger_coverage in the count for $w"
    grep -q '^reds_unfixed=' "$FLEET_BENCH_DIR/chain.$((T0 - w)).counts" || fail "no reds_unfixed in the count for $w"
    ! grep -qE '^(request_to_live_h|doctor_fail|chain_drift)=' "$FLEET_BENCH_DIR/chain.$((T0 - w)).counts" || fail "a full count ran for the watermark $w"
  done
  [ ! -e "$FLEET_BENCH_DIR/chain.0.counts" ] || fail "a watermark probe of fix keys took the full count"
  # a key no watermark changes still reads the one full count, taken once for any number of watermarks
  SENTINEL_SINCE=$((T0 - 60)) run "$SUBJECT" chain --check --kpi doctor_fail
  [ "$status" -le 2 ] || fail "doctor_fail: exit $status: $output"
  assert_equal "$(head -1 "$FLEET_BENCH_DIR/chain.0.counts")" "$T0"
  # a probe naming a fix key and another key under a watermark grades both: the other from the full count, the fix key from its own
  printf '%s\n' uncaused_close_share_max=0.02 >> "$KPI_THRESHOLDS"
  item f2 done high board:game:g-4 "{\"status\":\"failed\",\"finished\":\"$(date -u -d "@$((T0 - 3600))" +%FT%TZ)\"}" > "$DONE"
  rm -f "$FLEET_BENCH_DIR"/chain.*.counts
  SENTINEL_SINCE=$((T0 - 60)) run "$SUBJECT" kpi --check '^(uncaused_close_share|merged_open_rows)$'
  assert_failure 1
  assert_output --partial 'uncaused_close_share 1 '
  refute_output --partial 'unreadable'
  grep -q '^uncaused_close_share=1$' "$FLEET_BENCH_DIR/chain.0.counts" || fail "the full count lacks the other key"
}

@test "chain: every function that reads FIX_SINCE is a known reader, so CHAIN_FIX_KEYS names each chain KPI a watermark changes (ar-7458)" {
  # chain_snapshot hands a key outside CHAIN_FIX_KEYS the count taken with no watermark; a new reader must name its keys there
  local lib="$REPO_ROOT/.local/src/fleet-bench" readers
  readers=$(awk 'FNR == 1 { fn = "" } /^[a-z_]+\(\) *\{/ { fn = $1; sub(/\(\).*/, "", fn) } !/^ *#/ && /FIX_SINCE/ && fn != "" { print fn }' "$lib"/lib/*.sh | sort -u | tr '\n' ' ')
  assert_equal "$readers" "chain_links chain_snapshot reds_counts wants_stats "
  # the list the test above walks is the one chain_snapshot reads
  assert_equal "$(sed -n 's/^CHAIN_FIX_KEYS="\(.*\)".*/\1/p' "$lib/fleet-bench")" "ledger_coverage untracked_merged_prs merged_open_rows wants_unstamped reds_unfixed"
}

@test "chain: SENTINEL_SINCE starts the merged-PR links at a watch's fix, and a PR merged after the fix still trips (negative control)" {
  chain_fixture
  # an untracked PR merged two days back trips the chain
  ci_row '{repo: "o/r", number: 8, session_id: "h1", merged_epoch: ($t - 150000), ci_red: 0}'
  run "$SUBJECT" chain --check
  assert_failure 1
  assert_output "$(printf '%s\n' 'ledger_coverage 0.667 (min 0.95)' 'untracked_merged_prs 1 (max 0)')"
  # its fix merged 36h back: the PR before it no longer counts
  export SENTINEL_SINCE=$((T0 - 129600))
  run "$SUBJECT" chain --check
  assert_success
  # NEGATIVE CONTROL: one merged after the fix still counts
  ci_row '{repo: "o/r", number: 10, session_id: "h1", merged_epoch: ($t - 3600), ci_red: 0}'
  run "$SUBJECT" chain --check
  assert_failure 1
  assert_output "$(printf '%s\n' 'ledger_coverage 0.5 (min 0.95)' 'untracked_merged_prs 1 (max 0)')"
}

# lead_fixture: on the clean chain, five items the human asked for and two that do not count. game
# has no release-state row, so its merge is live: 48h and 12h. web has one, so live is the first
# tag holding the merge, at that tag's first recorded deploy, else the tag's time: c went out in a
# tag 2 days ago with no deploy recorded, 192h after its request; d is in no tag
# yet; the checkout lacks e. Outside the count: a merge 9 days ago, a shepherd item, an unmerged one.
lead_fixture() {
  chain_fixture
  iso() { date -u -d "@$((T0 - $1))" +%Y-%m-%dT%H:%M:%SZ; }
  lead() { jq -cn --arg s "$1" --arg p "$2" --arg f "$3" --arg q "$(iso "$4")" --arg d "$(iso "$5")" --arg m "$6" \
    '{slug: $s, state: "done", priority: "high", from: $f, project: $p, queued: $q, finished: $d} + (if $m == "" then {} else {merged: $m} end)'; }
  {
    lead a game human 259200 86400 aaa1111
    lead b game human 172800 129600 bbb2222
    lead c web human 864000 777600 ccc3333
    lead d web human 172800 86400 ddd4444
    lead e web human 172800 86400 eee5555
    lead old game human 1036800 777600 fff6666
    lead bot game shepherd 172800 86400 abc7777
    lead open game human 172800 86400 ''
  } >> "$DONE"
  export BENCH_RELEASES_CMD=releases-stub BENCH_RELEASED_CMD=released-stub
  # hub releases --json: web's release graph records a deploy only for another tag, so c is live at its tag
  jq -cn --argjson t "$T0" '{rows: [{project: "web"}, {project: "web"}],
    apps: [{project: "web", history: [{tag: "web-v1.0.0", reached: [{at: ($t - 3600)}]}, {tag: "web-v1.1.0", reached: []}]}]}' > "$SANDBOX/graph.json"
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$SANDBOX/graph.json" > "$SANDBOX/bin/releases-stub"
  jq -cn --argjson t "$T0" '{sha: "ccc3333", tag: "web-v1.1.0", at: ($t - 172800)}, {sha: "ddd4444", tag: null, at: null},
    {sha: "eee5555", tag: null, at: null, error: "commit not in the checkout"}' > "$SANDBOX/released.jsonl"
  printf '#!/usr/bin/env bash\necho "$*" >> "%s.calls"\ncat "%s"\n' "$SANDBOX/released" "$SANDBOX/released.jsonl" > "$SANDBOX/bin/released-stub"
  chmod +x "$SANDBOX/bin/releases-stub" "$SANDBOX/bin/released-stub"
}

@test "chain: request_to_live_h is the p50 hours from request to live, the merge with no release row, else the first tag" {
  lead_fixture
  run "$SUBJECT" chain --json
  assert_success
  assert_equal "$(jq -c '.request_to_live_h | [.["7d"], .now]' <<<"$output")" '[48,true]'
  # only a project with a release row asks release-state, once, with every merged commit
  run cat "$SANDBOX/released.calls"
  assert_output 'web ccc3333 ddd4444 eee5555'
  run "$SUBJECT" chain
  assert_line 'request_to_live_h: p50 48h over 3 live in 7d (2 on merge, 1 in a tag); of those merged in 28d, 1 in no tag yet, 1 unknown'
}

@test "chain: request_to_live_h takes a tag's first recorded deploy over the tag's own time" {
  lead_fixture
  # c's tag was cut 8 days ago, outside the 7d window; the graph records it reaching two channels
  jq -cn --argjson t "$T0" '{sha: "ccc3333", tag: "web-v1.1.0", at: ($t - 691200)}, {sha: "ddd4444", tag: null, at: null},
    {sha: "eee5555", tag: null, at: null, error: "commit not in the checkout"}' > "$SANDBOX/released.jsonl"
  # NEGATIVE CONTROL: with no deploy recorded, c is live at its tag, outside the window
  run "$SUBJECT" chain
  assert_line --partial 'request_to_live_h: p50 30h over 2 live in 7d (2 on merge, 0 in a tag)'
  jq --argjson t "$T0" '.apps[0].history[1].reached = [{at: ($t - 86400)}, {at: ($t - 172800)}]' "$SANDBOX/graph.json" > "$SANDBOX/g2"
  mv "$SANDBOX/g2" "$SANDBOX/graph.json"
  # live at the first of the two deploys, 2 days ago: 192h after the request
  run "$SUBJECT" chain
  assert_line --partial 'request_to_live_h: p50 48h over 3 live in 7d (2 on merge, 1 in a tag)'
}

@test "chain: request_to_live_h reads ? while a trust KPI is under its bound, and its note says which" {
  # NEGATIVE CONTROL: the same fixture with the gate off reads 48, so the ? below is the gate
  lead_fixture
  ci_row '{repo: "o/r", number: 8, session_id: "h1", merged_epoch: ($t - 3600), ci_red: 0}'
  BENCH_LEAD_TRUST= run "$SUBJECT" chain --json
  assert_equal "$(jq -c '.request_to_live_h["7d"]' <<<"$output")" 48
  run "$SUBJECT" chain --json
  assert_success
  assert_equal "$(jq -c '.request_to_live_h["7d"]' <<<"$output")" null
  run "$SUBJECT" chain
  assert_line 'request_to_live_h: p50 48h over 3 live in 7d (2 on merge, 1 in a tag); of those merged in 28d, 1 in no tag yet, 1 unknown; reads ? until ledger_coverage 0.667 (min 0.95)'
  # a trust KPI with no bound is not trusted either
  sed -i '/^epic_linked_share_min=/d' "$KPI_THRESHOLDS"
  sed -i '$d' "$FLEET_BENCH_DIR/pr-ci.jsonl"
  run "$SUBJECT" chain
  assert_line --partial '; reads ? until epic_linked_share 1 (no min)'
  # the release graph unreadable: ? with the gate open, and the note says so
  export BENCH_RELEASES_CMD=false BENCH_LEAD_TRUST=
  run "$SUBJECT" chain --json
  assert_equal "$(jq -c '.request_to_live_h["7d"]' <<<"$output")" null
  run "$SUBJECT" chain
  assert_line 'request_to_live_h: the done items or the release graph (hub releases --json) unreadable'
  # a snapshot that did not read: hub still prints JSON, with no rows and the error, and exits 1
  printf '{"rows":[],"apps":[],"errors":["release-state: no snapshot yet"]}\n' > "$SANDBOX/graph.json"
  export BENCH_RELEASES_CMD=releases-stub
  run "$SUBJECT" chain
  assert_line 'request_to_live_h: the done items or the release graph (hub releases --json) unreadable'
}

@test "chain: dup_pairs counts skill-drift --dups now against dup_pairs_max, never a nightly copy; no count reads ?" {
  chain_fixture
  printf '%s\n' dup_pairs_max=60 >> "$KPI_THRESHOLDS"
  run "$SUBJECT" chain --json
  assert_equal "$(jq -r '.dup_pairs["7d"]' <<<"$output")" null
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$SANDBOX/dups.json" > "$SANDBOX/bin/dups-stub"
  chmod +x "$SANDBOX/bin/dups-stub"
  export BENCH_DUPS_CMD=dups-stub
  echo '{"pairs":61}' > "$SANDBOX/dups.json"
  run "$SUBJECT" chain --check
  assert_failure
  assert_output --partial 'dup_pairs 61 (max 60)'
  # a fix shows at once: the count is taken live, never from a nightly dups.json (ar-6519)
  echo '{"pairs":60}' > "$SANDBOX/dups.json"
  run "$SUBJECT" chain --check
  assert_success
  run "$SUBJECT" chain --json
  assert_equal "$(jq -r '.dup_pairs["7d"]' <<<"$output")" 60
  # output that is not a count (skill-drift exits 2 with none on a missing homes file) could not be read
  printf '#!/usr/bin/env bash\necho "skill-drift: no homes file" >&2\nexit 2\n' > "$SANDBOX/bin/dups-stub"
  run "$SUBJECT" chain --json
  assert_equal "$(jq -r '.dup_pairs["7d"]' <<<"$output")" null
}

@test "chain: copy_stock_over counts the over lines of the last night's stock.last; none reads ?" {
  chain_fixture
  # the synced store's copy, whichever host ran the night; a reader of this host's own night dirs never sees it
  export BENCH_STOCK_LAST="$SANDBOX/stock.last"
  printf '%s\n' copy_stock_over_max=0 >> "$KPI_THRESHOLDS"
  printf '# scanned %s night 20261106 on razer-laptop\na_sites=8\nlower b_sites to 2\n' "$BENCH_NOW" > "$BENCH_STOCK_LAST"
  run "$SUBJECT" chain --check
  assert_success
  printf '# scanned %s night 20261107 on razer-laptop\na_sites=9\nover a_sites 9 (baseline 8)\n' "$BENCH_NOW" > "$BENCH_STOCK_LAST"
  run "$SUBJECT" chain --check
  assert_failure
  assert_output --partial 'copy_stock_over 1 (max 0)'
  # a scan past BENCH_STOCK_MAX_AGE_H is a runner that stopped, and one with no scanned line cannot be dated: both ?
  printf '# scanned %s night 20261104 on razer-laptop\nover a_sites 9 (baseline 8)\n' "$(( BENCH_NOW - 49 * 3600 ))" > "$BENCH_STOCK_LAST"
  run "$SUBJECT" chain --json
  assert_equal "$(jq -r '.copy_stock_over["7d"]' <<<"$output")" null
  printf 'over a_sites 9 (baseline 8)\n' > "$BENCH_STOCK_LAST"
  run "$SUBJECT" chain --json
  assert_equal "$(jq -r '.copy_stock_over["7d"]' <<<"$output")" null
  # a scan that could not run removed it: ?, never an older night's count
  rm "$BENCH_STOCK_LAST"
  run "$SUBJECT" chain --json
  assert_equal "$(jq -r '.copy_stock_over["7d"]' <<<"$output")" null
}

@test "chain: fn_over_cap sums the <repo>_fn_over_cap lines of stock.last; a scan with none reads ?" {
  chain_fixture
  printf '%s\n' fn_over_cap_max=10 >> "$KPI_THRESHOLDS"
  printf '# scanned %s night 20261106 on h\na_sites=8\na_fn_over_cap=6\nb_fn_over_cap=3\n' "$BENCH_NOW" > "$BENCH_STOCK_LAST"
  run "$SUBJECT" chain --check
  assert_success
  printf '# scanned %s night 20261106 on h\na_fn_over_cap=8\nb_fn_over_cap=3\n' "$BENCH_NOW" > "$BENCH_STOCK_LAST"
  run "$SUBJECT" chain --check
  assert_failure
  assert_output --partial 'fn_over_cap 11 (max 10)'
  # negative control: a scan from before shape-grow printed the count is ?, never 0
  printf '# scanned %s night 20261106 on h\na_sites=8\n' "$BENCH_NOW" > "$BENCH_STOCK_LAST"
  run "$SUBJECT" chain --json
  assert_equal "$(jq -r '.fn_over_cap["7d"]' <<<"$output")" null
  rm "$BENCH_STOCK_LAST"
  run "$SUBJECT" chain --json
  assert_equal "$(jq -r '.fn_over_cap["7d"], .copy_stock_over["7d"]' <<<"$output" | tr '\n' ' ')" 'null null '
}

@test "chain: a CI row with no repo is a PR no item names, and the other KPIs still count" {
  # NEGATIVE CONTROL: `.repo | ascii_downcase` on a repo-less row failed the whole jq program, and every chain KPI read ?
  chain_fixture
  ci_row '{session_id: "h4", merged_epoch: ($t - 3600), ci_red: 0}'
  run "$SUBJECT" chain --json
  assert_success
  run jq -c '[.ledger_coverage["7d"], .untracked_merged_prs["7d"], .ownerless_running["7d"]]' <<<"$output"
  assert_output '[0.667,1,0]'
}

@test "chain: an unreadable source reads ? and never trips a bound; the KPIs ride the kpi table and its gauges" {
  chain_fixture
  export BENCH_BOARD_CMD=false BENCH_PROJECTS_CMD=false BENCH_DOCTOR_LAST="$SANDBOX/none"
  # unread is UNKNOWN (exit 2, one unreadable: line), never a past line (exit 1) (ar-5413)
  run "$SUBJECT" chain --check
  assert_failure 2
  assert_equal "${#lines[@]}" 1
  assert_output --partial 'unreadable: board_orphan_started '
  run "$SUBJECT" kpi
  assert_line '| board_orphan_started (now) | - | - | max 0 | - |'
  assert_line '| ownerless_running (now) | 0 | - | max 0 | ok |'
  assert_line '| ledger_coverage (now) | 1 | - | min 0.95 | ok |'
  run "$SUBJECT" ledger
  assert_line 'doctor_fail=?'
}

@test "kpi: cost_per_merged_item averages the priced items landed with proof in the window, gateway spend included" {
  chain_fixture
  fin() { date -u -d "@$((T0 - $1 * 86400))" +%Y-%m-%dT%H:%M:%SZ; }
  {
    item a done high human "{\"merged\":\"a1\",\"outcome\":\"landed\",\"finished\":\"$(fin 1)\",\"cost_usd\":\"4\"}"
    item b done high human "{\"merged\":\"b1\",\"outcome\":\"landed\",\"finished\":\"$(fin 2)\",\"cost_usd\":\"1\",\"gateway_cost_usd\":\"1\"}"
    item unpriced done high human "{\"merged\":\"c1\",\"outcome\":\"landed\",\"finished\":\"$(fin 1)\"}"
    item unmerged done high human "{\"finished\":\"$(fin 1)\",\"cost_usd\":\"50\"}"
    item old done high human "{\"merged\":\"d1\",\"outcome\":\"landed\",\"finished\":\"$(fin 9)\",\"cost_usd\":\"50\"}"
  } > "$DONE"
  run "$SUBJECT" kpi
  assert_success
  assert_line '| cost_per_merged_item (now) | 3 | - | - | - |'
  : > "$DONE"
  run "$SUBJECT" kpi
  assert_line '| cost_per_merged_item (now) | - | - | - | - |'
}

# merged_open_rows and a #requested parent whose children took its close. The landing's close of a row with open children
# goes to them (agent-queue row_parent_unstart), and notes keeps a #requested parent open past them on its own work
# (has_own_work), so a child done on or after the item finished means no lost close (ar-6521: ucp-1446 landed #3189
# under open children, ucp-2405 closed five days later).
# kid_closed <parent of the child> <day it closed> [requested] [dup]: g-2's item merged and finished on
# 2026-10-27, g-2 is open (#requested unless the third word is false), and one child row is done in the window
kid_closed() {
  jq -c --arg of "$1" --arg day "$2" --argjson req "${3:-true}" --argjson dup "${4:-null}" '
    .rows += [{project: "game", lane: "agent", state: "open", id: "g-2", type: "fix", tags: ["of/g-0"], requested: $req}]
    | .done = [{project: "game", lane: "agent", state: "done", id: "g-7", closed: $day, tags: ["of/\($of)"], dup: $dup}]' "$BJSON.ok" > "$BJSON"
  jq -c '.finished = "2026-10-27T12:00:00Z"' "$DONE.ok" > "$DONE"
}

counts_one() {
  run "$SUBJECT" chain --check
  assert_failure 1
  assert_output 'merged_open_rows 1 (max 0)'
}

@test "chain: merged_open_rows skips a #requested row whose child was done after its item finished, and only that row" {
  chain_fixture
  cp "$DONE" "$DONE.ok"; cp "$BJSON" "$BJSON.ok"
  # the parent tag matches without case, and a child done on the finish day counts as after it
  kid_closed G-2 2026-10-27
  run "$SUBJECT" chain --check
  assert_success
  # a child done before the item finished took nothing from this landing
  kid_closed g-2 2026-10-26
  counts_one
  # a child of another row frees nothing
  kid_closed g-3 2026-11-01
  counts_one
  # a parent with no work of its own closes with its last child, so one left open is still a lost close
  kid_closed g-2 2026-11-01 false
  counts_one
  # a child closed as a dup did no work that took the close
  kid_closed g-2 2026-11-01 true '"g-8"'
  counts_one
}

@test "chain: store chain-links reads a source it was not handed as ?, each KPI on its own flags" {
  run "$SUBJECT" store chain-links --now 1800000000 --days 7 --fix 20260101 --grace 0
  assert_success
  assert_equal "$(grep -c '=?$' <<<"$output")" 10
  printf '[]\n' > "$SANDBOX/done.json"
  run "$SUBJECT" store chain-links --now 1800000000 --days 7 --fix 20260101 --grace 0 --done "$SANDBOX/done.json"
  assert_success
  assert_line 'uncaused_close_share=-'
  assert_line 'cost_per_merged_item=?'
  assert_equal "$(grep -c '=?$' <<<"$output")" 9
  run "$SUBJECT" store chain-links --now 1800000000 --days 7 --fix 20260101 --grace 0 --nope x
  assert_failure 64
}

@test "chain: store chain-release prints the two release KPIs from the release rollup on stdin" {
  run "$SUBJECT" store chain-release <<<'{}'
  assert_success
  assert_output $'release_overdue=0\nversion_tag_drift=0'
}
