# shellcheck shell=bash
# fleet-triage lib/triage.sh: Acts on reds: routes each to a fix item, files board rows (board_upsert), promotes a cause that keeps failing to an ask, retires fixed rows; the triage subcommand and its coverage, causes, route and backs modes.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# The board upsert is Rust (fleet src/triage/upsert_run.rs, which says how it keeps one open row per
# key; its store ops are listed in src/triage/mod.rs). These hand it the rows and keep what it did in
# UPSERT_STATE, one JSON object, which upsert_report and say_rowless read.

# board_upsert <rows: key TAB text TAB priority[ TAB route TAB members], one a line>: files them under the
# upsert lock. Status 1 when the board cannot be read, 2 when the lock stays held, which UPSERT_STATE then
# holds as its one failed write, so every caller still ends with upsert_report.
board_upsert() {
  local rc=0
  UPSERT_STATE=$(TRIAGE_MEMBERS="${TRIAGE_MEMBERS:-}" bench_store board-upsert <<<"$1") || rc=$?
  return "$rc"
}

# upsert_report <rows> [more] [part]: the one line and the outcome after board_upsert; NOOP when it wrote
# nothing, FAILED and status 1 when a row's write failed, said last, since fleet-dispatch's triage_pass
# names a failed triage by its last line (ar-5583).
upsert_report() { bench_store upsert-report --rows "$1" --more "${2:-}" --part "${3:-}" <<<"${UPSERT_STATE:-}"; }

# upsert_why <key> <priority tag> -> the priority reason (priority-reasons.tsv) a triage row at that priority files with.
upsert_why() { bench_store upsert-why -- "$1" "$2"; }

# say_rowless <kind> <raw> <key>: says a tripped watch or firing alert with no open row that board_upsert left unowned (ar-8684).
say_rowless() { bench_store upsert-rowless -- "$1" "$2" "$3" <<<"${UPSERT_STATE:-}"; }

# key_rows <board rows> <key> -> the open fleet-bench rows (board_key_rows lines) that are <key>'s: its cause's, else
# the rows that record it as a group member (TRIAGE_MEMBERS, ar-9866).
key_rows() { TRIAGE_MEMBERS="${TRIAGE_MEMBERS:-}" bench_store key-rows -- "$2" <<<"$1"; }

# board_members <board rows> -> "id TAB key" for each member detail line of an open fleet-bench row; fails when the
# board does not read, so a caller keeps what it cannot read.
board_members() { bench_store board-members <<<"$1"; }

# A pass's causes, rows and red fixes are Rust (fleet src/triage/promote_run.rs, which says each rule and
# its why; the ops are listed in src/triage/mod.rs). These hand it the pass's rows and the state it reads.

# triage_reset_gone <dry> -> each failed user unit with nothing left to fix that reset-failed ran on (or would).
triage_reset_gone() { bench_store triage-reset-gone --dry "$1"; }

# log_recent -> "runner <name>" for each runner with BENCH_GUARD_RECUR or more readable runs in the
# window, and the row key of each signature any of a runner's newest BENCH_GUARD_RECUR readable runs
# logged, lowercased as board keys are. A log row is recovered when its runner is listed and its key
# is not: the error is gone from as many newest runs as filing needs to see it. rc 1 when unread.
log_recent() { log_lines | bench_store triage-log-recent --recur "$BENCH_GUARD_RECUR"; }

# triage_filed <rows> -> the rows for the agent board.
triage_filed() { BENCH_READ_CACHE="${BENCH_READ_CACHE:-}" bench_store triage-filed <<<"$1"; }

# triage_group <routed rows> -> one board_upsert line a cause.
triage_group() { bench_store triage-group <<<"$1"; }

# triage_twins <rows> <filed keys>: drops the twin each row left in its old lane.
triage_twins() { bench_store triage-twins --filed "$2" <<<"$1"; }

# triage_human <rows> -> how many human sheet rows it filed and paged.
triage_human() { bench_store triage-human <<<"$1"; }

# triage_kind <key> -> " watch", " alert" or nothing: the kind tag a red is queued with.
triage_kind() { bench_store triage-kind -- "$1"; }

