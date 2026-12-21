# shellcheck shell=bash
# fleet-bench lib/chain.sh: The intake-to-merge chain and its pipeline: the chain, pipeline and prio-defaults subcommands (lead times, chain link counts, inbox and pipeline JSON).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# wants_stats <now> -> {total, unstamped, by_project: {<from>: {total, unstamped}}} over the last
# CHAIN_DAYS of the notes ingest record (`fleet-bench store wants-stats`, src/bench/wants.rs); nothing and
# a failure when the record cannot be read (its caller says so, so the op's own message is not shown).
wants_stats() { bench_store wants-stats --ingest "$(ingest_path)" --now "$1" --days "$CHAIN_DAYS" --fix-since "$FIX_SINCE" 2>/dev/null; }

# oldest_requested <now> -> the oldest open #requested agent row as {project, id, since, h}, the row
# behind requested_unstarted_h; nothing when there is none or the board does not read
oldest_requested() { bench_read $BENCH_BOARD_CMD 2>/dev/null | bench_store oldest-requested --now "$1" 2>/dev/null; }

# chain_notes <now> <chain json>: the lines under the chain table that say which rows sit behind
# its numbers, the lead time's raw value while its trust KPIs hold it at ? among them
chain_notes() {
  local t=$1 d held orphans behind projects rc args=() reads=(${BENCH_READ_CACHE:+--read-cache "$BENCH_READ_CACHE"} ${BENCH_QUEUE_SINCE:+--share "$BENCH_QUEUE_SINCE"})
  d=$(mktemp -d "${BENCH_READ_CACHE:-${TMPDIR:-/tmp}}/notes.XXXXXX") || return 1
  items_owned 2>/dev/null | bench_store ownerless 2>/dev/null
  if orphans=$(orphan_started_rows "$t"); then
    printf '%s\n' "$orphans" >"$d/orphans"; args+=(--orphans "$d/orphans")
    # the probe runs only when rows are named, as it reaches every worker
    [ -z "$orphans" ] || ! behind=$(stores_behind 2>/dev/null) || [ -z "$behind" ] || args+=(--behind "$behind")
  fi
  oldest_requested "$t" >"$d/oldest" 2>/dev/null; args+=(--oldest "$d/oldest")
  bench_store board-links --now "$t" "${reads[@]}" >"$d/links" 2>/dev/null; args+=(--links "$d/links")
  plans_old_note >"$d/plans-old"; args+=(--plans-old "$d/plans-old")
  plans_loose >"$d/loose" 2>/dev/null; args+=(--loose "$d/loose")
  prio_defaults >"$d/prio" 2>/dev/null; args+=(--prio "$d/prio")
  if projects=$(bench_read $BENCH_PROJECTS_CMD 2>/dev/null | bench_store keep --type array); then
    release_kpis "$t" "$projects" >"$d/release" 2>/dev/null; args+=(--release "$d/release")
  fi
  held=$(bench_store chain-held --chain <(printf '%s\n' "$2") --bars <(kpi_lines) --trust "$BENCH_LEAD_TRUST") || held="lead-trust unread"
  bench_store lead-read --now "$t" "${reads[@]}" >"$d/lead" 2>/dev/null && args+=(--lead "$d/lead")
  wants_stats "$t" >"$d/stats" 2>/dev/null && [ -s "$d/stats" ] && args+=(--stats "$d/stats")
  bench_store chain-notes --days "$CHAIN_DAYS" --lead-days "$BENCH_LEAD_DAYS" --ingest-path "$BENCH_INGEST" --held "$held" "${args[@]}"
  rc=$?
  rm -rf -- "$d"
  return $rc
}

