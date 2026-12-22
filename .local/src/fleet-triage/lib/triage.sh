# shellcheck shell=bash
# fleet-triage lib/triage.sh: Acts on reds: routes each to a fix item, files board rows (board_upsert), promotes a cause that keeps failing to an ask, retires fixed rows; the triage subcommand and its coverage, causes, route and backs modes.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# upsert_why <key> <priority tag> -> the priority reason (priority-reasons.tsv) of a triage row, by
# its priority: a firing alert at #high is a firing-alert, which the board's daily cap never holds
# (ar-4296); any other red at #high is a runtime fault, at #normal a fault, at #low a minor fault, and
# a lesson at #low is upkeep. Every row it files carries one, since the nightly priority pass asks a
# row with a priority but no reason only in its --reasons mode (a #normal watch row filed bare was a
# prio_default, ar-6525). Any other priority files without one, and the pass judges it.
upsert_why() {
  case "$1:$2" in
    'check(alert)'*:'#high') echo firing-alert ;;
    'check(lesson)'*:'#low') echo upkeep ;;
    *:'#high') echo runtime-fault ;;
    *:'#normal') echo fault ;;
    *:'#low') echo minor-fault ;;
  esac
}

# upsert_split <key> <text> -> the row's title, a tab, and its detail line.
# The agent board holds an open row's title to the grammar's 80 chars (notes-cli projects::TITLE_MAX)
# and refuses a session's add of a longer one, so the whole finding as the title failed every row of
# a triage run from a session (2026-12-01). The title is the text up to its first ", " (the key and
# its state: `check(watch): links tripped since 2026-12-01`) and the detail the rest; a head over the
# limit is cut at a word by `notes ptask propose`, the board's one cut, and the detail is then the
# whole text, as propose's other filers keep it. Status 1 when notes proposes none, or one the key is
# no longer a prefix of, since board_upsert finds a row by its key.
upsert_split() {
  local head=${2%%, *} title
  title=$($BENCH_NOTES_CMD ptask "$KPI_BOARD" --owner agent propose -- "$head") && [ -n "$title" ] || return 1
  [[ "${title,,}" == "${1,,}"* ]] || return 1
  if [ "$title" = "$head" ]; then head=${2#"$head"}; printf '%s\t%s\n' "$title" "${head#, }"; else printf '%s\t%s\n' "$title" "$2"; fi
}

# An exit-4 add: "inboxed earlier" means an open outbox line or a triage drop within a week already stands
# for the key, so nothing new was written; named so a tripped watch with no row shows why (ar-8684).
say_outbox() {
  local held
  if held=$(grep -m 1 '^inboxed earlier' <<<"$2"); then say "$1: held, notes says '${held:0:100}': it has no row until inbox-triage files it"
  else say "$1: sent to the outbox, where inbox-triage files it"; fi
}

# A tripped watch or firing alert (a kind) with no open row (its row waits in the outbox, or was refused) gets no item;
# said, since a silent skip left playground-nightly with no row, no item and no log line (ar-8684).
say_rowless() {
  [ -z "$1" ] || [ -n "$2" ] || say "triage: ${3:0:60} has no open board row, so no red item yet"
}

# board_upsert <rows: key TAB text TAB priority[ TAB route TAB members], one a line> keeps exactly one open agent-board row
# per key, or per cause group when a line carries the members triage_group joined to it (upsert_lead picks the
# key the row is filed under; each other member is one detail line, which notes writes once, and an open row
# a member had of its own is dropped as a dup of the group's), found by the cause marker fleet-bench files it with (key_cause in lib/board-keys.sh), never
# by its title, so a row a person or the inbox triager retitled is still its key's row and keeps that
# title (ar-9808). Each row is its title, the rest of the finding on a detail line (upsert_split),
# written by the add or the reopen that files the trip. A row whose title moved, or that takes its
# reason, is edited in place, and one whose title matches writes nothing, so a change in the rest
# alone is not written. The edit adds the rest as a detail line only when the row's old title held
# it, a ", " that no title upsert_split gives has (a row filed before titles were cut), so refreshes
# never pile up lines. An add runs only for a key with no open row, and passes its cause and key
# (`ptask add --cause --key`), so the writer takes no other key's row for its near twin (ar-4296: two
# alerts on one label, or one alert on two hosts, were twins, and the second had no row for days); an
# exit 3 with the owning item's line on stdout is a live queue item that owns the red's cause
# (`agent-queue owner-check`, ar-9810): said, counted in UPSERT_OWNED and no write. Any other exit 3
# is a red with no row, and no item, since triage_promote queues its cause's row: a failed write,
# never filed. A key with no open row but one with its cause closed in the board
# feed's window (upsert_closed) has that row reopened and its text refreshed, never a new row: a
# cause that is red again is the same work (alertmanager-fleet was filed 27 times in 7 days,
# 2026-11-18); the reopen's own `reopened:` stamp is the trip's history, so it writes no detail line
# of its own. A row whose condition cleared is triage_retire's. Every row is #size/s. A key
# upsert_split finds no title for, or too long for a cause, is a failed write. A reopen that fails is
# said and the key is filed as a new row, and a row whose add or edit fails is said and skipped, so
# one stuck row never stops the pass (ar-4064: one failed add skipped every red fix promotion after
# it). An add the board's daily cap refuses (exit 6) is said, counted in UPSERT_CAPPED and tried again
# next pass; a firing alert's row and a red marked urgent pass the cap.
# Each write names its row by id (a caused row always has one): the key's row is its first open row
# with its cause. A twin a race left open on the cause (ar-5690) is dropped as a dup of that row, its
# children moving under it; a twin being done is left and said.
# Leaves the counts in UPSERT_ADDED, UPSERT_EDITED, UPSERT_REOPENED, UPSERT_DROPPED, UPSERT_CAPPED and
# UPSERT_OWNED and the failed keys in UPSERT_FAILED, which upsert_report reports FAILED, so every
# caller ends with upsert_report;
# status 1 only when the board cannot be read, 2 when the upsert lock stays held (nothing is written).
# The read of the board and the writes after it are one section under BENCH_UPSERT_LOCK: the timed
# runner and every dispatch pass run triage, and two of them reading before either added filed the
# same key twice, then dropped one as a dup (2026-11-25: 45 same-day dup drops of check rows, ar-6078).
board_upsert() {
  local board closed bare tag human p c text pri more m why have hid twin id rc out added=0 edited=0 reopened=0 dropped=0 capped=0 owned=0 failed=() twins=() detail=() split mem=() sym=()
  upsert_zero
  upsert_lock_take || { say "$UPSERT_LOCK_WHY"; report_outcome FAILED "$UPSERT_LOCK_WHY"; return 2; }
  board=$(board_key_rows "$KPI_BOARD") || { upsert_lock_drop; report_outcome FAILED "$KPI_BOARD agent board unreadable"; return 1; }
  closed=$(upsert_closed); bare=$(upsert_unreasoned)
  human=$(board_key_rows "$KPI_BOARD" --sheet 2>/dev/null) || { human=; say "$KPI_BOARD human sheet unreadable: a row started there is not skipped this pass"; }
  while IFS=$'\t' read -r p text pri _ more; do
    mapfile -t mem < <(upsert_lead "$board" "$closed" "$p" "$text" "$more")
    p=${mem[0]%%$'\t'*} text=${mem[0]#*$'\t'} sym=(); for m in "${mem[@]:1}"; do sym+=(--detail "${m#*$'\t'}"); done
    split=$(upsert_split "$p" "$text") || { say "$p: notes gave no title of the board's length that keeps its key, so it has no row"; failed+=("$p"); continue; }
    text=${split%%$'\t'*} split=${split#*$'\t'}; detail=(${split:+--detail "$split"}); row_size_default text
    c=$(key_cause "$p") || { say "$p: its key is longer than a cause notes takes, so it has no row"; failed+=("$p"); continue; }
    mapfile -t twins < <(upsert_twins "$board" "${mem[@]%%$'\t'*}")
    have=; hid=
    [ ${#twins[@]} -eq 0 ] || { hid=${twins[0]%%$'\t'*}; have=${twins[0]#*$'\t'*$'\t'}; }
    for twin in "${twins[@]:1}"; do
      id=${twin%%$'\t'*}
      if [[ "$twin" == *$'\t'doing$'\t'* ]]; then
        say "$p: open twin $id of $hid left for triage"
      elif $BENCH_NOTES_CMD ptask "$KPI_BOARD" --owner agent drop "$id" --dup "$hid" >/dev/null; then
        dropped=$((dropped + 1))
      else
        say "could not drop $id, a twin of $hid for $p"; failed+=("$p")
      fi
    done
    # A key a person has started on the human sheet is theirs: an agent row filed here would make triage_twins
    # drop the row they are working (an open sheet copy with no agent row is a stray it drops, ar-6265).
    if [ -z "$have" ] && awk -F'\t' -v c="$c" -v w="$TRIAGE_WRITER" '$4 ~ /^[ \t]*- \[\/\]/ && $5 == c && $6 == w { f = 1 } END { exit !f }' <<<"$human"; then
      say "$p: started on the human sheet, left there"; continue
    fi
    id=; [ -n "$have" ] || id=$(awk -F'\t' -v c="$c" -v w="$TRIAGE_WRITER" '$2 == c && $3 == w { print $1; exit }' <<<"$closed")
    if [ -n "$id" ]; then
      if $BENCH_NOTES_CMD ptask "$KPI_BOARD" reopen "$id" --why "fleet-bench: $p red again" >/dev/null; then
        if $BENCH_NOTES_CMD ptask "$KPI_BOARD" --owner agent edit "$id" --text "$text$(upsert_reason "$p" "$id" "$bare")" "${detail[@]}" "${sym[@]}" >/dev/null; then
          reopened=$((reopened + 1))
        else
          say "edit failed for reopened $p ($id)"; failed+=("$p")
        fi
        continue
      fi
      say "could not reopen $id for $p: filing a new row"
    fi
    if [ -z "$have" ]; then
      rc=0 why=$(upsert_why "$p" "$pri")
      out=$(AGENTCTL_NAME="$TRIAGE_WRITER" $BENCH_NOTES_CMD ptask "$KPI_BOARD" --owner agent add "$text $pri" "${detail[@]}" "${sym[@]}" ${why:+--why "$why"} --origin "$TRIAGE_WRITER" --cause "$c" --key "$p") || rc=$?
      case $rc in
        0) added=$((added + 1)) ;;
        3) if upsert_owned "$p" "$out"; then owned=$((owned + 1)); else failed+=("$p"); fi ;;
        # Any board refusal (exit 6): the red waits for a later pass, and is no failure.
        6) say "$p: the board's daily cap holds this row; the next pass tries it again"; capped=$((capped + 1)) ;;
        4) say_outbox "$p" "$out" ;;
        *) say "add failed for $p"; failed+=("$p") ;;
      esac
    # a row someone retitled keeps their title: it is still this cause's row, and takes only new symptoms
    elif [[ "$have" == "${p,,}"* ]] && { tag=$(upsert_reason "$p" "$hid" "$bare") && [ -n "$tag" ] || [ "$(sed -E 's/ #why\/[a-z-]+//' <<<"$have")" != "${text,,}" ]; }; then   # a kept row's reason is no change
      [[ "$have" == *", "* ]] || detail=()   # a title upsert_split gave holds no ", ", so this row's rest is on its detail line
      upsert_edit "$hid" "$p" --text "$text$tag" "${detail[@]}" "${sym[@]}"; case $? in 0) edited=$((edited + 1)) ;; 1) failed+=("$p") ;; esac
    elif [ ${#sym[@]} -gt 0 ]; then
      upsert_edit "$hid" "$p" "${sym[@]}"; case $? in 0) edited=$((edited + 1)) ;; 1) failed+=("$p") ;; esac
    fi
  done <<<"$1"
  upsert_lock_drop
  UPSERT_ADDED=$added; UPSERT_EDITED=$edited; UPSERT_REOPENED=$reopened; UPSERT_DROPPED=$dropped; UPSERT_CAPPED=$capped; UPSERT_OWNED=$owned
  UPSERT_FAILED=$(IFS=';'; echo "${failed[*]}")
}