# triage_promote <rows> -> how many rows were queued as red fixes. The pass's log lines go on fd 3, not in
# the environment, where a day of them can pass the 128 KB cap on one string and fail the exec.
triage_promote() { TRIAGE_MEMBERS="${TRIAGE_MEMBERS:-}" UPSERT_STATE="${UPSERT_STATE:-}" TRIAGE_LOG_READ="${TRIAGE_LOG_READ:-}" TRIAGE_LOG_FILE=/dev/fd/3 BENCH_READ_CACHE="${BENCH_READ_CACHE:-}" bench_store triage-promote <<<"$1" 3<<<"${TRIAGE_LOG_LINES:-}"; }

# triage_spent_write <spent> [routed rows]: records the pass's spent causes and its held asks.
triage_spent_write() { bench_store triage-spent-write --spent "$1" <<<"${2:-}"; }

# triage_backfill <dry> < board -> the board: each open keyed row on the agent board or the human sheet
# filed before rows carried a cause (ar-9808) gets the cause board_upsert gives its key, on its lane (notes `edit --cause`,
# which only a fleet-bench process may write, so it names that writer as board_upsert's add does: a hand
# run of `fleet-triage triage` files and stamps as the dispatch pass does) and in
# the rows it prints, so this pass retires it by that cause. A dry run says "backfill: <id> cause:<cause>
# (<key>)" per row and writes nothing; every message goes to stderr. A row whose stamp fails, or whose
# key is too long for a cause, stays uncaused, so no pass retires it or files over it by title. Delete
# this once a pass stamps none.
triage_backfill() {
  local dry=$1 line scope title raw cause key c id lane marker_id='<!-- id:([^ ]+)'
  while IFS= read -r line; do
    IFS=$'\t' read -r scope _ _ title raw cause _ <<<"$line"
    lane=(); [ "$scope" = - ] || lane=(--owner "$scope")
    if [ -z "$cause" ] && [[ $title =~ $BOARD_KEY_ERE ]]; then
      # a runner's key carries the space after `is` (fix(runner): gc is ): cut it, so the
      # cause matches board_upsert's pass key (fix.runner:gc+is, never fix.runner:gc+is+)
      key=${BASH_REMATCH[1]% }
      if ! [[ $raw =~ $marker_id ]]; then
        say "backfill: no id on $key" >&2
      elif id=${BASH_REMATCH[1]} && ! c=$(key_cause "$key"); then
        say "backfill: $key is too long for a cause" >&2
      elif [ "$dry" = 1 ]; then
        echo "backfill: $id cause:$c ($key)" >&2; line=${line%$'\t\t'}$'\t'$c$'\t'$TRIAGE_WRITER
      elif AGENTCTL_NAME="$TRIAGE_WRITER" $BENCH_NOTES_CMD ptask "$KPI_BOARD" "${lane[@]}" edit "$id" --cause "$c" --origin "$TRIAGE_WRITER" >/dev/null </dev/null; then
        line=${line%$'\t\t'}$'\t'$c$'\t'$TRIAGE_WRITER
      else
        say "backfill: could not stamp $id ($key)" >&2
      fi
    fi
    printf '%s\n' "$line"
  done
}