# release_kpis <now> <projects json> -> {overdue: [{project, version, due_on, by}], drift: [{project, sheet,
# tag}]}, the release link over `notes projects --stats --json` (stages.md, "Versions"). overdue: a project
# with a human target (`target_on`) a day past that date with the targeted version still uncut (a cut moves
# the `Target:` line off the sheet), by "target", whoever owns its version; else a project whose own sheet
# counter owns its version (project_version_owner) still due a day after its cadence due date, so a
# wave-roll pass had all day to cut it, by "cadence"; else a prod-stage app (registry `type`) its tag owns
# still due a day after that date, by "tag": done rows waited out the prod cadence and no tag shipped them,
# which only a release cut fixes (stages.md, "Versions"). A tag at or above the open version is shipped
# with its roll pending, so it is not counted here. Games are left out: they ship on playtest and store
# windows, not the prod cadence (the plan's decision, an overdue prod app). Its `.release.due` already means done rows waited
# out the cadence. drift: a project a vX.Y.Z tag owns whose sheet is neither that tag (the roll is pending) nor
# a next open version above it (git_version_next_ok, what wave-roll may open). A game its parent versions
# (`version_parent`, project_version_owner `parent`) counts in neither: the parent is the one cut. A project
# release-window cuts with no checkout on this host (project_version_owner `unread`) counts in neither: its tags cannot be read here. A profile with `automation = false` counts in neither.
release_kpis() {
  local today prof name ver due_on tver ton stage parent shipped owner by ver_due
  today=$(date -d "@$1" +%F)
  jq -r '.[] | select(.automation != false) | [.profile, .name, (.version // "-"), (if .release.due then .release.due_on // "-" else "-" end),
      (.target_version // "-"), (.target_on // "-"), (.stage // "-"), (.version_parent // "")] | join("|")' <<<"$2" |
  while IFS='|' read -r prof name ver due_on tver ton stage parent; do
    shipped=$(project_release_version "$name")
    owner=$(project_version_owner "$name" "$shipped" "$parent")
    if [ "$ton" != - ]; then by=target ver_due=$tver due_on=$ton
    elif [ "$owner" = sheet ]; then by=cadence ver_due=$ver
    elif [ "$owner" = tag ] && [ "$stage" = prod ] && [ "$(project_field "$name" type)" = app ] &&
      { ! project_release_lib || ! git_version_ge "$shipped" "$ver"; }; then by=tag ver_due=$ver
    else by=; fi
    [ -n "$by" ] && [ "$due_on" != - ] && [[ "$due_on" < "$today" ]] &&
      jq -cn --arg p "$prof/$name" --arg v "$ver_due" --arg d "$due_on" --arg by "$by" '{overdue: {project: $p, version: $v, due_on: $d, by: $by}}'
    [ "$owner" = tag ] && [[ "$shipped" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] && [ "$ver" != "$shipped" ] &&
      project_release_lib && ! git_version_next_ok "$shipped" "$ver" &&
      jq -cn --arg p "$prof/$name" --arg v "$ver" --arg s "$shipped" '{drift: {project: $p, sheet: $v, tag: $s}}'
    :   # a project that counts in neither is no failed pass, under pipefail
  done | jq -sc '{overdue: map(.overdue // empty), drift: map(.drift // empty)}'
}

# chain_counts <now> [chain-fix-counts] -> one key=value line per KPI_CHAIN entry, ? when its source cannot be read
# (`store chain-counts`, src/bench/native/chain_run.rs, each section on its own thread); with chain-fix-counts only the
# lines that read FIX_SINCE: the links, wants_unstamped and reds_unfixed (chain_snapshot), a few reads and a filter, so a
# watch with its own fix watermark counts only these. One read cache serves the queue and board reads the sections
# share, and every queue view is cut from one listing (chain_share). The release, plan and route sections are still
# bash's: each is a file the op reads while bash writes it. What bash works out (reap_grace, the checked run types) goes
# in as flags; a run-types setting that does not check holds every link KPI at ?.
chain_counts() {
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads chain_counts "$@"; return; }
  [ -n "${BENCH_QUEUE_SINCE:-}" ] || { chain_share "$1" chain_counts "$@"; return; }
  local t=$1 op=${2:-chain-counts} rt='' args
  run_types_ok && rt=$DISPATCH_RUN_TYPES
  args=(--now "$t" --read-cache "$BENCH_READ_CACHE" --share "$BENCH_QUEUE_SINCE" --dir "$DIR" --grace "$(reap_grace)"
    --gap "$CHAIN_ORPHAN_GAP_S" --lock-wait "$CHAIN_LOCK_WAIT_S" --run-types "$rt" --gated-re "$BOARD_GATED_RE"
    --map "$BENCH_PROJECT_MAP" --fix-since "$FIX_SINCE" --dispatch-state "${FLEET_DISPATCH_STATE:-$HOME/.local/state/agentctl/dispatch}")
  [ "$op" = chain-fix-counts ] && { bench_store chain-fix-counts "${args[@]}"; return; }
  bench_store chain-counts "${args[@]}" --trust "$BENCH_LEAD_TRUST" --doctor "$BENCH_DOCTOR_LAST" --stock "$BENCH_STOCK_LAST" \
    --stock-max-s "$((BENCH_STOCK_MAX_AGE_H * 3600))" --headroom "$BENCH_HEADROOM" --record-tail "$BENCH_RECORD_TAIL" \
    --passes "$BENCH_PASSES" --room "$BENCH_ROOM_LOG" --intake-dir "$BENCH_INTAKE_DIR" \
    --release <(chain_release "$t") --plans <(chain_plans) --routes <(triage_coverage --count)
}

# chain_ready <now> <flags> -> `store ready-unstarted` over the last dispatch pass's row-state, its room line and its
# candidates: the ready_unstarted_h line with --wait <s> --count (the first sightings in $DIR/chain.ready.tsv, kept as
# orphan_held keeps its own), the RED lines of the rows past a bound with --reds <h> (chain_check).
chain_ready() {
  local t=$1 d=${FLEET_DISPATCH_STATE:-$HOME/.local/state/agentctl/dispatch}; shift
  bench_store ready-unstarted --dir "$DIR" --now "$t" --gap "$CHAIN_ORPHAN_GAP_S" --state "$d/row-state.json" --room "$BENCH_ROOM_LOG" --candidates "$d/candidates.jsonl" "$@"
}

# reap_grace -> the seconds the reap leaves a landing's two writes alone (DISPATCH_REAP_GRACE): a row must stay orphaned
# across counts that long before board_orphan_started counts it (store chain-links), and an item must have finished that long
# ago before merged_open_rows counts its open row, since every landing moves its item to done before it closes the row
# (agent-land, agent-queue close-row, fleet-dispatch close_row) and a count between the two read a landing still
# running as a lost close (ar-6521). Unset or unreadable is 0, the strict count: an over-count, never a hidden one (ar-6517).
reap_grace() {
  local g
  g=$(dispatch_conf_value "$BENCH_DISPATCH_CONF" DISPATCH_REAP_GRACE 2>/dev/null) && [[ "$g" =~ ^[0-9]+$ ]] || g=0
  echo "$g"
}

# orphan_held <now> --rows <json array> [flags] -> the rows seen orphaned for reap_grace or longer, one a line (`store orphan-held`:
# the first-sighting file $DIR/chain.orphans.tsv, which --wait <s> rewrites under its own lock, so two counts at once lose no
# sighting; --count prints their number; with no --rows it turns chain-links' lines on stdin). A file written CHAIN_ORPHAN_GAP_S or more before <now> holds none, since the counts
# between say nothing of whether a row stayed an orphan.
orphan_held() {
  local t=$1; shift
  bench_store orphan-held --dir "$DIR" --now "$t" --gap "$CHAIN_ORPHAN_GAP_S" --grace "$(reap_grace)" "$@"
}

# stores_behind -> nothing while every store sync is current, else the probe's first red line, one verdict per read cache (orphans.rs stores_behind)
stores_behind() { bench_store stores-behind --sync-probe "$BENCH_SYNC_CMD" ${BENCH_READ_CACHE:+--read-cache "$BENCH_READ_CACHE"}; }

# orphan_started_json <items json array> <board feed json> -> the rows board_orphan_started counts before its grace, as a JSON array of "<project>:<id>": the started agent rows no active item or gated row owns. The rule is row_owned (its one home, fleet src/links_rules.rs), the store op answers it; the binary gets the answer (chain-links --orphans).
orphan_started_json() {
  bench_store row-owners --items <(printf '%s' "$1") --gated <(plan_gated_rows "$2") --form orphan-ids <<<"$2"
}

# orphan_started_rows <now> -> "<project>:<id>" of each row board_orphan_started counts, one a line: orphaned now and first seen orphaned reap_grace or more before <now> ($DIR/chain.orphans.tsv, read only); rc 1 when the board or the queue cannot be read
orphan_started_rows() {
  local t=$1 board items rows
  board=$(links_feed) || return 1
  items=$(links_read $BENCH_ITEMS_CMD) || return 1
  rows=$(orphan_started_json "$items" "$board") || return 1
  orphan_held "$t" --rows "$rows"
}

# projects_rollup -> the projects rollup (an array), nothing when it is not one
projects_rollup() { bench_read $BENCH_PROJECTS_CMD 2>/dev/null | jq -ce 'arrays'; }

# links_read <cmd...> -> the command's output slurped into one JSON array, and its status
links_read() { bench_read "$@" 2>/dev/null | jq -sc .; }

# items_owned -> the active items. An item held on its ask waits in queued/ (ar-10131), which ownerless skips whole. Fails when
# the items cannot be read, so a caller reads ? and never a false ownerless count off a transient fault.
# A review item with a live validate item is marked validate_live: true: that review's session lands it on a pass or sends
# it back on a fail, so it owns it. The playground train's runner, which has no session, parks its land-train item so
# (train.py land, ar-8316); a closed or missing validate item is no owner (ar-9895). Live is fleet-dispatch's live_validate:
# the validate: field's item is active, or any active item tagged validate is after: this one, as a split item files one
# per PR and the field names only the latest (ar-8740). A queued one counts, as it does there: dispatch owns it.
items_owned() {
  local items
  items=$(bench_read $BENCH_ITEMS_CMD 2>/dev/null) || return 1
  bench_store items-owned <<<"$items"
}

# links_feed -> the board feed (.rows, open_of, done), nothing when it has no rows
links_feed() { bench_read $BENCH_BOARD_CMD 2>/dev/null | jq -ce 'select(.rows | arrays)'; }

# chain_release <now> -> release_overdue and version_tag_drift
chain_release() {
  local projects rel
  if projects=$(projects_rollup) && rel=$(release_kpis "$1" "$projects") && bench_store chain-release <<<"$rel"; then :
  else printf '%s=?\n' release_overdue version_tag_drift; fi
}

# doctor_fails -> the FAIL lines of the last notes doctor run that doctor_fail counts, less the stage gate's
# (src/fleet/src/bench/chain_local.rs); exit 1 when it cannot be read.
doctor_fails() { bench_store doctor-fails --file "$BENCH_DOCTOR_LAST"; }

# holder_remote -> the lease holder's name when another machine holds it (rc 0); rc 1 on the holder itself or with none
# known, where the record here is the holder's.
holder_remote() { bench_store holder-remote; }

# ingest_path -> a file path holding the chain record as the lease holder holds it, for a reader that takes a file
# (the store ops' --ingest, a grep): BENCH_INGEST itself on the holder or with none known; off it, the holder's copy
# fetched once into the read cache (with_reads), so a run reads it once. A holder that does not answer leaves a path
# that names no file, so every reader sees an unreadable record, never this machine's partial one (ar-9017); the
# failure is kept for the run (.failed), so one dead holder costs one ssh timeout, not one per reader. The store op
# (src/bench/native/reads.rs) owns the fetch.
ingest_path() { bench_store ingest-path --read-cache "${BENCH_READ_CACHE:?ingest_path runs inside with_reads}"; }

# pipeline_json <now> -> where every item sits and how each step scores: {since, drift, inbox_drift, doors_24h,
# out_24h, bottleneck, headline, steps, stages}. The steps are the stage registry's states and the stages its stages
# (flow.json, stage_file), each in the registry's order: a state object is {step: <id>, ...}, a stage object
# {stage: <id>, from, to, ...} with the same fields, so a stage's verdict sits on the arrow, never on a step of its
# own (plan lib-caller-sh-69-caller-hand-breezy-prism P5). A registry that cannot be read is a failed rollup,
# never a list of our own. WIP and the age of what sits in a
# step (p50, p90, oldest, minutes) come from the state files: the inbox lines (aged from the intake
# record's first event of the same text; a line it never saw counts in WIP, not in the age), the rows
# on the active profile's agent boards (on_board, the rows board_open counts) no active item has
# started (aged from the day they were filed), the queue items by
# state (aged from ready, started; a held queued item has no ready, so it counts in WIP but
# not in the age: agent-queue's one rule, and one another red or the core-only policy holds, its outside_hold, the same), and the items finished in the last 24h. In, out and dwell
# come from the record (`notes log --steps`), which cannot see work older than its start (since).
# drift counts the queue items the record and the queue folders place apart: at another step, held
# by the record but gone from the queue, or queued after the record began with no event of it. A fleet
# worker's closes reach the lease holder's record through fleet-dispatch's worker_records, and every
# machine reads that record (pipeline-read, src/bench/native/chain_run.rs steps_record), so a gap that stays is an event no writer sent.
# inbox_drift sets the lines the record holds in the inbox step (`notes log --steps` open) against the lines the outbox and every `## Inbox` hold here (the inbox WIP), apart
# either way: more in the record is a line that left with no event, or one a worker's session wrote
# to that worker's own outbox (its add event is imported, the line arrives only by its notes sync),
# fewer is a line the record never saw added. Null when either cannot be read.
#
# Each step also carries score (its measure over its bound), verdict (stopped, over at 1 or more,
# near at 0.8 or more, ok; "-" with no bound or no measure, never ok), why (the top 3 reasons as
# {reason, n}, counted from the step's own record; always a list, [] when nothing is tallied or the record is unreadable, because hub-core reads it as a Vec and a null fails the whole snapshot) and clears (what ends a stop, in the words of the
# gate that holds; dispatch only). The intake stage reads its runner's agent-proof state (BENCH_INTAKE_DIR): it is stopped
# while the runner's standing hold stands, measures the minutes it has stood against intake_stopped_max, and its why is
# how the runner's passes ended over 24h. The measure is the age p90 against step_age_p90_<step>_max in
# kpi-thresholds (an empty step measures 0), and for the dispatch stage the minutes the runner's hold has stood
# (`fleet-dispatch stopped`, which reads the live hold; none is 0) against DISPATCH_STARVED_MIN. Dispatch is stopped when
# `fleet-dispatch stopped` says so: any start, a floor one too, ends the hold (agent-proof.sh, ar-4387). headline names the worst step, stopped first (the largest score of them first),
# then the largest score past 1, a state or a stage, in one sentence (its step is that id); null while none is. The bottleneck is the step
# whose age p90 is furthest past its bound, null while every step is inside it. A source that cannot
# be read leaves its numbers null. doors_24h, out_24h, loops and exits count the ingest record's 24h (pipeline/ingest.rs `flow`; loops and
# exits: {<id>: n} over 24h, every registry id, null while the record is unreadable, never 0 for a count it could not make); each stage
# also carries moves_24h, its arrow's forward moves. Why each stage reads its record: plan can-we-update-our-gleaming-axolotl.
#
# The snapshot's stages carry two more counts, each read from the store that owns it. The dispatch stage gets `gates`, the work dispatch passed over, by gate. A row's or item's wait at a gate
# runs from its dispatch `skipped` event (`--why "gate=<id>..."`, written when the gate changes) to its next
# `skipped` at another gate or its next move, any action in pipeline/ingest.rs GATE_ENDS. An item's events
# join its row's through the event that names both (item-added, promoted). Each gate gets
# {gate, held, oldest_min, ended_24h, wait_p50_min, wait_p90_min}: held counts the waits still open, oldest_min is
# the longest of those, and the percentiles cover the waits that ended in the last 24h. The list is sorted by held,
# then ended_24h. It is [] when nothing was skipped and null when the chain event log cannot be read.
# The promote stage gets `promote_24h`, from its own events over the last 24h: {promoted (events), held, refused
# (distinct rows: a held row is written again on every pass while the hold is on), last_min, by_board: [{project, n}]
# (top 4), why_top: [{action, why, n}] (the top 3 held and refused reasons, n in distinct rows),
# queued (the queued step's wip), holder (the fleet lease holder now, which
# runs promote; null when unread)}; null when the chain event log cannot be read. Why: the promote box on the Flow rail had only a move count (plan why-doesnt-promotehave-any-gentle-graham).
#
# The reads are gathered by `store pipeline-read` (src/bench/native/chain_run.rs, the step record as the lease holder
# replays it, ar-7910) and computed by `store pipeline-json` (src/bench/pipeline/, which also holds the stage registry
# check, the 24h counts over the ingest record and the intake runner's passes). Each source goes in as a file only when
# its command answered, so one that did not leaves its numbers null.
pipeline_json() {
  bench_store pipeline-read --now "$1" ${BENCH_READ_CACHE:+--read-cache "$BENCH_READ_CACHE"} --headroom "$BENCH_HEADROOM" \
    --record-tail "$BENCH_RECORD_TAIL" --passes "$BENCH_PASSES" --intake-dir "$BENCH_INTAKE_DIR"
}

# pipeline_check <age|mix|held|owner|ask-hold|chain-lag> -- one line and exit 1 when the queue's flow is off: the queued
# step's age p90 past its bound (an empty step passes), or, while the mix
# is on, a class of service starved (agent-queue mix; off, nothing balances the classes), or a queued item a reap step would return to its board row
# (fleet-dispatch held-rows.sh held_items, the one selection the reap and starved read, so the watch never counts a hold no
# reap step moves: an item with its own PR, one stacked after a PR, one with no row; QUEUE.md "Admission"), or an urgent or high chain whose handoff p90 over 24h is past chain_handoff_p90_max
# (counting only handoffs whose successor started after the watch's fix watermark, FIX_SINCE, so a merged fix clears it at once; ar-9864), or an active item no session owns (ownerless, the
# ownerless_running KPI, which reap flags), or a queued item a pending ask names as its task with no ask:<id> tag holding it
# (ask-hold: a blocked item is queued and held on its ask, so the ask's answer resumes it; a running or review item with
# a pending ask is a live session waiting, which is fine). Exit 2 when its source cannot be read; ask-hold prints an
# `unreadable: <what>` line first, which Sentinel reads as "could not check". age, mix, owner, ask-hold and chain-lag are
# each one Sentinel watch (queue-age, queue-class-starved, queue-ownerless, queue-ask-unheld, chain-lag,
# in ~/.agent/watches), so one that stays red masks no other.
pipeline_check() {
  local out
  case "$1" in
    age) out=$(pipeline_json "$(now)" | bench_store pipeline-check --kind age) ;;
    mix) out=$($BENCH_MIX_CMD 2>/dev/null | bench_store pipeline-check --kind mix) ;;
    held) . "$SPLIT_DIR/../fleet-dispatch/lib/held-rows.sh" # the reap's own selection, HELD_JQ held_items
      # bounded: an hour count; an epoch second
      out=$(bench_read $BENCH_ITEMS_CMD 2>/dev/null) && out=$(jq -rs --argjson h "$HELD_AT_NEAR_H" --argjson now "$(now)" "$HELD_JQ"'[held_items[] | "\(.slug) (\(held_why))"]
        | if length == 0 then "" else "\(length) queued on a gate its board row can carry: \(.[:5] | join(", "))" end' <<<"$out") ;;
    ask-hold) local asks; asks=$(bench_read $BENCH_ASKS_ALL_CMD 2>/dev/null) || { echo "unreadable: agent-ask list --all"; return 2; }
      out=$(bench_read $BENCH_ITEMS_CMD 2>/dev/null) && out=$(bench_store ask-hold --asks <(printf '%s\n' "$asks") <<<"$out") || { echo "unreadable: the active queue items"; return 2; } ;;
    owner) out=$(items_owned 2>/dev/null) && out=$(bench_store ownerless --check <<<"$out") ;;
    chain-lag) local lim; lim=$(kpi_limits)
      out=$($BENCH_QUEUE_STATS_CMD --since "$(date -d "@$(($(now) - 86400))" +%F)" --fix-since "$FIX_SINCE" 2>/dev/null |
        bench_store pipeline-check --kind chain-lag --limits "$lim") ;;
    *) say "usage: fleet-bench pipeline --check age|mix|held|owner|ask-hold|chain-lag"; return 2 ;;
  esac || { say "pipeline --check $1: its source cannot be read"; return 2; }
  [ -z "$out" ] || { printf '%s\n' "$out"; return 1; }
}