# upsert_lead <board> <closed> <key> <text> <members> -> a cause group's members (triage_group), one "key TAB
# text" a line, its lead first: the first member whose cause has an open fleet-bench row, else the first an open
# row records as a member (key_rows: its lead recovered, ar-9866), else the first with a
# closed one upsert_closed lists, else <key>, the fault. The member that holds the row leads, so the group stays
# on that row when a pass's first member changes (a unit that failed before its runner did).
upsert_lead() {
  local m c pick='' rest=() members=("$3"$'\t'"$4")
  [ -n "$5" ] || { printf '%s\n' "${members[0]}"; return 0; }   # a row of no group leads itself
  IFS=$'\037' read -ra rest <<<"$5"
  for m in "${rest[@]}"; do members+=("${m/$'\036'/$'\t'}"); done
  for m in "${members[@]}"; do
    c=$(key_cause "${m%%$'\t'*}") || continue
    awk -F'\t' -v c="$c" -v w="$TRIAGE_WRITER" '$5 == c && $6 == w { f = 1 } END { exit !f }' <<<"$1" && { pick=$m; break; }
  done
  [ -n "$pick" ] || for m in "${members[@]}"; do
    [ -z "$(key_rows "$1" "${m%%$'\t'*}")" ] || { pick=$m; break; }
  done
  [ -n "$pick" ] || for m in "${members[@]}"; do
    c=$(key_cause "${m%%$'\t'*}") || continue
    awk -F'\t' -v c="$c" -v w="$TRIAGE_WRITER" '$2 == c && $3 == w { f = 1 } END { exit !f }' <<<"$2" && { pick=$m; break; }
  done
  [ -n "$pick" ] || pick=${members[0]}
  printf '%s\n' "$pick"
  for m in "${members[@]}"; do [ "${m%%$'\t'*}" = "${pick%%$'\t'*}" ] || printf '%s\n' "$m"; done
}

# upsert_twins <board> <key>... -> each open fleet-bench row with a key's cause, "id TAB doing TAB lowercased
# text", board order within a cause: the lead's (the first key) first, then each other member's, its cause's
# rows from before the group was one row. A row is listed once, so the lead's row is never its own twin.
upsert_twins() {
  local k
  for k in "${@:2}"; do
    key_rows "$1" "$k" | awk -F'\t' 'match($4, /<!-- id:[^ ]+/) {
      print substr($4, RSTART + 8, RLENGTH - 8) "\t" ($4 ~ /^[ \t]*- \[\/\]/ ? "doing" : "") "\t" $3 }'
  done | awk '!s[$0]++'
}

# key_rows <board> <key> -> the open fleet-bench rows of <board> (board_key_rows lines) that are <key>'s, board
# order: the rows its cause marks, else (none marked) a row that records it as a member of the cause group it
# holds (member_ids), so a key with a row of its own never resolves to an older group row. Why: a group's row is marked by the member that led it when filed; once that lead recovers,
# the members still live find the row by its detail lines, not by a marker of their own (ar-9866).
key_rows() {
  local c
  c=$(key_cause "$2") || return 0
  awk -F'\t' -v c="$c" -v w="$TRIAGE_WRITER" -v ids="$(member_ids "$2")" '$6 != w { next } $5 == c { own[++o] = $0; next }
    match($4, /<!-- id:[^ ]+/) && index(ids, " " substr($4, RSTART + 8, RLENGTH - 8) " ") { mem[++m] = $0 }
    END { if (o) for (i = 1; i <= o; i++) print own[i]; else for (i = 1; i <= m; i++) print mem[i] }' <<<"$1"
}

# member_ids <key> -> " <id> ... ", the rows board_members read <key> off as a group member ("  " when none).
member_ids() {
  awk -F'\t' -v k="${1,,}" 'BEGIN { printf " " } $2 == k { printf "%s ", $1 } END { printf " " }' <<<"${TRIAGE_MEMBERS:-}"
}

# board_members <board rows> -> "id TAB key" for each detail line of an open fleet-bench row that opens with a
# key (BOARD_KEY_ERE, lowercased, its trailing space cut as the pass's keys have none): the other members of
# the cause group the row holds, which board_upsert writes on it as detail lines. One `notes board --json --id`
# read; fails when it does, so a caller keeps what it cannot read.
board_members() {
  local -a ids=()
  mapfile -t ids < <(awk -F'\t' -v w="$TRIAGE_WRITER" '$6 == w && match($4, /<!-- id:[^ ]+/) { print "--id"; print substr($4, RSTART + 8, RLENGTH - 8) }' <<<"$1")
  [ "${#ids[@]}" -gt 0 ] || return 0
  $BENCH_NOTES_CMD board --json "${ids[@]}" 2>/dev/null </dev/null | jq -r --arg re "$BOARD_KEY_ERE" --arg tags "$BOARD_TAGS_ERE" \
    '.rows[] | .id as $id | (.details // [])[] | select(type == "string") | ascii_downcase | sub($tags; "") | match($re) | [$id, (.captures[0].string | sub(" +$"; ""))] | @tsv'
}