# triage_snap <dry> <causes> -> one pass. It reads each source once into its own locals (ar-7459:
# reading them twice cost about 12s a pass), which triage_hold_rows, triage_retire and log_lines read
# through bash's dynamic scope while triage_act runs: TRIAGE_BOARD (the agent board rows prefixed
# "agent" (the owner), each with its cause and origin columns, triage_backfill's stamps among them, then the sheet's
# prefixed "-"; TRIAGE_BOARD_READ 0 when the board is unreadable), TRIAGE_MEMBERS (board_members of those rows,
# which key_rows and group_live read; TRIAGE_MEMBERS_READ 0 when the feed is unreadable),
# TRIAGE_T, TRIAGE_ITEMS (TRIAGE_ITEMS_READ 0 when the queue is unreadable), TRIAGE_HOLDS
# (TRIAGE_HOLDS_READ 0 on a partial read) and TRIAGE_LOG_LINES, which log_lines then answers from
# (TRIAGE_LOG_READ 0 when runs.jsonl is unreadable) and TRIAGE_RED_ITEMS, which triage_red_rows answers
# from (TRIAGE_RED_READ 0 when TRIAGE_RED_CMD failed). The board is read only when triage_retire will
# run (not for --causes), and before the queue: a row dispatch starts between the two reads then shows its item, so
# row_in_hand never reads a just-started row as one no item holds.
triage_snap() {
  local TRIAGE_BOARD TRIAGE_BOARD_READ TRIAGE_T TRIAGE_ITEMS TRIAGE_ITEMS_READ TRIAGE_HOLDS TRIAGE_HOLDS_READ TRIAGE_LOG_LINES TRIAGE_LOG_READ sheet
  local TRIAGE_RED_ITEMS TRIAGE_RED_READ TRIAGE_MEMBERS='' TRIAGE_MEMBERS_READ=1
  TRIAGE_BOARD='' TRIAGE_BOARD_READ=0 TRIAGE_ITEMS_READ=1 TRIAGE_HOLDS='' TRIAGE_HOLDS_READ=1 TRIAGE_LOG_READ=1 TRIAGE_RED_READ=1
  TRIAGE_GONE=$(triage_reset_gone "$1")
  if [ -z "$2" ] && [ -d "$TRIAGE_WATCH_STATE" ] && TRIAGE_BOARD=$(board_key_rows "$KPI_BOARD"); then
    TRIAGE_BOARD_READ=1
    TRIAGE_BOARD=$(sed 's/^/agent\t/' <<<"$TRIAGE_BOARD")
    # The human sheet too: a row an earlier triage wrote there (a spent cause, a tripped watch) is closed
    # the same way once its red is gone. An unreadable sheet is skipped, never a reason to keep the agent rows.
    sheet=$(board_key_rows "$KPI_BOARD" --sheet 2>/dev/null </dev/null) && TRIAGE_BOARD+=$'\n'$(sed 's/^/-\t/' <<<"$sheet")
    TRIAGE_BOARD=$(triage_backfill "$1" <<<"$TRIAGE_BOARD")
    TRIAGE_MEMBERS=$(board_members "$(cut -f2- <<<"$TRIAGE_BOARD")" | members_unowned "$TRIAGE_BOARD") ||
      { TRIAGE_MEMBERS_READ=0; say "retire: the group members of $KPI_BOARD's rows are unreadable, so no row retires this pass"; }
  fi
  TRIAGE_T=$(now)
  TRIAGE_ITEMS=$(reds_items "$TRIAGE_T") || TRIAGE_ITEMS_READ=0
  [ "$TRIAGE_ITEMS_READ" = 0 ] || TRIAGE_HOLDS=$(hold_reds "$TRIAGE_T" "$TRIAGE_ITEMS") || TRIAGE_HOLDS_READ=0
  # shellcheck disable=SC2034  # log_lines (fleet-bench lib/core.sh) hands it to the native op
  TRIAGE_LOG_LINES=$(TRIAGE_LOG_READ='' log_lines) || TRIAGE_LOG_READ=0
  # shellcheck disable=SC2034  # triage_red_rows (fleet-bench lib/core.sh) hands it to the native op
  TRIAGE_RED_ITEMS=$($TRIAGE_RED_CMD "$TRIAGE_T") || TRIAGE_RED_READ=0
  triage_act "$1" "$2"
}

