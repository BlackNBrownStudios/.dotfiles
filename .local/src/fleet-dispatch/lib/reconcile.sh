# shellcheck shell=bash
# fleet-dispatch lib/reconcile.sh: After a reap, reconciles the board with the queue: answered and moved gates, failed-row asks, orphaned starts and plan reconcile.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# own_record <slug> <item json> -- the slug names this record: agent-queue show and set read a reused
# slug's newest item, so a write by slug for an older record would land on another item (land_row).
own_record() { [ "$(agent-queue show "$1" --json 2>/dev/null | jq -r '.file // ""')" = "$(jq -r '.file // ""' <<<"$2")" ]; }

# land_orphan <slug> [open] [item json] -- a started row whose item ended ok before its PR merged (closed by hand
# before agent-queue refused that): the row goes by that PR, not by the orphan timer. A merged:
# commit, or a PR its forge reads as MERGED (item_pr_state, then recorded), goes to close_row; OPEN leaves it started for the
# merge. Returns 1 when no PR holds the row, so the timer decides: no PR, closed unmerged, or a pr: its
# forge says does not exist (said on each pass, since no later read finds it either); 2 when the forge
# did not answer. `open` lets close_row close a row not started, and the item json reads that record
# instead of the slug's newest (land_row).
land_orphan() {
  local it=${3:-} oid info state
  [ -n "$it" ] || it=$(agent-queue show "$1" --json 2>/dev/null) || return 1
  oid=$(jq -r '.merged // ""' <<<"$it")
  if [ -z "$oid" ]; then
    [ -n "$(jq -r '.pr // ""' <<<"$it")" ] || return 1
    info=$(item_pr_state "$1" "$it") || {
      [ $? = 3 ] || return 2
      say "land_orphan: $1: the forge has no PR $(jq -r .pr <<<"$it"), so no PR holds its row"; return 1
    }
    read -r state oid _ <<<"$info"; oid=${oid#-} oid=${oid//,/ }
    case "$state" in
    # From land_row, an open PR holds the row only for an item that ended ok: a failed or cancelled
    # run's PR left open is nobody's, and must not keep a held row from its ask.
    OPEN) [ -z "${3:-}" ] || [ "$(jq -r '.outcome // ""' <<<"$it")" = landed ] || return 1; return 0 ;;
    MERGED) [ -n "$oid" ] || return 1
      ! own_record "$1" "$it" || agent-queue set "$1" "merged=$oid" >/dev/null || return 1
      it=$(jq -c --arg m "$oid" '.merged = $m' <<<"$it") ;;
    *) return 1 ;;
    esac
  fi
  close_row "$1" "${2:-}" "$it"
}

# parent_wait <slug> <key> <row line> <close error> <pr> <oid> <profile> <project> [--agent] -- rc 0 when a started parent's close was refused for open children: un-started (row_parent_unstart, as agent-land does), notes closes it with the last child; left started, it read as
# board_orphan_started (ar-9698). An open row (land_row's `open`) is rc 1, for reap_stuck: notes' unstart is a no-op that exits 0 there.
parent_wait() {
  local r
  [[ $3 == '- [/]'* ]] && r=$(row_parent_unstart "$1" "$2" "$4" ${7:+--profile "$7"} ptask "$8" "${@:9}") || return 1
  reap_unstuck "$1"; logline "$r"; echo "$r"
  settle_event "$8" "row un-started on merge proof: it closes with its open children" --item "$1" --id "$2" --pr "$5" --sha "$6"
}

# land_row <project> <row id> -- an open agent row whose work merged while it stayed open: each done
# item naming it with a PR, newest first, goes to land_orphan with its own record, so a later run
# under the same slug (agent-queue show reads the newest) does not hide the one that landed. On
# 2026-11-22 ar-225's ok item hid behind its failed rerun, ar-3634's behind a re-fill, and both rows
# were asked about again. A partial landing is not the row's work (ar-1270). Returns land_orphan's
# 0 (closed, or a PR still open) or 2 (the forge did not answer) from the first item that is not 1;
# 1 when no PR of any item merged or is open; 3 when the done items cannot be read.
land_row() {
  local it rc
  row_done_items || return 3
  while IFS= read -r it; do
    rc=0; land_orphan "$(jq -r .slug <<<"$it")" open "$it" </dev/null || rc=$?
    [ "$rc" = 1 ] || return "$rc"
  done < <(jq -sc --arg r "$1:$2" 'map(select(.row == $r and .partial != "yes")) | sort_by(.finished // "") | reverse | .[]' <<<"$ROW_DONE")
  return 1
}

# row_done_items -- ROW_DONE: every done queue item that names a row and a PR, a JSON object a line,
# read once a process (about 2 s over every done item) and only by a pass that needs it.
row_done_items() {
  [ -z "${ROW_DONE+set}" ] || return 0
  local d
  d=$(agent-queue list --json --state done --since 3650d 2>/dev/null | jq -c 'select((.row // "") != "" and (.pr // "") != "")') || return 1
  ROW_DONE=$d
}