# pipeline [--json | --check age|mix|held|owner|ask-hold|chain-lag] -- pipeline_json with the class mix
# (agent-queue mix), or a table of it with the bottleneck, the steps taking in more than they let out
# over 24h, the drift, the doors and the out line, and each class's starts against its share;
# --check is pipeline_check.
cmd_pipeline() {
  local json mix
  case "${1:-}" in
    ""|--json) ;;
    --check) pipeline_check "${2:-}"; return ;;
    *) say "usage: fleet-bench pipeline [--json | --check age|mix|held|owner|ask-hold|chain-lag]"; return 2 ;;
  esac
  json=$(pipeline_json "$(now)") || return 1
  mix=$($BENCH_MIX_CMD 2>/dev/null | bench_store keep --type object) || mix=null
  bench_store pipeline-text --mix <(printf '%s\n' "$mix") ${1:+--json} <<<"$json"
}

# chain_json <now> <counts> [<key>] -> the KPI_CHAIN rows of the KPI table graded from chain_counts
# output, or only <key>'s
chain_json() {
  kpi_json "$1" "$2" '{}' | bench_store chain-json --keys "${3:-$KPI_CHAIN}"
}

# chain_fix_counts <now> -> chain_counts' lines that read FIX_SINCE (chain_snapshot)
chain_fix_counts() { chain_counts "$1" chain-fix-counts; }

