# shellcheck shell=bash
# fleet-bench lib/chain.sh: The intake-to-merge chain and its pipeline: the chain, pipeline and prio-defaults subcommands (lead times, chain link counts, inbox and pipeline JSON).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# wants_stats <now> -> {total, unstamped, by_project: {<from>: {total, unstamped}}} over the last
# CHAIN_DAYS of the notes ingest record; nothing and a failure when the record cannot be read.
wants_stats() {
  [ -r "$BENCH_INGEST" ] || return 1
  # bounded: a numeric setting
  jq -Rnc --arg since "$(date -d "@$(( $1 - CHAIN_DAYS * 86400 ))" +%F)" --argjson fix "$FIX_SINCE" "$JQ_LIB"'
    [inputs | fromjson? | ((.want // "") != "") as $want | select((.ts // "")[0:10] >= $since and ($fix == 0 or (((.ts | epoch) // $fix) >= $fix)) and .lane == "agent" and (.action | IN("added", "filed")) and (human_writer or $want))
         | {from: (.from // "?"), stamped: ($want or ((.text // "") | test("#requested")))}] as $w
    | {total: ($w | length), unstamped: ($w | map(select(.stamped | not)) | length),
       by_project: ($w | group_by(.from) | map({key: .[0].from, value: {total: length, unstamped: map(select(.stamped | not)) | length}}) | from_entries)}' "$BENCH_INGEST"
}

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
# release graph cannot be read.
lead_time_json() {
  local t=$1 items graph rel deployed p released=() shas
  items=$(bench_read $BENCH_DONE_ITEMS_CMD --since "$(date -d "@$((t - BENCH_LEAD_DAYS * 86400))" +%F)" 2>/dev/null \
    | jq -sc 'map(select(.from == "human" and (.merged // "") != "") | {project, merged, queued, finished})') || return 1
  # hub exits 1 on any fault, a channel not probed included, so its exit says nothing here: a read
  # with no rows and an error is a snapshot that did not read.
  graph=$(bench_read $BENCH_RELEASES_CMD 2>/dev/null)
  rel=$(jq -ce 'if (.rows | length) == 0 and (.errors | length) > 0 then error("unread") else [.rows[].project] | unique end' <<<"$graph") || return 1
  # {project: {tag: the first deploy's epoch, null when none is recorded}}
  deployed=$(jq -c '[.apps[]? | {key: .project, value: ([.history[]? | {key: .tag, value: ([.reached[]?.at | values] | min)}] | from_entries)}] | from_entries' <<<"$graph") || return 1
  for p in $(jq -r --slurpfile r <(printf '%s\n' "$rel") '[.[].project | select(IN($r[0][]))] | unique[]' <<<"$items"); do
    mapfile -t shas < <(jq -r --arg p "$p" '.[] | select(.project == $p) | .merged | splits(" +") | select(. != "")' <<<"$items")
    released+=("$($BENCH_RELEASED_CMD "$p" "${shas[@]}" 2>/dev/null | jq -sc .)")
  done
  # bounded: a number, flag or timestamp; a numeric setting
  jq -c --argjson t "$t" --argjson days "$CHAIN_DAYS" --slurpfile r <(printf '%s\n' "$rel") --slurpfile d <(printf '%s\n' "$deployed") \
     --slurpfile x <(printf '%s\n' "${released[@]}" '[]') "$JQ_LIB"'
    . as $a | ($x | add | map(select(.sha)) | INDEX(.sha)) as $tag
    | [$a[] | [.merged | splits(" +") | select(. != "")] as $s | .project as $p
       | (.queued | ep) as $q
       | if (.project | IN($r[0][])) | not then {kind: "at_merge", at: (.finished | ep)}
         elif any($s[]; $tag[.] == null or $tag[.].error != null) then {kind: "unknown"}
         elif any($s[]; $tag[.].at == null) then {kind: "unreleased"}
         else {kind: "in_release", at: ([$s[] | $tag[.] | $d[0][$p][.tag] // .at] | max)} end
       | . + {q: $q}] as $rows
    | ($rows | map(select(.at != null and .q != null and .at > $t - $days * 86400 and .at <= $t))) as $live
    | ($live | map((.at - .q) / 3600 | round1)) as $h
    | {hours: $h, p50: ($h | median | if . == null then null else round1 end),
       at_merge: ($live | map(select(.kind == "at_merge")) | length),
       in_release: ($live | map(select(.kind == "in_release")) | length),
       unreleased: ($rows | map(select(.kind == "unreleased")) | length),
       unknown: ($rows | map(select(.kind == "unknown")) | length)}' <<<"$items"
}

# lead_untrusted <key=value lines> -> one "<kpi> <value> (min <bound>)" line per BENCH_LEAD_TRUST
# KPI that is unread, has no min in kpi-thresholds, or sits under it; nothing when all hold, and
# request_to_live_h reads its value only then (a lead time over a ledger that misses half the
# merges is not one). A share over nothing (`-`, an empty window) holds: it misses no merge.
lead_untrusted() {
  local kv=$1 k v min bars
  bars=$(kpi_lines)
  for k in $BENCH_LEAD_TRUST; do
    v=$(sed -n "s/^$k=//p" <<<"$kv" | tail -1)
    [ "$v" != - ] || continue
    min=$(sed -n "s/^${k}_min=//p" <<<"$bars" | tail -1)
    if [ -z "$min" ]; then echo "$k ${v:-?} (no min)"
    elif ! awk -v v="$v" -v m="$min" 'BEGIN { exit !(v ~ /^[0-9.]+$/ && v + 0 >= m + 0) }'; then echo "$k ${v:-?} (min $min)"; fi
  done
}

# oldest_requested <now> -> the oldest open #requested agent row as {project, id, since, h}, the row
# behind requested_unstarted_h; nothing when there is none or the board does not read
oldest_requested() {
  # bounded: a number, flag or timestamp
  bench_read $BENCH_BOARD_CMD 2>/dev/null | jq -c --argjson t "$1" "$JQ_LIB"'.rows // [] | oldest_request($t)' 2>/dev/null
}

# chain_notes <now> <chain json>: the lines under the chain table that say which rows sit behind
# its numbers, the lead time's raw value while its trust KPIs hold it at ? among them
chain_notes() {
  local t=$1 stats lead held
  bench_read $BENCH_ITEMS_CMD 2>/dev/null | jq -rs "$JQ_LIB"'
    map(ownerless | .slug) | select(. != []) | "ownerless_running: \(join(", "))"' 2>/dev/null
  local orphans behind
  if ! orphans=$(orphan_started_rows "$t"); then echo "board_orphan_started: the board or the queue unreadable, so its rows are not named"
  elif [ -z "$orphans" ]; then :
  elif behind=$(stores_behind 2>/dev/null) && [ -n "$behind" ]; then echo "board_orphan_started: not counted while a store sync is behind (store-sync-fresh): $behind"
  else echo "board_orphan_started: $(paste -sd, - <<<"$orphans" | sed 's/,/, /g')"
  fi
  oldest_requested "$t" | jq -r '"requested_unstarted_h: oldest is \(.project):\(.id), open since \(.since) (\(.h)h)"' 2>/dev/null
  board_links "$t" | jq -r 'def few: (.[0:8] | join(", ")) + (if length > 8 then ", \(length - 8) more" else "" end);
    (.orphans // [] | select(. != []) | "orphan_request_rows: " + (map("\(.project):\(.id) (\(.why))") | few)),
    (.blocked // [] | select(. != []) | sort_by(.at) | "next_up_blocked: skipped for a split over 24h ago, oldest first: " + (map("\(.project):\(.id) (\(.rule) \(.at[0:10]))") | few)),
    (.urgent // empty | "stale_urgent_d: oldest is \(.project):\(.id), filed \(.since) (\(.days)d)"),
    (.urgent_boards // [] | select(. != []) | "urgent_per_board: " + (map("\(.project) \(.n)") | few))' 2>/dev/null
  plans_old_note
  plans_loose 2>/dev/null | jq -rs 'select(length > 0) | "plan_rows_loose: no phase takes " + (map("\(.project):\(.row) (\(.plan | split("/") | last))") | .[0:8] | join(", "))
    + (if length > 8 then ", \(length - 8) more" else "" end)' 2>/dev/null
  prio_defaults | jq -r 'select(.total > 0) | "prio_default: \(.total) open rows with no priority or no #why that the last priority pass missed, by filer: " + ([.origins[] | "\(.origin) \(.n)"] | .[0:8] | join(", "))'
  local projects
  projects=$(bench_read $BENCH_PROJECTS_CMD 2>/dev/null | jq -ce 'arrays') && release_kpis "$t" "$projects" | jq -r '
    (.overdue | select(. != []) | "release_overdue: " + (map("\(.project) \(.version) \(if .by == "target" then "targeted for" elif .by == "tag" then "untagged, due since" else "due since" end) \(.due_on)") | join(", "))),
    (.drift | select(. != []) | "version_tag_drift: " + (map("\(.project) sheet \(.sheet), tag \(.tag)") | join(", ")))' 2>/dev/null
  held=$(lead_untrusted "$(jq -r 'to_entries[] | "\(.key)=\(.value["7d"] // "?")"' <<<"$2")" | paste -sd, - | sed 's/,/, /g')
  if lead=$(lead_time_json "$t"); then
    # bounded: a numeric setting
    jq -r --argjson d "$CHAIN_DAYS" --argjson lead "$BENCH_LEAD_DAYS" --arg held "$held" '"request_to_live_h: p50 \(.p50 // "-")h over \(.hours | length) live in \($d)d"
      + " (\(.at_merge) on merge, \(.in_release) in a tag); of those merged in \($lead)d, \(.unreleased) in no tag yet, \(.unknown) unknown"
      + (if $held == "" then "" else "; reads ? until \($held)" end)' <<<"$lead"
  else
    echo "request_to_live_h: the done items or the release graph (hub releases --json) unreadable"
  fi
  if stats=$(wants_stats "$t") && [ -n "$stats" ]; then
    # bounded: a numeric setting
    jq -r --argjson d "$CHAIN_DAYS" '"wants_unstamped: \(.unstamped) of \(.total) human-channel agent rows added in \($d)d carry no #requested, by project"
      + (if .total == 0 then "" else " (" + ([.by_project | to_entries | sort_by(-.value.unstamped)[] | "\(.key) \(.value.unstamped)/\(.value.total)"] | join(", ")) + ")" end)' <<<"$stats"
  else
    echo "wants_unstamped: $BENCH_INGEST unreadable"
  fi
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
# (`version_parent`, project_version_owner `parent`) counts in neither: the parent is the one cut. A profile with `automation = false` counts in neither.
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
# serves the queue and board reads they share.
chain_counts() {
  [ -n "${BENCH_READ_CACHE:-}" ] || { with_reads chain_counts "$@"; return; }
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
  par_wait
  cat "$PAR/links" "$PAR/rel"
  if [ -n "$(lead_untrusted "$(cat "$PAR/links")")" ] || [ ! -s "$PAR/lead" ]; then echo "request_to_live_h=?"
  else jq -r '"request_to_live_h=\(.p50 // "-")"' "$PAR/lead"; fi
  for s in board prio local plans routes queue reds spent pipeline; do cat "$PAR/$s"; done
}

# row_last <action regex> -> {"<project>:<id>": <epoch of its newest event of a matching action>} from the chain event log; {} when
# it cannot be read, so the KPI reading it over-counts (merged_open_rows every reopened row), never hides a lost close.
# The record is this host's only: merged_open_rows reads a reopen another host wrote from the row's reopened: marker token instead.
row_last() {
  [ -r "$BENCH_INGEST" ] || { echo '{}'; return; }
  { grep -hE "\"action\":\"($1)\"" "$BENCH_INGEST" || :; } | jq -Rnc "$JQ_LIB"'
    reduce (inputs | fromjson? | select((.id // "") != "" and (.from // "") != "" and (.ts | type) == "string")
        | {k: "\(.from):\(.id)", t: (.ts | epoch // empty)}) as $e ({};
      .[$e.k] = ([.[$e.k] // 0, $e.t] | max))'
}

# reap_grace -> the seconds the reap leaves a landing's two writes alone (DISPATCH_REAP_GRACE): a row must stay orphaned
# across counts that long before board_orphan_started counts it (orphans_held), and an item must have finished that long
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
    map(select(.lane == "agent" and .state == "doing" and (row_owned($items + $gated) | not)));'

# orphan_firsts <now> <rows json array> -> {"<project>:<id>": <first sighting>} for each row: the sighting
# $DIR/chain.orphans.tsv holds for it, else <now>. That file is the KPI's own first sightings: the epoch of the count that
# wrote it, then one "<row>\t<epoch>" a line. A file written CHAIN_ORPHAN_GAP_S or more before <now> holds none, since
# the counts between say nothing of whether a row stayed an orphan.
orphan_firsts() {
  # bounded: a number, flag or timestamp; a numeric setting
  { cat "$DIR/chain.orphans.tsv" 2>/dev/null || :; } | jq -Rn --argjson t "$1" --argjson gap "$CHAIN_ORPHAN_GAP_S" --slurpfile rows <(printf '%s\n' "$2") '
    [inputs] as $l | ($l[0] // "" | tonumber? // 0) as $at
    | (if $t - $at >= $gap then {} else reduce ($l[1:][] | split("\t") | select(length == 2 and (.[1] | test("^[0-9]+$"))))
        as [$r, $f] ({}; .[$r] = ($f | tonumber)) end) as $seen
    | reduce $rows[0][] as $r ({}; .[$r] = ([$seen[$r] // $t, $t] | min))'
}

# orphan_sight <now> <rows json array> -> orphan_firsts, with $DIR/chain.orphans.tsv rewritten to hold just these rows,
# under its own lock (chain_snapshot holds chain.lock across its count), so two counts at once do not lose a sighting
orphan_sight() {
  local t=$1 rows=$2 firsts tmp
  mkdir -p "$DIR" || return 1
  {
    ! command -v flock >/dev/null || flock -w "$CHAIN_LOCK_WAIT_S" 9 || return 1
    firsts=$(orphan_firsts "$t" "$rows") && tmp=$(mktemp "$DIR/chain.orphans.XXXXXX") || return 1
    { echo "$t"; jq -r 'to_entries[] | "\(.key)\t\(.value)"' <<<"$firsts"; } >"$tmp" && mv -f "$tmp" "$DIR/chain.orphans.tsv" \
      || { rm -f "$tmp"; return 1; }
    printf '%s' "$firsts"
  } 9>"$DIR/chain.orphans.lock"
}

# orphans_held <now>: chain_links' lines through, with board_orphan_started's rows (a JSON array) turned into the count
# of those seen orphaned on every count for reap_grace or longer, the orphan pass's own first-sighting rule
# (unstart_orphans; orphan_sight keeps the sightings), so a row that stops being one drops out. The KPI joins the queue
# and the board, each written and synced on its own, so one read can catch a row between two writes (a close after its
# item's move to done, a start before its add, a gated owner missing from one read of a board a sync is rewriting); each
# such window got its own grace (ar-6517, 8 fixes) and the next one tripped the watch again, while an orphan the reap
# would act on stays one. Sightings it cannot keep read ?.
orphans_held() {
  local t=$1 links rows firsts n='?'
  links=$(cat)
  rows=$(sed -n 's/^board_orphan_started=\(\[.*\]\)$/\1/p' <<<"$links")
  if [ -n "$rows" ]; then
    # bounded: a number, flag or timestamp
    firsts=$(orphan_sight "$t" "$rows") \
      && n=$(jq --argjson t "$t" --argjson g "$(reap_grace)" '[.[] | select(. <= $t - $g)] | length' <<<"$firsts") || n='?'
    links=$(sed "s/^board_orphan_started=.*/board_orphan_started=$n/" <<<"$links")
  fi
  printf '%s\n' "$links"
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

# orphan_started_rows <now> -> "<project>:<id>" of each row board_orphan_started counts, one a line: orphaned now and
# first seen orphaned reap_grace or more before <now> ($DIR/chain.orphans.tsv, read only); rc 1 when the board or the
# queue cannot be read
orphan_started_rows() {
  local t=$1 board items rows
  board=$(bench_read $BENCH_BOARD_CMD 2>/dev/null | jq -ce 'select(.rows | arrays)') || return 1
  items=$(bench_read $BENCH_ITEMS_CMD 2>/dev/null | jq -sc .) || return 1
  rows=$(jq -c --slurpfile a <(printf '%s' "$items") --slurpfile g <(plan_gated_rows "$board") "$JQ_LIB$ROW_OWNED_JQ$ORPHAN_STARTED_JQ"'
     .rows | orphan_started($a[0]; $g) | map("\(.project):\(.id)")' <<<"$board") || return 1
  # bounded: a number, flag or timestamp
  orphan_firsts "$t" "$rows" | jq -r --argjson t "$t" --argjson g "$(reap_grace)" 'to_entries[] | select(.value <= $t - $g) | .key'
}

# chain_links <now> -> the link KPIs read from the queue, the board, the projects and the CI rows
chain_links() {
  local t=$1 since active done board projects ci links reopens rt; rt=$(run_type_jq) || { printf '%s=?\n' ledger_coverage untracked_merged_prs board_orphan_started merged_open_rows ownerless_running epic_linked_share landed_unverified uncaused_close_share requested_unstarted_h cost_per_merged_item; return 0; }
  since=$(date -d "@$((t - (CHAIN_DAYS + 1) * 86400))" +%F) || return 1
  active=$(bench_read $BENCH_ITEMS_CMD 2>/dev/null | jq -sc .) || active=null
  done=$(bench_read $BENCH_DONE_ITEMS_CMD --since "$since" 2>/dev/null | jq -sc .) || done=null
  board=$(bench_read $BENCH_BOARD_CMD 2>/dev/null | jq -ce 'select(.rows | arrays)') || board=null   # the feed: .rows and open_of
  projects=$(bench_read $BENCH_PROJECTS_CMD 2>/dev/null | jq -ce 'arrays') || projects=null
  reopens=$(row_last reopened) || reopens='{}'
  # bounded: a number, flag or timestamp; a numeric setting
  ci=null; [ -r "$CI" ] && ci=$(ci_claimed | jq -sc --argjson t "$t" --argjson d "$CHAIN_DAYS" --argjson fix "$FIX_SINCE" \
    'map(select(.merged_epoch > ([$t - $d * 86400, $fix] | max) and .merged_epoch <= $t))')
  # bounded: a number, flag or timestamp; a numeric setting
  links=$(jq -rn --argjson t "$t" --argjson days "$CHAIN_DAYS" --slurpfile a <(printf '%s' "$active") --slurpfile d <(printf '%s' "$done") \
     --slurpfile b <(printf '%s' "$board") --slurpfile p <(printf '%s' "$projects") --slurpfile map <(jq -c . "$BENCH_PROJECT_MAP" 2>/dev/null || echo '{}') \
     --slurpfile c <(printf '%s' "$ci") --slurpfile r <(printf '%s' "$reopens") --argjson fix "$FIX_SINCE" --argjson grace "$(reap_grace)" --slurpfile g <(plan_gated_rows "$board") "$JQ_LIB$ROW_OWNED_JQ$ORPHAN_STARTED_JQ$rt"'
    # ? is a source it could not read; - is a share over nothing (an empty window), read but empty
    def n($v): if $v == null then "?" else $v end;
    def share($a; $b): ratio($a; $b) // "-";
    # a row'"'"'s reopened:<UTC second> marker token, which notes ptask reopen stamps in the shared store; 0 if none
    def reopened_at: ((.marker // "") | capture("reopened:(?<t>[^ ]+)") | .t | strptime("%Y-%m-%dT%H:%M:%SZ") | mktime)? // 0;
    ($b[0].open_of? // null) as $parents | $r[0] as $reopens
    # a parent id -> the newest day a child of it was done in the window (the feed'"'"'s done rows; a dup close took no work)
    | (reduce (($b[0].done? | arrays) // [] | .[] | select(.state == "done" and .dup == null) | .closed as $c
        | (.tags // [])[] | strings | select(startswith("of/")) | [ltrimstr("of/") | ascii_downcase, $c]) as [$k, $c]
        ({}; .[$k] |= ([., $c] | max))) as $kidclosed
    | $a[0] as $a | $d[0] as $d | ($b[0] | .rows?) as $b | $p[0] as $p | $c[0] as $c
    | (if $a == null or $d == null or $c == null then null
       else (($a + $d) | map(prkeys[]) | INDEX(.)) as $refs
         | {total: ($c | length),
            hit: ($c | map(select($refs[itemkey])) | length)} end) as $cov
    | ($b // [] | map(select(.lane == "agent"))) as $agent
    | ($b // [] | INDEX("\(.project):\(.id)")) as $open
    | ($agent | map(select(.automation != false and .type != "epic"))) as $linkable
    | ($b // [] | kidsof) as $kidsof
    | "ledger_coverage=\(n(if $cov == null then null else share($cov.hit; $cov.total) end))",
      "untracked_merged_prs=\(n(if $cov == null then null else $cov.total - $cov.hit end))",
      # the rows, which orphans_held turns into the count of those held past the grace
      "board_orphan_started=\(if $a == null or $b == null then "?" else $agent | orphan_started($a; $g) | map("\(.project):\(.id)") | tojson end)",
      "merged_open_rows=\(n(if $a == null or $d == null or $b == null or ($parents | type) != "object" then null
        else ($a | map((rowkey | strings), ((.takes // "") | split(" ")[] | select(. != ""))) | map(ascii_downcase) | INDEX(.)) as $worked
          | $d | map(select(landed)
            | ((.finished // "") | fromdateiso8601? // null) as $f
            | select($f == null or ($f >= $fix and $f <= $t - $grace))
            | select(any(rowkey | strings; $open[.] != null and $worked[ascii_downcase] == null and $parents[split(":")[-1] | ascii_downcase] == null
                and ($f == null or (([$reopens[.] // 0, ($open[.] | reopened_at)] | max) <= $f
                  and ($open[.].requested != true
                    or ($kidclosed[split(":")[-1] | ascii_downcase] // "") < ($f | strflocaltime("%F")))))))) | length end))",
      "ownerless_running=\(n(if $a == null then null
        else $a | map(ownerless) | length end))",
      "epic_linked_share=\(n(if $b == null or $p == null then null
        else share($linkable | map(select(.tags | any(startswith("of/")))) | length; $linkable | length) end))",
      "landed_unverified=\(n(if $p == null or $b == null then null
        else [$p | landed_epics($kidsof; $map[0] | epic_homes)] | length end))",
      "uncaused_close_share=\(n(if $d == null then null
        else [$d[] | select((.finished // "" | fromdateiso8601? // 0) > $t - $days * 86400)] as $w
          | share($w | map(select(.status == "failed" and ((.end_reason // "") == "") and (run_mode_is("canary") | not))) | length; $w | length) end))",
      "requested_unstarted_h=\(n(if $b == null then null else [$b | oldest_request($t) | .h] | first // 0 end))",
      "cost_per_merged_item=\(n(if $d == null then null else [$d[] | select(landed and (.finished // "" | fromdateiso8601? // 0) > $t - $days * 86400)
        | [.cost_usd, .gateway_cost_usd] | map(tonumber? // empty) | select(length > 0) | add]
        | if length == 0 then null else add / length * 100 | round / 100 end end))"')
  [ -n "$links" ] && orphans_held "$t" <<<"$links" | orphans_unless_behind
}

# chain_release <now> -> release_overdue and version_tag_drift
chain_release() {
  local projects rel
  if projects=$(bench_read $BENCH_PROJECTS_CMD 2>/dev/null | jq -ce 'arrays') && rel=$(release_kpis "$1" "$projects"); then
    jq -r '"release_overdue=\(.overdue | length)", "version_tag_drift=\(.drift | length)"' <<<"$rel"
  else printf '%s=?\n' release_overdue version_tag_drift; fi
}

# chain_board <now> -> the rows the board holds that no step will move (board_links)
chain_board() {
  local t=$1 bl
  if bl=$(board_links "$t"); then
    jq -r '"orphan_request_rows=\(.orphans | if . == null then "?" else length end)",
      "next_up_blocked=\(.blocked | if . == null then "?" else length end)",
      "stale_urgent_d=\(.urgent.days // 0)",
      "urgent_per_board=\(.urgent_boards | map(.n) | max // 0)",
      "done_inline_old=\(.done_old // "?")"' <<<"$bl"
  else printf '%s=?\n' orphan_request_rows next_up_blocked stale_urgent_d urgent_per_board done_inline_old; fi
}

# chain_prio -> prio_default, ? when the board cannot be read
chain_prio() {
  local pd
  if pd=$(prio_defaults) && [ -n "$pd" ]; then jq -r '"prio_default=\(.total)"' <<<"$pd"; else echo "prio_default=?"; fi
}

# chain_local <now> -> doctor_fail, estimated_token_share, copy_stock_over and fn_over_cap, read from local files, and dup_pairs, counted now
chain_local() {
  local t=$1 dups at
  # a stage-gate FAIL (project-map-doctor 6c, ending `; see: project-stage-check <name>`) is a project short of its declared
  # stage, and the gap rows the nightly project-index files own it; counted, it would hide a new doctor break (ar-6518)
  if [ -r "$BENCH_DOCTOR_LAST" ]; then echo "doctor_fail=$(grep '^FAIL' "$BENCH_DOCTOR_LAST" | grep -vcE '; see: project-stage-check [^ ]+$')"; else echo "doctor_fail=?"; fi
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
    (. as $p | ("backlog", "queued", "running", "review", "waiting") as $s | "step_age_p90_\($s)=\($p | step($s).measure | n)"),
    (step("queued") | "queue_net_24h=\(if .in_24h == null or .out_24h == null then "?" else .in_24h - .out_24h end)")' <<<"$pl"
}

# pipeline_record -> the step record ($BENCH_STEPS_CMD) as the fleet lease holder replays it. Only the holder takes
# every worker's events in (fleet-dispatch worker_records), so another machine's own record lacks each move made
# elsewhere since it last held the lease: on 2026-12-07 the workstation read a chain drift of 204 beside the
# holder's 27 (ar-7910). Off the holder the command runs there; a holder that does not answer leaves the record
# unread (drift null), never this machine's partial one, and so does a holder a worker cannot reach (the workstation, from a
# worker). No holder known, or this machine: the record here.
pipeline_record() {
  local h
  h=$("${FLEET_LEASE:-fleet-lease}" holder 2>/dev/null) && [ -n "$h" ] && [ "$h" != "${FLEET_HOST:-${HOSTNAME%%.*}}" ] ||
    { $BENCH_STEPS_CMD; return; }
  # shellcheck source=/dev/null
  declare -F fleet_host_run >/dev/null || . "${BENCH_LIB_DIR:-$BENCH_BIN/../lib}/fleet-hosts.sh" || return 1
  # shellcheck disable=SC2086 # the command and its flags are one setting, split as the local call splits it
  fleet_host_run "$h" $BENCH_STEPS_CMD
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
# state (aged from ready, started, waiting; a held queued item has no ready, so it counts in WIP but
# not in the age: agent-queue's one rule, and one another red holds, its outside_hold, the same), and the items finished in the last 24h. In, out and dwell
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
  local t=$1 d lim='{}' prof='' lw holder args=()
  d=$(mktemp -d "$BENCH_READ_CACHE/pipeline.XXXXXX") || return 1
  # the stopped object is read whatever the command's status
  { $BENCH_STOPPED_CMD 2>/dev/null || :; } > "$d/stopped"; args+=(--stopped "$d/stopped")
  pipeline_src --items bench_read $BENCH_ITEMS_CMD
  pipeline_src --done bench_read $BENCH_DONE_ITEMS_CMD --since "$(date -d "@$((t - 86400))" +%F)"
  pipeline_src --feed bench_read $BENCH_BOARD_CMD
  pipeline_src --record pipeline_record
  pipeline_src --verdicts bench_read $BENCH_VERDICTS_CMD
  [ -r "$BENCH_PASSES" ] && pipeline_src --passes tail -n "$BENCH_RECORD_TAIL" "$BENCH_PASSES"
  [ -r "$BENCH_INGEST" ] && args+=(--ingest "$BENCH_INGEST")
  # A headroom.json older than a pass's 45 minutes is no answer (hub_core::capacity::headroom).
  [ -n "$(find "$BENCH_HEADROOM" -mmin -45 2>/dev/null)" ] && args+=(--headroom "$BENCH_HEADROOM")
  lw=$($BENCH_SETTINGS_CMD get dispatch.LOW_WATER 2>/dev/null | grep -m1 -xE '0|[1-9][0-9]*') && args+=(--low-water "$lw")
  holder=$("${FLEET_LEASE:-fleet-lease}" holder 2>/dev/null) || holder=''
  [ -r "$KPI_THRESHOLDS" ] && lim=$(kpi_lines | kv_json)
  printf '%s\n' "$lim" > "$d/limits"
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

# pipeline_check <age|mix|held|owner|chain-lag> -- one line and exit 1 when the queue's flow is off: the queued
# step's age p90 past its bound (an empty step passes), or, while the mix
# is on, a class of service starved (agent-queue mix; off, nothing balances the classes), or a queued item with a pending gate (hold_for, past a desk turn),
# which belongs on its board row (QUEUE.md "Admission"), or an urgent or high chain whose handoff p90 over 24h is past chain_handoff_p90_max, or an active item no session owns (ownerless, the
# ownerless_running KPI, which reap flags). Exit 2 when
# its source cannot be read. age, mix, owner and chain-lag are each one Sentinel watch (queue-age, queue-class-starved, queue-ownerless, chain-lag,
# in ~/.agent/watches), so one that stays red masks no other.
pipeline_check() {
  local out
  case "$1" in
    age) out=$(pipeline_json "$(now)" | jq -er '.steps[] | select(.step == "queued")
           | if (.age_p90_min | type) == "number" and (.bound | type) == "number" and .age_p90_min > .bound
             then "queued age p90 \(.age_p90_min)m is past its bound of \(.bound)m" else "" end') ;;
    mix) out=$($BENCH_MIX_CMD 2>/dev/null | jq -er 'select(.starved | arrays) | .starve_days as $d | .on as $on
           | .starved | if length > 0 and $on then "starved: \(join(", ")) (runnable, none started in \($d)d)" else "" end') ;;
    held) out=$(bench_read $BENCH_ITEMS_CMD 2>/dev/null) && out=$(jq -sr '[.[] | select(.state == "queued" and (.hold // "") != ""
           and (.hold | test("^hold:[^ ]+ \\((behind |desk:auth waits)") | not)) | "\(.slug) (\(.hold))"]
           | if length == 0 then "" else "\(length) queued with a pending gate, which belongs on its board row: \(.[:5] | join(", "))" end' <<<"$out") ;;
    owner) out=$(bench_read $BENCH_ITEMS_CMD 2>/dev/null) && out=$(jq -sr "$JQ_LIB"'[.[] | ownerless | "\(.slug) (\(.state))"]
           | if length == 0 then "" else "\(length) running, review or waiting with no session: \(.[:5] | join(", "))" end' <<<"$out") ;;
    chain-lag) local lim='{}'; [ -r "$KPI_THRESHOLDS" ] && lim=$(kpi_lines | kv_json)
      # bounded: one threshold per KPI
      out=$($BENCH_QUEUE_STATS_CMD --since "$(date -d "@$(($(now) - 86400))" +%F)" 2>/dev/null | jq -er --argjson lim "$lim" '
        select(.chain.h24 | objects) | (($lim.chain_handoff_p90_max | numbers) // 60) as $b
        | [.chain.h24 | to_entries[] | select(.key == "urgent" or .key == "high") | select(.value.p90 > $b)
           | "\(.key) p90 \(.value.p90)m over \(.value.n) handoffs"]
        | if length == 0 then "" else "chain handoff over 24h is past its bound of \($b)m: \(join(", "))" end') ;;
    *) say "usage: fleet-bench pipeline --check age|mix|held|owner|chain-lag"; return 2 ;;
  esac || { say "pipeline --check $1: its source cannot be read"; return 2; }
  [ -z "$out" ] || { printf '%s\n' "$out"; return 1; }
}

# pipeline [--json | --check age|mix|held|owner|chain-lag] -- pipeline_json with the class mix
# (agent-queue mix), or a table of it with the bottleneck, the steps taking in more than they let out
# over 24h, the drift, the doors and the out line, and each class's starts against its share;
# --check is pipeline_check.
cmd_pipeline() {
  local json mix
  case "${1:-}" in
    ""|--json) ;;
    --check) pipeline_check "${2:-}"; return ;;
    *) say "usage: fleet-bench pipeline [--json | --check age|mix|held|owner|chain-lag]"; return 2 ;;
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
  pd=$(prio_defaults) && [ -n "$pd" ] || { say "prio-defaults: the board feed cannot be read"; return 1; }
  if [ "${1:-}" = --json ]; then printf '%s\n' "$pd"
  else jq -r '"prio_default \(.total)", (.origins[] | "  \(.origin) \(.n)  \(.ids | join(" "))")' <<<"$pd"; fi
}
