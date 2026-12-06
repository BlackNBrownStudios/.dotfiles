# shellcheck shell=bash
# agent-queue lib/admission.sh: Intake admission and its guards: make_room and admit with their log (the admission verb), board and cap holds, overflow rows, the work-machine and client guards, and job admission.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# aq_cap -> the queue cap: AGENT_QUEUE_CAP (a test's, a hand run's), else the setting queue.cap
# (.local/src/docs/settings.md); 0 is no cap. Exit 1 when neither is a whole number: settings_get has named
# the fault, and each caller says what it does without a cap.
aq_cap() {
  local cap
  cap="${AGENT_QUEUE_CAP:-$(settings_get queue.cap)}"
  [[ "$cap" =~ ^[0-9]+$ ]] && { printf '%s\n' "$cap"; return 0; }
  [ -z "$cap" ] || echo "agent-queue: the queue cap '$cap' is not a whole number (AGENT_QUEUE_CAP, else settings get queue.cap)" >&2
  return 1
}

# admission_now <cap> [<held slugs JSON>] -> "<runnable> <cap>": the queued items that can start now, and the cap. An item held on its
# own after: or tags (hold_for) waits in the queue and counts once its hold clears, as dispatch starts it then.
# Deriving a hold asks gh, rbw and agent-ask for every queued item, which must not run under the exclusive lock
# (collect_rows, ar-2544, ar-3025): there the count reads headers alone (--rows) and leaves out the items
# admission_held found held before the lock ([] when not given: every queued item counts). An
# item queued since then counts, toward the cap; one whose hold clears in that gap stays out until the next add's
# count, an overshoot bounded by the holds that clear in the moments between the read and the lock.
admission_now() {
  local runnable
  if [ "${AQ_HELD-}" = excl ]; then
    runnable="$(snap_json --rows "[.[] | select(.slug as \$s | ${2:-[]} | index(\$s) | not)] | length" queued)" || return 1
  else
    runnable="$(snap_json '[.[] | select(.hold == null)] | length' queued)" || return 1
  fi
  printf '%s %s\n' "$runnable" "$1"
}

# admission_held -> a JSON array of the slugs of the queued items held now, for admission_now under the lock.
# Called before the lock (add_admit). With admission off it derives nothing, so no hold is probed. A lock
# timeout exits its subshell with LOCK_BUSY, which add_admit passes on, so a busy queue logs one miss per add;
# any other failed read prints [], so every queued item counts.
admission_held() {
  local cap
  cap=$(aq_cap 2>/dev/null) && [ "$cap" != 0 ] || { echo '[]'; return 0; }   # admit says when the cap is unreadable
  snap_json '[.[] | select(.hold != null) | .slug]' queued && return 0
  echo "agent-queue: admission could not read which queued items are held, so it counts every one" >&2
  echo '[]'
}

