# shellcheck shell=bash
# This file is SOURCED, never executed, so it carries a shell directive rather than a shebang.
#
# chain-event.sh - one line on the notes ingest record per chain step a shell writer makes:
# agent-queue's item writes (stage queue), fleet-dispatch's start, reap and settle (dispatch),
# agent-land's merge (land). The record is the one log of what happened to a task from intake
# to landed (`notes log --item <slug>`); notes owns its format, so this only calls it.
#
#   chain_event <stage> <action> <from> <text> [notes ingest record flags...]
#
# The stage and action are a pair the stage registry (the pipeline) names; notes refuses any other.
# On a fleet worker the line goes to that worker's own record; the lease holder's `fleet-dispatch record`
# reads it over ssh (worker_records). Best effort, like the record itself: a step never fails because its
# log line did not land, but a refused or failed write says so on stderr, so a dropped event is seen.
chain_event() {
  local stage=$1 action=$2 from=$3 text=$4 err
  shift 4
  err=$(notes ingest record --stage "$stage" --action "$action" --from "${from:--}" "$@" -- "${text:--}" 2>&1 >/dev/null) ||
    echo "chain_event: $stage $action not recorded: ${err:-notes ingest record failed}" >&2
  return 0
}

# chain_row_key <item json> -> the key of the board row a queue item works (ar-10586), the --id an event naming
# that item carries so a coord-watch ledger naming the row id matches it: its row:, else a from: board:, past the
# profile (agent-queue's item_row; its own item events add it in itemevent.rs). Empty for no row or no item.
chain_row_key() {
  jq -r '((.from // "") | tostring | if startswith("board:") then .[6:] else "" end) as $board
    | (.row // "") | (if . != "" then . else $board end) | sub("^[^:]*:"; "")' <<<"${1:-{\}}" 2>/dev/null || true
}

# chain_event_row <stage> <action> <from> <text> [flags...] -> chain_event, plus --id <row key> when the flags name a
# queue item (--item <slug>) and no --id: fleet-dispatch's dispatch events (ar-10586). agent-land holds the item, so it
# calls chain_row_key itself.
chain_event_row() {
  local a prev='' slug='' key=''
  for a in "${@:5}"; do
    [ "$prev" != --item ] || slug=$a
    [ "$a" != --id ] || { slug=''; break; }
    prev=$a
  done
  [ -z "$slug" ] || key=$(chain_row_key "$(agent-queue show "$slug" --json 2>/dev/null)")
  chain_event "$@" ${key:+--id "$key"}
}
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: dispatch
