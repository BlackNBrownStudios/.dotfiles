# shellcheck shell=bash
# fleet-dispatch lib/fill.sh: Tops the queue up from the board (fill, pull-after). promote is fleet src/dispatch/promote.rs.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# picks_store <op> [<candidates>] -> one `store` op of picks.rs (or approved.rs) over the pass's gates and idle pools: the rows a session
# may take by the verdicts in force, or those the judge has yet to read. Status 1 when a read failed.
picks_store() {
  load_gates
  (walk_env; export TRIAGE_ROUTES; printf '%s\x1d\x1d%s\x1d%s' "${GATES_OUT:-}" "${POOL_IDLE:-}" "${2:-}" | dispatch_store "$1")
}

# picks <candidates> <room> -> the day rows to launch, one an area, at most <room>, in rank order.
picks() {
  [ "$2" -gt 0 ] && [ -n "$1" ] || return 0
  (walk_env; export TRIAGE_ROUTES; dispatch_store picks --room "$2" <<<"$1")
}

# fill_held_record -- after a real pass, under its lock: FILL_HELD_REC counts the passes in a row whose fill held on
# a board behind origin (stores_fresh board said no), with the first one's time and this pass's; a pass whose board was fresh
# writes 0, and one that read no board (a promote hold) leaves the record as it is. A run
# whose last pass is over DISPATCH_STARVED_MIN old starts again at the next held one: the passes stopped or read no
# board between, or the lease was on another host. starved reads it (fill_held_streak).
# 2026-12-08: 33 passes in a row held their fill from 04:54 while starts went on, so nothing paged and the queue drained to 5.
fill_held_record() {
  local now n=0 was first last
  [ -n "${FRESH_BOARD:-}" ] || return 0
  now=$(date +%s) first=$now
  if [ "${FRESH_BOARD:-}" = no ]; then
    read -r was first last 2>/dev/null <"$FILL_HELD_REC" || :
    if [[ "${was:-}" =~ ^[1-9][0-9]*$ && "${first:-}" =~ ^[0-9]+$ && "${last:-}" =~ ^[0-9]+$ ]] &&
      [ "$last" -ge $(( now - DISPATCH_STARVED_MIN * 60 )) ]; then n=$was; else first=$now; fi
    n=$(( n + 1 ))
  fi
  mkdir -p "${FILL_HELD_REC%/*}" && printf '%s %s %s\n' "$n" "$first" "$now" >"$FILL_HELD_REC.$$" && mv -f "$FILL_HELD_REC.$$" "$FILL_HELD_REC" ||
    { rm -f "$FILL_HELD_REC.$$"; say "fill: could not write $FILL_HELD_REC"; }
  return 0
}

# unjudged_rows -> the open rows no verdict covers yet, tier-3 rows and day candidates, once each. Status 1 when a read failed.
unjudged_rows() { picks_store unjudged; }

# judge_once -- judge the open rows no verdict covers, once a pass, however many fills ask. A pass (JUDGE_NOWAIT, main)
# asks for one batch, so neither its starts nor its unit wait on a backlog, and starts fleet-promote for the rest by the
# flag fleet-promote.path watches, as a board save does; its fill judges every row, promotes them and publishes its own outcome. A dry
# run never judges: it names what the cache says, and verdicts.jsonl stays as it was. A budget stop
# is not a failed fill: the cached verdicts still pick, settle names the stop, and nothing is woken. A failed read of
# the rows is a failed judge, never "nothing to judge".
# One judge at a time across the pass and a promote on a board save (fill_wake), under $DIR/.judge: the rows are read
# after the wait, so a row the other just judged is not asked about twice. A pass never waits:
# the other judge has the rows, however many, and promotes them itself.
judge_once() {
  local fd rows rc=${JUDGE_RC:-}
  if [ -z "$rc" ] && { rc=0; [ "$DRY" != 1 ]; }; then
    mkdir -p "$DIR" "${DISPATCH_PROMOTE_WAKE%/*}"; exec {fd}>"$DIR/.judge"
    if flock ${JUDGE_NOWAIT:+-n} "$fd"; then
      rows=$(OFF_SAY=1 unjudged_rows) && judge "$rows"; rc=$?; JUDGE_RC=$rc
      [ "$rc" = "$EX_BUDGET" ] || [ -z "${JUDGE_NOWAIT:-}" ] || [ "$(wc -l <<<"$rows")" -le "$JUDGE_BATCH" ] || touch "$DISPATCH_PROMOTE_WAKE" ||
        say "judge: could not touch $DISPATCH_PROMOTE_WAKE, so the rows past the first $JUDGE_BATCH wait for the next pass or board save"
    else say "judge: a promote on a board save is judging, so this pass goes on with the verdicts it has"; fi
    exec {fd}>&-
  fi
  [ "$rc" = "$EX_BUDGET" ] || return "$rc"
}