# upsert_edit <id> <key> <edit arg>... -> rc 0 when notes edited row <id>, 2 when it wrote nothing (it writes
# only a --detail the row does not hold yet, and says "already detailed" when it holds them all), 1 when the
# edit failed, said.
upsert_edit() {
  local out
  out=$($BENCH_NOTES_CMD ptask "$KPI_BOARD" --owner agent edit "$1" "${@:3}") || { say "edit failed for $2"; return 1; }
  [[ "$out" != 'already detailed'* ]] || return 2
}

# upsert_lock_take / upsert_lock_drop: the one process-wide lock on filing rows (BENCH_UPSERT_LOCK),
# held by board_upsert and triage_human around their read-then-add, so two triage runs (the timed
# runner and a dispatch pass) never both find a key missing and both file it. rc 1 when the lock is
# held past BENCH_UPSERT_LOCK_WAIT, 2 when it cannot be opened; UPSERT_LOCK_WHY says which. A caller
# never takes it twice (flock on a second descriptor of one file would wait on itself).
upsert_lock_take() {
  mkdir -p "${BENCH_UPSERT_LOCK%/*}" 2>/dev/null
  { exec {UPSERT_LOCK_FD}>>"$BENCH_UPSERT_LOCK"; } 2>/dev/null || { UPSERT_LOCK_WHY="cannot open the board upsert lock $BENCH_UPSERT_LOCK"; return 2; }
  flock -w "$BENCH_UPSERT_LOCK_WAIT" "$UPSERT_LOCK_FD" && return 0
  upsert_lock_drop
  UPSERT_LOCK_WHY="board upsert lock $BENCH_UPSERT_LOCK held for ${BENCH_UPSERT_LOCK_WAIT}s by another filer"
  return 1
}

upsert_lock_drop() { [ -z "${UPSERT_LOCK_FD:-}" ] || exec {UPSERT_LOCK_FD}>&-; UPSERT_LOCK_FD=; }

# upsert_owned <key> <stdout of a refused add>: says why the add of <key> exited 3 and succeeds when a
# live queue item owns its cause (the door printed that item's line, ar-9810); a refusal that printed
# nothing is a near twin of another open row, so the red has no row (ar-4296) and it fails.
upsert_owned() {
  if [ -n "$2" ]; then
    say "$1: live item $(cut -f2 <<<"$2") owns its cause, so no new row"
  else
    say "$1: the board took it for a twin of another open row, so it has no row"; return 1
  fi
}

# upsert_zero: the counts board_upsert leaves, all zero: a pass that writes nothing reports them.
upsert_zero() { UPSERT_ADDED=0; UPSERT_EDITED=0; UPSERT_REOPENED=0; UPSERT_DROPPED=0; UPSERT_CAPPED=0; UPSERT_OWNED=0; UPSERT_FAILED=; }

# upsert_report <rows> [more]: the one line and the outcome after board_upsert; NOOP when it wrote
# nothing, FAILED and status 1 when a row's write failed (UPSERT_FAILED). A failure is the last line,
# since fleet-dispatch's triage_pass names a failed triage by its last line (ar-5583).
upsert_report() {
  local did="$UPSERT_ADDED added, $UPSERT_EDITED refreshed"
  [ "${UPSERT_REOPENED:-0}" -eq 0 ] || did+=", $UPSERT_REOPENED reopened"
  [ "${UPSERT_DROPPED:-0}" -eq 0 ] || did+=", $UPSERT_DROPPED twins dropped"
  [ "${UPSERT_CAPPED:-0}" -eq 0 ] || did+=", $UPSERT_CAPPED held by the board's daily cap"
  [ "$UPSERT_OWNED" -eq 0 ] || did+=", $UPSERT_OWNED owned already"
  did+="${2:+, $2}"
  say "$(grep -c . <<<"$1") rows due: $did"
  if [ -n "${UPSERT_FAILED:-}" ]; then
    say "board write failed for $UPSERT_FAILED"
    report_outcome FAILED "board write failed for $UPSERT_FAILED; $did"
    return 1
  elif [ $((UPSERT_ADDED + UPSERT_EDITED + ${UPSERT_REOPENED:-0} + ${UPSERT_DROPPED:-0})) -eq 0 ] && [ -z "${2:-}" ]; then
    if [ $((${UPSERT_CAPPED:-0} + UPSERT_OWNED)) -eq 0 ]; then report_outcome NOOP "every row already current"; else report_outcome NOOP "$did"; fi
  else
    report_outcome WORKED "$did"
  fi
}

# triage_reset_gone <dry> -> each failed user unit with nothing left to fix that it ran reset-failed
# on, or would on a dry run, one a line: one whose unit file is gone (LoadState not-found: retired
# while failed), or a hand `systemd-run` service left failed (Transient=yes, auto-named run-u<N> or
# named with --unit like hd-proof-ucp-3449: every fleet caller of a systemd-run service, in the
# public or the private repo (agent-notify), passes --collect, so only a one-off job a session or the
# human started keeps its failed state, and its red is that job's caller's, ar-6975). A failed scope
# is filed: one fails
# 'resources' when a stop kills its systemd-run before the manager attaches it, and the callers whose
# work a later run repeats (store-sync, fleet-dispatch pull_one) pass --collect for that (ar-6516), so a failed
# scope is a start nothing repeats (ask-resume, fleet-shepherd). A detached hand job's failure
# is dropped on purpose: its owner reads it in the journal, which reset-failed keeps
# (`journalctl --user -u <unit>`). Only the failed state systemd keeps is left, so triage clears it
# rather than filing a row; a reset that fails is not printed, so triage_rows files it, with
# the reset why as its suffix. Each reset is said with its Result and why.
triage_reset_gone() {
  local u res why
  failed_units | bench_store triage-unit-gone | while IFS=$'\t' read -r u res why; do
    if [ "$1" = 1 ] || $TRIAGE_SYSTEMCTL --user reset-failed "$u" >/dev/null 2>&1; then
      say "reset: $u failed: $res, $why$([ "$1" = 1 ] && echo '; dry run, not reset')"
      printf '%s\n' "$u"
    else
      say "reset: could not reset-failed $u"
    fi
  done
}

# log_recent -> "runner <name>" for each runner with BENCH_GUARD_RECUR or more readable runs in the
# window, and the row key of each signature any of a runner's newest BENCH_GUARD_RECUR readable runs
# logged, lowercased as board keys are. A log row is recovered when its runner is listed and its key
# is not: the error is gone from as many newest runs as filing needs to see it. rc 1 when unread.
log_recent() { log_lines | bench_store triage-log-recent --recur "$BENCH_GUARD_RECUR"; }

# triage_filed <rows> -> the rows for the agent board: every one triage_queues, and an unrouted or
# script row; triage_queues takes a tripped watch on an alert or owned route, so it has a row its item works. Any
# other alert, owned or human red takes no agent row: dispatch would read an open one as work.
# An alert route's cause whose recorded ask stands (triage_ask_stands) takes none either, so its closed row is
# not reopened: the ask owns the trip, as it does in triage_promote. A row still open is the item's that
# recorded the ask, closed when it lands. An unreadable queue reads as no ask, so the row is filed.
# Why: source-pace's row reopened on a trip after ask dQF5Hu and was started by hand (ar-6100, 2026-11-30).
# An owned route's cause with an item closed ok this trip (read from the trip, trip_items) takes none either:
# that close is the trip's owner (cause_tries) and the owner row does the work; a row still open is that item's,
# closed with it. Why: mkt-costs-stale's row was reopened 16 minutes after each ok close and dispatch started
# it again, until mkt-27 (ar-6326, 2026-12-05).
triage_filed() {
  local line key route cause items='' looked=0 ask standing=' ' trip citems
  while IFS= read -r line; do
    IFS=$'\t' read -r key _ _ route cause _ <<<"$line"
    case "$route" in - | script) ;; *) triage_queues "$key" "$route" || continue ;; esac
    if [[ "$route" == owned:?* ]]; then
      [ "$looked" = 1 ] || { looked=1; items=$(triage_items </dev/null); }
      trip=$(watch_trip "$key")
      if citems=$(trip_items "$items" "$trip" </dev/null) && jq -e --arg c " cause:$cause " --arg trip "$trip" \
          "$JQ_LIB$CAUSE_JQ"'cause_items | trip_tries | closed_ok' <<<"$citems" >/dev/null 2>&1; then
        say "triage: $cause (${key:0:60}) closed ok this trip, ${route#owned:} owns it: no row" >&2
        continue
      fi
    fi
    if [ "$route" = alert ]; then
      [[ "$standing" != *" $cause "* ]] || continue
      [ "$looked" = 1 ] || { looked=1; items=$(triage_items </dev/null); }
      if ask=$(triage_ask_stands "$items" "$cause"); then
        say "triage: $cause (${key:0:60}) stands on ask $ask: no row" >&2
        standing+="$cause "
        continue
      fi
    fi
    printf '%s\n' "$line"
  done <<<"$1"
}

