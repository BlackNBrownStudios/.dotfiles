# shellcheck shell=bash
# fleet-dispatch lib/fill.sh: Tops the queue up from the board (fill, pull-after). The fill itself is fleet src/dispatch/fill.rs, run by fill_op; promote is promote.rs.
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


# unjudged_rows -> the open rows no verdict covers yet, tier-3 rows and day candidates, once each. Status 1 when a read failed.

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


# fill_op <op> [flags] [-- words] -> one fill.rs op (`store fill-day`, `promote-ready`, `judge-once`, `fill`) over the
# pass's gates and idle pools. The op leaves what the pass reads in a state file, which lands here as the pass's own
# globals: FILLED, FILL_HELD, FLOOR_SHORT and FILL_DRAINED (a fill that ran), JUDGE_RC and JUDGE_WHY (a judge that ran),
# FRESH_BOARD (the board read of origin, once a process) and NEXT_QUEUED (unset when rows were queued). Its status is the fill's.
fill_op() {
  local op=$1 st rc ran filled held short drained jrc why fresh moved dry=${DRY:-0}; shift   # mechanism: DRY is a dry run's own mark, never a setting
  load_gates; load_pool_idle
  st=$(scratch_mktemp) || { say "fill: no temp file"; return 1; }
  (walk_env; export TRIAGE_ROUTES; [ -z "${ACTIVE_SNAP+x}" ] || export ACTIVE_SNAP
   printf '%s\x1d\x1d%s\x1d' "${GATES_OUT:-}" "${POOL_IDLE:-}" | dispatch_store "$op" --state "$st" --dry "$dry" \
     --fresh "${FRESH_BOARD:-}" --judge-rc "${JUDGE_RC:-}" ${JUDGE_NOWAIT:+--nowait 1} --batch "$JUDGE_BATCH" \
     --entry "$SPLIT_DIR/fleet-dispatch" --pull-secs "$WORKER_PULL_SECS" --wake-file "$DISPATCH_PROMOTE_WAKE" \
     --rounds "$DISPATCH_PROMOTE_ROUNDS" --scratch "${SCRATCH:-}" "$@"); rc=$?
  IFS=$'\x1f' read -r ran filled held short drained jrc why fresh moved <"$st" || :
  rm -f "$st"
  if [ "$ran" = 1 ]; then FILLED=$filled FILL_HELD=$held FLOOR_SHORT=$short FILL_DRAINED=$drained; fi
  [ -z "$fresh" ] || FRESH_BOARD=$fresh
  [ -z "$jrc" ] || JUDGE_RC=$jrc
  [ -z "$why" ] || JUDGE_WHY=$why
  [ -z "$moved" ] || unset NEXT_QUEUED   # promoted rows changed the queue (pass_queue)
  return "$rc"
}

# fill_day -- promote every row the day picks offer into the queue (fill.rs): the pass calls it once, early, so a requested
# or sprint row is queued before the preempt and the queue pass read the queue. promote_ready, judge_once and
# fill_held_record are its other entries, and `fill` the verb by hand.
fill_day() { fill_op fill-day; }
promote_ready() { fill_op promote-ready --drained "${FILL_DRAINED:-}" --started "${STARTED:-}"; }
judge_once() { fill_op judge-once; }
fill_held_record() { dispatch_store fill-held-record --fresh "${FRESH_BOARD:-}"; }
cmd_fill() { fill_op fill -- "$@"; }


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
