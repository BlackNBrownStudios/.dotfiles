# shellcheck shell=bash
# fleet-dispatch lib/reconcile.sh: After a reap, reconciles the board with the queue: answered and moved gates, failed-row asks, orphaned starts and plan reconcile.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# land_row <project> <row id> -- closes an open agent row whose work merged while it stayed open (fleet
# src/dispatch/orphans.rs); 0 closed or its PR is open, 1 no PR holds it, 2 its forge did not answer, 3 the done
# items were not read.
land_row() { row_done_items || return 3; dispatch_store land-row -- "$1" "$2" <<<"$ROW_DONE"; }

# row_done_items -- ROW_DONE: every done queue item that names a row and a PR, a JSON object a line, read once a
# process (1.1 s and 44 MB on 2026-12-22) and only by a pass that needs it.
row_done_items() {
  [ -z "${ROW_DONE+set}" ] || return 0
  local d
  d=$(agent-queue list --json --state done --since 3650d 2>/dev/null | jq -c 'select((.row // "") != "" and (.pr // "") != "")') || return 1
  ROW_DONE=$d
}

# unstart_orphans -- settles each started row no queue item owns (fleet src/dispatch/orphans.rs), what it did a line each.
unstart_orphans() {
  dispatch_store unstart-orphans --grace "$DISPATCH_REAP_GRACE" --orphan-hours "$DISPATCH_ORPHAN_HOURS" \
    --row-hours "$DISPATCH_ORPHAN_ROW_HOURS" </dev/null
}

# reap_reconcile -- the reap's closing steps over what the session loop left: replays, orphaned starts,
# held rows, answered and moved gates, plans and epics, each timed by its own pass_mark.
reap_reconcile() {
  reap_replays; pass_mark "reap replays"
  unstart_orphans; pass_mark "reap orphans"
  cancel_shaped_away; pass_mark "reap shaped rows"
  ask_failed_rows; pass_mark "reap held rows"
  settle_answered_gates; pass_mark "reap answered gates"
  follow_moved_gates; pass_mark "reap moved gates"
  reconcile_plans; pass_mark "reap plans"
  reconcile_epics; pass_mark "reap epics"
  return 0
}