# triage_group <routed rows> -> one board_upsert line a cause: key TAB text TAB priority TAB route TAB members. Rows that
# share a route cause (column 5; "-" is none) are one fault, so one row: the first row leads (a fault comes before
# its symptoms in a pass), the priority is the group's highest, the route the lead's, and members holds each other row as key \036 text,
# joined by \037. Why: a gc unit failure and the gc runner failure it caused were two rows and two fixes for one
# fault (ar-9809); the liveness hold and watch rows were merged by a special case for the same reason.
triage_group() {
  awk -F'\t' '
    function rank(p) { return p == "#urgent" ? 4 : p == "#high" ? 3 : p == "#normal" ? 2 : p == "#low" ? 1 : 0 }
    { g = ($5 == "-" || $5 == "") ? "\001" NR : $5
      if (!(g in lead)) { order[++n] = g; lead[g] = $1 "\t" $2; pri[g] = $3; route[g] = $4; more[g] = ""; next }
      more[g] = more[g] (more[g] == "" ? "" : "\037") $1 "\036" $2
      if (rank($3) > rank(pri[g])) pri[g] = $3 }
    END { for (i = 1; i <= n; i++) { g = order[i]; print lead[g] "\t" pri[g] "\t" route[g] "\t" more[g] } }' <<<"$1"
}

# key_row_id <rows> <key> -> the id of the open row fleet-bench filed with the key's cause, in board_key_rows
# output (either owner); fails when there is none. A row is its key's by its marker, whatever its title says.
key_row_id() {
  local c
  c=$(key_cause "$2") || return 1
  awk -F'\t' -v c="$c" -v w="$TRIAGE_WRITER" '$5 == c && $6 == w && match($4, /<!-- id:[^ ]+/) { print substr($4, RSTART + 8, RLENGTH - 8); f = 1; exit }
    END { exit !f }' <<<"$1"
}

# triage_twins <rows> <filed keys>: a row lives in exactly one lane, the one its route names (triage is the
# one writer of a keyed row's lane: fleet-dispatch gives such a row no exit, bench_keyed), so once the new
# lane holds it the old lane's twin on the KPI_BOARD sheet is dropped, with the reason in its marker. A
# human route's agent-board twin goes first; then each filed key's sheet twin. Read from every pass, so a
# twin left by an earlier route or a drop that failed is retried. A sheet row is a twin only while the
# agent board holds its key open: a key whose agent add the daily cap held keeps its sheet row until the
# add lands (ar-6265). Closing a twin is the only write.
triage_twins() {
  local key route sheet have agent kpi id
  agent=$(board_key_rows "$KPI_BOARD" 2>/dev/null </dev/null) || return 0
  while IFS=$'\t' read -r key _ _ route _; do
    [ -n "$key" ] || continue
    case "$route" in human:?*) ;; *) continue ;; esac
    sheet=${route#human:}
    have=$(board_key_rows "$sheet" --sheet 2>/dev/null </dev/null) || continue
    key_row_id "$have" "$key" >/dev/null && id=$(key_row_id "$agent" "$key") || continue
    $BENCH_NOTES_CMD ptask "$KPI_BOARD" --owner agent drop "$id" --why "moved to the $sheet sheet" >/dev/null 2>&1 </dev/null \
      || say "twin: could not drop the agent row for $key"
  done <<<"$1"
  [ -n "$2" ] || return 0
  kpi=$(board_key_rows "$KPI_BOARD" --sheet 2>/dev/null </dev/null) || return 0
  while IFS= read -r key; do
    [ -n "$key" ] || continue
    id=$(key_row_id "$kpi" "$key") && key_row_id "$agent" "$key" >/dev/null || continue
    $BENCH_NOTES_CMD ptask "$KPI_BOARD" drop "$id" --why "moved to the agent board" >/dev/null 2>&1 </dev/null \
      || say "twin: could not drop the sheet row for $key"
  done <<<"$2"
}

# triage_human <rows>: a human route's row on that sheet, filed with its key's cause, paged once, the day
# it lands. A row filed before rows carried a cause is its twin by title in notes (exit 3), so no page. The page
# is keyed by the row, so a row closed and filed again within agent-notify's dedupe window
# (a watch that trips, clears and trips) does not page again: up to 6 pages a row on 2026-11-18.
triage_human() {
  local key text pri route sheet have why rc c n=0
  grep -q $'\thuman:' <<<"$1" || { echo 0; return 0; }
  upsert_lock_take || { say "triage: $UPSERT_LOCK_WHY: the human sheet rows wait for the next pass"; echo 0; return 0; }
  while IFS=$'\t' read -r key text pri route _; do
    case "$route" in human:?*) sheet=${route#human:} ;; *) continue ;; esac
    have=$(board_key_rows "$sheet" --sheet 2>/dev/null) || continue
    key_row_id "$have" "$key" >/dev/null && continue
    c=$(key_cause "$key") || { say "$key: its key is longer than a cause notes takes, so it has no row"; continue; }
    row_size_default text
    why=$(upsert_why "$key" "$pri")
    rc=0; $BENCH_NOTES_CMD ptask "$sheet" add "$text $pri" ${why:+--why "$why"} --origin "$TRIAGE_WRITER" --cause "$c" >/dev/null 2>&1 || rc=$?
    # 4: the row waits in the outbox for inbox-triage; the human is still paged, since the red needs them now.
    case "$rc" in 0 | 4) ;; *) continue ;; esac
    $TRIAGE_NOTIFY_CMD -t 'Needs you' -d "needs:$sheet:$key" "$sheet sheet: $key" >/dev/null 2>&1
    n=$((n + 1))
  done <<<"$1"
  upsert_lock_drop
  echo "$n"
}