# promote_cut <project> <id> -- exit 0 when the row's promote stopped between its two writes: in the notes ingest
# record, since the row was last open (added, filed, unstarted or reopened), fleet-dispatch started it (promote's
# `ptask start`) and no item, promote or land event followed. A pass killed there (RuntimeMaxSec at 13:17:02 on
# 2026-12-07, one second after it started ar-8018) leaves the row started with no item, and nothing else hands it
# back before the timer (ar-6517). A start that follows an item's move (a requeued item running again) has its item
# events beside it, so it is no cut. A record it cannot read is no proof: exit 1.
promote_cut() {
  [ -r "$NOTES_INGEST" ] || return 1
  # shellcheck disable=SC2016
  { grep -F "\"id\":\"$2\"" "$NOTES_INGEST" || true; } | jq -se --arg p "$1" '
    [.[] | select(.from == $p)] as $ev
    | ([$ev | to_entries[] | select(.value.action | IN("added", "filed", "unstarted", "reopened")) | .key] | max // -1) as $open
    | $ev[$open + 1:]
    | any(.action == "started" and .by == "fleet-dispatch" and .stage == "backlog")
      and all(.stage | IN("queue", "promote", "land") | not)' >/dev/null 2>&1
}

# orphan_settle <profile> <project> <id> <done items> -- settle an agent orphan seen past DISPATCH_REAP_GRACE before the timer; exit 1
# leaves it to the timer. A row whose newest item closed ok with no PR lost the close its move wrote (agent-queue
# reclose): closed with the item as proof, not un-started at the timer to be filled and refused again. A row whose
# promote was cut before its add (promote_cut) owns no item and never will: un-started with no failed verdict, since
# the pass that died failed, not the row; the next fill promotes it again. A row whose newest item ended failed or
# cancelled and was never settled (orphan_item_ended) is handed back as settle_row would have.
orphan_settle() {
  local out
  if out=$(agent-queue reclose "$2:$3" 2>/dev/null); then
    logline "settled orphan $2 agent row $3: its item closed ok with no PR (${out%%$'\n'*})"
    settle_event "$2" "orphan row settled on its item: ${out#*" board row $3 "}" --id "$3"
    echo "settled $2: $3 (${out#*" board row $3 "})"
  elif promote_cut "$2" "$3"; then
    np "$1" ptask "$2" --agent unstart "$3" >/dev/null 2>&1 || { logline "orphan $2 agent row $3: its promote was cut, un-start failed"; return 1; }
    logline "un-started orphan $2 agent row $3: its promote stopped before it filed an item"
    settle_event "$2" "orphan row un-started: its promote stopped before it filed an item" --id "$3"
    echo "un-started $2: $3 (its promote stopped before it filed an item)"
  elif orphan_item_ended "$1" "$2" "$3" "$4"; then
    :
  else
    return 1
  fi
}

# orphan_item_ended <profile> <project> <id> <done items> -- exit 0 when the row's newest failed or cancelled agent item was
# settled by settle_row now (un-started with a failed verdict, or dropped on the human's cancel). That item left the
# row started with nothing to own it: reap_done_rows reads only today's and yesterday's finished items, so an item
# that ended before then (a reap that did not run, a hold, a dead worker) was never settled, and the row waited the
# full DISPATCH_ORPHAN_ROW_HOURS unowned (ar-8775). Exit 1, leaving the row to the timer, when no such item exists,
# when its failure is already on record (the row was started again with no item, so charging it twice would hold the
# row early), or when the row is still started.
orphan_item_ended() {
  local slug
  slug=$(jq -rs --arg r "$2:$3" 'map(select(.row == $r and (.lane // "agent") == "agent" and .status != "ok")) | sort_by(.finished // "") | last | .slug // empty' <<<"$4") || return 1
  [ -n "$slug" ] || return 1
  ! grep -qsF "\"reason\":\"queue item $slug ended" "$VERDICTS" || return 1
  settle_row "$slug"
  [[ "$(row_line "$1" "$2" agent "$3")" != '- [/]'* ]]
}

# unstart_orphans -- a row started that no active queue item or gated row owns (row_owned in plan-phases.sh) is an
# orphan: its session never filed an item, or died before reap could see one. If an item landed
# (outcome landed) in the last DISPATCH_ORPHAN_HOURS plus a day names it, its PR decides first (land_orphan); a PR open
# longer than that falls to the timer. An agent row whose newest item closed ok with no PR, not reopened since, is closed
# with that item as proof (agent-queue reclose): the close its move wrote was lost, on a worker whose notes
# did not sync (ar-6517); a parent with open children is un-started, to close with them. An agent row whose promote was
# cut before its add (promote_cut) is un-started past the same grace, with no verdict. An agent row whose newest item ended failed or cancelled, too old for reap_done_rows, is settled as settle_row would past the same grace (orphan_item_ended). A row seen orphaned on every pass for DISPATCH_ORPHAN_ROW_HOURS is un-started and given a failed verdict, as
# settle_row does, so it is judged again (an agent row is also held and asked about at DISPATCH_FIX_TRIES
# failures, ask_failed_rows); the grace keeps a
# session that started a row a minute ago from losing it. First sightings live in $DIR/orphans.tsv
# (profile, project, key, first seen, and `human` for a human-sheet row); a row that stops being one drops out.
# A human-sheet row is the fleet's only while its marker carries the `run:` agent-queue writes when its
# item runs (unstart and done take it off): the human flips their own `[/]` in nvim with none, and that
# row is never touched, even when an item once named it; nor is any human row of a profile with automation off. A queue or board it cannot read changes nothing. The board feed covers every profile, as the KPI does.
unstart_orphans() {
  local items done_list landed board feed owners prof name key lane first now slug marker tag flag=() seen=''
  ! settle_held || return 0
  feed=$(notes board --json 2>/dev/null) && board=$(jq -ce '.rows | arrays' <<<"$feed") || return 0
  items=$(agent-queue list --json 2>/dev/null) || return 0
  # A row an active item or a gated board row owns (row_owned: its row, its takes, or its plan's live chain) is no orphan.
  owners=$({ printf '%s\n' "$items"; plan_gated_rows "$feed"; } | jq -cs .) || return 0
  done_list=$(agent-queue list --json --state done --since "$(date -d "-$((DISPATCH_ORPHAN_HOURS / 24 + 1)) days" +%F)" 2>/dev/null) || return 0
  landed=$(jq -rs 'map(select(.outcome == "landed" and (.row // "") != "")) | sort_by(.finished)
    | .[] | "\(.lane // "agent")\t\(.row | sub(":"; "\t"))\t\(.slug)"' <<<"$done_list")
  mkdir -p "$DIR"
  now=$(date +%s)
  # \x1f, not a tab: tab is IFS whitespace, so an empty field would take the next one's place.
  while IFS=$'\x1f' read -r prof lane name key marker; do
    [ "$prof" != - ] || prof=''
    if [ "$lane" = human ]; then
      [[ " $marker " =~ [[:space:]]run:[0-9] ]] || continue
      flag=() tag=$'\thuman'
    else
      flag=(--agent) tag=''
    fi
    slug=$(K="$lane"$'\t'"$name"$'\t'"$key" awk -F'\t' '$1"\t"$2"\t"$3 == ENVIRON["K"] { s = $4 } END { print s }' <<<"$landed")
    [ -n "$slug" ] && land_orphan "$slug" && continue
    # An agent row's sighting has four columns (the form before human rows were swept), a human row's a fifth.
    first=$(K="${prof:--}"$'\t'"$name"$'\t'"$key" L="$lane" awk -F'\t' \
      '$1"\t"$2"\t"$3 == ENVIRON["K"] && ($5 == "" ? "agent" : $5) == ENVIRON["L"] { print $4; exit }' "$DIR/orphans.tsv" 2>/dev/null)
    first=${first:-$now}
    # Seen orphaned for DISPATCH_REAP_GRACE first, so a row a session started a moment ago keeps it while its item is filed.
    [ "$lane" = agent ] && [ $(( now - first )) -ge "$DISPATCH_REAP_GRACE" ] && orphan_settle "$prof" "$name" "$key" "$done_list" && continue
    if [ $(( now - first )) -lt $(( DISPATCH_ORPHAN_ROW_HOURS * 3600 )) ]; then
      seen+="${prof:--}"$'\t'"$name"$'\t'"$key"$'\t'"$first$tag"$'\n'
      continue
    fi
    np "$prof" ptask "$name" "${flag[@]}" unstart "$key" >/dev/null 2>&1 ||
      { logline "orphan $name $lane row $key: un-start failed"; continue; }
    jq -cn --arg p "$name" --arg l "$lane" --arg k "$key" --arg at "$(date -Iseconds)" --arg h "$DISPATCH_ORPHAN_ROW_HOURS" \
      '{project: $p, lane: $l, key: $k, verdict: "failed", reason: "started \($h)h with no queue item", at: $at}' >> "$VERDICTS"
    logline "un-started orphan $name $lane row (started ${DISPATCH_ORPHAN_ROW_HOURS}h with no queue item): $key"
    settle_event "$name" "orphan row un-started: ${DISPATCH_ORPHAN_ROW_HOURS}h with no queue item" --id "$key"
    echo "un-started $name: $key (started with no queue item)"
  done < <(jq -r --slurpfile own <(printf '%s' "$owners") "$ROW_OWNED_JQ"'$own[0] as $own | .[] | select(.state == "doing" and (.lane == "agent" or (.lane == "human" and .automation != false)))
    | select(row_owned($own) | not)
    | [(if (.profile // "") == "" then "-" else .profile end), .lane, .project, (.id // (.text | ascii_downcase)),
       (((.raw // "") | capture("<!--(?<m>[^>]*)-->") | .m) // "")] | map(tostring | gsub("[\u001f\n]"; " ")) | join("\u001f")' <<<"$board")
  printf '%s' "$seen" > "$DIR/orphans.tsv.new" && mv "$DIR/orphans.tsv.new" "$DIR/orphans.tsv"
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

# cancel_shaped_away -- a queued shaping item (route_rows `shape`) whose row reads closed by id (done, or dropped: a
# split by hand, the human's drop) is cancelled as moot, its why the row's marker: its brief is to rewrite or split
# a row no board shows open any more, so a start would only find that out, and left queued it reads as live work.
# Only a queued one: a started item's session is the one shaping, and closes its own item. A row the id read does not
# return, a read that fails, or a row with no id changes nothing. Why: on 2026-12-17 a plan session split ar-8625 into
# ar-10136 and ar-10137 while its shaping item sat queued, and it stayed queued until a session cancelled it by hand (ar-10153).
cancel_shaped_away() {
  local items closed slug id why out
  local -a ids=()
  ! settle_held || return 0
  items=$(agent-queue list --json --state queued 2>/dev/null | jq -c 'select(((" " + (.tags // "") + " ") | contains(" shaping "))
    and ((.row // "") | test(":[a-z]{2,4}-[0-9]+$"))) | {slug, id: (.row | split(":")[-1])}') || return 0
  [ -n "$items" ] || return 0
  while IFS= read -r id; do ids+=(--id "$id"); done < <(jq -r .id <<<"$items" | sort -u)
  closed=$(notes board --json "${ids[@]}" 2>/dev/null | jq -c '[.rows[]? | select(.id != null)] | group_by(.id)
    | map(select(all(.state == "done")) | {key: .[0].id, value: ((.[0].marker // "") | (capture("(?<d>dropped: .*)$").d // "done"))}) | from_entries') || return 0
  while IFS=$'\x1f' read -r slug id why; do
    [ -n "$slug" ] || continue
    if ! out=$(agent-queue cancel "$slug" --as moot --why "row $id closed before its shaping started${why:+ ($why)}" </dev/null 2>&1); then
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
# recommended start (an agent tries it again with DISPATCH_FIX_TRIES more tries), or leave when one failure holds at
# once. The sheet is an approval, so only the human answers it, and it offers no drop: only the human drops a row
# (plan naur P4). A `cleared` record naming the sheet ends the hold once the row is on it, so only the answer
# decides (settle_sheet_line); a row that did not join keeps its hold and joins on the next reap. A started, done or
# dropped row, a human-lane row (the human's own Start ignores verdicts) and a row with no id are left alone.
ask_failed_rows() {
  local held board prof p key text fails n hold why rec aid rc
  local -A sheet_of=()
  held=$(judged_keys | awk -F'\t' '$2 == "agent" && $4 == "*" && $5 == "*"')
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
      '[inputs | fromjson? | objects | select(.project == $p and .lane == "agent" and .key == $k and (.verdict == "failed" or .verdict == "cleared"))]
       | (to_entries | map(select(.value.verdict == "cleared") | .key) | max // -1) as $c | .[$c + 1:]
       | "\(length)\t\(any(.[]; .hold == true))\t\(map(.reason // "no reason recorded") | join("; "))"' "$VERDICTS" 2>/dev/null | tr -cd '\t -~')
    IFS=$'\t' read -r n hold why <<<"$fails"
    why=${why:0:600} rec=start
    [ "$hold" != true ] || rec=leave
    sheet_join "$prof" "$p" "$key" "$rec" "its last $n runs failed: $why; $text" "$board" ||
      { logline "ask_failed_rows: $p agent row $key did not join its board's decision sheet"; continue; }
    aid=${sheet_of[$prof/$p]}
    jq -cn --arg p "$p" --arg k "$key" --arg a "$aid" --arg at "$(date -Iseconds)" \
      '{project: $p, lane: "agent", key: $k, verdict: "cleared", reason: "asked the human: decision sheet \($a)", ask: $a, at: $at}' >> "$VERDICTS" ||
      { logline "ask_failed_rows: could not record $p agent row $key's move to sheet $aid, so its hold stays"; continue; }
    logline "put $p agent row $key on decision sheet $aid after $n failures"
    echo "asked about $p: $key (failed $n times, decision sheet $aid)"
  done < <(jq -r '.rows[]? | select(.state == "open" and .lane == "agent" and (.owner // "agent") == "agent" and .id != null)
    | [.profile // "", .project, .id, ((.text // .raw // "") | gsub("[^ -~]|[#\"]"; ""))[0:120]]
    | join("\u001f")' <<<"$board")
  return 0
}

# sheet_pick <row id> <answer> <sheet context> [project] -> what the answer on a decision sheet does to that row's
# line: start, sheet, leave, drop or inbox, else nothing (the answer does not decide it). The row's own word first
# ("gm-4 sheet", "gm-4: leave", "gm-4:leave"; drop only so, by the human's word); on a project line ([project] given),
# then the project's word ("gungan inbox", PROJECT_WORD: no drop); else the one bulk option the rest of the answer
# names, every "<id> <word>" pair cut: recs is the line's own recommendation (a project line's "(project, leave)" or "(project, inbox)", project_join), start-all,
# sheet-all and leave-all their word. inbox is a project line's word alone: a row's own inbox elsewhere decides nothing.
SHEET_WORD='([[:space:]]*[:=][[:space:]]*|[[:space:]]+)(start|sheet|leave|drop|inbox)([^a-z0-9_-]|$)'
PROJECT_WORD='([[:space:]]*[:=][[:space:]]*|[[:space:]]+)(start|sheet|leave|inbox)([^a-z0-9_-]|$)'
sheet_pick() {
  local id=${1,,} a=${2,,} ctx=$3 p=${4:-} re rest o b=''
  p=${p,,}
  re="(^|[^a-z0-9_-])$id$SHEET_WORD"
  if [[ $a =~ $re ]]; then
    { [ "${BASH_REMATCH[3]}" != inbox ] || [ -n "$p" ]; } && printf '%s' "${BASH_REMATCH[3]}"
    return 0
  fi
  re="(^|[^a-z0-9_-])$p$PROJECT_WORD"
  [ -n "$p" ] && [[ $a =~ $re ]] && { printf '%s' "${BASH_REMATCH[3]}"; return 0; }
  rest=$(sed -E "s/(^|[^a-z0-9_-])[a-z]+-[0-9]+$SHEET_WORD/\1 \4/g" <<<"$a")
  for o in recs start-all sheet-all leave-all; do
    [[ $rest =~ (^|[^a-z0-9_-])$o([^a-z0-9_-]|$) ]] || continue
    [ -z "$b" ] || return 0
    b=$o
  done
  case "$b" in
    recs)
      if [ -n "$p" ]; then re="(^| )- $p \\(project, (leave|inbox)\\)"; else re="(^| )- $id \\((start|sheet|leave)"; fi
      [[ ${ctx,,} =~ $re ]] && printf '%s' "${BASH_REMATCH[2]}" ;;
    ?*) printf '%s' "${b%-all}" ;;
  esac
  return 0
}

# settle_sheet_line <profile> <project> <row id> <gate> <sheet id> <ask file> <row tags> <board json> -- do what the
# answered sheet says to one of its rows (sheet_pick), never SETTLE_SKIP_RE over the whole answer, so a "gm-4 drop"
# there drops gm-4 alone: start retags it #ask/<sheet>, a gate the answer clears, so the row is gated work picks start
# with no verdict; sheet moves it to the human lane (sheet_row, the capability its line names); leave retags it
# #ask/<sheet>/left, which no sheet asks about again and no state reads as stuck; drop drops it on the human's words;
# inbox, on a project line (#ask/<sheet>/project) alone, unfiles it to its project's Inbox, "reopen <id>" in its
# drop; an answer that does not decide it puts it on the board's next sheet, its recommendation kept. A bare
# #ask/<sheet> (a start) reads dead only on an answer that names several options; that row goes on the next sheet too.
settle_sheet_line() {
  local prof=$1 p=$2 id=$3 g=$4 aid=$5 ask=$6 t=$7 ans ctx pick cap="" why re g2 pl=''
  [[ $g == */line || $g == */project ]] || { sheet_rejoin "$prof" "$p" "$id" "$g" "$aid" "$ask" "your answer on sheet $aid named several options" "$8"; return 0; }
  [[ $g != */project ]] || pl=$p
  ans=$(sed -n '/^answer: */{s///p;q;}' <<<"$ask"); ctx=$(sed -n '/^context: */{s///p;q;}' <<<"$ask")
  pick=$(sheet_pick "$id" "$ans" "$ctx" "$pl")
  why="the human answered \"$(tr -cd ' -~' <<<"$ans" | tr -d '#<>' | cut -c1-160)\" on decision sheet $aid"
  case "$pick" in
    start|leave)
      g2="ask/$aid"; [ "$pick" = start ] || g2="ask/$aid/left"
      np "$prof" ptask "$p" --agent tag --add "$g2" --remove "$g" "$id" </dev/null >/dev/null 2>&1 ||
        { say "settle_answered_gates: could not retag $p row $id from #$g to #$g2"; return 0; } ;;
    sheet)
      re="(^| )- $id \\(sheet, capability: ([^)]+)\\)"; [[ $ctx =~ $re ]] && cap="capability: ${BASH_REMATCH[2]}"
      sheet_row "$prof" "$p" "$id" " #${t// / #}" ${cap:+"$cap"} || { say "settle_answered_gates: notes would not move $p $id to the human lane"; return 0; }
      np "$prof" ptask "$p" tag --remove "$g" "$id" </dev/null >/dev/null 2>&1 ||
        say "settle_answered_gates: $p row $id moved to the human lane, but #$g stayed on it" ;;
    drop)
      np "$prof" ptask "$p" --agent drop "$id" --why "$why" </dev/null >/dev/null 2>&1 ||
        { say "settle_answered_gates: could not drop $p row $id ($why)"; return 0; } ;;
    inbox)
      # The gate comes off first: unfile keeps the row's tags, so a row the human reopens would carry the answered gate
      # and the next reap would unfile it again. unfile refuses a started row or one with open children; with its gate
      # off, route reads that row again.
      np "$prof" ptask "$p" --agent tag --remove "$g" "$id" </dev/null >/dev/null 2>&1 ||
        { say "settle_answered_gates: could not take #$g off $p row $id, so it stays on the agent board ($why)"; return 0; }
      np "$prof" ptask "$p" --agent unfile --why "$why" "$id" </dev/null >/dev/null 2>&1 ||
        { logline "decision sheet $aid: $p row $id -> its project's line on the next sheet ($why, but notes would not move it to its Inbox)"; return 0; } ;;
    *) sheet_rejoin "$prof" "$p" "$id" "$g" "$aid" "$ask" "$why, which did not name it" "$8"; return 0 ;;
  esac
  logline "decision sheet $aid: $p row $id -> $pick ($why)"
}

# sheet_rejoin <profile> <project> <row id> <gate> <sheet id> <ask file> <why> <board json> -- the row's line of a
# sheet that did not settle it goes on the board's next sheet, its recommendation kept (leave when its line is gone).
# A project line goes whole: its gate comes off, and the next route puts the project's rows on one line again.
sheet_rejoin() {
  local re rec=leave ctx
  ctx=$(sed -n '/^context: */{s///p;q;}' <<<"$6")
  re="(^| )- $3 \\((start|sheet|leave)([^)]*)\\)"
  # A started project row carries the bare #ask/<sheet>: with no line of its own on a sheet that has its project's
  # line, it goes back to route as a /project row does, never onto a row line that recommends leave.
  if [[ $4 == */project ]] || { ! [[ $ctx =~ $re ]] && [[ $ctx == *"- $2 (project"* ]]; }; then
    np "$1" ptask "$2" --agent tag --remove "$4" "$3" </dev/null >/dev/null 2>&1 ||
      { say "settle_answered_gates: could not take #$4 off $2 row $3, so it stays off the next sheet ($7)"; return 0; }
    logline "decision sheet $5: $2 row $3 -> its project's line on the next sheet ($7)"
    return 0
  fi
  [[ $ctx =~ $re ]] && rec="${BASH_REMATCH[2]}${BASH_REMATCH[3]}"
  if sheet_join "$1" "$2" "$3" "$rec" "$7" "$8" "$4"; then
    logline "decision sheet $5: $2 row $3 -> the next sheet ($7)"
  else
    say "settle_answered_gates: $2 row $3 did not join its board's next decision sheet ($7)"
  fi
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
  pick=$(agent-ask answer-names "$aid" </dev/null 2>/dev/null)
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
    if np "$prof" ptask "$p" --agent drop "$id" --why "$why" </dev/null >/dev/null 2>&1; then
      logline "dropped $p row $id: $why"
    else
      say "settle_answered_gates: could not drop $p row $id ($why)"
    fi
    return 0
  fi
  # Any other answer, or a skip not the human's, is no start and no drop: the row joins its board's decision sheet
  # (plan naur P4: no unfile on an answer).
  sheet_leave "$prof" "$p" "$id" "$g" "$why" "$board"
}

# sheet_leave <profile> <project> <row id> <dead gate> <why> <board json> -- a row on a dead #ask/ gate no answer will
# settle joins its board's decision sheet, recommended leave, the dead gate off in the same write, so the human decides
# it with the rest: never a start, never a drop (only the human drops a row, P15), and never a row hidden for good on a
# gate that cannot clear, which starved tripped on each pass (ar-1815, ar-7481, hc-1712, nc-175; ar-8874). A sheet that
# will not take it leaves the gate for the next pass.
sheet_leave() {
  local prof=$1 p=$2 id=$3 g=$4 why=$5 board=$6
  if sheet_join "$prof" "$p" "$id" leave "$why" "$board" "$g"; then
    logline "put $p row $id on decision sheet ${sheet_of[$prof/$p]}: $why"
  else
    say "settle_answered_gates: $p row $id did not join its board's decision sheet ($why)"
  fi
}

settle_answered_gates() {
  local board prof p id t g aid ask st rsn to how rc sheet
  local -A sheet_of=()
  load_gates
  [ -z "$GATES_FAILED" ] || return 0
  board=$(notes board --json 2>/dev/null) || return 0
  while IFS=$'\x1f' read -r prof p id t; do
    # shellcheck disable=SC2086  # $t is a space-separated tag list
    regate_human_holds "$prof" "$p" "$id" $t
    for g in $t; do
      [[ $g == ask/?* && $g != ask/*/left ]] && [ "${GATE_ST[$g]:-}" = dead ] || continue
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
          if np "$prof" ptask "$p" --agent tag --add "ask/$to${g#ask/$aid}" --remove "$g" "$id" </dev/null >/dev/null 2>&1; then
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
      else
        [ "$st" = answered ] || continue
      fi
      if [ -n "$sheet" ]; then settle_sheet_line "$prof" "$p" "$id" "$g" "$aid" "$ask" "$t" "$board"
      else settle_other_answer "$prof" "$p" "$id" "$g" "$aid" "$ask" "$board"; fi
      continue 2
    done
  # Open rows only: a started row's item already passed its gates. A unit separator, not a tab: read
  # folds an empty profile into the next field across a tab.
  done < <(jq -r '.rows[]? | select(.state == "open" and .lane == "agent" and .id != null)
    | "\(.profile // "")\u001f\(.project)\u001f\(.id)\u001f\((.tags_cased // .tags // []) | join(" "))"' <<<"$board")
  return 0
}

# dead_rows <id>... -> one `notes board --json --id` object of these rows and of each row their dup closes
# lead to, read until every id of a chain was read (a cycle ends it); rc 1 when a read fails. A row
# dup-closed into one later dropped reads dead through that row (agent-queue gate, rows_state), so its
# copy is named in that row's drop (moved_copy). Why: apo-181 waited on ucp-4157, folded into ucp-4232,
# dropped to the sheet as ucp-4240, and its gate stayed dead (ar-5747).
dead_rows() {
  local json='{"rows": []}' more c
  local -a want=("$@") ids
  local -A SEEN=()
  while [ ${#want[@]} -gt 0 ]; do
    ids=()
    for c in "${want[@]}"; do SEEN[$c]=1 ids+=(--id "$c"); done
    more=$(notes board --json "${ids[@]}" 2>/dev/null) || return 1
    json=$(jq -c --slurpfile m <(printf '%s\n' "$more") '.rows += ($m[0].rows // [])' <<<"$json") || return 1
    want=()
    for c in $(jq -r '.rows[]? | .dup // empty' <<<"$more"); do
      [ -n "${SEEN[$c]:-}" ] || { SEEN[$c]=1; want+=("$c"); }
    done
  done
  printf '%s\n' "$json"
}

# dup_chain <dead_rows json> <id> -> <id>, then each row its dup closes lead to, one a line, up to the
# first that repeats.
dup_chain() {
  jq -r --arg id "$2" 'def hop($i; $seen): $i, ((first(.rows[] | select(.id == $i) | .dup // empty) // null) as $d
    | if $d == null or ($d | IN($seen[])) then empty else hop($d; $seen + [$d]) end); hop($id; [$id])' <<<"$1"
}

# moved_copies_load <dead row id>... -- what moved_copy reads, set in the caller's locals: dead_json (dead_rows), copy_of (each
# dead row's copies its drop names: "on the <sheet> sheet as <id>", or the list after "moved:") and copy_json (those
# copies read by id). rc 1 when a read fails: an empty read would look like a closed copy, so the caller moves nothing.
moved_copies_load() {
  local old to c
  local -a ids=()
  dead_json=$(dead_rows "$@") || return 1
  while IFS=$'\t' read -r old to; do
    copy_of[$old]=$to
    for c in $to; do ids+=(--id "$c"); done
  done < <(jq -r '.rows[]? | select(.id != null) | .id as $i | (.marker // "") as $m
    | [($m | capture("dropped: on the [^:]* sheet as (?<c>[A-Za-z0-9_-]+):") | .c),
       ($m | capture("dropped: moved: (?:(?:agent|human) )?rows? (?<r>[a-z]{2,4}-[0-9]+(?:(?:, ?| and )[a-z]{2,4}-[0-9]+)*)") | .r | scan("[a-z]{2,4}-[0-9]+"))]
    | select(length > 0) | [$i, join(" ")] | @tsv' <<<"$dead_json")
  copy_json='{}'
  [ ${#ids[@]} -eq 0 ] || copy_json=$(notes board --json "${ids[@]}" 2>/dev/null) || return 1
}

# moved_copy <dead row id> <gated row id> -> sets end and to (its caller's locals, read with the copy_of, copy_json and
# dead_json moved_copies_load set and the caller's open board): end is the first row of the dead row's dup chain (dup_chain), from that
# row itself, whose drop names a copy or that an open human row names "(agent row <end>)", and to the open
# rows its work went to; to is empty when no row of the chain names one or every copy its drop names closed.
moved_copy() {
  local n
  to='' end=$1
  for n in $(dup_chain "$dead_json" "$1"); do
    end=$n
    if [ -n "${copy_of[$n]:-}" ]; then
      to=$(jq -r --arg c "${copy_of[$n]}" --arg self "$2" '($c | split(" ")) as $cs | [.rows[]?
        | select(($self | IN($cs[]) | not) and .id != null and (.id | IN($cs[])) and (.state | IN("open", "doing"))) | .id]
        | unique | join(" ")' <<<"$copy_json")
      return 0
    fi
    to=$(jq -r --arg m "(agent row $n)" --arg self "$2" 'first(.rows[]?
      | select(.lane == "human" and .state == "open" and .id != null and .id != $self
          and ((.raw // "") | contains($m)))) | .id' <<<"$board")
    [ -z "$to" ] || return 0
  done
}

# follow_moved_gates -- each open agent- or human-lane row gated #after/<id> on a row that reads dead
# (dropped, or gone from the board) follows that row to where its work went: the open human-sheet row,
# of any profile and on any project's sheet, whose text says "(agent row <id>)", which the retired skip exits filed
# on the dropped row's own sheet until it moved the row itself (`notes ptask lane`, id kept, so a gate on it
# stays live; ar-7495) (a row id is unique across profiles: its code is project-map's, which
# project-map-doctor keeps unique, and notes never reuses an id; a gate may cross projects and
# profiles: apo-181 waits on ucp-2631, ar-4768; personal ar-1298 on bnb ucp-1443, ar-3172). The gate
# becomes #after/<that row's id>, so the row waits on the work, not on a closed copy. The dead row's
# drop names its copy ("on the <sheet> sheet as <id>", as the retired file_row wrote it), and both are read by id (`notes board
# --json --id`), which finds a row in any version: the open board lists only the open release's rows,
# so a copy aimed past it (its body kept a #vX tag) was never found and the gate stayed dead (ar-4825).
# A drop that moved the work by hand names where it went in a list after "moved:" ("dropped: moved:
# agent rows ucp-4026, ucp-4027", a split; an id later in free text is not one): the gate follows each
# open or in-progress row it names, so the row waits on each part. A named copy of either kind is
# followed in any lane and while doing, since that is where its work is; a row that is itself one of
# the named parts follows none, so split siblings never wait on each other. A row dropped before its
# drop named the copy is found by the open board's text. A dead row dup-closed into another is read
# through its dup closes (dead_rows), each row of the chain in turn, itself first (moved_copy).
# An agent row's dead gate with no such row, or whose copies have all closed (whatever their marker), or that
# moved to a file ("moved: improvements.md"), is route's: row_state gives the row the move ungate, and route_rows
# takes the gate off, or follows a copy found since, as here (plan mighty-dawn P13, ar-7842); a human row's stays for the human. Why: on 2026-11-22 ucp-2693
# and ucp-2984 waited on ucp-2691 and ucp-2688, both sent to the sheet as ucp-2983 and ucp-2988, and
# queue-starved paged (ar-3172); on 2026-11-30 a board review split human rows into agent rows and
# four agent rows waited on the dropped originals (ar-5747).
follow_moved_gates() {
  local board prof p lane id t g old to c end dead_json copy_json
  local -a lf adds want=()
  local -A copy_of=()
  load_gates
  [ -z "$GATES_FAILED" ] || return 0
  board=$(notes board --json 2>/dev/null) || return 0
  for g in "${!GATE_ST[@]}"; do
    [[ $g == after/?* ]] && [ "${GATE_ST[$g]}" = dead ] && want+=("${g#after/}")
  done
  [ ${#want[@]} -gt 0 ] || return 0
  moved_copies_load "${want[@]}" || return 0
  while IFS=$'\x1f' read -r prof p lane id t; do
    for g in $t; do
      [[ $g == after/?* ]] && [ "${GATE_ST[$g]:-}" = dead ] || continue
      old=${g#after/}
      moved_copy "$old" "$id"
      [ -n "$to" ] || continue
      lf=() adds=()
      [ "$lane" != agent ] || lf=(--agent)
      for c in $to; do adds+=(--add "after/$c"); done
      if np "$prof" ptask "$p" "${lf[@]}" tag --remove "$g" "${adds[@]}" "$id" </dev/null >/dev/null 2>&1; then
        logline "moved $p row $id from #$g to #after/${to// / #after/}: row $old$([ "$end" = "$old" ] || echo " (folded into $end)") went there"
      else
        say "follow_moved_gates: could not retag $p row $id from #$g to #after/${to// / #after/}"
      fi
    done
  done < <(jq -r '.rows[]? | select(.state == "open" and (.lane | IN("agent", "human")) and .id != null)
    | "\(.profile // "")\u001f\(.project)\u001f\(.lane)\u001f\(.id)\u001f\((.tags_cased // .tags // []) | join(" "))"' <<<"$board")
  return 0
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
    else sheet_leave "$prof" "$p" "$id" "$g" "ask $aid was cancelled in the human's words, and $g waited on it: $rsn" "$board"; fi
  elif cancelled_moot "$rsn"; then
    if np "$prof" ptask "$p" --agent tag --remove "$g" "$id" </dev/null >/dev/null 2>&1; then
      logline "took #$g off $p row $id: ask $aid was cancelled as moot ($rsn)"
    else
      say "settle_answered_gates: could not take #$g off $p row $id (ask $aid cancelled as moot)"
    fi
  elif ! repose_ask "$prof" "$p" "$id" "$g" "$aid" "$ask" "$rsn"; then
    sheet_leave "$prof" "$p" "$id" "$g" "ask $aid was cancelled (${rsn:-no reason given}) and is not posed again, and $g waited on it" "$board"
  fi
}

# cancelled_by_human <closed reason> -- true when the cancel gives the human's words, "human <date>: <words>"
# (fleet-asks, "Stuck asks"): the human deciding, not nobody, so neither the ask nor a sheet's rows are posed
# again. Posed again, it asked what they had dismissed (8 of 25 re-posts by 2026-12-08, 5gadqT came back as
# YykHNN). Its row is dropped when cancel_closes_row says their words close it (db-724 on uK4PEW kept starved red,
# ar-5747), else it goes on the decision sheet, which asks start, sheet or leave of the row, not the dismissed question
# (sheet_leave, ar-8874). A sheet's rows join the next sheet whatever its cancel says (sheet_rejoin).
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
  if np "$prof" ptask "$p" --agent drop "$id" --why "$why" </dev/null >/dev/null 2>&1; then
    logline "dropped $p row $id: $why"
  else
    say "settle_answered_gates: could not drop $p row $id ($why)"
  fi
}

# settle_routed_gate <profile> <project> <row id> <gate> <ask id> <ask> <closed reason> <row tags> <board json> -- a
# row gated on an ask agent-ask routed to the human's sheet (route_physical: a sheet row, the ask closed with
# `routed_row:`; an ask routed before the row replaced the hold has `routed_hold:`). That ask is never posed again: a
# post files a second row for the same act (18 orphan holds from hc-1712 and hc-1713, 2026-12-08, ar-8410). Cancelled
# after it was routed (agent-ask marks `routed_cancelled:`, or a later cancel's reason replaced "routed at ..."), the
# act is off whatever its row or hold says, own or joined: the row is dropped when the human's dated words say close
# (cancel_closes_row), else it goes on the decision sheet (sheet_leave), never kept on the dead gate (ar-8874). Otherwise the ask stands for the act and the row keeps its
# #ask gate, and the wait shows as the ask, never as a hold the human could release (ar-8574). The ask is answered `done`
# when the sheet row closes (agent-ask's settle_released); a legacy `routed_hold:` ask is no longer read by agent-ask
# (ar-8575): it stays cancelled, and ar-8800 drops this branch with the last of them; the answered gate then comes off as any does. Returns 1, doing nothing, for an ask never routed, which the caller settles as any cancel.
settle_routed_gate() {
  local prof=$1 p=$2 id=$3 g=$4 aid=$5 ask=$6 rsn=$7 t=$8 board=$9
  [ -n "$(sed -n '/^routed_\(hold\|row\): */{s///p;q;}' <<<"$ask")" ] || return 1
  if [ -n "$(sed -n '/^routed_cancelled: */{s///p;q;}' <<<"$ask")" ] ||
    [[ $(sed -n '/^closed_reason: */{s///p;q;}' <<<"$ask") != "routed at "* ]]; then
    if cancelled_by_human "$rsn" && cancel_closes_row "$rsn" "$t" "$g"; then
      drop_cancelled_row "$prof" "$p" "$id" "$g" "$aid" "$rsn"
    else
      sheet_leave "$prof" "$p" "$id" "$g" "ask $aid was cancelled after it was routed to the human's sheet (${rsn:-no reason given}), so no close of its row answers $g" "$board"
    fi
  fi
  return 0
}

# regate_human_holds <profile> <project> <row id> <tag>... -- a row an earlier pass moved onto `#hold/human-<id>`
# (the hold agent-ask set for an action ask, before ar-8573) goes back to `#ask/<id>`, the ask that stands for the
# act, once: the wait reads as the ask, not a hold the human could release. Only a hold the ask itself set (its
# `routed_hold:`) moves; a hold named for no such ask is left.
regate_human_holds() {
  local prof=$1 p=$2 id=$3 g aid ask; shift 3
  for g in "$@"; do
    [[ $g == hold/human-?* ]] || continue
    aid=${g#hold/human-}
    ask=$(ask_show "$aid") || continue
    # Only the ask that set this hold: an unrelated ask sharing the suffix, or a hold the human set by hand, stays.
    grep -qxF "routed_hold: human-$aid" <<<"$ask" && ! grep -q '^routed_cancelled:' <<<"$ask" || continue
    if np "$prof" ptask "$p" --agent tag --add "ask/$aid" --remove "$g" "$id" </dev/null >/dev/null 2>&1; then
      logline "moved $p row $id from #$g back to #ask/$aid: the ask stands for the act, no hold is joined"
    else
      say "settle_answered_gates: could not retag $p row $id from #$g to #ask/$aid"
    fi
  done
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
  if np "$prof" ptask "$p" --agent tag --add "$gate" --remove "$g" "$id" </dev/null >/dev/null 2>&1; then
    logline "posed cancelled ask $aid again as $new: $p row $id waits on it"
    echo "asked again about $p: $id (ask $aid was cancelled, now #$gate)"
  else
    say "settle_answered_gates: could not retag $p row $id from #$g to #$gate"
  fi
  return 0
}

# reconcile_plans files, every pass and with no daily cap, the loose rows (reconcile_loose) and then each orphan of
# every plan approved since PLAN_CUTOVER_EPOCH that no session holds (plans_unheld), the newest first. plan-approved.sh
# files a chain at approval, so the orphans that reach this are a plan whose epic: new proposal held that add, and a
# plan approved in a session the hook could not file from. A plan approved before the cutover files only by hand
# (agent-queue add --plan), and fleet-bench's plans_unqueued counts it until then. Why: the switch and the day cap
# (DISPATCH_PLAN_RECONCILE, DISPATCH_PLAN_RECONCILE_DAY) only rationed the backlog of old plans whose first pass on
# 2026-11-30 filed 53 phases from 24 plans (ar-7060); filing at approval leaves no backlog to ration (merry-wondering-gizmo P9).
reconcile_plans() {
  local unheld orphans c plan project out rc board rows open loose_filed=""
  unheld=$(plans_unheld) || return 0
  unheld=$(jq -c --argjson t "$PLAN_CUTOVER_EPOCH" 'select((.epoch // 0) >= $t)' <<<"$unheld") || return 0   # bounded: one epoch integer
  [ -n "$unheld" ] || return 0
  # The orphans are read before the loose rows are filed, and a plan reconcile_loose handed on (loose_filed) is
  # skipped below: its add ran this pass, and one that failed is filed by the next pass, not twice in this one.
  if orphans=$(plans_orphaned <(printf '%s\n' "$unheld")); then plan_fix_retire "$unheld" "$orphans"; else orphans=""; fi
  reconcile_loose "$unheld"
  [ -n "$orphans" ] || return 0
  # Blind when the board cannot be read: every orphan would look uncarried and be filed twice.
  board=$(notes board --json 2>/dev/null) && [ -n "$board" ] || return 0
  rows=$(plan_board_rows "$board") || return 0
  while IFS= read -r c; do
    plan=$(jq -r .plan <<<"$c"); project=$(jq -r .project <<<"$c")
    grep -qxF -- "$plan" <<<"$loose_filed" && continue
    plan_carried "$plan" "$rows" && continue
    open=$(plan_phase_list "$plan" | jq -r '[.[] | select(.state == "open") | .n | tostring] | join(",")')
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
    elif plan_fix_row "$plan" "$project" "$out"; then
      plan_filed_mark "$plan" "$open"
    else
      say "could not file the phases of $plan: $out"
    fi
  done < <(jq -sc 'sort_by(-(.epoch // 0))[]' <<<"$orphans")
}

# reconcile_loose <plans_unheld lines> -- hand each of those plans its loose rows (plans_loose, read once) to
# plan_file_loose, an open plan or a finished one, its chain in flight or not, the newest plan first: a row a plan's
# epic or items found is that plan's work until a phase takes it (2026-12-11: 12 loose rows, all under plans with an
# open phase, which only a finished plan's rows ever reached, ar-9122). A plan file gone since its approval, or one
# with no `## Phases` section, is left to the KPI (plan_rows_loose), not retried every pass: plan_phase_append has
# no checklist to add to. Loose rows that cannot be read file nothing. Each plan handed on is added to the caller's
# loose_filed, one path a line.
reconcile_loose() {
  local loose plan project rows
  loose=$(plans_loose 2>/dev/null) && [ -n "$loose" ] || return 0
  # three lines for each plan with loose rows: its path, its project, its rows as one JSON array (@tsv would escape
  # the backslashes in a title), so a plan with none costs no fork
  while IFS= read -r plan && IFS= read -r project && IFS= read -r rows; do
    [ -f "$plan" ] && grep -Eq '^## Phases([[:space:]]|$)' "$plan" || continue
    plan_file_loose "$plan" "$project" "$(jq -c '.[]' <<<"$rows")"
    loose_filed+="$plan"$'\n'
  done < <(jq -rn --slurpfile u <(printf '%s\n' "$1") --slurpfile l <(printf '%s\n' "$loose") '
    ($l | group_by(.plan | split("/") | last)
      | map({key: (.[0].plan | split("/") | last), value: map({row, project, title})}) | from_entries) as $by
    | $u | sort_by(-(.epoch // 0))[] | ($by[.plan | split("/") | last] // empty) as $rows
    | (.plan, (.project // ""), ($rows | tojson))')
}

# plan_filed_mark <plan> <open phases> -- add reconcile_plans' filing record (PLANS_FILED): "<plan><TAB><n,n>", the
# phases open then (plan_carried). A record from before P9 carries two more fields, the count filed and its day, which
# nothing reads now.
plan_filed_mark() {
  mkdir -p "$DIR" && printf '%s\t%s\n' "$1" "$2" >> "$PLANS_FILED"
}

# plan_file_loose <plan> <project> <loose rows, one {row, project, title} JSON a line> -- append one unchecked
# `P<n> close out <row>: <title> (takes <row>) (independent)` phase (plan_loose_phase_text) to the plan's checklist for each loose row, then file them:
# agent-queue add --plan files a new phase on a chain in flight, and the whole chain of a plan whose phases all
# landed, each at the higher priority of the plan and the row it takes (plan_takes_rank). The lines are written
# before the add, so a failed add leaves an open phase the next pass files (reconcile_plans, plan_carried).
plan_file_loose() {
  local plan="$1" project="$2" row n text rows=() out rc open
  while IFS= read -r row; do
    n=$(plan_next_label "$plan") && [ -n "$n" ] || { say "could not number a phase of $plan for loose row $(jq -r .row <<<"$row")"; return 0; }
    text=$(plan_loose_phase_text "$row" "$n")
    plan_phase_append "$plan" "$text" || { say "could not add the phase for loose row $(jq -r .row <<<"$row") to $plan: it has no ## Phases checklist"; return 0; }
    rows+=("$(jq -r .row <<<"$row")")
  done <<<"$3"
  open=$(plan_phase_list "$plan" | jq -r '[.[] | select(.state == "open") | .n | tostring] | join(",")')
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

# plan_fix_retire <plans_unheld lines> <plans_orphaned lines> -- on each board of a project with an unheld plan,
# closes the fix(plan) rows whose plan this pass judged and found no orphan: fixed and filed (an item names it) or
# finished. A row whose plan the pass did not judge (a live session holds it, or it left the ledger window) stays:
# a dry run lists the open causes, and only an unheld plan's leaves the keep list. Called only on a complete
# orphan read: a blind one would close every row.
plan_fix_retire() {
  local project board keep open cleared c
  while IFS= read -r project; do
    board=$(project_board "$project")
    [ -n "$board" ] || continue
    mapfile -t keep < <(jq -r --arg p "$project" 'select(.project == $p) | .plan' <<<"$2" | while IFS= read -r plan; do plan_cause "$plan"; done)
    open=$(notes ptask "$board" --agent retire --origin fleet-dispatch --within plan: --keep "${keep[@]}" --dry-run 2>/dev/null </dev/null) ||
      { say "could not read the fix(plan) rows on $board"; continue; }
    open=$(sed -n 's/^would retire .* (cause \(.*\))$/\1/p' <<<"$open")
    cleared=$(jq -r --arg p "$project" 'select(.project == $p) | .plan' <<<"$1" | while IFS= read -r plan; do plan_cause "$plan"; done)
    c=$(grep -vxF -f <(printf '%s\n' "$cleared") <<<"$open") || true
    [ "$c" != "$open" ] || continue
    [ -z "$c" ] || mapfile -t -O "${#keep[@]}" keep <<<"$c"
    notes ptask "$board" --agent retire --origin fleet-dispatch --within plan: --keep "${keep[@]}" >/dev/null 2>&1 </dev/null ||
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
  board=$(project_board "$2")
  [ -n "$board" ] || return 1
  notes ptask "$board" --agent add --why fault "fix(plan): $(basename "$1" .md): agent-queue refuses its Phases checklist ($why); fix it, then agent-queue add --plan $1 #size/s" \
    --origin fleet-dispatch --cause "$(plan_cause "$1")" >/dev/null 2>&1 || rc=$?
  # 3: an open twin, or the item that owns its cause holds it; 4: the outbox took it, where inbox-triage joins a later twin.
  case "$rc" in 0|3|4) logline "filed a fix row for $(basename "$1"): agent-queue refuses its Phases checklist" ;; *) return 1 ;; esac
}

# The Inbox lines of one project (`ptask inbox --json` on stdin) that need shaping before any board takes them: size L
# or XL, or #plan (the door check refuses both, notes-cli ready.rs). A line the person typed #plan on with no #go is
# theirs to review (inbox-plan holds it in a plan-mode session), so it is left.
# shellcheck disable=SC2016 # jq source, not shell
INBOX_SHAPE_JQ='.[]? | select(.text | test("(^|\\s)#(size/x?l|plan)(\\s|$)"; "i"))
  | select(((.text | test("(^|\\s)#plan(\\s|$)"; "i")) and (.text | test("(^|\\s)#from/\\S") | not)
      and (.text | test("(^|\\s)#go(\\s|$)"; "i") | not)) | not)
  | {profile: $prof, project: $p, text, details: (.details // []),
     words: (.text | gsub("(^|\\s)#\\S+"; "") | gsub("\\s+"; " ") | ltrimstr(" ") | rtrimstr(" "))}'

# inbox_plan_items -- each size L or #plan line in a project's `## Inbox` (INBOX_SHAPE_JQ) gets an `agent-queue add --plan`
# item in the pass that sees it, whatever the board's intake (plan mighty-dawn P17; QUEUE.md "Inbox"): a one-phase plan,
# inbox-shape-<key>.md in the project's directory of the plans store (store_dir plans), whose session plans the line in S or M phases, queues that plan and
# takes the line off the Inbox. <key> hashes the project and the line's words without its tags, so a tag triage or a
# person adds keeps the key, and the item is the plan's phase 1 (inbox-shape-<key>-p1): a line with one, open or
# closed, gets none. At most DISPATCH_EXIT_MAX adds a pass (0 is no cap), as route_rows' moves; the rest wait for the
# next. An add agent-queue refuses is logged, its plan removed so no other filer reads it, and tried again next pass.
# A project switched `inbox off` (no sweep reads its Inbox) or off dispatch (DISPATCH_OFF_PROJECTS) is left; a
# switch read that fails reads no Inbox, never every one. Whoever files the line first (inbox-plan, once intake
# runs, or this item's session) takes it off the Inbox; the other finds it gone and files nothing.
inbox_plan_items() {
  local board sw lines line prof p text words slug plan out rc n=0 tries=0
  sw=$(dispatch_switches 2>/dev/null) || { say "inbox plan: the project switches could not be read, so no Inbox is read"; return 0; }
  board=$(notes board --json 2>/dev/null) && [ -n "$board" ] || { say "inbox plan: notes board --json failed"; return 0; }
  lines=$(while IFS=$'\x1f' read -r prof p; do
      ! grep -qxF "$p"$'\tinbox\toff' <<<"$sw" && [ -z "$(off_project "$p")" ] || continue
      np "$prof" ptask "$p" inbox --json </dev/null 2>/dev/null | jq -c --arg prof "$prof" --arg p "$p" "$INBOX_SHAPE_JQ" 2>/dev/null
    done < <(jq -r '.projects[]? | select((.inbox // 0) > 0) | [(.profile // ""), .project] | join("\u001f")' <<<"$board"))
  while IFS= read -r line; do
    [ -n "$line" ] || continue
    [ "$DISPATCH_EXIT_MAX" = 0 ] || [ "$tries" -lt "$DISPATCH_EXIT_MAX" ] || break
    IFS=$'\x1f' read -r p text words < <(jq -r '[.project, .text, .words] | join("\u001f")' <<<"$line")
    slug="inbox-shape-$(printf '%s\t%s' "$p" "$words" | sha1sum | cut -c1-10)"
    ! agent-queue show "$slug-p1" --json </dev/null >/dev/null 2>&1 || continue
    tries=$((tries + 1))
    plan="$(store_dir plans --write)/$p/$slug.md" || { say "inbox plan: the plans store did not resolve"; return 0; }
    mkdir -p "${plan%/*}" && inbox_shape_plan "$line" > "$plan" || { say "inbox plan: could not write $plan"; continue; }
    out=$(AGENT_QUEUE_START=0 agent-queue add --plan "$plan" --project "$p" --slug "$slug" --from auto:inbox-shape </dev/null 2>&1); rc=$?
    if [ "$rc" -eq 0 ] || { [ "$rc" -eq "$AQ_EX_HELD" ] && grep -q '^held ' <<<"$out"; }; then
      logline "inbox plan: queued $slug-p1 for the $p Inbox line: ${text:0:120}"; n=$((n + 1))
    else
      rm -f "$plan"
      logline "inbox plan: $p Inbox line not queued (${out##*$'\n'}): ${text:0:120}"
    fi
  done <<<"$lines"
  [ "$n" = 0 ] || say "queued a shaping item for $n size L or #plan Inbox line(s)"
  return 0
}

# inbox_shape_plan <line json> -> the one-phase plan inbox_plan_items queues for an Inbox line: the line, its details,
# and what its session does (write a plan of S or M phases, queue it, and take the line off the Inbox, that plan its record).
# Its phase is typed check(inbox-shape): check's kinds.json exit is report, not pr, so a close reads unrated, not no-pr
# (OUTCOME_JQ; ar-8837). The area is its own, so it holds no row of a real inbox area (area_held).
inbox_shape_plan() {
  jq -r "$INBOX_SHAPE_PLAN_JQ" <<<"$1"
}
# shellcheck disable=SC2016 # jq source, not shell
IFS= read -r -d '' INBOX_SHAPE_PLAN_JQ <<'JQ' || true
(if .profile == "" then "" else " --profile \(.profile)" end) as $pf
| (if (.text | test("(^|\\s)#plan(\\s|$)"; "i")) then "#plan" else "size L" end) as $why
| "# Shape the \(.project) Inbox line: \(.text[0:80])\n",
  "fleet-dispatch filed this (inbox_plan_items, plan mighty-dawn P17): the line below waits in the \(.project) `## Inbox` as \($why), so the board door refuses it as one row (QUEUE.md \"Board contract\", shaping). The intake hold does not stop this item.\n",
  "Line: \(.text)\n",
  (if (.details | length) > 0 then "Details:\n" + (.details | map("- " + .) | join("\n")) + "\n" else empty end),
  "What the phase does: read the line, its epic (`#of/`) and the code it names, then write a plan for the work beside this one (<slug>.md in this plan's directory) that meets ~/.local/src/docs/planning.md, every phase #size/s or #size/m (plan-standard.sh refuses an L phase), with an `epic:` line naming the epic when the line has one, and queue it: `agent-queue add --plan <that plan> --project \(.project)`. Then take the line off the Inbox, its plan the record: `notes\($pf) ptask \(.project) file --skip --why \"planned: <that plan path>\" -- \"<words of the line>\"`. A line already gone from the Inbox (inbox-plan or a person filed it first) needs nothing: say so in Results and close. A line that is not agent work, or that its words cannot plan, stays in the Inbox: say why in this plan's Results. The phase is board work with no PR: tick it with the new plan's path, and close this item with `agent-queue move \"$AGENT_QUEUE_ITEM\" done --status ok`.\n",
  "## Phases\n",
  "- [ ] P1 check(inbox-shape): shape the \(.project) Inbox line into a plan of S or M phases and queue it #size/s"
JQ

# epic_verify_task <profile> <project> <epic id> <title> <evidence dir> -> the task of a verify item
# (reconcile_epics): what the epic promised, proof of it seen live, and the epic closed on that proof.
# item_brief gives a `verify` item proof_brief's close (its own story row and the item), never a PR.
# <evidence dir> is the evidence store reconcile_epics made, where the session keeps a file it cites as proof (ar-9787).
epic_verify_task() {
  local pf=''
  [ -z "$1" ] || pf=" --profile $1"
  echo "Verify epic $3 on $2: \"$4\". Every leaf has landed, so it waits on proof of its outcome, and a PR only proves a leaf landed."
  echo "Read what it promised: its row on the human sheet and its leaves, plans and PRs (notes$pf projects --roadmap $2 --json). Then see that outcome work live and keep the evidence: a run id, a URL, a command and its output, and a file kept as proof (a screenshot, a saved feed) saved as $5/$3-<what>-<date>-<time>.<ext>, its path named in the proof."
  echo "Count started or unowned board rows with \`fleet-dispatch row-state --dry-run --json\`, never an ad hoc scan of item: lines: select \`rows[]\` on \`.project\` (and \`.key\`, \`.state\`), a row is unowned when \`.live\` is false. \`counts[]\` and \`board_unowned_rows\` cover the whole board. rc 1 above the KPI bar still prints the JSON; rc 2 prints \`unreadable:\`, which is no count."
  echo "When it works, close the epic on that evidence: notes$pf ptask $2 done $3 --proof \"<evidence>\". An open check(...): verify $3 row on the human sheet is this same check: close it with the same proof."
  echo "When part of it does not work, send one follow-up per gap under the epic (notes$pf ptask $2 --agent add --detail \"goal: <the outcome that gap must reach>\" --detail \"check: <a command or observable state that proves it>\" -- \"fix(<area>): <gap> #size/<s|m|l> #of/$3\", which goes to the outbox for inbox-triage to file, or onto the board while inbox-triage is off). Every gap row carries both the goal: and the check: line: without them the board's ready check keeps the row in the Inbox and the epic stalls. Leave the epic open, and close this item with those gaps named as its proof: the rows filed, once they land, queue the epic's next verify."
  echo "Only when no artifact can prove it (a look, a feel, a play only the human can judge) post one agent-ask naming what to try and what counts as yes, and once they answer yes close the epic with --proof \"human: <their words>\"."
}

# reap_archive <slug> <server> <tmux session> <host> <item json> -- <host> is the item's (empty: this machine); once settle_item has moved the item out of running and
# waiting (into review, requeued, closed, or back on its row), the gone run's worktree is archived on its host with `wt archive`,
# which keeps a landed, occupied or submodule-holding tree and removes one only after its bundle verifies; the journal
# names the bundle. The note is left as settle_item wrote it: epics and the requeue guards match its head.
# A dispatched session is named after its wt slot (`<repo>-agent-<n>`); any other name has no tree, and a slot
# another open item now names (recycled) is that item's. Running and waiting keep the tree: restore and ask-resume
# reopen the run in it. A review item's PR head is pushed and its lander works in `gh pr checkout`, so its tree goes
# too, tried once per run: reap settles a review item every pass, and each try is an ssh and a fetch
# ($DIR/archived/<slug>@<session>@<started>, pruned by reap_sweep). The mark is written once wt has answered (archived,
# or kept on purpose: landed, occupied) or another item holds the slot; an ssh or state-read failure tries again next pass.
# Why: a run that died mid-work was requeued, a later run in another slot closed it ok, and the dead run's tree sat
# held with no owner (razer 2026-12-12: about 20 of 36 held dotfiles slots, ar-9532); review items held 13 of
# hp-victus's 66 dotfiles trees with no session (2026-12-15, dispatch-stall-after-thursday P2).
reap_archive() {
  local slug=$1 sess=$3 host=$4 out rc mark=''
  [[ "$sess" =~ -agent-[0-9]+$ ]] || return 0
  case $(item_state "$slug" "$5") in
  running | waiting) return 0 ;;
  review)
    mark="$DIR/archived/${slug//\//_}@${host:+$host:}$sess@$(jq -r '.started // "" | gsub("[^0-9A-Za-z]"; "")' <<<"$5" 2>/dev/null)"
    [ ! -e "$mark" ] || return 0 ;;
  esac
  out=$(agent-queue list --json --state active 2>/dev/null |
    jq -rs --arg me "$slug" --arg s "$2:$sess" --arg h "$host" \
      'first(.[] | select(.slug != $me and .state != "queued" and .session == $s and (.host // "") == $h) | .slug) // ""') ||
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
