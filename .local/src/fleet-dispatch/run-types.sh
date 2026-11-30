# shellcheck shell=bash
# run-types.sh - the run-type profiles: one entry per kind of run, as data in DISPATCH_RUN_TYPES
# (.config/fleet-dispatch/run-types.json). Sourced by fleet-dispatch, whose `profiles` verb is cmd_profiles.
# Schema and the inventory of branches the profiles will replace: .local/src/fleet-dispatch/docs/run-type-inventory.md.
# Nothing else reads a profile yet (ar-3979); ar-3981 and ar-3982 move the branches onto these functions.
# Every function fails loudly: a missing file, an unknown run type, a key outside the schema, or a value
# outside its enum is a message on stderr and rc 1, never an empty answer.

# run_types_check -> rc 0 when the file is valid JSON, every profile has exactly the schema's fields,
# each enum field holds a value the schema lists, every item_match parses as a jq filter, no harness is
# claimed by two profiles, and exactly one profile is the default. Else one line a problem, rc 1.
run_types_check() {
  local out
  [ -r "$DISPATCH_RUN_TYPES" ] || { echo "run-types: no profile file at $DISPATCH_RUN_TYPES" >&2; return 1; }
  out=$(jq -r '
    (.schema.fields // []) as $f | (.schema // {}) as $s | (.run_types // {}) as $t
    | (if ($f | length) == 0 then "schema.fields is empty" else empty end),
      ($t | to_entries[] | .key as $k | .value as $p
        | (if ($p | type) != "object" then "\($k): not an object"
           else
             (($f - ($p | keys)) | map("\($k): missing field \(.)")[]),
             ((($p | keys) - $f) | map("\($k): field \(.) is not in the schema")[]),
             (["kind", "liveness", "judged_by"][] as $e
              | select(($p[$e] // null) != null and (($s[$e] // []) | index($p[$e])) == null)
              | "\($k): \($e) \($p[$e] | tojson) is not one of \($s[$e] | join("|"))"),
             (if ($p.harnesses // null | type) != "array" then "\($k): harnesses is not a list" else empty end),
             (if ($p.default | type) != "boolean" then "\($k): default is not true or false" else empty end),
             (if ($p.item_match // null | type) != "string" then "\($k): item_match is not a string" else empty end),
             (if $p.kind == "harness" and (($p.harnesses | type) == "array") and ($p.harnesses | length) == 0 then "\($k): a harness type names no harness" else empty end),
             (if $p.kind == "harness" and ($p.item_match // "") != "" then "\($k): a harness type has no item_match" else empty end),
             (if $p.kind == "mode" and (($p.harnesses | type) == "array") and ($p.harnesses | length) > 0 then "\($k): a mode names no harness" else empty end),
             (if $p.kind == "mode" and ($p.item_match // "") == "" then "\($k): a mode needs an item_match" else empty end),
             (if $p.kind == "agent-run" and (($p.item_match // "") != "" or (($p.harnesses | type) == "array" and ($p.harnesses | length) > 0)) then "\($k): an agent-run type has no harnesses or item_match" else empty end),
             (if $p.default == true and $p.kind != "harness" then "\($k): the default profile must be a harness type" else empty end)
           end)),
      ([$t[] | select(type == "object" and (.harnesses | type) == "array") | .harnesses[]] | group_by(.) | map(select(length > 1) | "harness \(.[0]) is in two profiles")[]),
      (([$t[] | select(type == "object" and .default == true)] | length) as $n | if $n != 1 then "\($n) default profiles, want 1" else empty end)
  ' "$DISPATCH_RUN_TYPES" 2>&1) || { echo "run-types: $DISPATCH_RUN_TYPES is not valid JSON" >&2; return 1; }
  # A filter that does not compile is a profile that matches nothing, so it is checked here, not at use.
  # The text is compiled in the position a reader will give it, inside parentheses.
  local k m
  for k in $(jq -r '.run_types | keys[]' "$DISPATCH_RUN_TYPES" 2>/dev/null); do
    m=$(jq -r --arg k "$k" '.run_types[$k].item_match // "" | strings' "$DISPATCH_RUN_TYPES" 2>/dev/null)
    [ -n "$m" ] || continue
    jq -n "($m) as \$x | 0" >/dev/null 2>&1 || out+=${out:+$'\n'}"$k: item_match is not a jq filter: $m"
  done
  [ -z "$out" ] || { printf '%s\n' "$out" | sed 's/^/run-types: /' >&2; return 1; }
}

# run_types_ok -> rc 0 when the file passed run_types_check in this process and has not changed since, so a
# reader called once per queue item validates once, not once per call.
run_types_ok() {
  local sig
  sig="$DISPATCH_RUN_TYPES $(stat -c '%y %s' "$DISPATCH_RUN_TYPES" 2>/dev/null)"
  [ "${_RUN_TYPES_OK:-}" = "$sig" ] && return 0
  run_types_check || return 1
  _RUN_TYPES_OK=$sig
}

# run_type_names -> each run type, one a line, in the file's order.
run_type_names() { run_types_ok && jq -r '.run_types | keys_unsorted[]' "$DISPATCH_RUN_TYPES"; }

# run_type_get <run type> [field] -> the profile as one JSON line, or its field (a list as JSON, text bare).
run_type_get() {
  local t="${1:?run_type_get: no run type}" f="${2:-}"
  run_types_ok || return 1
  jq -e --arg t "$t" '.run_types | has($t)' "$DISPATCH_RUN_TYPES" >/dev/null ||
    { echo "run-types: unknown run type '$t' (have: $(jq -r '.run_types | keys_unsorted | join(" ")' "$DISPATCH_RUN_TYPES"))" >&2; return 1; }
  if [ -z "$f" ]; then jq -c --arg t "$t" '.run_types[$t]' "$DISPATCH_RUN_TYPES"; return; fi
  jq -e --arg t "$t" --arg f "$f" '.schema.fields | index($f)' "$DISPATCH_RUN_TYPES" >/dev/null ||
    { echo "run-types: '$f' is not a profile field (have: $(jq -r '.schema.fields | join(" ")' "$DISPATCH_RUN_TYPES"))" >&2; return 1; }
  jq -r --arg t "$t" --arg f "$f" '.run_types[$t][$f] | if type == "array" then tojson else tostring end' "$DISPATCH_RUN_TYPES"
}

# run_type_of_harness <harness> -> the run type of the harness a queue item's .agent names (the default
# profile for an empty name). Unknown harness: rc 1 with a message.
run_type_of_harness() {
  local h="${1:-}"
  run_types_ok || return 1
  jq -er --arg h "$h" '[.run_types | to_entries[] | select(.value.kind == "harness") | select(if $h == "" then .value.default else (.value.harnesses | index($h)) != null end) | .key] | first // empty' \
    "$DISPATCH_RUN_TYPES" || { echo "run-types: no run type takes harness '$h'" >&2; return 1; }
}

# cmd_profiles [--json] -- one line per run type: its name, kind and fields; --json is the file's run_types.
cmd_profiles() {
  run_types_check || return 1
  if [ "${1:-}" = --json ]; then jq -c '.run_types' "$DISPATCH_RUN_TYPES"; return; fi
  jq -r '.run_types | to_entries[] | .value as $p
    | "\(.key)\t\($p.kind)\tharnesses=\($p.harnesses | join(",") | if . == "" then "-" else . end)\tliveness=\($p.liveness)\tjudged_by=\($p.judged_by)\(if $p.default then "\tdefault" else "" end)"' "$DISPATCH_RUN_TYPES"
}
