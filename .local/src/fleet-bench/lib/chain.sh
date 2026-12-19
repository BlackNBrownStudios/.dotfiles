# shellcheck shell=bash
# fleet-bench lib/chain.sh: The intake-to-merge chain and its pipeline: the chain, pipeline and prio-defaults subcommands (lead times, chain link counts, inbox and pipeline JSON).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# wants_stats <now> -> {total, unstamped, by_project: {<from>: {total, unstamped}}} over the last
# CHAIN_DAYS of the notes ingest record (`fleet-bench store wants-stats`, src/bench/wants.rs); nothing and
# a failure when the record cannot be read (its caller says so, so the op's own message is not shown).
wants_stats() { bench_store wants-stats --ingest "$(ingest_path)" --now "$1" --days "$CHAIN_DAYS" --fix-since "$FIX_SINCE" 2>/dev/null; }

# lead_time_json <now> -> {hours, p50, at_merge, in_release, unreleased, unknown}: request to live
# for the items the human asked for (from: human) with merge proof, finished in the last
# BENCH_LEAD_DAYS. Request is the item's queued time. Live is the item's finished time (agent-land
# closes it at the merge) in a project release-state has no row for, since its merge is its
# deploy; else the first tag of the project's line holding every merged commit (release-state
# released), live at the first deploy the release graph records for that tag (hub releases
# --json, each history row's reached), or at the tag's own time when none is. hours and p50 cover those live in the last
# CHAIN_DAYS; unreleased counts the merged ones no tag holds yet, unknown the ones whose commit
# the checkout lacks (one of an item's merges in another repo makes it unknown too), both over
# the whole BENCH_LEAD_DAYS. A failure when the queue or the
# release graph cannot be read. The reads are gathered here and computed by `fleet-bench store
# lead-time-json` (src/bench/lead.rs); `lead-queries` names the projects release-state is asked about.
lead_time_json() {
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads lead_time_json "$@"; return; }
  local t=$1 d n=0 q
  d=$(mktemp -d "$BENCH_READ_CACHE/lead.XXXXXX") && mkdir "$d/released" || return 1
  # a queue that does not read is a failure, not an empty queue (an empty one would read as no lead time to report)
  bench_read $BENCH_DONE_ITEMS_CMD --keys "$DONE_KEYS_SIZES" --since "$(date -d "@$((t - BENCH_LEAD_DAYS * 86400))" +%F)" > "$d/items" 2>/dev/null || return 1
  # hub exits 1 on any fault, a channel not probed included, so its exit says nothing here: a read
  # with no rows and an error is a snapshot that did not read (the op says so).
  bench_read $BENCH_RELEASES_CMD > "$d/graph" 2>/dev/null || :
  bench_store lead-queries --items "$d/items" --graph "$d/graph" > "$d/queries" 2>/dev/null || return 1
  while read -ra q; do
    n=$((n + 1))
    $BENCH_RELEASED_CMD "${q[@]}" > "$d/released/$(printf %04d "$n")" 2>/dev/null </dev/null || :
  done < "$d/queries"
  bench_store lead-time-json --now "$t" --days "$CHAIN_DAYS" --items "$d/items" --graph "$d/graph" --released-dir "$d/released" 2>/dev/null
}

# lead_untrusted <key=value lines> -> one "<kpi> <value> (min <bound>)" line per BENCH_LEAD_TRUST
# KPI that is unread, has no min in kpi-thresholds, or sits under it; nothing when all hold, and
# request_to_live_h reads its value only then (a lead time over a ledger that misses half the
# merges is not one). A share over nothing (`-`, an empty window) holds: it misses no merge. When the
# op itself fails the gate is unread, so one "lead-trust unread" line holds the lead time at ? too.
lead_untrusted() { bench_store lead-untrusted --kv <(printf '%s\n' "$1") --bars <(kpi_lines) --trust "$BENCH_LEAD_TRUST" || echo "lead-trust unread"; }

# oldest_requested <now> -> the oldest open #requested agent row as {project, id, since, h}, the row
# behind requested_unstarted_h; nothing when there is none or the board does not read
oldest_requested() { bench_read $BENCH_BOARD_CMD 2>/dev/null | bench_store oldest-requested --now "$1" 2>/dev/null; }