# day_picks -> the rows a session may take: every open row, judged ones included (a row judged on an earlier pass can
# be picked now), one row an area. Status 1 when a read failed.
day_picks() { picks_store day-picks; }

# promote <row> <tags> [<task>] [repeat] [mode] -- one row of a walk or a board read into the queue (`store promote-row`,
# promote.rs: every refusal, the claim, the item, an epic row's stories or chain). PROMOTED is the item it queued and
# EPIC_TOOK what an epic's row took, both empty with none; rc 1, the why said, when the row was refused, any other rc when the op could not read its rules (fill_day fails on it). The callers'
# locals START_NOW, PROMOTE_RESTART, PROMOTE_HAND, PROMOTE_TYPE and GATE_CLEAR (a gate proved clear by an event the
# board does not show yet) go in as flags, and the pass's gates ahead of the row. No <task> is the row's own words.
promote() {
  local out
  out=$(walk_env; dispatch_store promote-row --tags "$2" ${3:+--task "$3"} ${4:+--repeat 1} ${5:+--mode "$5"} \
    ${START_NOW:+--now 1} ${PROMOTE_RESTART:+--restart 1} ${PROMOTE_HAND:+--hand 1} ${PROMOTE_TYPE:+--type "$PROMOTE_TYPE"} \
    ${GATE_CLEAR:+--clear "$GATE_CLEAR"} <<<"${GATES_LOADED:+${GATES_OUT:+$GATES_OUT$'\x1d'}}$1") || return
  # shellcheck disable=SC2034  # both are cmd_start's to read
  IFS=$ROW_US read -r PROMOTED EPIC_TOOK <<<"${out%%$'\n'*}"
  [[ $out != *$'\n'* ]] || printf '%s\n' "${out#*$'\n'}"
}

# promote_ready -- after every pass, promote every row the board offers (fill_day), whatever held the
# pass's starts: the dispatch hold, a closed gate or a full pace target stops starts only, never board -> queue.
# Only the promote hold and a board behind origin (fill_day) stop it (the human, 2026-12-01: nothing stops
# board -> queue): promote never reads how deep the queue is.
# The run verb calls it after the pass, under its lock, just before the judge (main). A pass that started sessions walks again: the early fill ran before them.
promote_ready() {
  # The pass's own fill already took every row the board offered, and left none to judge: a second
  # walk this pass would find the same rows (a sibling picks left out for a promoted row's area waits for the next pass), about 20s for none (ar-7459).
  if [ -n "${FILL_DRAINED:-}" ] && [[ "${STARTED:-}" != [1-9]* ]]; then say "promote: this pass's fill took every row the board offers, so the board is not walked again"; return 0; fi
  fill_day
}

# fill_promote_held -> rc 0 and why on stdout while the promote stage's hold (stage_held promote) stops a fill:
# fill_day reads it before the judge's model calls, and promote reads it again for each row.
fill_promote_held() {
  local held
  held=$(stage_held promote) || return 1
  echo "promote is held, so no row is promoted (${held#held: })"
}