# room_victims <rank> [<n>] [pulls] -> the runnable items a return may take to make room, last-ranked first, one slug a line,
# at most <n> (empty: all): none ranked above <rank> (prio_rank, 0 takes any); with `pulls`, only the board's own pulls
# (from board:), so neither a trim nor make_room undoes an add the cap exempts (trainee, canary, auto:*, a land step's item:).
# Never chosen: a held item (it takes no room), urgent or red
# work, the human's (human_work), an item with no row to return to, one with a PR, pushed work or a handoff (open_pr:, pr:,
# salvage:, handoff:; the return drops them, ar-6119), a chain's head, a plan's phase (plan_phase_item): its phases go in
# past the cap (a --plan, a phase pull), and a returned one waits on its row behind dispatch's fill, which stops at the
# cap, so its chain stops there; nor a slug in AQ_ROOM_KEEP. make_room and cmd_trim choose by it.
# Why `pulls` for make_room too: 2026-12-05 22:53Z red ConvergenceDrift adds returned the after-merge applies that clear them (ar-6394).
room_victims() {
  local cands c f k=0
  cands="$(collect queued | jq -r --argjson pr "$1" --argjson rank "$PRIO_RANK_JSON" --arg keep " ${AQ_ROOM_KEEP:-} " --arg pulls "${3:-}" '
    ([.[] | (.after // "") | splits("[ ,]+") | select(. != "")]) as $heads
    | [.[] | select(.hold == null and .priority != "urgent" and (.row // "") != "")
        | select($pulls == "" or ((.from // "") | startswith("board:")))
        | select((" " + (.tags // "") + " ") | test(" (red|requested|#requested) ") | not)
        | select(.from != "human")
        | select(((.open_pr // "") + (.pr // "") + (.salvage // "") + (.handoff // "")) == "")
        | select(($rank[.priority] // 1) >= $pr)
        | select(.slug as $s | $keep | contains(" \($s) ") | not)
        | select(.slug as $s | $heads | index($s) | not)] | reverse[] | "\(.slug)\t\(.file)"')" || return 1
  while IFS=$'\t' read -r c f; do
    [ -n "$c" ] && ! plan_phase_item "$f" || continue
    printf '%s\n' "$c"; k=$((k + 1))
    [ -z "${2:-}" ] || [ "$k" -lt "$2" ] || break
  done <<<"$cands"
}

# make_room <priority> <tags> <slug> -> at the cap, an urgent or `red` add, or the pull of a row whose
# #after/ an ok close just cleared (AGENT_QUEUE_PULL=after from dispatch, fleet-dispatch pull-after: held, that row
# waited for a pass, and a pass then never took the backlog tier, retired by ar-4626; 2026-11-20, chain-after-stuck), returns
# the last-ranked runnable board pull room_victims allows to its board row (cmd_return: lossless, the row is un-started and
# dispatch promotes it again), so the add goes in under the cap. Only exactly at the cap: over it, one return still leaves
# the count at or over the cap and admit holds the add anyway (2026-11-20: ptc-q3-bulk-lift returned ar-2860 with 65
# runnable against a cap of 50, ar-4026); dispatch's trim brings an over-cap queue back to it each pass (cmd_trim).
# Whatever the add's priority, an urgent or red add may return any rank; any other add only one it does not outrank.
# No such item: nothing moves, and admit holds the add like any other; a held urgent add's row ranks first and goes in
# at the next free place (ar-5357). Runs before the add takes the lock, since the return takes it: an add the lock would
# refuse (already queued, finished ok, its cause: owned) moves nothing, and a victim that starts meanwhile is not
# returned. A pull-after's pull never returns an item that the same pull-after already queued (AQ_ROOM_KEEP, its
# slugs), so rows behind one close do not push each other out.
make_room() {
  local now r l victim="" pr=0 top='' cap
  cap=$(aq_cap) || return 0   # admit, next, says the add goes in unchecked
  [ "$cap" != 0 ] || return 0
  { [ "$1" = urgent ] && admission_exempt aq-room-urgent && top=1; } || { [[ " $2 " == *" red "* ]] && admission_exempt aq-room-red && top=1; } ||
    { dispatch_after && admission_exempt aq-room-pull-after; } || return 0
  [ -n "$top" ] || pr="$(prio_rank "$1" || echo 1)"
  [ -z "$(find_item "$3")" ] || return 0
  ( cause_owner "$2" ) >/dev/null 2>&1 || return 0
  [ -n "${repeat:-}" ] || [ -z "$(finished_ok "$3" "${slug_from_text:+$text}" "${from:-}")" ] || return 0
  now="$(admission_now "$cap")" && read -r r l <<<"$now" && [[ "$r" =~ ^[0-9]+$ ]] && [ "$r" -eq "$l" ] || return 0
  victim="$(room_victims "$pr" 1 pulls)" || return 0
  [ -n "$victim" ] || return 0
  # Returned once it is no longer active, its row un-started or not (cmd_return says which).
  ( AQ_RETURN_QUEUED=1 cmd_return "$victim" --why "made room for $1 $3: the queue is at its cap of $l" ) >&2
  [ -z "$(find_item "$victim")" ] || return 0
  lock; admission_log "${from:-}" "${project:-}" "$victim" "returned for $3" "$r" "$l" returned; unlock
  echo "agent-queue: returned $victim to its board row to make room for $1 $3 under the cap of $l" >&2
}

# trim -> with the runnable items over the cap, returns the overflow to the board: the last-ranked items room_victims
# allows, one per item over, each to its row (cmd_return, lossless; dispatch promotes it again once there is room).
# Admission checks each add, but the count also climbs with no add checked: the adds admission.json exempts from the cap
# (validate, merge-owed steps, epic verifies, plan phases), a hold that clears and an item requeued, so the queue sat
# over its cap after each fix closed one filer (ar-3659, ar-5767 x3, 2026-11-25 to 12-02). Dispatch runs it once a
# pass before triage queues reds, so a red finds the queue at the cap, where make_room takes it in. Prints one line when
# it returned any, and the one line of why when it returned fewer than were over; silent at or under the cap.
cmd_trim() {
  local cap now r l n v f p k=0 vs=()
  [ $# -eq 0 ] || die "usage: agent-queue trim"
  cap=$(aq_cap) || return 0   # aq_cap names the fault; admit lets adds in unchecked, so there is no cap to trim to
  [ "$cap" != 0 ] || return 0
  # No more queued files than the cap: nothing can be over it, and no hold is derived (each pass, and every test pass).
  local qf=("$AQ_DIR"/queued/*.md); [ -e "${qf[0]}" ] && [ "${#qf[@]}" -gt "$cap" ] || return 0
  now="$(admission_now "$cap")" || die "the queue could not be read"
  read -r r l <<<"$now"
  [ "$r" -gt "$l" ] || return 0
  n=$((r - l))
  mapfile -t vs < <(room_victims 0 "" pulls)
  for v in "${vs[@]}"; do
    [ "$k" -lt "$n" ] || break
    f="$(find_item "$v")"; [ -n "$f" ] || continue
    p="$(fm_get "$f" project)"
    ( AQ_RETURN_QUEUED=1 cmd_return "$v" --why "trimmed to the cap: $r items can start now against a cap of $l" ) >&2 || continue
    [ -z "$(find_item "$v")" ] || continue
    k=$((k + 1))   # returned: a lock miss on its log line stops neither the count nor the next return
    ( lock; admission_log "agent-queue:trim" "$p" "$v" "trimmed to the cap" "$r" "$l" trimmed; unlock ) || true
  done
  [ "$k" -eq 0 ] || echo "trim: returned $k of the $n runnable items over the cap of $l to their board rows"
  [ "$k" -eq "$n" ] || echo "trim: $((n - k)) stay over the cap of $l: no other runnable item may go back (only a board pull goes, never urgent, red, the human's, a PR, a plan phase or no row)"
}

# aq_held_days -> the days the admission log and the held count keep: AGENT_QUEUE_HELD_DAYS (a test's), else the
# setting queue.AQ_HELD_DAYS. Exit 1 when neither is a whole number above 0.
aq_held_days() {
  local d="${AGENT_QUEUE_HELD_DAYS:-$(settings_get queue.AQ_HELD_DAYS)}"
  [[ "$d" =~ ^[1-9][0-9]*$ ]] && { printf '%s\n' "$d"; return 0; }
  [ -z "$d" ] || echo "agent-queue: the held-days window '$d' is not a whole number above 0 (AGENT_QUEUE_HELD_DAYS, else settings get queue.AQ_HELD_DAYS)" >&2
  return 1
}

# admission_since <days> -> the UTC start of the window the log and the held count keep.
admission_since() { now_utc "$1 days ago"; }

# admit <from> <priority> <tags> <project> <slug> <title> [<held slugs JSON>] -> 0 when the add may go in; else says
# why on stderr, logs the hold and returns 1. An unreadable queue admits with a warning: the check
# never blocks work on its own fault. The log keeps the window only, since a filer retries.
admit() {
  local from=$1 priority=$2 tags=$3 project=$4 slug=$5 title=$6 now r l cap
  cap=$(aq_cap) || { echo "agent-queue: admission could not read its cap, so this add goes in unchecked" >&2; return 0; }
  [ "$cap" != 0 ] || return 0
  now="$(admission_now "$cap" "${7:-}")" && read -r r l <<<"$now" && [[ "$r" =~ ^[0-9]+$ && "$l" =~ ^[0-9]+$ ]] ||
    { echo "agent-queue: admission could not read the queue, so this add goes in unchecked" >&2; return 0; }
  [ "$r" -ge "$l" ] || return 0
  admission_log "$from" "$project" "$slug" "$title" "$r" "$l" cap
  echo "agent-queue: held by admission, nothing was queued: $r items can start now against a cap of $l ($from)" >&2
  return 1
}

# admission_log <from> <project> <slug> <title> <runnable> <limit> <why> -> one line in AQ_ADMISSION_LOG,
# which keeps the window only. Called under the lock: the log is rewritten through a tmp file.
admission_log() {
  local days
  days="$(aq_held_days)" || return 1   # aq_held_days named the fault; the log is left as it is
  mkdir -p "$AQ_DIR"
  { [ -s "$AQ_ADMISSION_LOG" ] && jq -c --arg s "$(admission_since "$days")" 'select(.at >= $s)' "$AQ_ADMISSION_LOG" 2>/dev/null
    jq -nc --arg at "$(now_utc)" --arg from "$1" --arg project "$2" --arg slug "$3" --arg title "$4" \
      --argjson runnable "${5:-null}" --argjson limit "${6:-null}" --arg why "$7" \
      '{at: $at, from: $from, project: $project, slug: $slug, title: $title, runnable: $runnable, limit: $limit, why: $why}'
  } > "$AQ_ADMISSION_LOG.tmp" && mv -f "$AQ_ADMISSION_LOG.tmp" "$AQ_ADMISSION_LOG"
}

# Only the board fills the queue (the human, 2026-11-18, after three filers' 225 `night` items took the
# runnable count from 205 to 362 when the night window opened): dispatch's pull (kind dispatch: fleet-dispatch's
# promote, trainee and epic-verify adds), agent-land's merge-owed steps (kind land, ar-5865), a session's own
# --running record, the human, at a terminal or in a session they started (caller_hand), and a plan's phases
# (AQ_ITEM_PLAN, set by add --plan alone: the entry point unsets it): the plan is work already given, and its
# phases chain by item after:, which a board row cannot carry once the row goes through intake. The kind is what
# `agent-panel caller` derives from the cgroup and the claude ancestor (lib/caller.sh), never a variable the
# caller sets: before ar-6691 any shell passed with AGENT_QUEUE_PULL=dispatch. Any other add, a dispatch-run
# agent's or a filer's, is filed on the board instead and exits AQ_EX_HELD.
# Provisional (rules.jsonl, anchor "Only the board fills the queue"): hand sessions add straight in;
# the human, 2026-11-19, made their want start at add there (start_at_add).
# running_from -> the `from` of a --running record that names no --from or --want: a session's record of its own
# work is the session's, item:<slug> in a queue item's session, and `from: human` stays for what the human typed
# (a terminal add, --want, the hub's Add) (ar-4154).
running_from() {
  if [ -n "$(caller_item)" ]; then echo "item:$(caller_item)"
  elif [ -n "$(caller_session)" ]; then echo session
  else echo human; fi
}

# dispatch_after -> this add is dispatch's pull of a row an ok close cleared (AGENT_QUEUE_PULL=after, fleet-dispatch
# pull-after): a mode of the board's own pull, so it is honoured for the board's own pull (dispatch, or a hand start) only and a flag set by anyone else is ignored.
dispatch_after() { [ "${AGENT_QUEUE_PULL:-}" = after ] && { caller_is dispatch || caller_start; }; }

# pull_ok <running> <from> <from_given> -> true when this add may go into the queue at all.
# gate: aq-pull-ok
pull_ok() {
  { [ -n "$1" ] && admission_exempt aq-pull-running; } || { [ -n "${AQ_ITEM_PLAN:-}" ] && admission_exempt aq-pull-plan; } ||
    { caller_is dispatch && admission_exempt aq-pull-dispatch; } ||
    { caller_land && admission_exempt aq-pull-land; } || { caller_start && admission_exempt aq-pull-start; } ||
    { caller_hand "$2" "$3" && admission_exempt aq-pull-human; } ||
    { [ -n "${under_way:-}" ] && admission_exempt aq-pull-land-step; }
}

# land_step <title> <first line> <pr> -> true when this add is a step of work under way: a queue item's session
# files the landing of PRs that are still open. Its title (the line past any `type(area): `, as add_admit has it
# from `notes row parse`) starts with the word land, and every PR it names, <pr> (--pr) and each owner/repo#N
# or forge URL on the line, reads OPEN. A bare `#7` names
# no repo to read, so a line with one is no step, nor is one that names no PR. cmd_add reads it once into under_way, which pull_ok,
# the cap and story_owed pass: with intake held, 20 such steps went to the board and notes refused each
# (2026-12-05, ar-7743). A session's new idea names no open PR to land, so it still goes to the board. An
# unread PR state (gh down) is not OPEN, so the add fails closed to the board.
land_step() {
  local ref refs=()
  [ -n "$(caller_item)" ] && [[ "$1" =~ ^[Ll]and([^A-Za-z]|$) ]] || return 1
  ! [[ "$(pr_list "$2" | sed -E 's|[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+#[0-9]+||g')" =~ \#[0-9] ]] || return 1
  read -ra refs <<<"$(pr_list "$3") $(pr_list "$2" | { grep -oE '[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+#[0-9]+' || true; } | paste -sd' ')"
  [ "${#refs[@]}" -gt 0 ] || return 1
  for ref in "${refs[@]}"; do [ "$(pr_state "$ref")" = OPEN ] || return 1; done
}

# board_only_say -> the one line every add the board takes instead prints first.
board_only_say() {
  echo "agent-queue: only the board fills the queue: an agent or a script files a board row and dispatch pulls it (QUEUE.md \"Admission\")" >&2
}

# admission_exemptions -> the rows of admission.json, one per line: id, whether it is on, layer, what it skips, who and
# the trigger. The table is the only list of what skips a check (QUEUE.md "Admission"); this prints it.
admission_exemptions() {
  local f; f="$(admission_file)"
  [ -r "$f" ] || die "no admission table at $f (AGENT_ADMISSION_FILE, else the overlay's .config/agentctl/admission.json)"
  jq -r '.exemptions[] | [.id, (if .active then "on" else "off" end), .layer, .skips, .who, .trigger] | join("\t")' "$f"
}

# admission [--json|--exemptions] -> admission_now, the items the cap held and the adds sent to the board (the
# board-only rule) in the last queue.AQ_HELD_DAYS days, each counted once however often its filer retried, the
# items an urgent or red add returned to the board (make_room), so urgent inflation shows, and the ones trim
# returned (trimmed_7d), so an over-cap queue shows apart from it, and the land steps let in as work under way
# (underway_7d, land_step), which no gate held.
# --exemptions prints the exemption table instead. --json adds `day`, the last 24h: `held` as held_7d counts it, and `why`, those same items per
# reason (a line from before the log kept its reason is a cap hold); the pipeline's admission step.
cmd_admission() {
  local json='' now r l since held=0 boarded=0 returned=0 trimmed=0 underway=0 day='' cap days
  case "${1:-}" in --json) json=1 ;; --exemptions) admission_exemptions; return ;; '') ;; *) die "unknown option: $1" ;; esac
  cap=$(aq_cap) || die "the queue cap could not be read"
  now="$(admission_now "$cap")" || die "the queue could not be read"
  read -r r l <<<"$now"
  days="$(aq_held_days)" || die "the held-days window could not be read"
  since="$(admission_since "$days")"
  if [ -s "$AQ_ADMISSION_LOG" ]; then
    read -r held boarded returned trimmed underway day < <(jq -rs --arg s "$since" --arg d "$(now_utc '1 day ago')" '
      def items: map([.project, .slug]) | unique | length;
      def held: map(select(.why | IN("board-only", "gated", "returned", "trimmed", "under-way") | not));
      [.[] | select(.at >= $s)] as $w | [$w[] | select(.at >= $d)] as $x
      | ($w | held | items)
      , ([$w[] | select(.why | IN("board-only", "gated")) | [.project, .slug, .title]] | unique | length)
      , ([$w[] | select(.why == "returned")] | length)
      , ([$w[] | select(.why == "trimmed")] | length)
      , ([$w[] | select(.why == "under-way") | [.project, .slug]] | unique | length)
      , ({held: ($x | held | items), why: ($x | held | group_by(.why // "cap") | map({key: (.[0].why // "cap"), value: items}) | from_entries)} | tojson)' \
      "$AQ_ADMISSION_LOG" 2>/dev/null | paste -sd' ')
  fi
  if [ -n "$json" ]; then
    jq -nc --argjson r "$r" --argjson l "$l" --argjson h "${held:-0}" --argjson b "${boarded:-0}" --argjson x "${returned:-0}" --argjson t "${trimmed:-0}" --argjson u "${underway:-0}" --argjson on "$([ "$cap" != 0 ] && echo true || echo false)" \
      --argjson day "${day:-null}" \
      '{on: $on, runnable: $r, limit: $l, held_7d: $h, boarded_7d: $b, returned_7d: $x, trimmed_7d: $t, underway_7d: $u, day: ($day // {held: 0, why: {}}), admits: (($on | not) or $r < $l)}'
  else
    printf 'admission: %s, %s can start now against a cap of %s; %s adds held, %s sent to the board and %s returned for urgent work and %s trimmed to the cap, and %s land steps let in as work under way in %s days\n' \
      "$([ "$cap" != 0 ] && { [ "$r" -lt "$l" ] && echo admitting || echo holding; } || echo off)" "$r" "$l" "${held:-0}" "${boarded:-0}" "${returned:-0}" "${trimmed:-0}" "${underway:-0}" "$days"
  fi
}

# overflow_row <project> <title> <priority> <epic> <want> <task> <gates> <name> [<tags>] -- an add the queue does
# not take leaves its board row un-started, ranked as filed (`#requested` first) with the whole task under
# it as its brief, carrying <gates> (board gate tags, no #) when it waits on any, and says so on stderr, and
# prints `held <name> -> <board>:<id>` on stdout, the line every caller reads the row from (never stderr). A project
# with no board to file on gets the command to run by hand and a non-zero return: the caller still holds
# the task, and nothing was written.
overflow_row() {
  local kept board prof id gates="${7:-}"
  kept="$(file_story "$1" "$2" "$3" "$4" "$5" "$6" keep "$gates" "${9:-}")"
  if [ "$kept" = inbox ]; then
    echo "agent-queue: $8 is no board row: notes sent it to the outbox (a session's follow-up, for inbox-triage) or to $1's Inbox (not ready for the board, the reason is above)" >&2
    echo "inboxed $8 -> inbox"
  elif [ "$kept" = gated ]; then
    echo "agent-queue: $1's board refused $8 (the reason is above): nothing was filed or kept, so file it again tomorrow, or keep it with notes improve $1" >&2
    return "$AQ_EX_GATED"
  elif [ -n "$kept" ]; then
    IFS=$'\t' read -r board prof id <<<"$kept"
    if [ -n "$gates" ]; then
      echo "agent-queue: its board row $id on $board waits on #${gates// / #}: dispatch promotes it once that clears" >&2
    else
      echo "agent-queue: its board row $id on $board is left un-started with its rank and brief: dispatch promotes it as the queue drains" >&2
    fi
    echo "held $8 -> $board:$id${gates:+ (#${gates// / #})}"
  else
    echo "agent-queue: $1 has no board row to file this on: notes ptask $1 --agent add \"<type(area): title> #size/s${gates:+ #${gates// / #}}\"" >&2
    return 1
  fi
}

# add_writes_work <add args...> -> exit 0 when the add would file work: anything but a --running
# record or a plan --dry-run/--check, read from the args before any `--`.
add_writes_work() {
  local a
  for a in "$@"; do
    case "$a" in --) break ;; --running | --dry-run | --check) return 1 ;; esac
  done
  return 0
}

# work_machine_guard <add args...> -- a work machine queues nothing: no dispatcher runs there and
# home runners never take work, so an item filed there never starts (project_work_machine).
work_machine_guard() {
  add_writes_work "$@" && project_work_machine || return 0
  die "this is a work machine ($PROJECT_MACHINE_PROFILE): no dispatcher runs here and home runners never take work. Put the follow-up in the project's tracker (ticket), or work it in this session"
}

# add_board_hold -- cmd_add's add that is not the queue's to pull (pull_ok), or that waits on a board row
# (AFTER_ROWS), under the lock: logged, the lock let go, and its board row filed, gated (GATES, set by add_admit) or left
# where it is; then exits held. Like the two below, it runs inside cmd_add and reads its locals.
add_board_hold() {
  local bwhy=board-only
  [ -z "$GATES" ] || bwhy=gated
  admission_log "$from" "$project" "$slug" "$hold_title" "" "" "$bwhy"
  unlock
  [ -n "$GATES" ] || board_only_say
  case "$row:$from" in
    :board:*) [ -z "$GATES" ] || die "$slug waits on #${GATES// / #}, so row ${from#board:} stays on the board until that clears"
      echo "agent-queue: its row ${from#board:} is left where it is: dispatch promotes it" >&2 ;;
    :canary | :trainee) [ -z "$GATES" ] || die "a $from item waits on no gate: add it once #${GATES// / #} clears"
      overflow_row "$project" "$hold_title" "$priority" "$epic" "${want:-$(requested_tag "$tags" && echo human)}" "$text" "" "$slug" "$tags" || exit $? ;;
    :*) overflow_row "$project" "$hold_title" "$priority" "$epic" "${want:-$(requested_tag "$tags" && echo human)}" "$text" "$GATES" "$slug" "$tags" || exit $? ;;
    *) if [ -n "$GATES" ]; then
         local rboard rlab
         IFS=$'\t' read -r rboard rlab _ < <(aq_project_board "$project")
         # shellcheck disable=SC2086 # GATES is a space-separated list of tags
         gate_row "$rboard:$row" "$rlab" agent $GATES || die "row $row did not take its gates, so nothing was held: $GATE_HINT"
         echo "agent-queue: row $row waits on #${GATES// / #}: dispatch promotes it once that clears" >&2
         echo "held $slug -> $rboard:$row (#${GATES// / #})"
       else
         echo "agent-queue: row $row is left where it is: dispatch promotes it" >&2
       fi ;;
  esac
  exit "$AQ_EX_HELD"
}

# add_cap_hold -- cmd_add's add held at the cap (admit), under the lock: exits held, its board row left
# where it is, or filed when it has none.
add_cap_hold() {
  unlock # the board write is notes' and can be slow: the lock covers only the count
  # A pull from its board row (from: board:<project>:<id>) has its row already: filing the task again
  # relied on notes' twin check, which missed it (ar-3407: ar-2721 pulled, ar-3406 filed).
  local held_row=''
  case "$row:$from" in
    :board:?*:?*) held_row="${from#board:}" ;;
    :*) ;;
    *) IFS=$'\t' read -r held_row _ < <(aq_project_board "$project"); held_row="${held_row:-$project}:$row" ;;
  esac
  if [ -n "$held_row" ]; then
    echo "agent-queue: row $held_row is left un-started where it is: dispatch promotes it as the queue drains" >&2
    echo "held $slug -> $held_row"
  else overflow_row "$project" "$hold_title" "$priority" "$epic" "${want:-$(requested_tag "$tags" && echo human)}" "$text" "" "$slug" "$tags" || { [ "$?" != "$AQ_EX_GATED" ] || exit "$AQ_EX_GATED"; }; fi
  exit "$AQ_EX_HELD"
}

# client_guard <add args...> -- a client's work project (its tracker names a `client`) is hidden on every
# machine but that client's (project_visible), and no add here files work for one: a sweep of stale plans
# re-queued a client repo's plan on the personal box, and its run pushed and admin-merged a PR in the
# client's repo overnight (ar-6083). A --running record is a hand session's own record and passes.
client_guard() {
  add_writes_work "$@" || return 0
  local project="" key
  while [ $# -gt 0 ]; do
    case "$1" in --) break ;; --project) project="${2-}"; shift 2 || break ;; *) shift ;; esac
  done
  [ -n "$project" ] || project="$(project_of_cwd)"
  [ -n "$project" ] || return 0
  key="$(project_lookup "$project")" || key="$project"
  client_refuse "$key"
}

client_refuse() {
  project_visible "$1" && return 0
  die "$1 is a client's work project, hidden on this machine ($PROJECT_MACHINE_PROFILE): no agent here queues or runs work in it. Work it on that client's machine, or by hand"
}

# client_set_guard <set args...> -- `set <slug> project=<p>` moves an item into a project: refused for a
# client's project as an add is (client_guard).
client_set_guard() {
  local a key
  for a in "$@"; do
    case "$a" in project=?*) key="$(project_lookup "${a#project=}")" || key="${a#project=}"; client_refuse "$key" ;; esac
  done
}

# story_refused <story> <slug> <project>: an add whose own story row was refused queues nothing and exits:
# AQ_EX_GATED for the daily cap or a gate (file_story's `gated`).
story_refused() {
  case "$1" in
    gated) echo "agent-queue: $2 is not queued: its board row was refused by the daily cap or the gate (the reason is above)" >&2; exit "$AQ_EX_GATED" ;;
  esac
}

# job_check <run> <running> -- a --mode job add's command is one agentctl runner and its arguments, which
# `agentctl start <runner> -- <args>` takes word for word (no shell reads it). Dies on no command, a runner with
# no conf, a KIND=call runner (its caller starts it), a KIND=persistent one (no run ends), a RESTART runner (a retry has no args) or one that may run a model (EFFECT is not none: a job
# item runs no model session), and on --running, since dispatch starts a job item and nothing works it.
job_check() {
  local name="${1%% *}" conf="${AGENTCTL_CONF_DIR:-$HOME/.config/agentctl/agents}/${1%% *}.conf" eff kind rst
  [ -n "$1" ] || die "--mode job needs --run \"<runner> [args]\": the agentctl runner a dispatch pass starts with no model"
  [ -z "$2" ] || die "--mode job items are started by dispatch: no --running"
  [[ "$name" =~ ^[a-z0-9][a-z0-9-]*$ ]] || die "--run starts with a runner name (agentctl list), not $name"
  [ -f "$conf" ] || die "--run names no agentctl runner: $name has no $conf"
  eff="$(sed -n 's/^EFFECT=//p' "$conf" | tail -1 | tr -d "\"'")" kind="$(sed -n 's/^KIND=//p' "$conf" | tail -1 | tr -d "\"'")"
  [ "$kind" != call ] || die "--run: $name is KIND=call, started by its caller, not by a job item"
  [ "$kind" != persistent ] || die "--run: $name is KIND=persistent, which has no run end for the item to close on"
  [ "$eff" = none ] || die "--run: $name has EFFECT=${eff:-unset}, and a job item runs no model: only an EFFECT=none runner"
  rst="$(sed -n 's/^RESTART=//p' "$conf" | tail -1 | tr -d "\"'")"
  [ -z "$rst" ] || [ "$rst" = no ] || die "--run: $name has RESTART=$rst, and a restart runs with no arguments (the stop report removes them): only a RESTART=no runner"
}

# job_admit <mode> <run> <running> -- the --mode and --run of an add must agree (die). A job item's own words are its
# command, so it needs no task beside it: sets the caller's `text` when it has none.
job_admit() {
  case "$1" in oneshot | plan) [ -z "$2" ] || die "--run is the command of a --mode job item" ;; job) job_check "$2" "$3" ;; *) die "--mode is oneshot, plan or job, not $1" ;; esac
  [ "$1" != job ] || [ -n "$(printf '%s' "${text:-}" | tr -d '[:space:]')" ] || text="job: $2"
}

# job_keep_gates <mode> <running> <from> <from_given> -- a job item is never filed as a board row: a row cannot carry
# --run, so it would turn into a session, and a caller the queue turns away to the board (board_only_say) would lose
# its command. It waits on its holds in the queue like any add; a wait on a board row (--after a row) dies.
job_keep_gates() {
  [ "$1" = job ] || return 0
  pull_ok "$2" "$3" "$4" || die "--mode job goes straight into the queue only from the human (a terminal, a session they opened, the hub): a board row cannot carry --run"
  [ -z "$AFTER_ROWS" ] || die "--mode job waits on queue items (--after <slug>), not on a board row (${AFTER_ROWS})"
}

# row_door <row> <running> <project> -- --row is a session recording the row it works (--running), a link and
# not a promotion. Any other add naming a row would start it, which is promote's alone (fleet-dispatch promote,
# the Board's Start) with its plan chain, brief, priority and finished-ok checks, so it queues nothing and exits
# AQ_EX_HELD, the row left where it is, naming that command on the board the row's code names (ar-7240, one door
# from board to queue).
row_door() {
  [ -n "$1" ] && [ -z "$2" ] || return 0
  echo "agent-queue: nothing queued: --row without --running would start board row $1, and promote is that door: $(promote_cmd "$3" "$1")" >&2
  exit "$AQ_EX_HELD"
}

# promote_cmd <project> <row> -> the promote that starts <row> (an id, or `<id>` when the caller lists several):
# on the agent board the row's code names, else <project>'s, with that board's notes profile, since promote reads
# the board through both and the wrong one answers "not on the board".
promote_cmd() {
  local p board prof
  p="$(project_of_code "${2%-*}")"
  IFS=$'\t' read -r board prof _ < <(aq_project_board "${p:-$1}")
  printf 'fleet-dispatch promote --project %s%s --agent --row %s' "${board:-$1}" "${prof:+ --profile $prof}" "$2"
}

# row_guard <row> <epic and want> <from> -- --row links a row already filed, so it shapes no new story and is no board pull.
row_guard() {
  local row_id='^[a-z0-9]+-[0-9]+$'
  [ -n "$1" ] || return 0
  [[ "$1" =~ $row_id ]] || die "--row is a row id, <code>-<N>, not $1"
  [ -z "$2" ] || die "--epic and --want shape a new story; --row links a row already filed"
  case "$3" in board:* | canary | trainee) die "--row is for an item not promoted from the board and not a canary or trainee review, not --from $3" ;; esac
}