cause_tries() {
  local owned=false
  case "${4:-}" in alert | owned:?*) owned=true ;; esac
  # bounded: a number, flag or timestamp; a numeric setting; a number or flag with a null or zero default
  jq --arg c " cause:$2 " --arg trip "${3:-}" --slurpfile owned <(printf '%s\n' "$owned") --argjson now "$(now)" \
    --argjson after "$TRIAGE_WATCH_AFTER" --argjson most "$TRIAGE_PROVES_MAX" --argjson verdict "${5:-0}" \
    "$JQ_LIB$CAUSE_JQ"'def settles: ((.finished | ep) // 0) as $f | [$f + $after, ([(.proves_at | ep) // 0, $f + $most] | min)] | max;
    def after_verdict: ((.finished | ep) // 0) as $f | $verdict > 0 and $f > $verdict and $f + $most >= $now;
    cause_items | trip_tries as $tries
    | if any(.[]; .state != "done"
                or (((.merged // "") != "" or (.status == "ok" and (.outcome // "") != "landed" and (.proves_at // "") != ""))
                    and (settles >= $now or after_verdict)))
         or ($owned[0] and ($tries | closed_ok))
      then -1 else ($tries | length) end' <<<"$1"
}

# watch_trip <key> -> the epoch a watch row's watch tripped at, on any route; nothing for any other
# row. 2026-11-20 (ar-4064): tries were counted over the whole window, so a watch that cleared and
# tripped again found its tries spent by an earlier trip, and 12 of 22 tripped watches had no owner.
# A watch that flaps gets TRIAGE_FIX_TRIES items and one escalation a trip by design (every trip has an owner, ar-1531);
# only a trip that outlasts its patience (the native watch reds, fleet src/bench/native/reds) is a red, which bounds how often that can be. On an alert route the
# owner of a later trip can be the ask an earlier trip's item recorded (triage_ask_stands), not a new item.
watch_trip() {
  local n
  n=$(key_watch "$1") || return 0
  watch_since "$n"
}

# runner_verdict_at <key> -> the epoch of the newest reading a runner or fix(logs) row rests on (the
# binary's triage-verdict-at, which says why); nothing for any other row, or when it cannot be read.
runner_verdict_at() {
  local sd
  [[ "$1" == 'fix(runner): '* || "$1" == 'fix(logs): '* ]] && proof_lib && sd=$(proof_state_dir) && [ -n "$sd" ] || return 0
  log_lines | bench_store triage-verdict-at --state-dir "$sd" --key "$1" || true
}

# cause_slugs <items> <cause> [trip] -> the slugs of the tries cause_tries counts, oldest first, comma-joined
cause_slugs() {
  jq -r --arg c " cause:$2 " --arg trip "${3:-}" "$JQ_LIB$CAUSE_JQ"'cause_items | trip_tries | sort_by((.queued | ep) // 0) | map(.slug) | join(",")' <<<"$1"
}

# cause_loop <items> <cause> <key> <trip>: triage_promote's loop rule for one tripped red. Sets the caller's
# backs to the closes it came back after when they make it a loop (cause_backs), else empty, and returns 0 to go
# on (a loop with no owner yet queues its cause item), 1 to queue nothing: its owner is live, its family got one
# queued this pass (the caller's owners, added once the promote succeeds, so a host whose row cannot be queued
# leaves the family to its next host), or its owner closed with the red back, which adds it to the caller's spent
# with its loop ask (triage_spent_ask). An owner that closed cancelled or failed did no root-cause pass, so the
# first one leaves room for one more owner; a second spends it too.
cause_loop() {
  local fam last ask
  fam=$(family_prefix "$3")
  backs=$(cause_backs "$1" "$2" "$4" "$3")
  [ "$(grep -c . <<<"$backs")" -ge "$TRIAGE_CAUSE_BACKS" ] || { backs=''; return 0; }
  if last=$(loop_owner "$1" "$2" "$3") && { [ "$(cut -f4 <<<"$last")" = ok ] || [ "$(cut -f5 <<<"$last")" -ge 2 ] || [ "$(cut -f2 <<<"$last")" != done ]; }; then
    [ "$(cut -f2 <<<"$last")" = done ] && [[ $'\n'"$spent" != *$'\n'"$2"$'\t'* ]] || return 1
    ask=$(triage_spent_ask "$2" "$3" "$(cut -f1 <<<"$backs" | paste -sd,)" "$1" '' \
      "$(cut -f1 <<<"$last")" "$(cut -f3 <<<"$last")" "$(grep -c . <<<"$backs")")
    spent+="$2"$'\t'"$3"$'\t'"$ask"$'\n'
    return 1
  fi
  # no owner yet: one for the family this pass, however many of its hosts fire
  [ -z "$fam" ] || [[ "$owners" != *$'\n'"$fam"$'\n'* ]] || return 1
}

# cause_final <items> <cause> [trip] -> the newest of the tries cause_tries counts that is tagged `final` (triage
# queues one once a cause's escalation did not hold), as `<slug> TAB <capability keys> TAB <what it found>`: the
# keys are each `capability: <key>` its note or cancel reason names (capabilities.md's form for a human-only
# action), space-joined, and what it found is that text on one line. Rc 1 when the cause has no final try.
cause_final() {
  jq -er --arg c " cause:$2 " --arg trip "${3:-}" "$JQ_LIB$CAUSE_JQ"'cause_items | trip_tries
    | map(select(tagged("final"))) | sort_by((.queued | ep) // 0) | last // empty
    | ([.note, .cancel_why] | map(select(. != null and . != "")) | join(" ")) as $f
    | [.slug, ([$f | scan("(?:^|[^A-Za-z0-9_-])capability: *([A-Za-z0-9-]+)") | .[0]] | join(" ")),
       ($f | gsub("[\t\n\r]+"; " ") | gsub("; "; ", "))] | @tsv' <<<"$1"
}

# family_prefix <key> -> the title prefix every item of a firing alert's family starts with
# (`check(alert): <name> `), so one alert on many hosts counts its closes as one red, as red_family asks
# once for them; nothing for any other key, whose cause tag is its family.
family_prefix() { [[ "$1" == 'check(alert): '* ]] || return 0; local w=${1#'check(alert): '}; printf 'check(alert): %s ' "${w%% *}"; }
# alerts_firing [all] -> each alert firing now (triage_alerts) as a JSON array of `<name> <id>`; null given all.
# FAMILY_JQ's family_items is the cause's items ($c) plus, given an alert's $key, the items of its alert name whose
# label is its own or one firing now ($firing), every label when $firing is null. An alert's other labels count
# only while they fire with it: one alert on many hosts at once is one red, as red_family asks once for them, but a
# cronjob or workload whose fix held is not a close this one came back after, and a host it fires on alone still
# loops on its own closes. Why: HomelabCronJobFailed and WorkloadMemoryOverRequest counted other cronjobs' and
# workloads' closes as loops, so each new label was spent behind an ask and sat unqueued for days (immich-scenery,
# convergence-check, alloy, portfolio-web, 2026-12-16 to 12-18, ar-10125).
alerts_firing() { if [ -n "${1:-}" ]; then echo null; else triage_alerts | jq -Rnc '[inputs | split("\t") | .[0] + " " + .[1]]'; fi; }
FAMILY_JQ='def alert_of: capture("^check\\(alert\\): (?<n>[^ ]+) (?<i>[^ ]+)") // null;
def family_items: ($key | alert_of) as $k | [.[] | select(((" " + (.tags // "") + " ") | contains($c)) or ($k != null
  and ((.title // .task // "") | alert_of as $m | $m != null and $m.n == $k.n and ($firing == null or $m.i == $k.i or ($firing | index(["\($m.n) \($m.i)"]) != null)))))];'

# cause_backs <items> <cause> <trip> [key [all]] -> the closes its red came back after: the family's items (FAMILY_JQ)
# that closed ok in the last TRIAGE_FIX_DAYS and finished before <trip>, oldest first, one `<slug> TAB <pr or ->
# TAB <finished>` line each, a merged fix by its PR and one that closed with no merge (the red cleared on its own, or a fix
# with no PR such as an ansible apply) by `-`. A PR several items record (one landing closing them all) is one fix, at its oldest. `triage --backs`
# prints them for a cause item's brief (fleet-dispatch cause_line), and triage_promote reads TRIAGE_CAUSE_BACKS
# of them as a loop. Counted over the window, not the trip, since each trip starts its tries again (watch_trip):
# a watch whose fixes kept merging and not holding got a fresh item every trip (fleet-liveness 12 and
# dotfiles-gate-budget 11 came-back fixes, 2026-11-27, ar-6018; fleet-bottleneck 9 and ConvergenceDrift 23
# items in the 7 days to 2026-12-07, when a close with no merge did not count and a cause item a day was allowed).
cause_backs() {
  # bounded: an epoch; one firing alert a line, tens
  jq -r --arg c " cause:$2 " --arg key "${4:-}" --argjson firing "$(alerts_firing "${5:-}")" --arg trip "$3" --argjson since "$(( $(now) - TRIAGE_FIX_DAYS * 86400 ))" \
    "$JQ_LIB$FAMILY_JQ"'family_items | map(((.finished | ep) // 0) as $f
      | select(.state == "done" and .status == "ok" and $f >= $since and $f < ($trip | tonumber)) | . + {f: $f})
    | sort_by(.f) | map(. + {fix: (if (.merged // "") != "" and (.pr // "") != "" then .pr else "-" end)})
    | reduce .[] as $i ([]; if $i.fix != "-" and any(.[]; .fix == $i.fix) then . else . + [$i] end)
    | .[] | [.slug, .fix, .finished] | @tsv' <<<"$1"
}

# loop_owner <items> <cause> [key] -> the newest item of the cause's family (FAMILY_JQ) tagged `cause` (the one
# item a looping red gets), as `<slug> TAB <state> TAB <what it found> TAB <status> TAB <how many the family has>`,
# what it found its note or cancel reason on one line; rc 1 when the family has none in <items>.
loop_owner() {
  # bounded: one firing alert a line, tens
  jq -er --arg c " cause:$2 " --arg key "${3:-}" --argjson firing "$(alerts_firing)" "$JQ_LIB$FAMILY_JQ"'family_items | map(select(tagged("cause")))
    | sort_by((.queued | ep) // 0) | length as $n | last // empty
    | [.slug, .state, ([.note, .cancel_why] | map(select(. != null and . != "")) | join(" ") | gsub("[\t\n\r]+"; " ") | .[0:600]),
       (.status // ""), $n]
    | @tsv' <<<"$1"
}

# triage_items [from] -> the queue items since <from> (an epoch; the last TRIAGE_FIX_DAYS) as one array; rc 1 when unreadable
triage_items() {
  bench_read $TRIAGE_ITEMS_CMD --since "$(date -d "@${1:-$(( $(now) - TRIAGE_FIX_DAYS * 86400 ))}" +%F)" 2>/dev/null | jq -cs .
}

# trip_items <items> <trip> -> the items an alert or owned route counts its trip's owner in: <items> (the
# TRIAGE_FIX_DAYS window), or the queue read from <trip> when the trip is older than that; rc 1 when that read fails.
trip_items() {
  if [ -n "$2" ] && [ "$2" -lt "$(( $(now) - TRIAGE_FIX_DAYS * 86400 ))" ]; then triage_items "$2"
  else printf '%s\n' "$1"; fi
}

# triage_kind <key> -> " watch" for a tripped watch's own red, which triage tags `watch` (below), and " alert"
# for one firing alert's red, tagged `alert`: both are outside the daily cap, bounded by what is red (a
# watch, an alert), and only a watch's starts ahead of the other reds (fleet-dispatch pass_order). Nothing for any other red.
triage_kind() { if key_watch "$1" >/dev/null; then echo ' watch'; elif [[ "$1" == 'check(alert): '* ]]; then echo ' alert'; fi; }

# triage_promote <rows> -> how many rows triage_queues were queued as red fixes. A red fix runs and
# merges itself at any hour (policy.md Tier-3 gate), so each guard here keeps that from running away: a
# promote hold (TRIAGE_HOLD_CMD) or an unreadable queue queues nothing, TRIAGE_FIX_CAP bounds the day's other reds, an
# item in hand stands for its cause (cause_tries), and a cause gets at most TRIAGE_FIX_TRIES items and one escalation in
# the window, a watch's in its current trip. A tripped watch's item is tagged `watch` and is outside the cap: each watch is one cause,
# so the watches bound it, and fleet-dispatch starts each ahead of the other reds.
# A row a closed try left started that no live item holds (row_in_hand) is promoted with --restart, and a
# promote that refuses is said with its reason (ar-4654).
# A later try is tagged `retry:<earlier slugs>` so its session starts from what did not hold. Once its
# TRIAGE_FIX_TRIES did not hold, a cause gets one escalation: an item tagged `escalate`, pinned to
# TRIAGE_ESCALATE_MODEL, whose brief is fix-red's root-cause pass. When that did not hold either it gets
# one last item, tagged `final` and pinned the same way, whose brief carries what each earlier item found
# (fleet-dispatch final_line). Only once that closed with the red still here is the cause spent: it stays
# on its agent row, counted by the reds_spent KPI, and gets an ask only when the final item named a
# human-only action (`capability: <key>`, cause_final), so Needs you holds a red only for a step an agent
# cannot take (ask UfRZaR, 2026-11-20, "needs me should only be what needs me"; ask j3Ukdl, 2026-11-30:
# "what should the next fix do?" is an agent's question). An alert route's cause whose ask still stands
# (triage_ask_stands) queues nothing: that ask owns the trip.
# A tripped watch or firing alert whose red came back after TRIAGE_CAUSE_BACKS or more closes of its family in
# the window (cause_backs) is a loop, and a loop gets one owner, never an item a trip: one item tagged `cause`,
# pinned to TRIAGE_ESCALATE_MODEL, its retry: naming those items, its brief (fleet-dispatch cause_line) every
# close with its PR. While it is open it stands for the whole family (an alert's other hosts firing with it). Once it closed
# and the red is back, the cause is spent at once and asks the human one question (triage_spent_ask's loop ask):
# a red that returns after every fix and a root-cause pass has a bound, window or cause no fix reaches. The
# window rolls, so a cause quiet for TRIAGE_FIX_DAYS starts from nothing. Not on an alert or owned route, whose
# owner is its ask or its row. Why: an owner allowed once a trip, as long as the last held a day, gave
# fleet-bottleneck 9 merged "fixes" and ConvergenceDrift 23 items in the 7 days to 2026-12-07 (the human:
# "it triggers a loop of tasks and the reds never get fixed").
triage_promote() {
  local board key raw route cause tags items citems used trip tries more kind n=0 capped=0 seen=' ' model backs restart err ask standing=' ' final last hkey
  $TRIAGE_HOLD_CMD >/dev/null 2>&1 || { echo 0; return 0; }
  items=$(triage_items) || { echo 0; return 0; }
  used=$(jq --arg d "$(date -u -d "@$(now)" +%F)" \
    "$JQ_LIB"'[.[] | select(tagged("red") and (tagged("watch") | not) and (tagged("alert") | not) and (.queued // "" | startswith($d)))] | length' <<<"$items")
  board=$(board_key_rows "$KPI_BOARD") || { echo 0; return 0; }
  local spent='' owners=$'\n'
  while IFS=$'\t' read -r key _ _ route cause tags; do
    triage_queues "$key" "$route" || continue
    kind=$(triage_kind "$key")
    if [ "$route" = alert ]; then
      [[ "$standing" != *" $cause "* ]] || continue
      if ask=$(triage_ask_stands "$items" "$cause"); then
        say "triage: $cause (${key:0:60}) stands on ask $ask: no item"
        standing+="$cause "
        continue
      fi
    fi
    trip=$(watch_trip "$key")
    # an alert counts its tries from its firing; with no firing start it gets no item, since counting over
    # the window spends it on earlier firings' fixes and asks the human (alert_trip)
    if [[ "$key" == 'check(alert): '* ]]; then
      trip=$(alert_trip "$key")
      [ -n "$trip" ] || { say "triage: $cause (${key:0:60}) has no firing start in $TRIAGE_ALERT_WATCH's evidence: no item"; continue; }
    fi
    # An alert or owned route's trip stands on an item closed ok since it, however long ago (cause_tries), so
    # a trip older than the window reads the cause's items from the trip: ar-2692 closed ok on mkt-costs-stale's
    # owned:mkt-27 trip 2026-11-22, aged out of the 7-day window, and the red was filed again (ar-6326).
    citems=$items
    case "$route" in alert | owned:?*)
      citems=$(trip_items "$items" "$trip") || { say "triage: $cause (${key:0:60}) cannot read the queue since its trip: no item"; continue; } ;;
    esac
    tries=$(cause_tries "$citems" "$cause" "$trip" "$route" "$(runner_verdict_at "$key")")
    # Spent is counted before the day's cap, which says nothing about a cause's own tries; an
    # unreadable count is neither spent nor a try.
    [[ "$tries" =~ ^-?[0-9]+$ ]] || continue
    backs=''
    # an alert or owned route's merges were beside its red (cause_tries), so none came back
    case "$route" in alert | owned:?*) ;; *)
      if [ -n "$trip" ] && [ "$tries" -ge 0 ]; then cause_loop "$items" "$cause" "$key" "$trip" || continue; fi ;;
    esac
    final=''
    if [ "$tries" -gt "$TRIAGE_FIX_TRIES" ] && [ -z "$backs" ]; then
      # its escalation did not hold: one final item, then spent; a loop's one owner is its cause item instead.
      if last=$(cause_final "$citems" "$cause" "$trip"); then
        [[ $'\n'"$spent" != *$'\n'"$cause"$'\t'* ]] || continue   # one line a cause, however many rows it has
        hkey=$(triage_human_key "$(cut -f2 <<<"$last")") || hkey=''
        ask=$(triage_spent_ask "$cause" "$key" "$(cause_slugs "$citems" "$cause" "$trip")" "$items" "$hkey" "$(cut -f1 <<<"$last")" "$(cut -f3 <<<"$last")")
        spent+="$cause"$'\t'"$key"$'\t'"$ask"$'\n'
        continue
      fi
      final=1
    fi
    [ -n "$kind" ] || [ $((used + capped)) -lt "$TRIAGE_FIX_CAP" ] || continue
    [[ "$seen" != *" $cause "* ]] || continue
    seen+="$cause "
    [ "$tries" -ge 0 ] || continue
    more=''; [ "$tries" -eq 0 ] || more=" retry:$(cause_slugs "$citems" "$cause" "$trip")"
    model=(); [ "$tries" -lt "$TRIAGE_FIX_TRIES" ] || { more=" escalate$more"; model=(--model "$TRIAGE_ESCALATE_MODEL"); }
    [ -z "$backs" ] || { more=" cause retry:$(cut -f1 <<<"$backs" | awk '!s[$0]++' | paste -sd,)"; model=(--model "$TRIAGE_ESCALATE_MODEL"); }
    [ -z "$final" ] || { more=" final retry:$(cause_slugs "$citems" "$cause" "$trip")"; model=(--model "$TRIAGE_ESCALATE_MODEL"); }
    raw=$(group_line "$board" "$1" "$cause" "$key")
    # A row its own fix item (slug = its id) left started when it closed, with no live item behind it, is
    # queued again with --restart, as a todo one is (ar-4654): it waited 72h for the orphan pass. A row
    # started by hand has no such item and stays.
    restart=()
    case $raw in
      '- [ ]'*) ;;
      '- [/]'*) [[ $raw =~ id:([a-z]+-[0-9]+) ]] && jq -e --arg id "${BASH_REMATCH[1]}" 'any(.[]; .slug == $id and .state == "done")' <<<"$items" >/dev/null &&
        ! row_in_hand "$items" "$raw" || continue
        restart=(--restart) ;;
      *) say_rowless "$kind" "$raw" "$key"; continue ;;
    esac
    err=$($TRIAGE_PROMOTE_CMD --agent "${restart[@]}" --project "$KPI_BOARD" "${model[@]}" --tags "red$kind cause:$cause$more${tags:+ $tags}" --raw "$raw" 2>&1 >/dev/null) ||
      { say "triage: could not queue $key (${raw:0:5}): $(tail -n 1 <<<"$err")"; continue; }
    n=$((n + 1)); [ -n "$kind" ] || capped=$((capped + 1))
    [ -z "$backs" ] || owners+="$(family_prefix "$key")"$'\n'
  done <<<"$1"
  triage_spent_write "$spent" "$1"
  echo "$n"
}

# group_line <board> <rows> <cause> <key> -> the board line of the fleet-bench row <key>'s cause group is filed
# on: board_upsert files a group (triage_group) under whichever member's key held a row (upsert_lead), so each
# routed row of <cause> is tried in pass order, by its marker or as a member the row records (key_rows); a key of no cause ("-") is its own group. Prints nothing when
# no member has a row.
group_line() {
  local k l
  while IFS= read -r k; do
    l=$(key_rows "$1" "$k" | awk -F'\t' 'NR == 1 { print $4 }')
    [ -z "$l" ] || { printf '%s\n' "$l"; break; }
  done < <(if [ "$3" = - ]; then printf '%s\n' "$4"; else awk -F'\t' -v c="$3" '$5 == c { print $1 }' <<<"$2"; fi)
  return 0
}

# triage_ask_stands <items> <cause> -> the id of the ask the cause's newest item in <items> that recorded
# one names (`agent-queue set <slug> ask=<id>`, fix-red's alert route), rc 0 while it is pending or was
# answered under TRIAGE_FIX_DAYS ago, whatever the answer (the human decided; a trip that outlasts the
# decision is theirs to read); rc 1 otherwise, or when agent-ask cannot show it. <items> lists done items
# for TRIAGE_FIX_DAYS only, so an ask left pending longer gets one item a window, which records it again.
# An alert route's item
# exists to put the human's decision to them, so a later trip that finds it made only repeats it:
# source-pace tripped on, as the human chose (asks agERZ5, KntBiO "keep", 2026-11-21), and got an item a
# trip that closed in minutes finding the same answer (ar-3436, ar-4216; ar-4538).
triage_ask_stands() {
  local id ask st at
  id=$(jq -r --arg c " cause:$2 " --arg trip "" "$JQ_LIB$CAUSE_JQ"'cause_items | map(select((.ask // "") != ""))
    | sort_by((.queued | ep) // 0) | last | .ask // empty' <<<"$1" 2>/dev/null)
  [[ "$id" =~ ^[A-Za-z0-9]+$ ]] && ask=$($TRIAGE_ASK_CMD show "$id" 2>/dev/null) || return 1
  st=$(sed -n '/^status: /{s///p;q;}' <<<"$ask")
  if [ "$st" != pending ]; then
    [ "$st" = answered ] || return 1
    at=$(sed -n '/^answered_at: /{s///p;q;}' <<<"$ask")
    [ -n "$at" ] && at=$(date -d "$at" +%s 2>/dev/null) && [ $(( at + TRIAGE_FIX_DAYS * 86400 )) -gt "$(now)" ] || return 1
  fi
  printf '%s' "$id"
}

# triage_ask_held <agent-ask show output> <items> -> rc 0 while a returning cause's last ask holds it
# off the human: still pending, or cancelled by anyone but triage (TRIAGE_CANCEL_WHY) under
# TRIAGE_ASK_HOLD_SEC ago or while a queue item in <items> or an ask its reason names is still open.
# An answered ask holds nothing: its answer was tried, so a red back once more is a new question.
triage_ask_held() {
  local st at why tok words
  st=$(sed -n '/^status: /{s///p;q;}' <<<"$1")
  [ "$st" != pending ] || return 0
  [ "$st" = cancelled ] || return 1
  why=$(sed -n '/^closed_reason: /{s///p;q;}' <<<"$1")
  [ "$why" != "$TRIAGE_CANCEL_WHY" ] || return 1
  at=$(sed -n '/^closed_at: /{s///p;q;}' <<<"$1")
  # date -d '' reads as today's midnight, so a cancel with no stamp gets only the hold of its reason.
  [ -n "$at" ] && at=$(date -d "$at" +%s 2>/dev/null) && [ $(( $(now) - at )) -lt "$TRIAGE_ASK_HOLD_SEC" ] && return 0
  # A word with a hyphen (hc-1133, fix-ci-runner) is looked up as a slug in <items>, in one jq call; a
  # six-character word with a capital or a digit (mHHGUX) is asked of agent-ask, so a plain word costs
  # no call. A word missed here shortens the hold to TRIAGE_ASK_HOLD_SEC, never posts at once.
  words=$(grep -oE '[A-Za-z0-9]+(-[A-Za-z0-9]+)*' <<<"$why" | sort -u)
  jq -e --arg w "$words" '($w | split("\n") | map(select(contains("-")))) as $s
    | any(.[]; (.slug | IN($s[])) and .state != "done")' <<<"$2" >/dev/null 2>&1 && return 0
  for tok in $words; do
    [[ "$tok" =~ ^[A-Za-z0-9]{6}$ && "$tok" =~ [A-Z0-9] ]] || continue
    at=$($TRIAGE_ASK_CMD show "$tok" 2>/dev/null) || continue
    grep -qx 'status: pending' <<<"$at" && return 0
  done
  return 1
}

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

# alerts_readable -> 1 when the alert watch says what is firing: it is not paused and is OK (nothing
# fires) or TRIP with alerts listed; 0 for ERROR (Alertmanager unreachable), a pause, missing
# evidence, or a TRIAGE_ALERT_BLIND alert in the list (the series the others are built on are gone, so
# their absence says nothing), where an open check(alert) row stays rather than reading as recovered.
alerts_readable() {
  local s
  ! watch_paused "$TRIAGE_ALERT_WATCH" || { echo 0; return; }
  s=$(cat "$TRIAGE_WATCH_STATE/$TRIAGE_ALERT_WATCH.state" 2>/dev/null)
  [ "$s" != OK ] || { echo 1; return; }
  [ "$s" = TRIP ] || { echo 0; return; }
  triage_alerts | awk -F'\t' -v blind=" $TRIAGE_ALERT_BLIND " 'index(blind, " " $1 " ") { b = 1 } END { print (NR && !b) ? 1 : 0 }'
}

# alert_settled <key> -> rc 0 once passes have read this alert as gone for TRIAGE_ALERT_SETTLE; adds its line to
# triage_retire's $cleared. The first such reading comes from TRIAGE_ALERT_CLEAR_FILE, and is this pass when the
# file has none or its last one is TRIAGE_ALERT_SETTLE old (dispatch was paused or the lease was elsewhere: what
# happened between is unknown), so a close rests on three readings.
alert_settled() {
  local since
  since=$({ [ ! -s "$TRIAGE_ALERT_CLEAR_FILE" ] || cat "$TRIAGE_ALERT_CLEAR_FILE"; } |
    awk -F'\t' -v k="$1" -v t="$TRIAGE_T" -v s="$TRIAGE_ALERT_SETTLE" '$1 == k && t - $3 < s { e = $2 } END { print e ? e : t }')
  cleared+="$1"$'\t'"$since"$'\t'"$TRIAGE_T"$'\n'
  [ $((TRIAGE_T - since)) -ge "$TRIAGE_ALERT_SETTLE" ]
}

# alert_clear_write <lines: key TAB first read gone TAB last read gone> -> TRIAGE_ALERT_CLEAR_FILE holds just these
alert_clear_write() {
  local f=$TRIAGE_ALERT_CLEAR_FILE
  mkdir -p "$(dirname "$f")" && printf '%s' "$1" > "$f.$$" && mv "$f.$$" "$f" || { rm -f "$f.$$"; say "retire: could not write $f"; }
}

# row_in_hand <items json> <raw row> -> rc 0 when a live queue item (queued, running, review)
# holds the row its id names, when the row names no id, or when the items cannot be read. A `[/]` row
# held by none is orphaned: its item closed (ok with no PR, cancelled) and nothing works it, so triage
# treats it as a todo row (ar-4415, ar-4654: six such rows sat open on watches that read OK).
row_in_hand() {
  local rc
  [[ $2 =~ id:([a-z]+-[0-9]+) ]] || return 0
  jq -e --arg id "${BASH_REMATCH[1]}" 'any(.[]; .state != "done"
    and ((.row // "") | . == $id or endswith(":" + $id)))' <<<"$1" >/dev/null 2>&1
  rc=$?; [ "$rc" != 1 ]
}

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

# row_retire <dry> <scope> <row id> <key> -> closes one recovered row (dry: names it) and counts it in TRIAGE_RETIRED
row_retire() {
  if [ "$1" = 1 ]; then echo "retire: $4"
  elif ! $BENCH_NOTES_CMD ptask "$KPI_BOARD" ${2:+--owner "$2"} done "$3" --proof "run:fleet-bench-triage-$(date -d "@$TRIAGE_T" +%F)" >/dev/null; then
    say "retire: could not close $4"; return 0
  fi
  TRIAGE_RETIRED=$((TRIAGE_RETIRED + 1))
}

# triage_retire <dry> -> closes each check(watch), fix(hold), fix(logs), fix(unit), fix(runner) or check(red) row nobody works (todo, or an agent-board row started with no live item: row_in_hand) whose
# key left reds_live and whose cause group has no member left in it (group_live), so a recovered fault stops reading as a red; if it comes back, triage files it
# again. Only a reading that says "not red" closes a row. These stay open: every row when the queue or the
# board cannot be read, a watch whose probe could not run (ERROR), a log row log_recent does not read
# as recovered (its error in a newest run, too few runs, no ledger), every hold row when a repo's runs
# could not be read, every unit row when systemctl cannot list the failed units, every alert row unless the alert watch is read (alerts_readable)
# and its alert has been gone from it for TRIAGE_ALERT_SETTLE (alert_settled: an alert whose series vanished
# clears minutes before the alert that says so fires, ar-11297),
# a runner row unless its runner's last-outcome reads a verdict that is not FAILED or STALLED (runner_cleared: off
# its lease's holder a runner reads no row, which says nothing of it), every check(red) row when TRIAGE_RED_CMD
# failed, and a ci- hold whose
# merge has left the REDS_DAYS window hold_reds reads. A row
# that fails to close is said and tried again next pass: retiring never stops new reds being filed.
# Reads triage_snap's snapshot, and takes the pass's row keys (the cut -f1 of every row it built,
# its hold rows among them) rather than building them again. A row's key is read off its
# fleet-bench cause (cause_key) and the row closed by its id, so a row someone retitled still retires
# (ar-9808), on the human sheet as on the agent board. Leaves the count in
# TRIAGE_RETIRED.
triage_retire() {
  local dry=$1 scope t=$TRIAGE_T items=$TRIAGE_ITEMS live keys slugs raw cause origin row key recent logs_read=$TRIAGE_LOG_READ runner units_read=1 alerts_read n
  local sd verdicts='' cleared=''
  local merge='after cleanup merges? ([^ ]+) \('
  local marker_id='<!-- id:([^ ]+)'
  TRIAGE_RETIRED=0
  [ -d "$TRIAGE_WATCH_STATE" ] || return 0
  [ "$TRIAGE_BOARD_READ" = 1 ] || { say "retire: $KPI_BOARD agent board unreadable"; return 0; }
  [ "$TRIAGE_ITEMS_READ" = 1 ] || return 0
  [ "$logs_read" = 0 ] || recent=$(log_recent) || logs_read=0
  failed_units >/dev/null || units_read=0
  # a watch read that failed says nothing is live, so it would close every watch row still red
  keys=$(watch_keys TRIP && watch_keys ERROR) || { say "retire: cannot read the watch keys"; return 0; }
  live=$(printf '%s\n%s\n' "$2" "$keys" | tr '[:upper:]' '[:lower:]')
  slugs=$(jq -r '.[].slug' <<<"$items")
  alerts_read=$(alerts_readable)
  proof_lib && sd=$(proof_state_dir) && [ -n "$sd" ] && verdicts=$(runner_verdicts "$sd")
  while IFS=$'\t' read -r scope _ _ _ raw cause origin; do
    # a cause is a key's only when it reads back as itself: another fleet-bench cause of the same shape is not
    [ "$origin" = "$TRIAGE_WRITER" ] && key=$(cause_key "$cause") && [ "$(key_cause "$key")" = "$cause" ] && [[ $raw =~ $marker_id ]] || continue
    row=${BASH_REMATCH[1]}
    # only these kinds close on recovery; a lesson row is retro's (retro_retire)
    case $key in 'check(watch): '* | 'check(alert): '* | 'fix(hold): '* | 'fix(logs): '* | 'fix(unit): '* | 'fix(runner): '* | 'check(red): '*) ;; *) key_watch "$key" >/dev/null || continue ;; esac
    runner=; [[ $key =~ ^fix\(logs\):\ ([^ ]+) ]] && runner=${BASH_REMATCH[1]}
    [ "$scope" != - ] || scope=
    ! grep -qxF -- "$key" <<<"$live" || continue
    ! group_live "$row" "$live" || continue
    # a row: watch still red with no readable since has no key to keep its row by: it stays
    if n=$(key_watch "$key") && [ -z "$(watch_since "$n")" ]; then
      case $(cat "$TRIAGE_WATCH_STATE/$n.state" 2>/dev/null) in TRIP|ERROR) continue ;; esac
    fi
    # A started sheet row is the human's (or a hand session's), which no queue item tracks: it stays.
    [[ $raw == '- [ ]'* ]] || { [ -n "$scope" ] && [[ $raw == '- [/]'* ]] && ! row_in_hand "$items" "$raw"; } || continue
    [[ $key == 'check(alert): '* ]] && { [ "$alerts_read" = 0 ] || ! alert_settled "$key"; } && continue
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
    row_retire "$dry" "$scope" "$row" "$key"
  done <<<"$TRIAGE_BOARD"
  [ "$dry" = 1 ] || alert_clear_write "$cleared"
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
      # given a firing alert's key, the closes are its alert's on every host (alerts_firing all): a superset of those
      # triage counted, since the labels that fired with it may have cleared by the time its owner starts.
      [ -n "${2:-}" ] && [[ "${3:-}" =~ ^[0-9]+$ ]] || { say "usage: fleet-triage triage --backs <cause> <before epoch> [<watch> | <alert key>]"; return 2; }
      q=$(triage_items) || { say "triage --backs: cannot read the queue ($TRIAGE_ITEMS_CMD)"; return 1; }
      cause_backs "$q" "$2" "$3" "${4:-}" all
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
  local dry=$1 causes=$2 rows keys filed q h gone did extra key route tags keep=keep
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
  filed=$(triage_filed "$rows")
  # A held lock fails this pass's filing (upsert_report says so) but not the human sheet, twins or red fixes after it.
  if [ -n "$filed" ]; then
    board_upsert "$(triage_group "$filed")" || { [ $? = 2 ] || return 1; UPSERT_FAILED="$UPSERT_LOCK_WHY"; }
  else upsert_zero; fi
  h=$(triage_human "$rows")
  triage_twins "$rows" "$(cut -f1 <<<"$filed")"
  q=$(triage_promote "$rows")
  extra=$(printf '%s' "$([ "$q" -gt 0 ] && echo "$q queued as red fixes")${h:+$([ "$h" -gt 0 ] && echo " $h for the human")}${did:+ $did}" | sed 's/^ //')
  upsert_report "$rows" "$extra"
}