# fill_day -- promote every row day_picks offers into the queue, `from: board:`: no count, so promote never
# reads how deep the queue is. The pass calls it once, early, so a requested or sprint row (RANK_JQ ranks them first)
# is queued before the preempt and the queue pass read the queue. A cleanup row's item is tagged `cleanup`, and
# every item `tier<N>` (item_tier). FILLED counts the rows queued, never one promote refused (a dry run: the rows offered).
# FILL_DRAINED is set when a real fill made every read, a refused row included, which promote_ready reads. A failed
# judge call costs its own rows alone, and so does a failed read of the picks or of promote's rules (its rc past 1): the
# other picks are promoted, then it returns 1.
fill_day() {
  local picked c tags pl rc=0 took unread='' filled_projects=''
  FILLED=0 FLOOR_SHORT='' FILL_DRAINED=''
  # The promote hold stops a fill; then a real fill wants its board up to origin.
  FILL_HELD=$(fill_promote_held) || [ "$DRY" = 1 ] || stores_fresh board 'fill held: this store could not be brought up to origin, so its board may be behind' || FILL_HELD="this store could not be brought up to origin, so no row is promoted from a board that may be behind"
  [ -z "$FILL_HELD" ] || { say "fill: $FILL_HELD"; return 0; }
  load_pool_idle   # once, before the judge's and the picks' subshells
  judge_once || rc=1
  picked=$(day_picks) || { rc=1 unread=1; say "fill: the open rows could not all be read, so a ready row may still be on the board"; }
  while IFS= read -r c; do
    [ -n "$c" ] && took=0 || continue
    if [ "$DRY" = 1 ]; then echo "would queue: $(jq -r '"\(.project) (\(.stage)) \(.owner), \(.worker), \(.area), \(.priority): \(.key) [\(.why // "")]"' <<<"$c")"
    else
      tags=$(jq -r '[if .cleanup == 0 then "cleanup" else empty end, if .tier then "tier\(.tier)" else empty end] | join(" ")' <<<"$c")
      # The idle-pool rank term, logged per pick so its effect can be counted against pool_busy_share.
      pl=$(jq -r 'select((.pool_idle // "") != "") | "rank term idle pool \(.pool_idle): \(.project) \(.owner) row \(.key)"' <<<"$c")
      [ -z "$pl" ] || logline "$pl"
      promote "$c" "$tags"; took=$?
    fi
    case "$took" in 0) FILLED=$(( FILLED + 1 )); filled_projects+="$(jq -r '.project // ""' <<<"$c") " ;; 1) ;; *) rc=1 unread=1 ;; esac
  done <<<"$picked"
  [ "$DRY" = 1 ] || [ -n "$unread" ] || FILL_DRAINED=${JUDGE_RC:+1}   # empty while another judge holds the rows
  [ "$DRY" = 1 ] || [ -z "$picked" ] || unset NEXT_QUEUED   # promoted rows changed the queue (pass_queue)
  floor_shortfall "$filled_projects"   # say what a project class lacks
  return "$rc"
}

# project_gaps -> one `<gap> <project>...` line per classes.json class that names `projects` and sets a
# min_live (unity, trader), while its projects' live items (the active list less review) and runnable ones
# (queued, no hold) together are fewer than that min_live, which floor_shortfall reports, so a project the
# human did not put on focus is seen when it has no sessions while a focus project fills the queue (plan fleet-product-work-first P4: at 14:03 on 2026-11-23, 34 Unity items queued and no trader
# one). It counts a project's items whatever class they rank in, as the floor is that project's
# sessions: a #requested trader item ranks in `requested` and is still a trader session. Nothing when
# the mix is off or either read fails.
project_gaps() {
  local mix active
  mix=$(agent-queue mix --json 2>/dev/null) && active=$(active_items) || return 0
  dispatch_store project-gaps --mix "$mix" <<<"$active" 2>/dev/null || true
}