# chain_cached <now> <file> <counter> [<key>...] -> <counter>'s lines, reused from <file> when that was counted under
# CHAIN_SNAPSHOT_MAX_S before <now>, at or after a Sentinel recheck's start (RECHECK_AT), and read a number for each
# <key>, else counted now and written there; chain.lock is held across the count, so the first probe counts and the
# rest read it. A key it could not read (`<key>=?`) is counted again, never read as clear.
chain_cached() {
  local t=$1 f=$2 counter=$3 k at counts fresh
  shift 3
  command -v flock >/dev/null && mkdir -p "$DIR" || { "$counter" "$t"; return; }
  {
    flock -w "$CHAIN_LOCK_WAIT_S" 8 || return 1
    fresh=0
    if read -r at 2>/dev/null < "$f" && [[ "$at" =~ ^[0-9]+$ ]] && [ "$at" -le "$t" ] && [ "$at" -ge "$RECHECK_AT" ] && [ $(( t - at )) -lt "$CHAIN_SNAPSHOT_MAX_S" ]; then
      fresh=1
      for k in "$@"; do grep -qE "^$k=(-?[0-9.]+(e[-+]?[0-9]+)?|-)\$" "$f" || { fresh=0; break; }; done
    fi
    if [ "$fresh" = 1 ]; then tail -n +2 "$f"; return 0; fi
    # the count's own sections must not hold the lock: a killed probe would leave them holding it
    counts=$("$counter" "$t" 8>&-) || return 1
    printf '%s\n%s\n' "$t" "$counts" > "$f.tmp" && mv -f "$f.tmp" "$f"
    find "$DIR" -maxdepth 1 -name 'chain.*.counts' -mmin +120 -delete 2>/dev/null
    printf '%s\n' "$counts"
  } 8>"$DIR/chain.lock"
}