# triage_hold_rows -> a row per red that counts against a cleanup merge, naming each merge, from
# triage_snap's holds: none when the queue was unreadable, and the ones read when a repo's runs were not.
# A ci- hold whose key a landed item's title starts with gets no row, and is said: its red is a run
# at one sha that a fix cannot turn green, so it stays in hold_reds until main's next run of that
# workflow, and each pass until then reopened or filed its row again (ar-8889: eight rows for
# ci-b943549e-fleet-agent-image after #5194 fixed it). Left out of the pass's keys, an open twin of it
# is closed by triage_retire. A liveness hold is a live trip, so a landed fix that left it red files again;
# its row names the watch's own row as its fault (a 4th column), so the trip and its suspects are one
# board row under the watch's cause (triage_route).
triage_hold_rows() {
  local landed line
  [ "${TRIAGE_ITEMS_READ:-}" = 1 ] && [ -n "${TRIAGE_HOLDS:-}" ] || return 0
  # an unreadable read files every hold, as before this skip existed, and says so
  landed=$(jq -r "$JQ_LIB"'.[] | select(landed) | (.title // "" | tostring | ascii_downcase) | select(startswith("fix(hold): ci-"))' <<<"$TRIAGE_ITEMS") ||
    { landed=; say "triage: cannot read the landed items, so a ci hold with a landed fix is filed again" >&2; }
  jq -r --arg landed "$landed" "$JQ_LIB"'(.merges | map("\(.slug) (PR \(.n) at \(.sha[0:8]))") | join(", ")) as $m
    | (hold_key | ascii_downcase) as $k
    | if ($k | startswith("fix(hold): ci-")) and ($landed | split("\n") | any(startswith($k))) then "-\t\(hold_key)"
      else "+\t\(hold_key)\t\(hold_key) after cleanup merge\(if (.merges | length) > 1 then "s" else "" end) \($m): \(.what)\t#high\(if .watch then "\tcheck(watch): \(.watch) tripped since" else "" end)" end' <<<"$TRIAGE_HOLDS" |
    while IFS= read -r line; do
      case $line in
        -$'\t'*) say "triage: ${line#*$'\t'} has a landed fix: no row" >&2 ;;
        *) printf '%s\n' "${line#*$'\t'}" ;;
      esac
    done
}

# row_in_hand <items json> <raw row> -> rc 0 when a live queue item holds the row, or it names no id.
row_in_hand() { bench_store triage-in-hand -- "$2" <<<"$1"; }

# runner_cleared <runner> <verdicts>: the verdicts (runner_verdicts, read once a retire pass) give it one, and
# not FAILED or STALLED. A runner this machine does not read, or reads no verdict of, keeps its row.
runner_cleared() {
  awk -F'\t' -v n="$1" '$1 == n && $2 != "" && $2 != "FAILED" && $2 != "STALLED" { ok = 1 } END { exit !ok }' <<<"$2"
}

# members_unowned <board rows, scope-prefixed> -> the "id TAB key" lines on stdin whose key has no open
# fleet-bench row of its own: a member filed on its own row since is that row's, not the older group row's,
# so a detail line that named it once neither holds that row open nor takes its filings.
members_unowned() {
  local id k c
  while IFS=$'\t' read -r id k; do
    [ -n "$k" ] || continue
    c=$(key_cause "$k") && awk -F'\t' -v c="$c" -v w="$TRIAGE_WRITER" '$6 == c && $7 == w { f = 1 } END { exit !f }' <<<"$1" && continue
    printf '%s\t%s\n' "$id" "$k"
  done
}

# group_live <id> <live keys> -> rc 0 when a member board_members read off row <id> is live, or when the members
# could not be read (unknown is not cleared). Why: a cause group's row is marked by its lead's key, so a lead
# that recovered closed the row while its runner member was still red, and the next pass filed it again (ar-9866).
group_live() {
  [ "$TRIAGE_MEMBERS_READ" = 1 ] || return 0
  awk -F'\t' -v id="$1" 'NR == FNR { live[$0]; next } $1 == id && ($2 in live) { f = 1 } END { exit !f }' <(printf '%s\n' "$2") - <<<"$TRIAGE_MEMBERS"
}