# floor_shortfall <filled projects> -- at the end of fill_day, given the projects of the rows it promoted: for each class of project_gaps (`<gap> <project>...`, a class's gap counted
# over all its projects) still under its min_live after this fill, say and log one line per project naming the shortfall
# and why that project's open rows could not fill it (ar-6532: trader sat at 0 of min_live 2 for days, and no pass
# said why). The reasons are counted from the last pass's candidates snapshot ($CANDIDATES, `suggest`'s `blocked`;
# a read of it costs nothing, a live suggest costs seconds a pass), each open row once under its first reason.
# FLOOR_SHORT carries the lines to the pass's settle line, and each line is a dispatch `floor-short` chain event from
# its project when its count changed (floor_short_event), so the record shows the shortfall now log.md is gone (#4915
# review). Reporting only: no gate, hold or judge rule reads it.
floor_shortfall() {
  local pgaps; pgaps=$(project_gaps)
  local gap ps p have short why line shorts=''
  while read -r gap ps; do
    [ -n "$gap" ] || continue
    have=$(for p in $ps; do tr ' ' '\n' <<<"${1:-}" | grep -cxF -- "$p" || true; done | awk '{ n += $1 } END { print n + 0 }')
    short=$gap; [ "$DRY" != 1 ] || short=$(( gap - have ))   # a real pass queued what it promoted, so project_gaps is already net of it
    [ "$short" -gt 0 ] || continue
    for p in $ps; do
      if [ -s "$CANDIDATES" ]; then
        why=$(jq -rs --arg p "$p" 'map(select(.project == $p)) as $r
          | def cat: if . == null then "eligible but ranked out (area, rank or share)"
              elif startswith("waits on") then "waits on a gate or an ask"
              elif startswith("a parent") then "a parent with open children"
              elif startswith("judge") then "judge skip" elif startswith("tier") then "tier gate"
              else (sub(":.*$"; "") | .[0:40]) end;
            "\($r | length) open rows (last pass): " + ($r | map(.blocked[0] | cat) | group_by(.) | map("\(length) \(.[0])")
              | join(", ") | if . == "" then "none" else . end)' "$CANDIDATES" 2>/dev/null) || why="the last pass's candidates could not be read"
      else why="no candidates snapshot yet"; fi
      line="$p still $short under its min_live, this fill promoted $have for its class: $why"
      FLOOR_SHORT+="${FLOOR_SHORT:+; }$line"
      say "$line"
      shorts+=" $p"; floor_short_event "$p" "$short" "$line"
    done
  done <<<"$pgaps"
  floor_shorts_keep "$shorts"
}

# floor_short_event <project> <short> <line> -- one dispatch `floor-short` event with <line> when <project>'s FLOOR_SHORTS
# stamp names another short count, or none, or is a day old, so a shortfall that lasts writes once a day while it does
# (a day-window reader still sees it), never once a pass (the timer's 15 min), as skipped events go by change of gate. A dry run writes nothing.
floor_short_event() {
  [ "${DRY:-0}" != 1 ] || return 0   # mechanism: DRY is a dry run's own mark, never a setting
  dispatch_store shorts-mark --file "$FLOOR_SHORTS" "$1" "$2" || return 0
  dispatch_event floor-short "$1" "$3"
}
# floor_shorts_keep <projects> -- drop the FLOOR_SHORTS stamps of every project not in <projects> (the ones still short
# this fill), so a floor that filled and falls short again writes a new event. A dry run keeps them.
floor_shorts_keep() {
  [ "${DRY:-0}" != 1 ] || return 0   # mechanism: DRY is a dry run's own mark, never a setting
  dispatch_store shorts-keep --file "$FLOOR_SHORTS" --keep "$1"
}

# cmd_pull_after [--queue-only] <row id> -- the open board rows gated #after/<row id>, on Tasks or in `## Waiting`
# (one aimed at a later release stays there, as `rows` leaves it out), agent rows and epics only, since the human's own row
# needs its verdict however its gate clears, pulled the moment that row's item closed
# ok (an agent-queue event, serve_events), so a plan's next phase waits for no pass. Each is promoted as a pass would (its
# other gates still hold it: promote); a row it could not queue gets a log line.
# An urgent or high one is started at once (start --item); a low one waits its turn (agent-queue waits_turn).
# The row it waited on may still read open (an item with a PR closes its row at the merge, after this move), so
# its after/ counts clear here: the ok close is the proof. Under the promote hold (stage_held) nothing is pulled;
# the dispatch hold and --queue-only (an item closed under AGENT_QUEUE_START=0) queue the rows and start none.
cmd_pull_after() {
  local id='' board c pri err rc queue_only='' a held
  for a in "$@"; do
    case "$a" in
      --queue-only) queue_only=1 ;;
      -*) say "pull-after: unknown argument: $a"; return 2 ;;
      *) id=$a ;;
    esac
  done
  [ -n "$id" ] || { say "usage: fleet-dispatch pull-after [--queue-only] <row id>"; return 2; }
  if held=$(stage_held promote); then say "pull-after $id: promote is held, so the rows after it stay on the board (${held#held: })"; return 0; fi
  # The dispatch hold stops starts only: the rows are queued and the pass after its release starts them.
  ! stage_held dispatch >/dev/null || queue_only=1
  board=$(notes board --json --waiting 2>/dev/null) || { say "pull-after $id: notes board --json failed, so a pass promotes the rows after it"; return 1; }
  local GATE_CLEAR=after/$id
  err=$(scratch_mktemp) || return 1
  # The rows come on fd 3, so nothing the body runs can read them: on stdin, the first start ate every
  # row after it (2026-11-20: ar-4071 behind ar-4069, chain-after-stuck). The start also gets
  # </dev/null, as in restore_world, so it never reads this run's stdin, and 3<&-, so the
  # session it launches does not keep the row pipe.
  while IFS= read -r -u 3 c; do
    [ -n "$c" ] || continue
    PROMOTED=''
    # Its reason goes to the log too: a kick's stderr is only in its unit's journal.
    rc=0; promote "$c" "" "$(jq -r .raw <<<"$c" | sed 's/^- \[.\] //')" 2>"$err" || rc=$?
    cat "$err" >&2
    [ "$rc" = 0 ] || { logline "pull-after $id: row $(jq -r .key <<<"$c") was not queued: $(tail -n 1 "$err" | sed 's/^fleet-dispatch: //')"; continue; }
    # A plan row whose chain filed every phase on its own row queued nothing to start.
    [ -n "$PROMOTED" ] && [ -z "$queue_only" ] || continue
    pri=$(agent-queue show "$PROMOTED" --json 2>/dev/null | jq -r '.priority // empty')
    # Normal and low wait for a pass, as at agent-queue add (waits_turn): only urgent and high jump.
    case "$pri" in normal|low) say "pull-after $id: $PROMOTED is $pri priority, so a pass starts it in its turn"; continue ;; esac
    cmd_start --item "$PROMOTED" </dev/null 3<&- || say "pull-after $id: $PROMOTED could not start now, so it stays queued for a pass"
  done 3< <(jq -c --arg g "after/$id" 'INDEX(.projects[]?; .project) as $p
    | .rows[]?, (.waiting[]? | select($p[.project].version as $v | $v == null or .version == $v)) | select(.state == "open" and .id != null and (.owner == "agent" or .type == "epic") and ((.tags // []) | index($g)))
    | {profile: (.profile // ""), project, owner, key: .id, raw: (.raw // .text // "")}' <<<"$board")
  rm -f "$err"
  return 0
}

# pull_closed_after -- pull-after --queue-only each row id an #after/ gate waited on at the last pass that
# reads clear now. A row closed with no queue item (the human's answer, a session's notes ptask done) runs
# no pull event, so its rows waited for a pass to rank them, a low one for good (2026-11-20:
# ar-2099 behind ar-1969 until a hand pull-after, ar-4129). A row an item closed ok had its rows pulled
# then, and they are no longer open, so none is pulled twice. The pass's own start takes what this queues.
# Reads load_gates (a gate keyed @<row> is a grant, not an order); a failed read leaves the file as it was.
pull_closed_after() {
  [ -z "$GATES_FAILED" ] || return 0
  local g id now=''
  for g in "${!GATE_ST[@]}"; do
    [[ $g == after/?* && $g != *@* && ${GATE_ST[$g]} == pending ]] && now+="${g#after/}"$'\n'
  done
  if [ -f "$AFTER_PENDING" ]; then
    while IFS= read -r id; do
      [ -n "$id" ] && [ "${GATE_ST[after/$id]:-}" = clear ] || continue
      cmd_pull_after --queue-only "$id" </dev/null || say "pull_closed_after: pull-after $id failed, so a pass ranks the rows after it"
    done <"$AFTER_PENDING"
  fi
  printf '%s' "$now" >"$AFTER_PENDING.tmp" && mv "$AFTER_PENDING.tmp" "$AFTER_PENDING"
}

# take_approved_rows -- the human's rows whose #ask/<id>/<option> gate cleared become the agent's (approved.rs), said and logged.
take_approved_rows() { picks_store take-approved; }

# fill_wake_mtime -> the mtime of DISPATCH_PROMOTE_WAKE, the board-save flag agentctl-inbox-triage --watch writes.
fill_wake_mtime() { stat -c %y "$DISPATCH_PROMOTE_WAKE" 2>/dev/null; }

# fill_wake -- `fill --wake`, run by agentctl@fleet-promote (fleet-promote.path) on each board save: the pass's
# promote (promote_ready) on the event, so a row that turns ready is queued in about a minute, not at the next
# timed pass; that pass stays as the resync. Never under the pass's .lock: a kick that finds it held stands
# down (cmd_kick). Its own .promote keeps one at a time, judge_once's .judge keeps it off the pass's judge,
# and agent-queue add refuses a second live item for a row. PathChanged= drops a save that lands while the
# unit runs, so a save during a round gets one more, DISPATCH_PROMOTE_ROUNDS at most; the pass reads one later.
fill_wake() {
  local fd seen round=0 promoted=0
  mkdir -p "$DIR"; exec {fd}>"$DIR/.promote"
  if ! flock -n "$fd"; then
    fill_wake_outcome NOOP "promote: another promote is running"; return 0
  fi
  while [ "$round" -lt "$DISPATCH_PROMOTE_ROUNDS" ]; do
    round=$((round + 1)) seen=$(fill_wake_mtime)
    local JUDGE_RC='' FILLED=0 FILL_DRAINED='' FILL_HELD='' rc   # this round's, read by the fill it calls
    promote_ready; rc=$? promoted=$((promoted + FILLED))
    [ "$rc" = 0 ] || { fill_wake_outcome FAILED "promote: $promoted row(s) queued, but $(judge_failed)"; return 1; }
    [ -z "$FILL_HELD" ] || { fill_wake_outcome NOOP "promote: $FILL_HELD"; return 0; }
    [ "$(fill_wake_mtime)" != "$seen" ] || break
  done
  if [ "$promoted" -gt 0 ]; then fill_wake_outcome WORKED "promote: $promoted row(s) queued on a board save"
  else fill_wake_outcome NOOP "promote: a board save queued no row"; fi
}

# fill_wake_outcome <verdict> <words> -- the fleet-promote unit's own outcome, never the pass's (settle, KICK); by hand
# it publishes nothing (proof_runner_outcome).
fill_wake_outcome() {
  say "fill --wake: $2"
  # shellcheck source=/dev/null
  . "$HOME/.local/lib/agent-proof.sh" 2>/dev/null || return 0
  proof_runner_outcome "$1" "$2" 2>/dev/null || true
}

# cmd_fill [--dry-run] [--json] [--wake] -- by hand: promote every pick into the queue, no
# gate. --dry-run is the order a pass would promote rows in, with no judge call and no write:
# `ready` rows are day_picks (cached verdicts only, a live area skipped, tier-3 rows included), then
# `unjudged` rows, which no current verdict covers and the next pass judges first; status 1 when a read
# failed, with the rows that were read. --wake: fill_wake.
cmd_fill() {
  local ready unj dry=0 json='' wake='' rc=0 held
  while [ $# -gt 0 ]; do
    case "$1" in --dry-run) dry=1 ;; --json) json=1 ;; --wake) wake=1 ;; *) say "fill: unknown argument: $1"; return 2 ;; esac
    shift
  done
  load_gates; load_pool_idle   # once, so each subshell of the fill reads the same gates and pools
  if [ -n "$wake" ]; then
    [ "$dry" = 0 ] || { say "fill: --wake takes no --dry-run"; return 2; }
    local DRY=0; fill_wake; return
  fi
  if [ "$dry" = 0 ]; then
    DRY=0; mkdir -p "$DIR"; exec 9>"$DIR/.lock"
    flock -n 9 || { say "fill: another pass is running"; return 0; }
    fill_day; return
  fi
  ready=$(day_picks) || rc=1
  unj=$(unjudged_rows) || rc=1
  [ "$rc" = 0 ] || say "fill: the open rows could not all be read, so rows may be missing here"
  [ -n "$json" ] || ! held=$(stage_held promote) || echo "fill: promote is held, so a fill would promote none of these (${held#held: })"
  if [ -n "$json" ]; then
    { [ -z "$ready" ] || jq -c '. + {state: "ready"}' <<<"$ready"
      [ -z "$unj" ] || jq -c '. + {state: "unjudged"}' <<<"$unj"; }
    return "$rc"
  fi
  [ -n "$ready$unj" ] || [ "$rc" = 1 ] || { echo "fill: no open row to promote"; return 0; }
  [ -z "$ready" ] || jq -r '"ready     \(.project) (\(.stage)) \(.owner), \(.worker), \(.area), \(.priority): \(.key) [\(.why // "")]"' <<<"$ready"
  [ -z "$unj" ] || jq -r '"unjudged  \(.project) (\(.stage)) \(.owner): \(.key)"' <<<"$unj"
  return "$rc"
}