# chain_snapshot <now> [<key>...] -> chain_counts for those keys. Each chain KPI has its own watch probing one key, and
# the full count takes minutes, so the first probe of a pass or recheck counts and the rest read it from
# $DIR/chain.0.counts (ar-3966); a recheck reads none from before it, since one counted before a fix went live held its
# red 55 min (ar-6517). The caller grades the counts (kpi_json), so a thresholds edit holds at once. The CHAIN_FIX_KEYS
# keys honor a watch's fix watermark (FIX_SINCE, from SENTINEL_SINCE) and are the only ones that differ by it, so a probe
# with a watermark reads those from $DIR/chain.<since>.counts, counted by chain_fix_counts alone, and any other key from
# the one full count: a full count per resolved watch held the Sentinel pass lock an hour (ar-7458, ar-8221).
# `kpi --check` passes every chain key its ERE names (ar-7464).
chain_snapshot() {
  local t=$1 since=$FIX_SINCE k fix=() rest=() over base
  shift
  for k in "$@"; do if [[ " $CHAIN_FIX_KEYS " == *" $k "* ]]; then fix+=("$k"); else rest+=("$k"); fi; done
  # a local, so the counters below (dynamic scope) count with the watermark their keys read, and the caller keeps its own
  local FIX_SINCE=0
  if [ "$since" = 0 ] || [ "${#fix[@]}" = 0 ]; then chain_cached "$t" "$DIR/chain.0.counts" chain_counts "$@"; return; fi
  FIX_SINCE=$since
  over=$(chain_cached "$t" "$DIR/chain.$since.counts" chain_fix_counts "${fix[@]}") || return 1
  if [ "${#rest[@]}" = 0 ]; then printf '%s\n' "$over"; return 0; fi
  FIX_SINCE=0
  base=$(chain_cached "$t" "$DIR/chain.0.counts" chain_counts "${rest[@]}") || return 1
  # the watermarked lines of the fix keys win over the full count's; a line of any other key comes from the full count
  bench_store kv-overlay --keys "$CHAIN_FIX_KEYS" --over <(printf '%s\n' "$over") --base <(printf '%s\n' "$base")
}