# chain_notes <now> <chain json>: the lines under the chain table that say which rows sit behind
# its numbers, the lead time's raw value while its trust KPIs hold it at ? among them
chain_notes() {
  local t=$1 d held orphans behind projects rc args=()
  d=$(mktemp -d "${BENCH_READ_CACHE:-${TMPDIR:-/tmp}}/notes.XXXXXX") || return 1
  items_owned 2>/dev/null | jq -rs "$JQ_LIB"'
    map(ownerless | .slug) | select(. != []) | "ownerless_running: \(join(", "))"' 2>/dev/null
  if orphans=$(orphan_started_rows "$t"); then
    printf '%s\n' "$orphans" >"$d/orphans"; args+=(--orphans "$d/orphans")
    # the probe runs only when rows are named, as it reaches every worker
    [ -z "$orphans" ] || ! behind=$(stores_behind 2>/dev/null) || [ -z "$behind" ] || args+=(--behind "$behind")
  fi
  oldest_requested "$t" >"$d/oldest" 2>/dev/null; args+=(--oldest "$d/oldest")
  board_links "$t" >"$d/links" 2>/dev/null; args+=(--links "$d/links")
  plans_old_note >"$d/plans-old"; args+=(--plans-old "$d/plans-old")
  plans_loose >"$d/loose" 2>/dev/null; args+=(--loose "$d/loose")
  prio_defaults >"$d/prio" 2>/dev/null; args+=(--prio "$d/prio")
  if projects=$(bench_read $BENCH_PROJECTS_CMD 2>/dev/null | jq -ce 'arrays'); then
    release_kpis "$t" "$projects" >"$d/release" 2>/dev/null; args+=(--release "$d/release")
  fi
  held=$(lead_untrusted "$(jq -r 'to_entries[] | "\(.key)=\(.value["7d"] // "?")"' <<<"$2")" | paste -sd, - | sed 's/,/, /g')
  lead_time_json "$t" >"$d/lead" 2>/dev/null && args+=(--lead "$d/lead")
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

# chain_counts <now> -> one key=value line per KPI_CHAIN entry, ? when its source cannot be read
# Its sections read on their own, so they run at once and print in this order; one read cache
# serves the queue and board reads they share, and every queue view is cut from one listing (chain_share).
chain_counts() {
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads chain_counts "$@"; return; }
  [ -n "${BENCH_QUEUE_SINCE:-}" ] || { chain_share "$1" chain_counts "$@"; return; }
  local t=$1 PAR PAR_PIDS s
  par_open || return 1
  par_go links chain_links "$t"
  par_go rel chain_release "$t"
  # computed beside the links rather than after them: it is the slowest section, and it is
  # dropped when lead_untrusted holds it at ?
  par_go lead lead_time_json "$t"
  par_go board chain_board "$t"
  par_go local chain_local "$t"
  par_go prio chain_prio
  par_go plans chain_plans
  par_go routes chain_routes
  par_go queue chain_queue "$t"
  par_go reds reds_counts "$t"
  par_go spent reds_spent
  par_go pipeline chain_pipeline "$t"
  par_go epics chain_epics "$t"
  par_go ready chain_ready "$t" --wait "$CHAIN_LOCK_WAIT_S" --count
  par_wait
  cat "$PAR/links" "$PAR/epics" "$PAR/rel"
  if [ -n "$(lead_untrusted "$(cat "$PAR/links")")" ] || [ ! -s "$PAR/lead" ]; then echo "request_to_live_h=?"
  else jq -r '"request_to_live_h=\(.p50 // "-")"' "$PAR/lead"; fi
  for s in board prio local plans routes queue reds spent pipeline ready; do cat "$PAR/$s"; done
}

# chain_ready <now> <flags> -> `store ready-unstarted` over the last dispatch pass's row-state, its room line and its
# candidates: the ready_unstarted_h line with --wait <s> --count (the first sightings in $DIR/chain.ready.tsv, kept as
# orphan_held keeps its own), the RED lines of the rows past a bound with --reds <h> (chain_check).
chain_ready() {
  local t=$1 d=${FLEET_DISPATCH_STATE:-$HOME/.local/state/agentctl/dispatch}; shift
  bench_store ready-unstarted --dir "$DIR" --now "$t" --gap "$CHAIN_ORPHAN_GAP_S" --state "$d/row-state.json" --room "$BENCH_ROOM_LOG" --candidates "$d/candidates.jsonl" "$@"
}

# reap_grace -> the seconds the reap leaves a landing's two writes alone (DISPATCH_REAP_GRACE): a row must stay orphaned
# across counts that long before board_orphan_started counts it (chain_links), and an item must have finished that long
# ago before merged_open_rows counts its open row, since every landing moves its item to done before it closes the row
# (agent-land, agent-queue close_row_on_item, fleet-dispatch close_row) and a count between the two read a landing still
# running as a lost close (ar-6521). Unset or unreadable is 0, the strict count: an over-count, never a hidden one (ar-6517).
reap_grace() {
  local g
  g=$(dispatch_conf_value "$BENCH_DISPATCH_CONF" DISPATCH_REAP_GRACE 2>/dev/null) && [[ "$g" =~ ^[0-9]+$ ]] || g=0
  echo "$g"
}

# ORPHAN_STARTED_JQ: orphan_started($items; $gated), over the board's rows, -> the started agent rows no owner holds
# (row_owned, the orphan pass's rule, so ROW_OWNED_JQ goes before it): the active items and the gated rows (plan_gated_rows).
ORPHAN_STARTED_JQ='
  def orphan_started($items; $gated):
    map(select(.owner == "agent" and .state == "doing" and (row_owned($items + $gated) | not)));'

# orphan_held <now> --rows <json array> [flags] -> the rows seen orphaned for reap_grace or longer, one a line (`store orphan-held`:
# the first-sighting file $DIR/chain.orphans.tsv, which --wait <s> rewrites under its own lock, so two counts at once lose no
# sighting; --count prints their number; with no --rows it turns chain-links' lines on stdin). A file written CHAIN_ORPHAN_GAP_S or more before <now> holds none, since the counts
# between say nothing of whether a row stayed an orphan.
orphan_held() {
  local t=$1; shift
  bench_store orphan-held --dir "$DIR" --now "$t" --gap "$CHAIN_ORPHAN_GAP_S" --grace "$(reap_grace)" "$@"
}

# stores_behind -> nothing while every store sync is current, else the probe's first red line (BENCH_SYNC_CMD, store-sync-fresh's
# own probe), said on stderr too; one verdict per read cache, so chain_links and chain_notes agree. board_orphan_started joins
# the queue (~/.agent) and the board (~/.notes), each synced across hosts on its own, so while one is behind, a row closed on
# another host reads as a started row no item owns: store-sync-fresh's red, not an orphan, so the KPI reads ? (ar-6517:
# razer-laptop's notes sync stopped 2026-12-02 11:08 to 16:54, and rows closed on cachyos, ucp-4174 among them, tripped it
# twice). Only exit 1 with a stuck, stale or lost line is behind; a probe that cannot say (a timeout, unreadable) keeps the count.
stores_behind() {
  local f=${BENCH_READ_CACHE:+$BENCH_READ_CACHE/stores-behind} out rc=0
  [ -n "$f" ] && [ -e "$f" ] && { cat "$f"; return; }
  out=$($BENCH_SYNC_CMD 2>&1) || rc=$?
  if [ "$rc" -eq 1 ] && out=$(grep -m1 -E 'store sync (stuck|stale|lost)' <<<"$out"); then
    say "board_orphan_started: not counted while a store sync is behind (store-sync-fresh): $out"
  else
    [ "$rc" -eq 0 ] || say "board_orphan_started: counted, the store sync probe could not say ($BENCH_SYNC_CMD exit $rc)"; out=
  fi
  [ -z "$f" ] || printf '%s' "$out" >"$f"
  printf '%s' "$out"
}

# orphans_unless_behind: chain_links' lines through, but board_orphan_started as ? when it counts rows while a store sync is
# behind (stores_behind); the probe runs only then, so a count of 0 costs no ssh to the workers
orphans_unless_behind() {
  local links behind; links=$(cat)
  grep -qE '^board_orphan_started=[1-9]' <<<"$links" && behind=$(stores_behind) && [ -n "$behind" ] \
    && links=$(sed 's/^board_orphan_started=.*/board_orphan_started=?/' <<<"$links")
  printf '%s\n' "$links"
}

# orphan_started_json <items json array> <board feed json> -> the rows board_orphan_started counts before its grace, as a JSON array of "<project>:<id>": the started agent rows no active item or gated row owns. The rule is row_owned (its one home, plan-phases.sh), so jq asks it; the binary gets the answer (chain-links --orphans).
orphan_started_json() {
  jq -c --slurpfile a <(printf '%s' "$1") --slurpfile g <(plan_gated_rows "$2") "$JQ_LIB$ROW_OWNED_JQ$ORPHAN_STARTED_JQ"'
     .rows | orphan_started($a[0]; $g) | map("\(.project):\(.id)")' <<<"$2"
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

# links_src <flag> <cmd...> -> adds <flag> <file> to chain_links' args (its d and args), the file holding the command's output, only when the command answered with something: a flag left out is a source the KPIs read as ?
links_src() {
  local f=$1; shift
  "$@" > "$d/${f#--}" 2>/dev/null && [ -s "$d/${f#--}" ] && args+=("$f" "$d/${f#--}")
}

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
  jq -sc '(map(.slug // empty)) as $live
    | (map(select((.tags // "") | split(" ") | index("validate")) | .after // empty)) as $vafter | .[]
    | if .state == "review" and (((.validate // "") as $v | $v != "" and ($live | index([$v])))
        or (.slug as $s | ($s // "") != "" and ($vafter | index([$s]))))
      then . + {validate_live: true} else . end' <<<"$items"
}

# items_owned_array -> items_owned slurped into one JSON array, for chain_links
items_owned_array() { local out; out=$(items_owned) || return 1; jq -sc . <<<"$out"; }

# links_ci -> the claimed merges (ci_claimed) in one array; the binary keeps those in the window
links_ci() { ci_claimed | jq -sc .; }

# links_feed -> the board feed (.rows, open_of, done), nothing when it has no rows
links_feed() { bench_read $BENCH_BOARD_CMD 2>/dev/null | jq -ce 'select(.rows | arrays)'; }

# links_rules <run type jq defs> -> adds the answers of the three row rules to chain_links' args: which started rows no owner holds (row_owned), which epics have landed (epic_landed) and which done items are canaries (run_mode_is; only a failed close with no end_reason, finished in the window, asks: the ones the op reads). Each stays in its jq home (plan-phases.sh, epic-landed.jq, run-types.sh), which fleet-dispatch reads too, so the binary holds no copy; a rule whose sources were read and that cannot answer fails the call, never a KPI counted without it.
links_rules() {
  local rt=$1
  if [ -s "$d/items" ] && [ -s "$d/feed" ]; then
    orphan_started_json "$(<"$d/items")" "$(<"$d/feed")" > "$d/orphans" && args+=(--orphans "$d/orphans") || return 1
  fi
  if [ -s "$d/projects" ] && [ -s "$d/feed" ]; then
    jq -nc --slurpfile b "$d/feed" --slurpfile p "$d/projects" --slurpfile map <(jq -c . "$BENCH_PROJECT_MAP" 2>/dev/null || echo '{}') "$JQ_LIB"'
      ($b[0].rows | kidsof) as $kidsof | [$p[0] | landed_epics($kidsof; $map[0] | epic_homes) | .id]' > "$d/epics" \
      && args+=(--epics "$d/epics") || return 1
  fi
  if [ -s "$d/done" ]; then
    jq -c --argjson t "$t" --argjson days "$CHAIN_DAYS" "$JQ_LIB$rt"'[to_entries[] | select((.value.finished // "" | fromdateiso8601? // 0) > $t - $days * 86400 and .value.status == "failed" and ((.value.end_reason // "") == "") and (.value | run_mode_is("canary"))) | .key]' "$d/done" > "$d/canary" || return 1 # bounded: a day count and an epoch
    args+=(--canary "$d/canary")
  fi
}

# chain_links <now> -> the link KPIs read from the queue, the board, the projects and the CI rows: each source into a file of one read cache, and the binary counts them (bench_store chain-links, src/bench/chain.rs)
chain_links() {
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads chain_links "$@"; return; }
  local t=$1 since d args=() links rt; rt=$(run_type_jq) || { printf '%s=?\n' ledger_coverage untracked_merged_prs board_orphan_started merged_open_rows ownerless_running epic_linked_share landed_unverified uncaused_close_share requested_unstarted_h cost_per_merged_item; return 0; }
  since=$(date -d "@$((t - (CHAIN_DAYS + 1) * 86400))" +%F) || return 1
  d=$(mktemp -d "$BENCH_READ_CACHE/links.XXXXXX") || return 1
  links_src --items items_owned_array
  links_src --done links_read $BENCH_DONE_ITEMS_CMD --since "$since"
  links_src --feed links_feed
  links_src --projects projects_rollup
  bench_store row-last --ingest "$(ingest_path)" --actions reopened > "$d/reopens" && args+=(--reopens "$d/reopens")
  [ -r "$CI" ] && links_src --ci links_ci
  links_rules "$rt" || return 1
  links=$(bench_store chain-links --now "$t" --days "$CHAIN_DAYS" --fix "$FIX_SINCE" --grace "$(reap_grace)" "${args[@]}") || return 1
  # board_orphan_started's rows (a JSON array) become the count of those seen orphaned on every count for reap_grace or longer,
  # the orphan pass's own first-sighting rule (unstart_orphans; orphan_held keeps the sightings, ? when it cannot), so a row
  # that stops being one drops out. The KPI joins the queue and the board, each written and synced on its own, so one read can
  # catch a row between two writes (a close after its item's move to done, a start before its add, a gated owner missing from
  # one read of a board a sync is rewriting); each such window got its own grace (ar-6517, 8 fixes) and the next one tripped
  # the watch again, while an orphan the reap would act on stays one.
  [ -n "$links" ] && orphan_held "$t" --wait "$CHAIN_LOCK_WAIT_S" <<<"$links" | orphans_unless_behind
}

# chain_release <now> -> release_overdue and version_tag_drift
chain_release() {
  local projects rel
  if projects=$(projects_rollup) && rel=$(release_kpis "$1" "$projects") && bench_store chain-release <<<"$rel"; then :
  else printf '%s=?\n' release_overdue version_tag_drift; fi
}

# chain_board <now> -> the rows the board holds that no step will move (board_links)
chain_board() {
  local t=$1 bl
  if bl=$(board_links "$t"); then
    jq -r '"orphan_request_rows=\(.orphans | if . == null then "?" else length end)",
      "next_up_blocked=\(.blocked | if . == null then "?" else length end)",
      "stale_urgent_d=\(if .urgent_boards == null then "?" else .urgent.days // 0 end)",
      "urgent_per_board=\(.urgent_boards | if . == null then "?" else map(.n) | max // 0 end)",
      "done_inline_old=\(.done_old // "?")"' <<<"$bl"
  else printf '%s=?\n' orphan_request_rows next_up_blocked stale_urgent_d urgent_per_board done_inline_old; fi
}

# chain_prio -> prio_default, ? when the board cannot be read
chain_prio() {
  local pd
  if pd=$(prio_defaults) && [ -n "$pd" ]; then jq -r '"prio_default=\(.total)"' <<<"$pd"; else echo "prio_default=?"; fi
}

# doctor_fails -> the FAIL lines of the last notes doctor run that doctor_fail counts, as written; exit 1 when it cannot be read.
# A stage-gate FAIL (project-map-doctor 6c, ending `; see: project-stage-check <name>`) is a project short of its declared
# stage, and the gap rows the nightly project-index files own it; counted, it would hide a new doctor break (ar-6518).
doctor_fails() {
  [ -r "$BENCH_DOCTOR_LAST" ] || return 1
  grep '^FAIL' "$BENCH_DOCTOR_LAST" | grep -vE '; see: project-stage-check [^ ]+$'
  return 0
}

# chain_local <now> -> doctor_fail, estimated_token_share, copy_stock_over and fn_over_cap, read from local files, and dup_pairs, counted now
chain_local() {
  local t=$1 dups at df
  if df=$(doctor_fails); then echo "doctor_fail=$(grep -c . <<<"$df")"; else echo "doctor_fail=?"; fi
  # older than four tries is an estimator that stopped, not today's share
  # bounded: arithmetic, one number
  echo "estimated_token_share=$(jq -r --argjson oldest "$((t - BENCH_FLEET_COST_EVERY_MIN * 240))" 'if (.as_of_epoch // 0) < $oldest then "?" else .coverage.estimated_token_share // "?" end' "$BENCH_FLEET_COST_FILE" 2>/dev/null || echo '?')"
  if dups=$($BENCH_DUPS_CMD 2>/dev/null | jq -er '.pairs | numbers' 2>/dev/null); then echo "dup_pairs=$dups"; else echo "dup_pairs=?"; fi
  # the last night's scan, whichever host held the lease: a scan that could not run removed it, and one older than
  # BENCH_STOCK_MAX_AGE_H (a runner that stopped, or a night that failed before its scan) reads ?, never as now
  at=$(sed -n '1s/^# scanned \([0-9][0-9]*\) .*/\1/p' "$BENCH_STOCK_LAST" 2>/dev/null)
  if [ -z "$at" ] || [ $((t - at)) -gt $((BENCH_STOCK_MAX_AGE_H * 3600)) ]; then printf 'copy_stock_over=?\nfn_over_cap=?\n'; return 0; fi
  echo "copy_stock_over=$(grep -c '^over ' "$BENCH_STOCK_LAST")"
  # a night from before shape-grow printed the count has no line, so it reads ?, never 0
  awk -F= '/^[^ =]+_fn_over_cap=[0-9]+$/ { n += $2; seen = 1 } END { print "fn_over_cap=" (seen ? n : "?") }' "$BENCH_STOCK_LAST"
}

# chain_routes -> routes_unresolved
chain_routes() { echo "routes_unresolved=$(triage_coverage | grep -c .)"; }

# chain_queue <now> -> wants_unstamped
chain_queue() {
  local t=$1 wants
  if wants=$(wants_stats "$t"); then jq -r '"wants_unstamped=\(if .total == 0 then 0 else (.unstamped / .total * 1000 | round) / 1000 end)"' <<<"$wants"; else echo "wants_unstamped=?"; fi
}

# chain_pipeline <now> -> chain_drift, chain_inbox_drift, each step's step_age_p90 and queue_net_24h (pipeline_json).
# Each step's measure (pipeline_json), its age p90, 0 for an empty step: ? when its WIP could not be read, and
# every key ? when the rollup failed (an unreadable stage registry), so no key goes missing and forces a recount.
chain_pipeline() {
  local pl
  pl=$(pipeline_json "$1") || pl='{}'
  jq -r 'def n: if . == null then "?" else . end; def step($s): [.steps[]? | select(.step == $s)] | first;
    "chain_drift=\(.drift | n)",
    "chain_inbox_drift=\(.inbox_drift | n)",
    (. as $p | ("backlog", "queued", "running", "review") as $s | "step_age_p90_\($s)=\($p | step($s).measure | n)"),
    (step("queued") | "queue_net_24h=\(if .in_24h == null or .out_24h == null then "?" else .in_24h - .out_24h end)")' <<<"$pl"
}

# pipeline_record -> the step record ($BENCH_STEPS_CMD) as the fleet lease holder replays it. Only the holder takes
# every worker's events in (fleet-dispatch worker_records), so another machine's own record lacks each move made
# elsewhere since it last held the lease: on 2026-12-07 the workstation read a chain drift of 204 beside the
# holder's 27 (ar-7910). A holder that does not answer leaves the record unread (drift null), never this machine's
# partial one (holder_run).
# shellcheck disable=SC2086 # the command and its flags are one setting, split as the local call splits it
pipeline_record() { holder_run $BENCH_STEPS_CMD; }

# holder_remote -> the lease holder's name when another machine holds it (rc 0); rc 1 on the holder itself or with none
# known, where the record here is the holder's.
holder_remote() {
  local h
  h=$("${FLEET_LEASE:-fleet-lease}" holder 2>/dev/null) && [ -n "$h" ] && [ "$h" != "${FLEET_HOST:-${HOSTNAME%%.*}}" ] && printf '%s' "$h"
}

# holder_run <cmd...> -> the command's output as the fleet lease holder answers it: run there over ssh off the holder,
# here on it or with no holder known. The chain record (notes ingest.jsonl) is each machine's own and only the holder
# imports every worker's lines (fleet-dispatch worker_records), so a reader of it off the holder reads the holder's,
# never this machine's partial one; a holder that does not answer (from a worker that cannot reach it) fails the call.
holder_run() {
  local h
  h=$(holder_remote) || { "$@"; return; }
  # shellcheck source=/dev/null
  declare -F fleet_host_run >/dev/null || . "${BENCH_LIB_DIR:-$BENCH_BIN/../lib}/fleet-hosts.sh" || return 1
  fleet_host_run "$h" "$@"
}

# holder_ingest [<egrep>] -> the chain record (BENCH_INGEST) as the lease holder holds it, only the lines matching <egrep>
# with one. The read runs where the record is, so a filter sends only its matches; grep's 1 is no match, not a failed
# read. A record under this machine's home goes as a path under the holder's, which may differ (the mac-mini's /Users).
holder_ingest() {
  # shellcheck disable=SC2016 # the holder's shell expands these
  holder_run sh -c 'case $1 in /*) f=$1 ;; *) f=$HOME/$1 ;; esac; [ -r "$f" ] || exit 2; if [ -n "$2" ]; then grep -hE "$2" "$f"; [ $? -le 1 ]; else cat "$f"; fi' \
    ingest-record "${BENCH_INGEST#"$HOME"/}" "${1:-}"
}

# ingest_path -> a file path holding the chain record as the lease holder holds it, for a reader that takes a file
# (the store ops' --ingest, a grep): BENCH_INGEST itself on the holder or with none known; off it, the holder's copy
# fetched once into the read cache (with_reads), so a run reads it once. A holder that does not answer leaves a path
# that names no file, so every reader sees an unreadable record, never this machine's partial one (ar-9017); the
# failure is kept for the run (.failed), so one dead holder costs one ssh timeout, not one per reader. Each fetch
# writes its own temp file, so two readers on a machine with no flock never share a half-written one.
ingest_path() {
  local f="${BENCH_READ_CACHE:?ingest_path runs inside with_reads}/ingest.holder" part
  holder_remote >/dev/null || { printf '%s' "$BENCH_INGEST"; return; }
  {
    if command -v flock >/dev/null; then flock 9; fi
    if [ ! -e "$f" ] && [ ! -e "$f.failed" ]; then
      part=$(mktemp "$f.XXXXXX") || return 1
      if holder_ingest >"$part" 9>&-; then mv -f "$part" "$f"; else rm -f "$part"; : >"$f.failed"; fi
    fi
  } 9>"$f.lock"
  printf '%s' "$f"
}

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
# machine reads that record (pipeline_record), so a gap that stays is an event no writer sent.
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
# (top 4), why_top: [{action, why, n}] (the top 3 held and refused reasons, n in distinct rows), low_water
# (dispatch.LOW_WATER, null when unread), queued (the queued step's wip), holder (the fleet lease holder now, which
# runs promote; null when unread)}; null when the chain event log cannot be read. Why: the promote box on the Flow rail had only a move count (plan why-doesnt-promotehave-any-gentle-graham).
#
# The reads are gathered here and computed by `fleet-bench store pipeline-json` (src/bench/pipeline/, which also
# holds the stage registry check, the 24h counts over the ingest record and the intake runner's passes). Each source
# goes in as a file only when its command answered, so one that did not leaves its numbers null.
pipeline_json() {
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads pipeline_json "$@"; return; }
  local t=$1 d prof='' lw holder ingest args=()
  d=$(mktemp -d "$BENCH_READ_CACHE/pipeline.XXXXXX") || return 1
  # the stopped object is read whatever the command's status
  { $BENCH_STOPPED_CMD 2>/dev/null || :; } > "$d/stopped"; args+=(--stopped "$d/stopped")
  pipeline_src --items bench_read $BENCH_ITEMS_CMD
  pipeline_src --done bench_read $BENCH_DONE_ITEMS_CMD --since "$(date -d "@$((t - 86400))" +%F)"
  pipeline_src --feed bench_read $BENCH_BOARD_CMD
  pipeline_src --record pipeline_record
  pipeline_src --verdicts bench_read $BENCH_VERDICTS_CMD
  [ -r "$BENCH_PASSES" ] && pipeline_src --passes tail -n "$BENCH_RECORD_TAIL" "$BENCH_PASSES"
  ingest=$(ingest_path); [ -r "$ingest" ] && args+=(--ingest "$ingest")
  # A headroom.json older than a pass's 45 minutes is no answer (hub_core::capacity::headroom).
  [ -n "$(find "$BENCH_HEADROOM" -mmin -45 2>/dev/null)" ] && args+=(--headroom "$BENCH_HEADROOM")
  lw=$($BENCH_SETTINGS_CMD get dispatch.LOW_WATER 2>/dev/null | grep -m1 -xE '0|[1-9][0-9]*') && args+=(--low-water "$lw")
  holder=$("${FLEET_LEASE:-fleet-lease}" holder 2>/dev/null) || holder=''
  kpi_limits > "$d/limits"
  bench_profile && prof=$BENCH_PROFILE
  bench_store pipeline-json --now "$t" --registry "$(stage_file)" --limits "$d/limits" --profile "$prof" \
    --conf-dir "$LEDGER_CONF_DIR" --intake-dir "$BENCH_INTAKE_DIR" --intake-tail "$BENCH_INTAKE_TAIL" --holder "$holder" "${args[@]}"
}

# pipeline_src <flag> <cmd...> -> adds <flag> <file> to pipeline_json's args, the file holding the command's output,
# only when the command answered (pipeline_json's d and args)
pipeline_src() {
  local f=$1; shift
  "$@" > "$d/${f#--}" 2>/dev/null && args+=("$f" "$d/${f#--}")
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
    age) out=$(pipeline_json "$(now)" | jq -er '.steps[] | select(.step == "queued")
           | if (.age_p90_min | type) == "number" and (.bound | type) == "number" and .age_p90_min > .bound
             then "queued age p90 \(.age_p90_min)m is past its bound of \(.bound)m" else "" end') ;;
    mix) out=$($BENCH_MIX_CMD 2>/dev/null | jq -er 'select(.starved | arrays) | .starve_days as $d | .on as $on
           | .starved | if length > 0 and $on then "starved: \(join(", ")) (runnable, none started in \($d)d)" else "" end') ;;
    held) . "$SPLIT_DIR/../fleet-dispatch/lib/held-rows.sh" # the reap's own selection, HELD_JQ held_items
      # bounded: an hour count; an epoch second
      out=$(bench_read $BENCH_ITEMS_CMD 2>/dev/null) && out=$(jq -rs --argjson h "$HELD_AT_NEAR_H" --argjson now "$(now)" "$HELD_JQ"'[held_items[] | "\(.slug) (\(held_why))"]
        | if length == 0 then "" else "\(length) queued on a gate its board row can carry: \(.[:5] | join(", "))" end' <<<"$out") ;;
    ask-hold) local asks; asks=$(bench_read $BENCH_ASKS_ALL_CMD 2>/dev/null) || { echo "unreadable: agent-ask list --all"; return 2; }
      out=$(bench_read $BENCH_ITEMS_CMD 2>/dev/null) && out=$(bench_store ask-hold --asks <(printf '%s\n' "$asks") <<<"$out") || { echo "unreadable: the active queue items"; return 2; } ;;
    owner) out=$(items_owned 2>/dev/null) && out=$(jq -sr "$JQ_LIB"'[.[] | ownerless | "\(.slug) (\(.state))"]
           | if length == 0 then "" else "\(length) running or review with no session: \(.[:5] | join(", "))" end' <<<"$out") ;;
    chain-lag) local lim; lim=$(kpi_limits)
      # bounded: one threshold per KPI
      out=$($BENCH_QUEUE_STATS_CMD --since "$(date -d "@$(($(now) - 86400))" +%F)" --fix-since "$FIX_SINCE" 2>/dev/null | jq -er --argjson lim "$lim" '
        select(.chain.h24 | objects) | (($lim.chain_handoff_p90_max | numbers) // 60) as $b
        | [.chain.h24 | to_entries[] | select(.key == "urgent" or .key == "high") | select(.value.p90 > $b)
           | "\(.key) p90 \(.value.p90)m over \(.value.n) handoffs"]
        | if length == 0 then "" else "chain handoff over 24h is past its bound of \($b)m: \(join(", "))" end') ;;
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
  mix=$($BENCH_MIX_CMD 2>/dev/null | jq -ce 'objects') || mix=null
  json=$(jq -c --slurpfile m <(printf '%s\n' "$mix") '. + {mix: $m[0]}' <<<"$json")
  [ "${1:-}" = --json ] && { printf '%s\n' "$json"; return 0; }
  jq -r 'def m: if . == null then "-" elif . >= 1440 then "\(. / 144 | round / 10)d" elif . >= 60 then "\(. / 6 | round / 10)h" else "\(.)m" end;
    def c: if . == null then "-" else tostring end;
    "step       wip   age p50   p90  oldest   in/out 1h  in/out 24h  dwell p50   p90   bound",
    (.steps[], .stages[]? | "\(.step // .stage | . + "         " | .[0:8]) \(.wip | c | " " * (5 - length) + .) \(.age_p50_min | m | " " * (9 - length) + .) \(.age_p90_min | m | " " * (5 - length) + .) \(.oldest_min | m | " " * (7 - length) + .) \("\(.in_1h | c)/\(.out_1h | c)" | " " * (11 - length) + .) \("\(.in_24h | c)/\(.out_24h | c)" | " " * (11 - length) + .) \(.dwell_p50_min | m | " " * (10 - length) + .) \(.dwell_p90_min | m | " " * (5 - length) + .) \(.bound | m | " " * (7 - length) + .)"),
    "",
    (.bottleneck | if . then "bottleneck: \(.step), age p90 \(.age_p90_min | m) against a bound of \(.bound | m) (\(.ratio)x)"
                   else "bottleneck: none, every step with a bound is inside it" end),
    (.headline | if . then "headline: \(.text)" else "headline: none, no step is stopped or past its bound" end),
    "score: \([.steps[], .stages[]? | (.step // .stage) as $id | if .verdict == "-" then "\($id) -" else "\($id) \(if .score == null then "" else "\(.score * 100 | round)% " end)\(.verdict)" end] | join(", "))",
    (.steps[] | select(.blocked) | "blocked at \(.step): \(.blocked)"),
    ([.steps[], .stages[]? | select(.in_24h != null and .step != "done" and .in_24h > .out_24h) | "\(.step // .stage) +\(.in_24h - .out_24h)"]
      | if length > 0 then "growing over 24h: \(join(", "))" else empty end),
    ([.steps[], .stages[]? | select((.problems_n // 0) > 0) | "\(.step // .stage) \(.problems_n)"]
      | if length > 0 then "problems over 24h: \(join(", "))" else empty end),
    "drift: \(.drift | c) queue items the record and the queue folders place apart (it sees queue items from \(.items_since // "-"))",
    (.doors_24h | if . == null then "doors 24h: the chain event log is unreadable"
      elif length == 0 then "doors 24h: nothing filed"
      else "doors 24h (rows filed, + inbox lines): \(map("\(.door) \(.rows)\(if .lines > 0 then " +\(.lines)" else "" end)") | join(", "))" end),
    (.out_24h | if . == null then empty
      else "out 24h: merged \(.merged), done \(.done), dup \(.dup), moved \(.moved), dropped \(.dropped)" end),
    (.loops | if . == null or . == {} then empty else "loops 24h: \(to_entries | map("\(.key) \(.value)") | join(", "))" end),
    (.exits | if . == null or . == {} then empty else "exits 24h: \(to_entries | map("\(.key) \(.value)") | join(", "))" end),
    (.stages[]? | select(.stage == "dispatch") | .gates | if . == null then "dispatch gates: the chain event log is unreadable" elif length == 0 then empty
      else "dispatch gates: \(map("\(.gate) \(.held) held\(if .held > 0 then " oldest \(.oldest_min | m)" else "" end)\(if .ended_24h > 0 then ", \(.ended_24h) waits ended 24h p50 \(.wait_p50_min | m) p90 \(.wait_p90_min | m)" else "" end)") | join("; "))" end),
    (.stages[]? | select(.stage == "promote") | .promote_24h | if . == null then "promote 24h: the chain event log is unreadable"
      else "promote 24h: \(.promoted) promoted, \(.held) held, \(.refused) refused\(if .last_min != null then ", last \(.last_min | m) ago" else "" end)\(if .holder then ", lease holder \(.holder)" else "" end); queued \(.queued | c) against a low water of \(.low_water | c)\(if (.why_top | length) > 0 then "; most: \(.why_top | map("\(.action) \(.n): \(.why)") | join("; "))" else "" end)" end),
    (.mix | if . == null then "mix: unreadable"
      else "mix (\(if .on then "on" else "off" end)), started in \(.window_days)d against share: \([.classes[] | "\(.name) \(.started) (\(.pct // 0)% of \(.share)%)"] | join(", "))",
        "starved: \(if (.starved | length) > 0 then "\(.starved | join(", ")), runnable and none started in \(.starve_days)d" else "none" end)" end)' <<<"$json"
}

# chain_json <now> <counts> [<key>] -> the KPI_CHAIN rows of the KPI table graded from chain_counts
# output, or only <key>'s
chain_json() {
  kpi_json "$1" "$2" '{}' | jq -c --arg k "${3:-$KPI_CHAIN}" '($k | split(" ")) as $ks | with_entries(select(.key | IN($ks[])))'
}

# chain_fix_counts <now> -> the chain_counts lines that read FIX_SINCE: the links (chain_links), wants_unstamped and
# reds_unfixed. Their sources are a few reads and a filter, none of the minutes chain_counts spends on lead_time_json,
# so a watch with its own fix watermark counts only these (chain_snapshot).
chain_fix_counts() {
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads chain_fix_counts "$@"; return; }
  [ -n "${BENCH_QUEUE_SINCE:-}" ] || { chain_share "$1" chain_fix_counts "$@"; return; }
  local t=$1 PAR PAR_PIDS
  par_open || return 1
  par_go links chain_links "$t"
  par_go queue chain_queue "$t"
  par_go reds reds_counts "$t"
  par_wait
  cat "$PAR/links" "$PAR/queue" "$PAR/reds"
}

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
  awk -F= -v keys="$CHAIN_FIX_KEYS" 'BEGIN { n = split(keys, a, " "); for (i = 1; i <= n; i++) fix[a[i]] }
    NR == FNR { if ($1 in fix) { seen[$1]; print }; next } !($1 in seen)' <(printf '%s\n' "$over") <(printf '%s\n' "$base")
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
  local pd
  case "${1:-}" in ""|--json) ;; *) say "usage: fleet-bench prio-defaults [--json]"; return 2 ;; esac
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads cmd_prio_defaults "$@"; return; }
  pd=$(prio_defaults) && [ -n "$pd" ] || { say "prio-defaults: the board feed or the lease holder's chain record cannot be read"; return 1; }
  if [ "${1:-}" = --json ]; then printf '%s\n' "$pd"
  else jq -r '"prio_default \(.total)", (.origins[] | "  \(.origin) \(.n)  \(.ids | join(" "))")' <<<"$pd"; fi
}
