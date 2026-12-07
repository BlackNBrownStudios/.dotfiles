# shellcheck shell=bash
# The maps a pass reads its lines against: seen (the record's left, held and refused lines), near (a
# left outbox line's neighbours), asked (the lines waiting on an answer) and missed (a #p: tag that named
# no project). They go to jq by file in PASS_MAPS, one directory a sweep, never as an argument: the seen
# map grows with the chain event log, and passed as one argument it outgrew the kernel's 128 KB cap, so
# every read of the outbox failed inside a process substitution and each sweep moved nothing.

PASS_MAPS=""
MAPS=(seen near asked missed)

# maps_write <record_seen output> <asked>: the pass's four maps, written fresh; the sweep's directory
# is made on its first pass. The lines the ask cap deferred this sweep (DEFERRED) wait as asked ones.
maps_write() {
  [ -d "$PASS_MAPS" ] || PASS_MAPS="$(mktemp -d)" || { maps_failed "a directory for the maps"; return 1; }
  { jq -c .seen <<<"$1" >"$PASS_MAPS/seen" && jq -c .near <<<"$1" >"$PASS_MAPS/near" && echo '[]' >"$PASS_MAPS/missed" &&
    jq -c --argjson d "$DEFERRED" '. + ($d | map({key: ., value: true}) | from_entries)' <<<"$2" >"$PASS_MAPS/asked"; } ||
    { maps_failed "the record's maps"; return 1; }
}

# missed_add <raw>: one more outbox line whose #p: tag named no project, for the model.
missed_add() {
  local m; m="$(jq -c --arg raw "$1" '. + [$raw]' "$PASS_MAPS/missed")" && printf '%s\n' "$m" >"$PASS_MAPS/missed"
}

# maps_jq <jq args>... <program>: jq with the maps bound as $seen, $near, $asked and $missed.
maps_jq() {
  local m bind='' args=()
  for m in "${MAPS[@]}"; do
    args+=(--slurpfile "$m" "$PASS_MAPS/$m"); bind+="\$${m}[0] as \$$m | "
  done
  jq "${@:1:$#-1}" "${args[@]}" "$bind${!#}"
}

# maps_failed <what>: a read or write the pass cannot go on without, said and kept for the proof.
maps_failed() { say "$1 could not be read or written; the pass stops"; proof_why "$1 could not be read or written"; }

# maps_close: the sweep is done with its maps: their files, then the directory.
maps_close() {
  local m
  [ -d "$PASS_MAPS" ] || return 0
  for m in "${MAPS[@]}"; do rm -f -- "$PASS_MAPS/$m"; done
  rmdir -- "$PASS_MAPS"; PASS_MAPS=""
}