# chain [--json|--check] [--kpi <key>] -- the KPI_CHAIN rows of the KPI table, counted now. --check
# prints one line per chain KPI past its threshold and exits 1 when any is. --kpi narrows it to one
# KPI_CHAIN key, read from chain_snapshot: `chain --check --kpi <key>` is the probe of that KPI's
# chain-<key> Sentinel watch, so a new trip shows while other chain KPIs stay red. An unknown key
# exits 2, and so does --check on a count that failed or a bounded KPI it could not read (chain_check).
cmd_chain() {
  local t json counts mode='' kpi='' args=("$@") usage="usage: fleet-bench chain [--json|--check] [--kpi <key>]"
  while [ $# -gt 0 ]; do
    case "$1" in
      --json|--check) [ -z "$mode" ] || { say "$usage"; return 2; }; mode=$1 ;;
      --kpi) [ -n "${2:-}" ] || { say "$usage"; return 2; }; kpi=$2; shift ;;
      *) say "$usage"; return 2 ;;
    esac
    shift
  done
  [ -z "$kpi" ] || [[ " $KPI_CHAIN " == *" $kpi "* ]] || { say "chain: $kpi is not a chain KPI (KPI_CHAIN)"; return 2; }
  # one read cache for the counts and the notes under the table, which read the same sources
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads cmd_chain "${args[@]}"; return; }
  t=$(now)
  if [ -n "$kpi" ]; then
    # "unreadable:" reads UNKNOWN to Sentinel: a count that failed says nothing about this KPI
    counts=$(chain_snapshot "$t" "$kpi")
  else
    counts=$(chain_counts "$t")
  fi && json=$(chain_json "$t" "$counts" "$kpi") || {
    [ "$mode" = --check ] || { say "chain: the chain count failed"; return 1; }
    echo "unreadable: the chain count failed"; return 2
  }
  case "$mode" in
    --json) printf '%s\n' "$json" ;;
    --check) chain_check "$json" "$counts" ;;
    *) kpi_table "$json"; [ -n "$kpi" ] || chain_notes "$t" "$json" ;;
  esac
}

# prio-defaults [--json] -- the open rows that rank by default (no priority tag or no #why/<reason>) that the
# last priority pass missed, by the filer that wrote them, most first, with sample ids: the rows behind the prio_default KPI.
cmd_prio_defaults() {
  local form
  case "${1:-}" in "") form=text ;; --json) form=json ;; *) say "usage: fleet-bench prio-defaults [--json]"; return 2 ;; esac
  prio_defaults "$form" || { say "prio-defaults: the board feed or the lease holder's chain record cannot be read"; return 1; }
}