# triage_retire <dry> -> closes each check(watch), fix(hold), fix(logs), fix(unit), fix(runner) or check(red) row nobody works (todo, or an agent-board row started with no live item: row_in_hand) whose
# key left reds_live and whose cause group has no member left in it (group_live), so a recovered fault stops reading as a red; if it comes back, triage files it
# again. Only a reading that says "not red" closes a row. These stay open: every row when the queue or the
# board cannot be read, a watch whose probe could not run (ERROR), a watch row until its watch has read OK
# for TRIAGE_CLEAR_HOLD seconds (its .since), a log row log_recent does not read
# as recovered (its error in a newest run, too few runs, no ledger), every hold row when a repo's runs
# could not be read, every unit row when systemctl cannot list the failed units, every alert row until three
# readings of the alert watch in a row, spanning TRIAGE_CLEAR_HOLD, are without its alert (alerts_held),
# a runner row unless its runner's last-outcome reads a verdict that is not FAILED or STALLED (runner_cleared: off
# its lease's holder a runner reads no row, which says nothing of it), every check(red) row when TRIAGE_RED_CMD
# failed, and a ci- hold whose
# merge has left the REDS_DAYS window hold_reds reads. A row
# that fails to close is said and tried again next pass: retiring never stops new reds being filed.
# Reads triage_snap's snapshot, and takes the pass's row keys (the cut -f1 of every row it built,
# its hold rows among them) rather than building them again. A row's key is read off its
# fleet-bench cause (cause_key) and the row closed by its id, so a row someone retitled still retires
# (ar-9808), on the human sheet as on the agent board. A row's open child rows move under its own #of/ parent
# as it closes; with no parent it stays open, said, until they close (ar-12800). Leaves the count in
# TRIAGE_RETIRED.
triage_retire() {
  local dry=$1 scope t=$TRIAGE_T items=$TRIAGE_ITEMS live keys slugs raw cause origin row key recent logs_read=$TRIAGE_LOG_READ runner units_read=1 held n
  local sd verdicts='' err kids
  local merge='after cleanup merges? ([^ ]+) \('
  # a row's parent tag, and notes' settle refusal: "<id> has N open child row(s) (<ids>); pass --children ..."
  local of_tag=' #of/([^ ]+)' open_kids=' open child row\(s\) \((.*)\); pass --children'
  local marker_id='<!-- id:([^ ]+)'
  TRIAGE_RETIRED=0
  [ -d "$TRIAGE_WATCH_STATE" ] || return 0
  [ "$TRIAGE_BOARD_READ" = 1 ] || { say "retire: $KPI_BOARD agent board unreadable"; return 0; }
  [ "$TRIAGE_ITEMS_READ" = 1 ] || return 0
  [ "$logs_read" = 0 ] || recent=$(log_recent) || logs_read=0
  failed_units >/dev/null || units_read=0
  # a watch read that failed says nothing is live, so it would close every watch row still red
  keys=$(watch_keys TRIP && watch_keys ERROR) || { say "retire: cannot read the watch keys"; return 0; }
  held=$(alerts_held "$t" "$([ "$dry" = 1 ] || echo keep)") || held='*'
  # with every alert held, a cause group's alert members are held too, whatever leads its row (group_live)
  [ "$held" != '*' ] || keys+=$'\n'$(cut -f2 <<<"$TRIAGE_MEMBERS" | grep '^check(alert): ')
  live=$(printf '%s\n%s\n%s\n' "$2" "$keys" "$held" | tr '[:upper:]' '[:lower:]')
  slugs=$(jq -r '.[].slug' <<<"$items")
  proof_lib && sd=$(proof_state_dir) && [ -n "$sd" ] && verdicts=$(runner_verdicts "$sd")
  while IFS=$'\t' read -r scope _ _ _ raw cause origin; do
    # a cause is a key's only when it reads back as itself: another fleet-bench cause of the same shape is not
    [ "$origin" = "$TRIAGE_WRITER" ] && key=$(cause_key "$cause") && [ "$(key_cause "$key")" = "$cause" ] && [[ $raw =~ $marker_id ]] || continue
    row=${BASH_REMATCH[1]}
    # only these kinds close on recovery; a lesson row is retro's (src/triage/retro_run.rs retire)
    case $key in 'check(watch): '* | 'check(alert): '* | 'fix(hold): '* | 'fix(logs): '* | 'fix(unit): '* | 'fix(runner): '* | 'check(red): '*) ;; *) key_watch "$key" >/dev/null || continue ;; esac
    runner=; [[ $key =~ ^fix\(logs\):\ ([^ ]+) ]] && runner=${BASH_REMATCH[1]}
    [ "$scope" != - ] || scope=
    ! grep -qxF -- "$key" <<<"$live" || continue
    ! group_live "$row" "$live" || continue
    # a watch row stays while red with no since, or until its watch reads OK past TRIAGE_CLEAR_HOLD (settle.rs watch_stays)
    ! { n=$(key_watch "$key") && ! bench_store watch-cleared --watch "$n" --now "$t"; } || continue
    # A started sheet row is the human's (or a hand session's), which no queue item tracks: it stays.
    [[ $raw == '- [ ]'* ]] || { [ -n "$scope" ] && [[ $raw == '- [/]'* ]] && ! row_in_hand "$items" "$raw"; } || continue
    [[ $key == 'check(alert): '* ]] && [ "$held" = '*' ] && continue
    if [[ $key == 'fix(logs): '* ]]; then
      [ "$logs_read" = 1 ] && grep -qxF -- "runner $runner" <<<"$recent" && ! grep -qxF -- "$key" <<<"$recent" || continue
    fi
    [[ $key == 'fix(unit): '* ]] && [ "$units_read" = 0 ] && continue
    # mechanism: unset means no red read this pass, so no check(red) row retires
    [[ $key == 'check(red): '* ]] && [ "${TRIAGE_RED_READ:-0}" != 1 ] && continue
    if [[ $key =~ ^fix\(runner\):\ ([^ ]+)\ is ]]; then runner_cleared "${BASH_REMATCH[1]}" "$verdicts" || continue; fi
    if [[ $key == 'fix(hold): '* ]]; then
      [ "$TRIAGE_HOLDS_READ" = 1 ] || continue
      if [[ $key == 'fix(hold): ci-'* ]]; then
        [[ $raw =~ $merge ]] && grep -qxF -- "${BASH_REMATCH[1]}" <<<"$slugs" || continue
      fi
    fi
    if [ "$dry" = 1 ]; then echo "retire: $key"; TRIAGE_RETIRED=$((TRIAGE_RETIRED + 1)); continue; fi
    # Open child rows filed under the red (a fault its session found) are work of their own: they move up to
    # the red's parent, and with no parent the red stays open until they close (ar-12800).
    kids=(); [[ $raw =~ $of_tag ]] && kids=(--children "${BASH_REMATCH[1]}")
    if err=$($BENCH_NOTES_CMD ptask "$KPI_BOARD" ${scope:+--owner "$scope"} done "$row" --proof "run:fleet-bench-triage-$(date -d "@$t" +%F)" "${kids[@]}" 2>&1 >/dev/null); then TRIAGE_RETIRED=$((TRIAGE_RETIRED + 1))
    elif [ ${#kids[@]} = 0 ] && [[ $err =~ $open_kids ]]; then say "retire: $key stays open until its child rows (${BASH_REMATCH[1]}) close, as it has no parent row to hand them to"
    else say "retire: could not close $key${err:+: $err}"; fi
  done <<<"$TRIAGE_BOARD"
}

cmd_triage() {
  local rows dry=0 causes="" q text re route skill fix tags key
  case "${1:-}" in
    "") ;;
    --dry-run) dry=1 ;;
    --causes) dry=1; causes=1 ;;
    --route)
      # The route table as a query, one row key an argument: the Schedules tab's triage column.
      shift
      # An unreadable table is a failed read, not a table with no route for any key.
      [ -r "$TRIAGE_ROUTES" ] || { say "triage --route: cannot read $TRIAGE_ROUTES"; return 2; }
      routes_store triage-lookup "$@"
      return
      ;;
    --backs)
      # A cause item's earlier fixes, read from the queue at its start (fleet-dispatch item_brief): the
      # record, never a copy carried on the item.
      # Given its watch, a last `probe TAB <file>` line names the watch's probe output now, when it has one;
      # given a firing alert's key, the closes are its alert's on every host: a superset of those
      # triage counted, since the labels that fired with it may have cleared by the time its owner starts.
      [ -n "${2:-}" ] && [[ "${3:-}" =~ ^[0-9]+$ ]] || { say "usage: fleet-triage triage --backs <cause> <before epoch> [<watch> | <alert key>]"; return 2; }
      bench_store triage-backs --cause "$2" --before "$3" --key "${4:-}" || return 1
      [ -z "${4:-}" ] || [[ "$4" == 'check(alert): '* ]] || [ ! -s "$TRIAGE_WATCH_STATE/$4.out" ] || printf 'probe\t%s\n' "$TRIAGE_WATCH_STATE/$4.out"
      return 0
      ;;
    --coverage)
      rows=$(triage_coverage)
      [ -z "$rows" ] || { echo "$rows"; return 1; }
      return 0
      ;;
    *) say "usage: fleet-triage triage [--dry-run|--causes|--coverage|--route <key>...|--backs <cause> <before epoch> [<watch>]]"; return 2 ;;
  esac
  triage_snap "$dry" "$causes"
}