# cancel_shaped_away -- a queued shaping item (route's `shape`, routerows.rs) whose row reads closed by id (done, or dropped: a
# split by hand, the human's drop) is cancelled as moot, its why the row's marker: its brief is to rewrite or split
# a row no board shows open any more, so a start would only find that out, and left queued it reads as live work.
# Only a queued one: a started item's session is the one shaping, and closes its own item. A row the id read does not
# return, a read that fails, or a row with no id changes nothing. Why: on 2026-12-17 a plan session split ar-8625 into
# ar-10136 and ar-10137 while its shaping item sat queued, and it stayed queued until a session cancelled it by hand (ar-10153).
cancel_shaped_away() {
  local items closed slug id why out
  local -a ids=()
  ! stage_held land >/dev/null || return 0
  items=$(agent-queue list --json --state active 2>/dev/null | jq -c 'select(.state == "queued") | select(((" " + (.tags // "") + " ") | contains(" shaping "))
    and ((.row // "") | test(":[a-z]{2,4}-[0-9]+$"))) | {slug, id: (.row | split(":")[-1])}') || return 0
  [ -n "$items" ] || return 0
  while IFS= read -r id; do ids+=(--id "$id"); done < <(jq -r .id <<<"$items" | sort -u)
  closed=$(notes board --json "${ids[@]}" 2>/dev/null | jq -c '[.rows[]? | select(.id != null)] | group_by(.id)
    | map(select(all(.state == "done")) | {key: .[0].id, value: ((.[0].marker // "") | (capture("(?<d>dropped: .*)$").d // "done"))}) | from_entries') || return 0
  while IFS=$'\x1f' read -r slug id why; do
    [ -n "$slug" ] || continue
    if ! out=$(agent-queue drop "$slug" --as moot --why "row $id closed before its shaping started${why:+ ($why)}" </dev/null 2>&1); then
      say "cancel_shaped_away: could not cancel shaping item $slug of closed row $id: $(tail -n 1 <<<"$out")"
      continue
    fi
    logline "cancelled shaping item $slug: its row $id closed${why:+ ($why)}"
    echo "cancelled shaping item $slug (row $id closed${why:+: $why})"
  done < <(jq -r --slurpfile c <(printf '%s\n' "$closed") 'select($c[0][.id] != null) | [.slug, .id, $c[0][.id]] | join("\u001f")' <<<"$items")
  return 0
}

# ask_failed_rows -- an open agent-board row its failures hold (in_force: DISPATCH_FIX_TRIES failed records since its
# last `cleared`, or one marked `hold`) joins its board's decision sheet (sheet_join) with each failure's reason,
# recommended start (an agent tries it again with DISPATCH_FIX_TRIES more tries), or sheet when one failure holds at
# once. The sheet is an approval, so only the human answers it, and it offers no drop: only the human drops a row
# (plan naur P4). A `cleared` record naming the sheet ends the hold once the row is on it, so only the answer
# decides (settle_sheet_line); a row that did not join keeps its hold and joins on the next reap. A started, done or
# dropped row, a human-lane row (the human's own Start ignores verdicts) and a row with no id are left alone.
ask_failed_rows() {
  local held board prof p key text fails n hold why rec aid rc
  local -A sheet_of=()
  held=$(judged_keys | awk -F'\t' '$2 == "agent" && $4 == "*" && $5 == "*"') || { logline "ask_failed_rows: the verdicts could not be read, so the next reap asks"; return 1; }
  [ -n "$held" ] || return 0
  board=$(notes board --json 2>/dev/null) || return 0
  while IFS=$'\x1f' read -r prof p key text; do
    grep -qxF "$p"$'\tagent\t'"$key"$'\t*\t*' <<<"$held" || continue
    # Work that merged though the row stayed open closes it, or waits on its open PR: asking to start
    # it again would redo landed work (2026-11-21: ar-4041 and ar-225 asked after their PRs merged). A
    # queue or forge that cannot be read asks as before, since the human decides when nothing proves it.
    rc=0; land_row "$p" "$key" || rc=$?
    [ "$rc" != 0 ] || continue
    # The failures since the row's last `cleared`: their count, whether one holds at once, and their reasons.
    fails=$(jq -rRn --arg p "$p" --arg k "$key" \
      '[inputs | fromjson? | objects | select(.project == $p and .owner == "agent" and .key == $k and (.verdict == "failed" or .verdict == "cleared"))]
       | (to_entries | map(select(.value.verdict == "cleared") | .key) | max // -1) as $c | .[$c + 1:]
       | "\(length)\t\(any(.[]; .hold == true))\t\(map(.reason // "no reason recorded") | join("; "))"' "$VERDICTS" 2>/dev/null | tr -cd '\t -~')
    IFS=$'\t' read -r n hold why <<<"$fails"
    why=${why:0:600} rec=start
    [ "$hold" != true ] || rec=sheet
    sheet_join "$prof" "$p" "$key" "$rec" "its last $n runs failed: $why; $text" "$board" ||
      { logline "ask_failed_rows: $p agent row $key did not join its board's decision sheet"; continue; }
    aid=${sheet_of[$prof/$p]}
    jq -cn --arg p "$p" --arg k "$key" --arg a "$aid" --arg at "$(date -Iseconds)" \
      '{project: $p, owner: "agent", key: $k, verdict: "cleared", reason: "asked the human: decision sheet \($a)", ask: $a, at: $at}' >> "$VERDICTS" ||
      { logline "ask_failed_rows: could not record $p agent row $key's move to sheet $aid, so its hold stays"; continue; }
    logline "put $p agent row $key on decision sheet $aid after $n failures"
    echo "asked about $p: $key (failed $n times, decision sheet $aid)"
  done < <(jq -r '.rows[]? | select(.state == "open" and .owner == "agent" and .id != null)
    | [.profile // "", .project, .id, ((.text // .raw // "") | gsub("[^ -~]|[#\"]"; ""))[0:120]]
    | join("\u001f")' <<<"$board")
  return 0
}

# sheet_pick <row id> <answer> <sheet context> -> what the answer on a decision sheet does to that row's line: start,
# sheet or drop, else nothing (the answer does not decide it). The row's own word first ("gm-4 sheet", "gm-4: start",
# "gm-4:start"; drop only so, by the human's word); else the one bulk option the rest of the answer names, every
# "<id> <word>" pair cut: recs is the line's own recommendation, start-all and sheet-all their word. A key line (a
# sheet notes refused for want of a capability key, ar-12358) is decided by its own word alone: no bulk option starts
# a row the human kept for themselves.
SHEET_WORD='([[:space:]]*[:=][[:space:]]*|[[:space:]]+)(start|sheet|drop)([^a-z0-9_-]|$)'
sheet_pick() {
  local id=${1,,} a=${2,,} ctx=$3 re rest o b=''
  re="(^|[^a-z0-9_-])$id$SHEET_WORD"
  [[ $a =~ $re ]] && { printf '%s' "${BASH_REMATCH[3]}"; return 0; }
  # Named with any other word ("gm-4 leave, rest recs"), it is no part of the rest: a bulk word never starts it.
  [[ ! $a =~ (^|[^a-z0-9_-])$id([^a-z0-9_-]|$) ]] || return 0
  re="(^| )- $id \\(key[,)]"; [[ ! ${ctx,,} =~ $re ]] || return 0
  rest=$(sed -E "s/(^|[^a-z0-9_-])[a-z]+-[0-9]+$SHEET_WORD/\1 \4/g" <<<"$a")
  for o in recs start-all sheet-all; do
    [[ $rest =~ (^|[^a-z0-9_-])$o([^a-z0-9_-]|$) ]] || continue
    [ -z "$b" ] || return 0
    b=$o
  done
  case "$b" in
    recs)
      re="(^| )- $id \\((start|sheet)"
      [[ ${ctx,,} =~ $re ]] && printf '%s' "${BASH_REMATCH[2]}" ;;
    ?*) printf '%s' "${b%-all}" ;;
  esac
  return 0
}

# settle_sheet_line <profile> <project> <row id> <gate> <sheet id> <ask file> <row tags> <board json> -- do what the
# answered sheet says to one of its rows (sheet_pick), never SETTLE_SKIP_RE over the whole answer, so a "gm-4 drop"
# there drops gm-4 alone: start retags it #ask/<sheet>, a gate the answer clears, so the row is gated work picks start
# with no verdict; sheet moves it to the human lane (sheet_row, its line's capability, or on a line with none the one the
# answer names, "gm-4 sheet physical", a stray word notes refuses): one notes refuses for want of a key goes on the next sheet as a key line, which asks for the key or the
# row's own start (sheet_pick), any other refusal with its recommendation kept; drop drops it on the
# human's words; an answer that does not decide it puts it on the board's next sheet, its recommendation kept. A bare
# #ask/<sheet> (a start) reads dead only on an answer that names several options; that row goes on the next sheet too.
settle_sheet_line() {
  local prof=$1 p=$2 id=$3 g=$4 aid=$5 ask=$6 t=$7 ans ctx pick cap="" why re key=""
  [[ $g == */line ]] || { sheet_rejoin "$prof" "$p" "$id" "$g" "$aid" "$ask" "your answer on sheet $aid named several options" "$8"; return 0; }
  ans=$(sed -n '/^answer: */{s///p;q;}' <<<"$ask"); ctx=$(sed -n '/^context: */{s///p;q;}' <<<"$ask")
  pick=$(sheet_pick "$id" "$ans" "$ctx")
  why="the human answered \"$(tr -cd ' -~' <<<"$ans" | tr -d '#<>' | cut -c1-160)\" on decision sheet $aid"
  case "$pick" in
    start)
      np "$prof" ptask "$p" --owner agent tag --add "ask/$aid" --remove "$g" "$id" </dev/null >/dev/null 2>&1 ||
        { say "settle_answered_gates: could not retag $p row $id from #$g to #ask/$aid"; return 0; } ;;
    sheet)
      re="(^| )- $id \\(sheet, capability: ([^)]+)\\)"; [[ $ctx =~ $re ]] && cap="capability: ${BASH_REMATCH[2]}"
      re="(^|[^a-z0-9_-])${id,,}[[:space:]:=]+sheet[[:space:]]+(capability:[[:space:]]*)?([a-z][a-z0-9-]*)"; [[ -z $cap && ${ans,,} =~ $re ]] && cap="capability: ${BASH_REMATCH[3]}"
      # sheet-row's exit 2: notes refused it for want of a capability key, so it comes back a key line (ar-12358)
      sheet_row "$prof" "$p" "$id" ${cap:+"$cap"} || { [ $? != 2 ] || key=key; sheet_rejoin "$prof" "$p" "$id" "$g" "$aid" "$ask" "$why, but notes would not move it to your sheet${key:+ without a capability key}" "$8" "$key"; return 0; }
      np "$prof" ptask "$p" tag --remove "$g" "$id" </dev/null >/dev/null 2>&1 ||
        say "settle_answered_gates: $p row $id moved to the human lane, but #$g stayed on it" ;;
    drop)
      np "$prof" ptask "$p" --owner agent drop "$id" --why "$why" </dev/null >/dev/null 2>&1 ||
        { say "settle_answered_gates: could not drop $p row $id ($why)"; return 0; } ;;
    *) sheet_rejoin "$prof" "$p" "$id" "$g" "$aid" "$ask" "$why, which did not name it" "$8"; return 0 ;;
  esac
  logline "decision sheet $aid: $p row $id -> $pick ($why)"
}

# sheet_rejoin <profile> <project> <row id> <gate> <sheet id> <ask file> <why> <board json> [key] -- the row's line of
# a sheet that did not settle it goes on the board's next sheet, its recommendation kept (sheet when its line is gone).
# key makes it a key line (a row notes will not move to the human sheet without a capability key): its why asks for the
# key or the row's own start, and only those settle it, so recs never starts it (sheet_pick, ar-12358).
sheet_rejoin() {
  local re rec=sheet ctx why=$7
  ctx=$(sed -n '/^context: */{s///p;q;}' <<<"$6")
  re="(^| )- $3 \\((start|sheet|key)([^)]*)\\)"
  [[ $ctx =~ $re ]] && rec="${BASH_REMATCH[2]}${BASH_REMATCH[3]}"
  [ "${9:-$rec}" != key ] || why="$why; answer \"$3 sheet <key>\" with a key of capabilities.md, or \"$3 start\" to give it to an agent, since recs leaves it here"
  sheet_join "$1" "$2" "$3" "${9:-$rec}" "$why" "$8" "$4" && { logline "decision sheet $5: $2 row $3 -> the next sheet ($7)"; return 0; }
  say "settle_answered_gates: $2 row $3 did not join its board's next decision sheet ($7)"
}

# settle_other_answer <profile> <project> <id> <gate> <ask id> <ask text> <board json>: an answered ask that is
# no decision sheet, its gate still dead: the human's skip drops the row, any other answer puts it on the sheet. A
# skip from the judge, an agent or a hold is no drop: only the human drops a row (P15, ar-7844), so it goes on the
# sheet with the rest, the skip as its why.
settle_other_answer() {
  local prof=$1 p=$2 id=$3 g=$4 aid=$5 ask=$6 board=$7 ans by who why skip pick i
  local -a os ns
  ans=$(sed -n '/^answer: */{s///p;q;}' <<<"$ask")
  skip=; grep -Eiq "$SETTLE_SKIP_RE" <<<"$ans" && skip=1
  # The option it picks (agent-ask answer-names: "b", "b (human: ...)", "B"), and that option's meaning
  # from option_notes:, pipe-aligned with options:. The meaning is a skip only when it opens with one, so
  # "run it, do not cancel the deploy" is no skip.
  pick=$(ask_read answer-names "$aid")
  if [ -n "$pick" ] && [[ $pick != *$'\n'* ]]; then
    IFS='|' read -r -a os <<<"$(sed -n '/^options: */{s///p;q;}' <<<"$ask")"
    IFS='|' read -r -a ns <<<"$(sed -n '/^option_notes: */{s///p;q;}' <<<"$ask")"
    for i in "${!os[@]}"; do
      [ "${os[i],,}" = "${pick,,}" ] && [ -n "${ns[i]:-}" ] || continue
      [ "${ans,,}" != "${pick,,}" ] || ans="$ans: ${ns[i]}"
      grep -Eiq "^[[:space:]]*$SETTLE_SKIP_RE" <<<"${ns[i]}" && skip=1
      break
    done
  fi
  # The answer goes into a drop or sheet why: one line of plain ASCII, no # (a tag) or <> (a marker end).
  ans=$(tr -cd ' -~' <<<"$ans" | tr -d '#<>' | cut -c1-160)
  # Unset is the human, as the judge reads it (agent-ask ask/judge.rs).
  by=$(sed -n '/^answered_by: */{s///p;q;}' <<<"$ask"); case "$by" in ''|human) who="the human" by=human ;; *) who="the $by" ;; esac
  why="$who answered \"$ans\" to ask $aid, and #$g waited on another answer"
  if [ -n "$skip" ] && [ "$by" = human ]; then
    if np "$prof" ptask "$p" --owner agent drop "$id" --why "$why" </dev/null >/dev/null 2>&1; then
      logline "dropped $p row $id: $why"
    else
      say "settle_answered_gates: could not drop $p row $id ($why)"
    fi
    return 0
  fi
  # Any other answer, or a skip not the human's, is no start and no drop: the row joins its board's decision sheet
  # (plan naur P4: no unfile on an answer).
  sheet_dead "$prof" "$p" "$id" "$g" "$why" "$board"
}

settle_answered_gates() {
  local board prof p id t g aid ask st rsn to how rc sheet
  local -A sheet_of=()
  load_gates
  [ -z "$GATES_FAILED" ] || return 0
  board=$(notes board --json --waiting 2>/dev/null) || return 0
  while IFS=$'\x1f' read -r prof p id t; do
    for g in $t; do
      [[ $g == ask/?* ]] && [ "${GATE_ST[$g]:-}" = dead ] || continue
      aid=${g#ask/}; aid=${aid%%/*}
      ask=$(ask_show "$aid") || continue
      st=$(sed -n '/^status: */{s///p;q;}' <<<"$ask")
      sheet=''; [[ $(sed -n '/^question: */{s///p;q;}' <<<"$ask") != "$SHEET_Q"* ]] || sheet=1
      # Any answer, as ask_pending reads it: the human's, the judge's or an agent's.
      if [ "$st" = cancelled ]; then
        rsn=$(sed -n '/^closed_reason: */{s///p;q;}' <<<"$ask" | tr -cd ' -~' | tr -d '#<>' | cut -c1-160)
        # join_ask moved the asker's sessions to the older ask, and expire cancels an ask on a row as a
        # duplicate of the answer the human gave on it since (WArrA5, ar-4703): the gate follows, options and all.
        # The option goes with it: the other ask's answer settles the row as any answer does.
        if [[ $rsn =~ ^(joined|duplicate\ of)\ ([A-Za-z0-9_-]+): ]] && to=${BASH_REMATCH[2]} && how=${BASH_REMATCH[1]} &&
          ask_show "$to" >/dev/null; then
          [ "$how" = joined ] || how='was cancelled as a duplicate of'
          if np "$prof" ptask "$p" --owner agent tag --add "ask/$to${g#ask/$aid}" --remove "$g" "$id" </dev/null >/dev/null 2>&1; then
            logline "moved $p row $id from #$g to ask $to: ask $aid $how it"
          else
            say "settle_answered_gates: could not retag $p row $id from #$g to #ask/$to"
          fi
          continue 2
        fi
        # 0: closed, or a PR is open or its proof is not in yet (reap_stuck says why); 2: the forge
        # did not answer, so the next pass reads it again. 1: no merged PR, so the work is not done.
        rc=0; land_row "$p" "$id" || rc=$?
        [ "$rc" != 3 ] || { say "settle_answered_gates: could not read the done queue items"; return 0; }
        [ "$rc" = 1 ] && ! settle_routed_gate "$prof" "$p" "$id" "$g" "$aid" "$ask" "$rsn" "$t" "$board" || continue 2
        settle_cancelled_gate "$prof" "$p" "$id" "$g" "$aid" "$ask" "$rsn" "$t" "$board" "$sheet"
        continue 2
      # An open ask the gate can never match (#ask/JishZD/done on an ask offering run or skip): no answer will
      # settle it, so it goes on the sheet now, not after the answer (ar-11937). An unread ask is no verdict.
      elif [ "$st" = pending ]; then [[ ${GATE_WHY[$g]:-} == *'could not be read'* ]] ||
        sheet_dead "$prof" "$p" "$id" "$g" "ask $aid is open, but $(tr -cd ' -~' <<<"${GATE_WHY[$g]:-its gate reads dead}" | tr -d '#<>' | cut -c1-200)" "$board"; continue 2
      elif [ "$st" != answered ]; then continue; fi
      if [ -n "$sheet" ]; then settle_sheet_line "$prof" "$p" "$id" "$g" "$aid" "$ask" "$t" "$board"
      else settle_other_answer "$prof" "$p" "$id" "$g" "$aid" "$ask" "$board"; fi
      continue 2
    done
  # Open rows only: a started row's item already passed its gates. Those in `## Waiting` too: a sheet holds them, and
  # route puts one whose answer was not applied here on a new sheet each pass. A unit separator, not a tab: read
  # folds an empty profile into the next field across a tab.
  done < <(jq -r '(.rows[]?, .waiting[]?) | select(.state == "open" and .owner == "agent" and .id != null)
    | "\(.profile // "")\u001f\(.project)\u001f\(.id)\u001f\((.tags_cased // .tags // []) | join(" "))"' <<<"$board")
  return 0
}

# follow_moved_gates -- each open row gated #after/<id> on a row that reads dead waits instead on the rows its work
# went to (fleet src/dispatch/movedgates.rs).
follow_moved_gates() {
  local g dead=()
  load_gates
  [ -z "$GATES_FAILED" ] || return 0
  for g in "${!GATE_ST[@]}"; do
    [[ $g == after/?* ]] && [ "${GATE_ST[$g]}" = dead ] && dead+=("${g#after/}")
  done
  [ ${#dead[@]} = 0 ] || dispatch_store follow-moved-gates -- "${dead[@]}" </dev/null || :
}

# settle_cancelled_gate <profile> <project> <row id> <gate> <ask id> <ask> <closed reason> <row tags> <board json>
# <sheet: 1 or empty> -- a row on an ask cancelled before anyone answered it, not routed and not closed by its work.
# A cancelled decision sheet, the human's or not, is not posed again whole: each of its rows joins the board's next
# one, as the sheet's terms say of a line its answer did not name. Their words on a sheet name no row, so they drop
# none (only the human drops a row, P15). The human's words on an ask close the row only when they say so, dated, and
# no other gate still holds it (cancel_closes_row); else the row goes on the decision sheet, never posed the dismissed
# question again (ar-8367). A moot cancel says nothing waits on the answer, so the gate comes off and the row goes on
# without it (cancelled_moot). Any other cancel is posed again once (repose_ask), and a row repose_ask will not pose
# goes on the decision sheet: no row stays hidden on a gate that cannot clear (ar-8874).
settle_cancelled_gate() {
  local prof=$1 p=$2 id=$3 g=$4 aid=$5 ask=$6 rsn=$7 t=$8 board=$9 sheet=${10}
  if [ -n "$sheet" ]; then
    sheet_rejoin "$prof" "$p" "$id" "$g" "$aid" "$ask" "sheet $aid was cancelled (${rsn:-no reason given})" "$board"
  elif cancelled_by_human "$rsn"; then
    if cancel_closes_row "$rsn" "$t" "$g"; then drop_cancelled_row "$prof" "$p" "$id" "$g" "$aid" "$rsn"
    else sheet_dead "$prof" "$p" "$id" "$g" "ask $aid was cancelled in the human's words, and $g waited on it: $rsn" "$board"; fi
  elif cancelled_moot "$rsn"; then
    if np "$prof" ptask "$p" --owner agent tag --remove "$g" "$id" </dev/null >/dev/null 2>&1; then
      logline "took #$g off $p row $id: ask $aid was cancelled as moot ($rsn)"
    else
      say "settle_answered_gates: could not take #$g off $p row $id (ask $aid cancelled as moot)"
    fi
  elif ! repose_ask "$prof" "$p" "$id" "$g" "$aid" "$ask" "$rsn"; then
    sheet_dead "$prof" "$p" "$id" "$g" "ask $aid was cancelled (${rsn:-no reason given}) and is not posed again, and $g waited on it" "$board"
  fi
}

# cancelled_by_human <closed reason> -- true when the cancel gives the human's words, "human <date>: <words>"
# (fleet-asks, "Stuck asks"): the human deciding, not nobody, so neither the ask nor a sheet's rows are posed
# again. Posed again, it asked what they had dismissed (8 of 25 re-posts by 2026-12-08, 5gadqT came back as
# YykHNN). Its row is dropped when cancel_closes_row says their words close it (db-724 on uK4PEW kept starved red,
# ar-5747), else it goes on the decision sheet, which asks start or sheet of the row, not the dismissed question
# (sheet_dead, ar-8874). A sheet's rows join the next sheet whatever its cancel says (sheet_rejoin).
cancelled_by_human() { [[ $1 =~ ^(the\ )?human(\ [0-9]{4}-[0-9]{2}-[0-9]{2}[^:]*)?: ]]; }

# cancelled_moot <closed reason> -- true when the cancel says the question no longer needs an answer: agent-ask
# expire's "moot: ..." (a landed or dropped row) or an agent's "premise gone". Posed again, it asked the human what
# nothing waits on: xFC9YE re-posed avKvrw ("moot: the outbox is empty") and cStdJP re-posed uu7FdU ("premise gone"),
# both cancelled again by hand in the row review (ar-10072).
cancelled_moot() { [[ ${1,,} =~ ^(moot|premise\ gone)([^a-z]|$) ]]; }

# cancel_closes_row <closed reason> <row tags> <dead gate> -- true when the cancel is the human's dated words
# ("human <date>: ...", an agent can write "the human:") and they say to close or skip the work, and no other gate
# of the row is still pending. "releases are not human rows" says the question was wrong, not that the work is.
cancel_closes_row() {
  local rsn=$1 t=$2 dead=$3 g
  [[ $rsn =~ ^human\ [0-9]{4}-[0-9]{2}-[0-9]{2}[^:]*: ]] || return 1
  grep -Eiq "$SETTLE_SKIP_RE|\b(close|closed)\b" <<<"${rsn#*:}" || return 1
  for g in $t; do
    [ "$g" != "$dead" ] && [ -n "${GATE_ST[$g]+x}" ] && [ "${GATE_ST[$g]}" != dead ] && return 1
  done
  return 0
}

# drop_cancelled_row <profile> <project> <row id> <gate> <ask id> <closed reason> -- the human's cancel closes the
# row it gated, as their skip does (settle_other_answer). The gate is written without its #, which reads as a tag.
drop_cancelled_row() {
  local prof=$1 p=$2 id=$3 g=$4 aid=$5 rsn=$6 why
  why="ask $aid was cancelled, and its gate $g waited on it: $rsn"
  if np "$prof" ptask "$p" --owner agent drop "$id" --why "$why" </dev/null >/dev/null 2>&1; then
    logline "dropped $p row $id: $why"
  else
    say "settle_answered_gates: could not drop $p row $id ($why)"
  fi
}

# settle_routed_gate <profile> <project> <row id> <gate> <ask id> <ask> <closed reason> <row tags> <board json> -- a
# row gated on an ask agent-ask routed to the human's sheet (route_physical: a sheet row, the ask closed with
# `routed_row:`). That ask is never posed again: a
# post files a second row for the same act (18 orphan holds from hc-1712 and hc-1713, 2026-12-08, ar-8410). Cancelled
# after it was routed (agent-ask marks `routed_cancelled:`, or a later cancel's reason replaced "routed at ..."), the
# act is off whatever its row says, own or joined: the row is dropped when the human's dated words say close
# (cancel_closes_row), else it goes on the decision sheet (sheet_dead), never kept on the dead gate (ar-8874). Otherwise the ask stands for the act and the row keeps its
# #ask gate, and the wait shows as the ask, never as a hold the human could release (ar-8574). The ask is answered `done`
# when the sheet row closes (agent-ask's settle_released); the answered gate then comes off as any does. Returns 1, doing nothing, for an ask never routed, which the caller settles as any cancel.
settle_routed_gate() {
  local prof=$1 p=$2 id=$3 g=$4 aid=$5 ask=$6 rsn=$7 t=$8 board=$9
  [ -n "$(sed -n '/^routed_row: */{s///p;q;}' <<<"$ask")" ] || return 1
  if [ -n "$(sed -n '/^routed_cancelled: */{s///p;q;}' <<<"$ask")" ] ||
    [[ $(sed -n '/^closed_reason: */{s///p;q;}' <<<"$ask") != "routed at "* ]]; then
    if cancelled_by_human "$rsn" && cancel_closes_row "$rsn" "$t" "$g"; then
      drop_cancelled_row "$prof" "$p" "$id" "$g" "$aid" "$rsn"
    else
      sheet_dead "$prof" "$p" "$id" "$g" "ask $aid was cancelled after it was routed to the human's sheet (${rsn:-no reason given}), so no close of its row answers $g" "$board"
    fi
  fi
  return 0
}

repose_ask() {
  local prof=$1 p=$2 id=$3 g=$4 aid=$5 ask=$6 rsn=$7 f q kind ap opts='' n ctx new gate
  local -A A=()
  for f in question kind project options option_notes context recommend recommend_why; do
    A[$f]=$(sed -n "/^$f: */{s///p;q;}" <<<"$ask")
  done
  ctx=${A[context]}
  [[ $ctx != "$REPOSED_MARK"* ]] || return 1
  new=$(cat "$REPOSED/$aid" 2>/dev/null)
  # The record is the new ask's id.
  if [[ $new =~ ^[A-Za-z0-9_-]+$ ]] && ask_show "$new" >/dev/null; then gate="ask/$new${g#ask/$aid}"
  else
    # An ask filed with no project sits in _unscoped, which post refuses as no canonical project, so the
    # row's project asks it (ar-5747: IFvaqg on ar-3131 failed on every pass of 2026-12-07).
    q=${A[question]} kind=${A[kind]:-question} ap=${A[project]:-$p}
    [ "$ap" != _unscoped ] || ap=$p
    # A retry-or-drop ask ask_failed_rows posted (a `cleared` verdict names it) goes back as the gate it
    # is now, so the judge answers it; ones posted before 2026-11-23 were approvals.
    [ "$kind" != approval ] || ! jq -Rne --arg a "$aid" 'any(inputs | fromjson? | objects; .verdict == "cleared" and .ask == $a)' "$VERDICTS" >/dev/null 2>&1 || kind=gate
    [ -n "$q" ] || { say "settle_answered_gates: cancelled ask $aid has no question to pose again ($p row $id)"; return 1; }
    # `options:` holds the slugs and `option_notes:` their meanings, pipe-aligned; post takes slug=meaning
    # and refuses a bare slug, so a missing meaning (a gate's default approve|hold) reads as agent-ask's audit words.
    if [ -n "${A[options]}" ]; then
      local -a os ns
      IFS='|' read -r -a os <<<"${A[options]}"; IFS='|' read -r -a ns <<<"${A[option_notes]}"
      for n in "${!os[@]}"; do opts+="${opts:+|}${os[n]}=${ns[n]:-as the asker offered it}"; done
    fi
    ctx="$REPOSED_MARK ask $aid was cancelled (${rsn:-no reason given}) before anyone answered it, and board row $id ($p) waits on this answer.${ctx:+ $ctx}"
    # An action posted again goes to a human-sheet row, or joins one (ask_post): the row waits on the ask standing for it.
    if ! new=$(ask_post --kind "$kind" --project "$ap" ${prof:+--profile "$prof"} \
        ${opts:+--options "$opts"} ${A[recommend]:+--recommend "${A[recommend]}"} ${A[recommend_why]:+--why "${A[recommend_why]}"} \
        --context "$ctx" -- "$q"); then
      say "settle_answered_gates: could not pose cancelled ask $aid again for $p row $id ($new)"; return 0
    fi
    gate="ask/$new${g#ask/$aid}"
    mkdir -p "$REPOSED" && printf '%s\n' "$new" > "$REPOSED/$aid" ||
      say "settle_answered_gates: could not record $new as the re-post of $aid"
  fi
  if np "$prof" ptask "$p" --owner agent tag --add "$gate" --remove "$g" "$id" </dev/null >/dev/null 2>&1; then
    logline "posed cancelled ask $aid again as $new: $p row $id waits on it"
    echo "asked again about $p: $id (ask $aid was cancelled, now #$gate)"
  else
    say "settle_answered_gates: could not retag $p row $id from #$g to #$gate"
  fi
  return 0
}

# reconcile_plans ticks the phases each orphan's taken rows already closed (plan-tick-taken), then files, every pass
# and with no daily cap, the loose rows (reconcile_loose) and then each orphan of every approved plan, of any age,
# that no session holds (plan-unheld), the newest first. agent-queue plan-approved files a chain at approval, so the
# orphans that reach this are a plan whose epic: new proposal held that add, and a plan approved in a session the hook
# could not file from. A filing that fails or is held writes its reason to $DIR/plans-unfiled/<plan name>, which
# fleet-bench's plans_unqueued names beside the plan. Why no cutover: one left 35 approved plans for the human alone to
# file, and none was (ar-12392); the backlog that cutover rationed (53 phases at once, ar-7060) was settled plan by
# plan first (ar-12391).
reconcile_plans() {
  local unheld orphans c plan project out rc board rows open loose_filed=""
  unheld=$(agent-queue store plan-unheld --ledger "$PLAN_LEDGER" --quiet-min "$PLAN_QUIET_MIN") || return 0
  agent-queue store plan-orphaned <<<"$unheld" | agent-queue store plan-tick-taken | while IFS= read -r c; do logline "$c"; echo "$c"; done
  # The orphans are read before the loose rows are filed, and a plan reconcile_loose handed on (loose_filed) is
  # skipped below: its add ran this pass, and one that failed is filed by the next pass, not twice in this one. With
  # no plan unheld there is no orphan, but a held plan's loose rows still go to reconcile_loose (ar-12660).
  if [ -n "$unheld" ] && orphans=$(agent-queue store plan-orphaned <<<"$unheld"); then plan_fix_retire "$unheld" "$orphans"; else orphans=""; fi
  reconcile_loose "$unheld"
  [ -n "$orphans" ] || return 0
  # Blind when the board cannot be read: every orphan would look uncarried and be filed twice. A row in a sheet's
  # ## Waiting or aimed at a later release carries its plan too (crate::planlinks CARRY_FLAGS).
  board=$(notes board --json --later --waiting 2>/dev/null) && [ -n "$board" ] || return 0
  rows=$(agent-queue store plan-board-rows <<<"$board") || return 0
  while IFS= read -r c; do
    plan=$(jq -r .plan <<<"$c"); project=$(jq -r .project <<<"$c")
    grep -qxF -- "$plan" <<<"$loose_filed" && continue
    agent-queue store plan-carried --filed "$PLANS_FILED" -- "$plan" <<<"$rows" || [ $? -ne 1 ] && continue   # carried, or no answer: never filed on a guess
    open=$(agent-queue store plan-phase-list -- "$plan" | jq -r '[.[] | select(.state == "open") | .n | tostring] | join(",")')
    out=$(AGENT_QUEUE_START=0 agent-queue add --plan "$plan" --project "$project" --from auto:plans 2>&1); rc=$?
    if [ "$rc" -eq 0 ] || { [ "$rc" -eq "$AQ_EX_HELD" ] && grep -q '^held ' <<<"$out"; }; then
      plan_filed_mark "$plan" "$open"
      logline "filed $(basename "$plan") to run its open phases ($open): nothing carries them"
    elif [ "$rc" -eq "$AQ_EX_FINISHED" ]; then
      # every open phase already landed on an item that left its box unticked: nothing to carry, so it is
      # recorded like a filing and not retried each pass; a phase opened later is filed (ar-6523)
      plan_filed_mark "$plan" "$open"
      logline "left $(basename "$plan"): its open phases ($open) already landed on items; tick its boxes"
    elif [ "$rc" -eq "$AQ_EX_HELD" ]; then
      logline "left $(basename "$plan") for next pass: ${out##*$'\n'}"
      mkdir -p "$DIR/plans-unfiled" && printf '%(%s)T\theld: %s\n' -1 "${out##*$'\n'}" > "$DIR/plans-unfiled/${plan##*/}"
    elif plan_fix_row "$plan" "$project" "$out"; then
      plan_filed_mark "$plan" "$open"
    else
      say "could not file the phases of $plan: $out"
      mkdir -p "$DIR/plans-unfiled" && printf '%(%s)T\tagent-queue add --plan exited %s: %s\n' -1 "$rc" "${out##*$'\n'}" > "$DIR/plans-unfiled/${plan##*/}"
    fi
  done < <(jq -sc 'sort_by(-(.epoch // 0))[]' <<<"$orphans")
}

# reconcile_loose <plan-unheld lines> -- hand every approved plan its loose rows (plans-loose, read once) to
# plan_file_loose, an open plan or a finished one, its chain in flight or not, held by a session or not, in plans-loose's
# order (the newest approval first): a row a plan's epic or items found is that plan's work until a phase takes it
# (2026-12-11: 12 loose rows, all under plans with an open phase, which only a finished plan's rows ever reached,
# ar-9122; 2026-12-30: hc-2394 sat loose under a plan its session held, ar-12660). plans-loose names only plans with a
# `## Phases` section to add to, so this can file every row the KPI (plan_rows_loose) counts. A plan not on the
# plan-unheld lines is held: it gets its phases but no add. Loose rows that cannot be read file nothing. Each unheld
# plan handed on is added to the caller's loose_filed, one path a line.
reconcile_loose() {
  local loose plan held project rows
  loose=$(agent-queue store plans-loose --ledger "$PLAN_LEDGER" 2>/dev/null) &&
    [ -n "$loose" ] || return 0
  # four lines for each plan with loose rows: its path, held or unheld, its project, its rows as one JSON array (@tsv
  # would escape the backslashes in a title), so a plan with none costs no fork
  while IFS= read -r plan && IFS= read -r held && IFS= read -r project && IFS= read -r rows; do
    plan_file_loose "$plan" "$project" "$(jq -c '.[]' <<<"$rows")" "$held"
    [ "$held" = held ] || loose_filed+="$plan"$'\n'
  done < <(jq -rn --slurpfile u <(printf '%s\n' "$1") --slurpfile l <(printf '%s\n' "$loose") '
    ($u | map({key: (.plan | split("/") | last), value: (.project // "")}) | from_entries) as $unheld
    | reduce $l[].plan as $p ([]; if index([$p]) then . else . + [$p] end) | .[] as $plan | ($plan | split("/") | last) as $b
    | ($plan, (if $unheld | has($b) then "unheld" else "held" end), ($unheld[$b] // ""),
       ([$l[] | select(.plan == $plan) | {row, project, title}] | tojson))')
}

# plan_filed_mark <plan> <open phases> -- add reconcile_plans' filing record (PLANS_FILED): "<plan><TAB><n,n>", the
# phases open then (plan-carried). A record from before P9 carries two more fields, the count filed and its day, which
# nothing reads now.
plan_filed_mark() { mkdir -p "$DIR" && printf '%s\t%s\n' "$1" "$2" >> "$PLANS_FILED" && rm -f "$DIR/plans-unfiled/${1##*/}"; }


# plan_file_loose <plan> <project> <loose rows, one {row, project, title} JSON a line> <held|unheld> -- append one unchecked
# `P<n> close out <row>: <title> (takes <row>) (independent)` phase (plan-take-loose) to the plan's checklist for each loose row, then file them:
# agent-queue add --plan files a new phase on a chain in flight, and the whole chain of a plan whose phases all
# landed, each at the higher priority of the plan and the row it takes (plan_takes_rank). The lines are written
# before the add, so a failed add leaves an open phase the next pass files (reconcile_plans, plan-carried). A held
# plan gets the lines and no add: an add on it would queue its holder's own phases a second time (planlinks::unheld),
# so its holder builds them or, once it lets go, the orphan pass files them.
plan_file_loose() {
  local plan="$1" project="$2" taken rows=() out rc open
  taken=$(agent-queue store plan-take-loose -- "$plan" <<<"$3" 2>&1) || { say "could not add the phases for its loose rows to $plan: $taken"; return 0; }
  mapfile -t rows < <(cut -f2 <<<"$taken")
  [ "$4" = unheld ] || { logline "added a phase for each loose row (${rows[*]}) to $(basename "$plan"); its session holds it, so none is filed"; return 0; }
  open=$(agent-queue store plan-phase-list -- "$plan" | jq -r '[.[] | select(.state == "open") | .n | tostring] | join(",")')
  out=$(AGENT_QUEUE_START=0 agent-queue add --plan "$plan" --project "$project" --from auto:plans 2>&1); rc=$?
  if [ "$rc" -eq 0 ] || { [ "$rc" -eq "$AQ_EX_HELD" ] && grep -q '^held ' <<<"$out"; }; then
    plan_filed_mark "$plan" "$open"
    logline "filed $(basename "$plan") a phase for each loose row (${rows[*]}): no phase took them"
  else
    logline "added a phase for each loose row (${rows[*]}) to $(basename "$plan"); filing them left for next pass: ${out##*$'\n'}"
  fi
}

# plan_cause <plan> -> its fix(plan) row's cause: plan:<file name, .md off, each byte notes takes no cause
# of as ->, a run of - as one>
plan_cause() {
  local b=${1##*/}
  printf 'plan:%s\n' "$(printf '%s' "${b%.md}" | tr -c 'A-Za-z0-9._' '-' | tr -s '-' | cut -c1-120)"
}

# plan_fix_retire <plan-unheld lines> <plan-orphaned lines> -- on each board of a project with an unheld plan,
# closes the fix(plan) rows whose plan this pass judged and found no orphan: fixed and filed (an item names it) or
# finished. A row whose plan the pass did not judge (a live session holds it, or it left the ledger window) stays:
# a dry run lists the open causes, and only an unheld plan's leaves the keep list. Called only on a complete
# orphan read: a blind one would close every row.
plan_fix_retire() {
  local project board keep open cleared c
  while IFS= read -r project; do
    board=$(agent-core project board "$project")
    [ -n "$board" ] || continue
    mapfile -t keep < <(jq -r --arg p "$project" 'select(.project == $p) | .plan' <<<"$2" | while IFS= read -r plan; do plan_cause "$plan"; done)
    open=$(notes ptask "$board" --owner agent retire --origin fleet-dispatch --within plan: --keep "${keep[@]}" --dry-run 2>/dev/null </dev/null) ||
      { say "could not read the fix(plan) rows on $board"; continue; }
    open=$(sed -n 's/^would retire .* (cause \(.*\))$/\1/p' <<<"$open")
    cleared=$(jq -r --arg p "$project" 'select(.project == $p) | .plan' <<<"$1" | while IFS= read -r plan; do plan_cause "$plan"; done)
    c=$(grep -vxF -f <(printf '%s\n' "$cleared") <<<"$open") || true
    [ "$c" != "$open" ] || continue
    [ -z "$c" ] || mapfile -t -O "${#keep[@]}" keep <<<"$c"
    notes ptask "$board" --owner agent retire --origin fleet-dispatch --within plan: --keep "${keep[@]}" >/dev/null 2>&1 </dev/null ||
      say "could not retire the cleared fix(plan) rows on $board"
  done < <(jq -r '.project // empty' <<<"$1" | sort -u)
}

# plan_fix_row <plan> <project> <agent-queue output> -- when agent-queue refused the plan's Phases
# checklist, file one fix(plan) row on the project's board with the plan's cause (plan_fix_retire closes it once
# the plan is no orphan), so the plan is fixed once rather than retried every pass; fails when the refusal is
# anything else or the row could not be filed.
plan_fix_row() {
  local why board rc=0
  why="${3##*$'\n'}"; why="${why#agent-queue: }"; why="${why#--plan *: }"
  [[ "$why" == "could not read its Phases checklist: "* ]] || return 1
  why=$(tr -cd ' -~' <<<"${why#could not read its Phases checklist: }" | tr -d '#' | cut -c1-160)
  board=$(agent-core project board "$2")
  [ -n "$board" ] || return 1
  notes ptask "$board" --owner agent add --why fault "fix(plan): $(basename "$1" .md): agent-queue refuses its Phases checklist ($why); fix it, then agent-queue add --plan $1 #size/s" \
    --origin fleet-dispatch --cause "$(plan_cause "$1")" >/dev/null 2>&1 || rc=$?
  # 3: an open twin, or the item that owns its cause holds it; 4: the outbox took it, where inbox-triage joins a later twin.
  case "$rc" in 0|3|4) logline "filed a fix row for $(basename "$1"): agent-queue refuses its Phases checklist" ;; *) return 1 ;; esac
}

# epic_verify_task <profile> <project> <epic id> <title> <evidence dir> -> the task of a verify item
# (reconcile_epics): what the epic promised, proof of it seen live, and the epic closed on that proof.
# item_brief gives a `verify` item the proof brief's close (its own story row and the item), never a PR.
# <evidence dir> is the evidence store reconcile_epics made, where the session keeps a file it cites as proof (ar-9787).
epic_verify_task() {
  local pf=''
  [ -z "$1" ] || pf=" --profile $1"
  echo "Verify epic $3 on $2: \"$4\". Every leaf has landed, so it waits on proof of its outcome, and a PR only proves a leaf landed."
  echo "Read what it promised: its row on the human sheet and its leaves, plans and PRs (notes$pf projects --roadmap $2 --json). Then see that outcome work live and keep the evidence: a run id, a URL, a command and its output, and a file kept as proof (a screenshot, a saved feed) saved as $5/$3-<what>-<date>-<time>.<ext>, its path named in the proof."
  echo "Count started or unowned board rows with \`fleet-dispatch row-state --dry-run --json\`, never an ad hoc scan of item: lines: select \`rows[]\` on \`.project\` (and \`.key\`, \`.state\`), a row is unowned when \`.live\` is false. \`counts[]\` and \`board_unowned_rows\` cover the whole board. rc 1 above 0 still prints the JSON; rc 2 prints \`unreadable:\`, which is no count."
  echo "When it works, close the epic on that evidence: notes$pf ptask $2 done $3 --proof \"<evidence>\". An open check(...): verify $3 row on the human sheet is this same check: close it with the same proof."
  echo "When part of it does not work, send one follow-up per gap under the epic (notes$pf ptask $2 --owner agent add --detail \"goal: <the outcome that gap must reach>\" --detail \"check: <a command or observable state that proves it>\" -- \"fix(<area>): <gap> #size/<s|m|l> #of/$3\", which goes to the outbox for inbox-triage to file, or onto the board while inbox-triage is off). Every gap row carries both the goal: and the check: line: without them the board's ready check keeps the row in the Inbox and the epic stalls. Leave the epic open, and close this item with those gaps named as its proof: the rows filed, once they land, queue the epic's next verify."
  echo "Only when no artifact can prove it (a look, a feel, a play only the human can judge) post one agent-ask naming what to try and what counts as yes, and once they answer yes close the epic with --proof \"human: <their words>\"."
}

# reap_archive <slug> <server> <tmux session> <host> <item json> -- <host> is the item's (empty: this machine); once settle_item has moved the item out of running
# (into review, requeued, closed, or back on its row), the gone run's worktree is archived on its host with `wt archive`,
# which keeps a landed, occupied or submodule-holding tree and removes one only after its bundle verifies; the journal
# names the bundle. The note is left as settle_item wrote it: epics and the requeue guards match its head.
# A dispatched session is named after its wt slot (`<repo>-agent-<n>`); any other name has no tree, and a slot
# another open item now names (recycled) is that item's. A running item keeps the tree: restore and ask-resume
# reopen the run in it. A review item's PR head is pushed and its lander works in `gh pr checkout`, so its tree goes
# too, tried once per run: reap settles a review item every pass, and each try is an ssh and a fetch
# ($DIR/archived/<slug>@<session>@<started>, pruned by reap_sweep). The mark is written once wt has answered (archived,
# kept on purpose: landed, occupied, or no tree left) or another item holds the slot; an ssh or state-read failure tries again next pass.
# Why: a run that died mid-work was requeued, a later run in another slot closed it ok, and the dead run's tree sat
# held with no owner (razer 2026-12-12: about 20 of 36 held dotfiles slots, ar-9532); review items held 13 of
# hp-victus's 66 dotfiles trees with no session (2026-12-15, dispatch-stall-after-thursday P2).
reap_archive() {
  local slug=$1 sess=$3 host=$4 out rc mark=''
  [[ "$sess" =~ -agent-[0-9]+$ ]] || return 0
  case $(item_state "$slug" "$5") in
  running) return 0 ;;
  review)
    mark="$DIR/archived/${slug//\//_}@${host:+$host:}$sess@$(jq -r '.started // "" | gsub("[^0-9A-Za-z]"; "")' <<<"$5" 2>/dev/null)"
    [ ! -e "$mark" ] || return 0 ;;
  esac
  out=$(active_items | dispatch_store slot-holder --me "${FLEET_HOST:-}" --slug "$slug" --session "$2:$sess" --host "$host") ||
    { logline "reaped $sess: queue item $slug's tree not archived: the queue did not read"; return 0; }
  [ -z "$out" ] || { archive_mark "$mark"; logline "reaped $sess: queue item $slug's tree not archived: queue item $out holds that slot now"; return 0; }
  out=$(on_host "$host" wt archive "$sess" 2>&1); rc=$?
  case $rc in 0 | 1) archive_mark "$mark" ;; esac
  if [ "$rc" = 0 ] && [[ "$out" =~ archived\ [^[:space:]]+\ to\ ([^[:space:]]+) ]]; then
    logline "reaped $sess: queue item $slug's tree archived${host:+ on $host} to ${BASH_REMATCH[1]}; wt revive puts it back"
  else
    out=$(tail -n1 <<<"$out")
    logline "reaped $sess: queue item $slug's tree not archived${host:+ on $host} (wt archive rc $rc): ${out:-no output}"
  fi
}

# archive_mark <mark> -- record reap_archive's try for a review run (empty: not one). A failed write is logged:
# without its mark, every pass tries that archive again.
archive_mark() {
  [ -z "$1" ] || { mkdir -p "${1%/*}" && : >"$1"; } ||
    logline "reap: could not write the archive mark $1; the next pass tries that tree again"
}
# Rust or bash: Rust, `src/dispatch/` | carried by: ar-8104 (P30) | system: dispatch