# triage_act <dry> <causes> -> builds the pass's rows from triage_snap's reads, then lists them (dry),
# prints their causes, or files, queues and retires them.
triage_act() {
  local dry=$1 causes=$2 rows keys filed q h gone did extra key route tags keep=keep failed= rc=0
  gone=$(grep -c . <<<"$TRIAGE_GONE")
  [ "$dry" = 1 ] && keep=''
  # A cause group's first row leads its board row (triage_group): a hold first, as it is its watch's trip with the
  # merges that broke it named, then faults before their symptoms (runners, units, watches, logs, reds).
  rows=$({ triage_hold_rows; triage_rows; triage_log_rows; triage_red_rows $keep; } | grep .)
  keys=$(cut -f1 <<<"$rows")
  [ -n "$rows" ] && rows=$(triage_route "$rows")
  if [ -n "$causes" ]; then
    # The tags triage_promote files each red it queues with, once per cause, less its retry: tag.
    local seen=' ' cause
    while IFS=$'\t' read -r key _ _ route cause tags; do
      triage_queues "$key" "$route" && [[ "$seen" != *" $cause "* ]] || continue
      seen+="$cause "
      printf 'red%s cause:%s%s\t%s\n' "$(triage_kind "$key")" "$cause" "${tags:+ $tags}" "$key"
    done <<<"$rows"
    return 0
  fi
  if [ "$dry" = 1 ]; then
    # one line a board row, as board_upsert files it, each further symptom of its cause under it
    [ -z "$rows" ] || triage_group "$rows" | while IFS=$'\t' read -r _ text pri route more; do
      printf '%s %s%s\n' "$text" "$pri" "$([ "$route" = - ] || printf ' (%s)' "$route")"
      [ -z "$more" ] || tr '\037' '\n' <<<"$more" | sed 's/^[^\x1e]*\x1e/  symptom: /'
    done
    triage_retire 1 "$keys"
    return 0
  fi
  triage_retire 0 "$keys"
  did=$(printf '%s' "$([ "$TRIAGE_RETIRED" -gt 0 ] && echo "$TRIAGE_RETIRED recovered rows closed")$([ "$gone" -gt 0 ] && echo " $gone failed units reset")" | sed 's/^ //')
  if [ -z "$rows" ]; then
    triage_spent_write ''
    say "no runner, unit, watch or log error at fault"
    if [ -n "$did" ]; then report_outcome WORKED "$did"
    else report_outcome NOOP "no runner, unit, watch or log error at fault"; fi
    return 0
  fi
  # A failed store op (a bad TRIAGE_* setting, say) fails the pass but not the steps after it, and is said last,
  # after upsert_report, as fleet-dispatch's triage_pass reads it: never a pass that filed 0 (ar-12814).
  filed=$(triage_filed "$rows") || failed+="${failed:+;} triage-filed failed (status $?)"
  # A held lock fails this pass's filing (upsert_report says so) but not the human sheet, twins or red fixes after it.
  UPSERT_STATE=  # wrote nothing until board_upsert does: upsert_report reports no writes
  [ -z "$filed" ] || board_upsert "$(triage_group "$filed")" || { [ $? = 2 ] || return 1; }
  h=$(triage_human "$rows") || failed+="${failed:+;} triage-human failed (status $?)"
  triage_twins "$rows" "$(cut -f1 <<<"$filed")"
  q=$(triage_promote "$rows") || failed+="${failed:+;} triage-promote failed (status $?)"
  extra=$(printf '%s' "$([ "${q:-0}" -gt 0 ] && echo "$q queued as red fixes")${h:+$([ "$h" -gt 0 ] && echo " $h for the human")}${did:+ $did}" | sed 's/^ //')
  upsert_report "$rows" "$extra" || rc=$?
  [ -n "$failed" ] || return "$rc"
  say "triage:$failed"; report_outcome FAILED "${failed# }"; return 1
}
# Rust or bash: Rust, `src/triage/` beside improve | carried by: hamster P299 | system: telemetry
