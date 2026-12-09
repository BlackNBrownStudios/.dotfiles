# shellcheck shell=bash
# run-types.sh - the run-type profiles: one entry per kind of run, as data in DISPATCH_RUN_TYPES
# (.config/fleet-dispatch/run-types.json). The one reader: fleet-dispatch (whose `profiles` verb is cmd_profiles),
# fleet-bench and agentctl-session-outcomes source it, so no second parser exists. Schema and the inventory of branches the
# profiles replace: .local/src/fleet-dispatch/docs/run-type-inventory.md.
# Every function fails loudly: a missing file, an unknown run type, a key outside the schema, or a value
# outside its enum is a message on stderr and rc 1, never an empty answer. The default file is the one beside
# this library's checkout (stow links this file into $HOME/.local/lib, the profile file into ~/.config).
: "${DISPATCH_RUN_TYPES:=$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../../.config/fleet-dispatch/run-types.json}"

# run_types_check -> rc 0 when the file is valid JSON, every profile has exactly the schema's fields,
# each enum field holds a value the schema lists, every item_match parses as a jq filter, no harness is
# claimed by two profiles, and exactly one profile is the default. Else one line a problem, rc 1.
run_types_check() {
  local out k m
  [ -r "$DISPATCH_RUN_TYPES" ] || { echo "run-types: no profile file at $DISPATCH_RUN_TYPES" >&2; return 1; }
  out=$(jq -r '
    (.schema.fields // []) as $f | (.schema // {}) as $s | (.run_types // {}) as $t
    | (if ($f | length) == 0 then "schema.fields is empty" else empty end),
      ($t | to_entries[] | .key as $k | .value as $p
        | (if ($p | type) != "object" then "\($k): not an object"
           else
             (($f - ($p | keys)) | map("\($k): missing field \(.)")[]),
             ((($p | keys) - $f) | map("\($k): field \(.) is not in the schema")[]),
             (["kind", "liveness", "judged_by", "end_classifier"][] as $e
              | select(($p[$e] // null) != null and (($s[$e] // []) | index($p[$e])) == null)
              | "\($k): \($e) \($p[$e] | tojson) is not one of \($s[$e] | join("|"))"),
             (if ($p.harnesses // null | type) != "array" then "\($k): harnesses is not a list" else empty end),
             (if ($p.outside_ends // null | type) != "array" or ($p.outside_ends | map(type != "string") | any) then "\($k): outside_ends is not a list of end reasons" else empty end),
             (if ($p.default | type) != "boolean" then "\($k): default is not true or false" else empty end),
             (if ($p.item_match // null | type) != "string" then "\($k): item_match is not a string" else empty end),
             (if $p.kind == "harness" and (($p.harnesses | type) == "array") and ($p.harnesses | length) == 0 then "\($k): a harness type names no harness" else empty end),
             (if $p.kind == "harness" and ($p.item_match // "") != "" then "\($k): a harness type has no item_match" else empty end),
             (if $p.kind == "mode" and (($p.harnesses | type) == "array") and ($p.harnesses | length) > 0 then "\($k): a mode names no harness" else empty end),
             (if $p.kind == "mode" and ($p.item_match // "") == "" then "\($k): a mode needs an item_match" else empty end),
             (if $p.kind == "agent-run" and (($p.item_match // "") != "" or (($p.harnesses | type) == "array" and ($p.harnesses | length) > 0)) then "\($k): an agent-run type has no harnesses or item_match" else empty end),
             (if $p.default == true and $p.kind != "harness" then "\($k): the default profile must be a harness type" else empty end),
             (if ($p.process_match // null | type) != "string" then "\($k): process_match is not a string"
              elif $p.liveness == "process" and $p.process_match == "" then "\($k): process liveness needs a process_match"
              elif $p.liveness != "process" and $p.process_match != "" then "\($k): only process liveness has a process_match" else empty end),
             (($p.ready_probe // null) as $r
              | if $r == null then empty
                elif ($r | type) != "object" then "\($k): ready_probe is not null or an object"
                else (($s.ready_probe_keys - ($r | keys)) | map("\($k): ready_probe lacks \(.)")[]),
                     ((($r | keys) - $s.ready_probe_keys) | map("\($k): ready_probe has an extra \(.)")[]),
                     (if ($r.tools | type) != "array" or ($r.tools | map(type != "string") | any) then "\($k): ready_probe.tools is not a list of commands" else empty end),
                     (if ($r.cmd | type) != "array" or ($r.cmd | length) == 0 or ($r.cmd | map(type != "string") | any) then "\($k): ready_probe.cmd is not a non-empty argv" else empty end),
                     (if ($r.timeout | type) != "number" or $r.timeout <= 0 then "\($k): ready_probe.timeout is not a positive number of seconds" else empty end),
                     (if ($r.sandboxed | type) != "boolean" then "\($k): ready_probe.sandboxed is not true or false" else empty end),
                     (["tools_missing", "no_answer", "failed"][] as $m | select(($r[$m] | type) != "string" or $r[$m] == "") | "\($k): ready_probe.\($m) is not a message")
                end)
           end)),
      ([$t[] | select(type == "object" and (.harnesses | type) == "array") | .harnesses[]] | group_by(.) | map(select(length > 1) | "harness \(.[0]) is in two profiles")[]),
      (([$t[] | select(type == "object" and .default == true)] | length) as $n | if $n != 1 then "\($n) default profiles, want 1" else empty end)
  ' "$DISPATCH_RUN_TYPES" 2>&1) || { echo "run-types: $DISPATCH_RUN_TYPES is not valid JSON" >&2; return 1; }
  m=$(run_types_models_errors); [ -z "$m" ] || out+=${out:+$'\n'}$m
  # A filter that does not compile is a profile that matches nothing, so it is checked here, not at use. The text is compiled in the position a reader will give it, inside parentheses.
  for k in $(jq -r '.run_types | keys[]' "$DISPATCH_RUN_TYPES" 2>/dev/null); do
    m=$(jq -r --arg k "$k" '.run_types[$k].process_match // "" | strings' "$DISPATCH_RUN_TYPES" 2>/dev/null)
    # pgrep reads process_match as an extended regex and exits 2 on a bad one, which a reader takes as cannot-tell.
    [ -z "$m" ] || { grep -E -- "$m" </dev/null >/dev/null 2>&1; [ $? -le 1 ]; } || out+=${out:+$'\n'}"$k: process_match is not an extended regex: $m"
    m=$(jq -r --arg k "$k" '.run_types[$k].item_match // "" | strings' "$DISPATCH_RUN_TYPES" 2>/dev/null)
    [ -n "$m" ] || continue
    jq -n "($m) as \$x | 0" >/dev/null 2>&1 || out+=${out:+$'\n'}"$k: item_match is not a jq filter: $m"
  done
  [ -z "$out" ] || { printf '%s\n' "$out" | sed 's/^/run-types: /' >&2; return 1; }
}

# run_types_models_errors -> one line for each profile whose ready_probe.models is not null or {cmd: a non-empty argv,
# unknown: a message}: the list command and message probe_models_why (fleet-dispatch lib/hosts.sh) runs (ar-7425).
run_types_models_errors() {
  jq -r '.run_types // {} | to_entries[] | .key as $k | (.value.ready_probe // null | objects | .models // null) as $mo
    | if $mo == null then empty
      elif ($mo | type) != "object" then "\($k): ready_probe.models is not null or an object"
      elif ($mo.cmd | type) != "array" or ($mo.cmd | length) == 0 or ($mo.cmd | map(type != "string") | any) then "\($k): ready_probe.models.cmd is not a non-empty argv"
      elif ($mo.unknown | type) != "string" or $mo.unknown == "" then "\($k): ready_probe.models.unknown is not a message"
      else empty end' "$DISPATCH_RUN_TYPES" 2>/dev/null
}

# run_types_ok -> rc 0 when the file passed run_types_check in this process and has not changed since. A reader
# called inside $(...) validates in its own subshell, so a loop calls run_types_ok once first: the subshells inherit it.
run_types_ok() {
  local sig
  sig="$DISPATCH_RUN_TYPES $(stat -c '%y %s' "$DISPATCH_RUN_TYPES" 2>/dev/null)"
  [ "${_RUN_TYPES_OK:-}" = "$sig" ] && return 0
  [ "${_RUN_TYPES_BAD:-}" != "$sig" ] || return 1   # a file that failed is said once, not at every reader
  run_types_check || { _RUN_TYPES_BAD=$sig; return 1; }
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
# profile for an empty name; the default's own `claude` is listed in its harnesses, though its map entry states
# only a ready and capabilities). Unknown harness: rc 1 with a message.
run_type_of_harness() {
  local h="${1:-}"
  run_types_ok || return 1
  jq -er --arg h "$h" '[.run_types | to_entries[] | select(.value.kind == "harness") | select(if $h == "" then .value.default else (.value.harnesses | index($h)) != null end) | .key] | first // empty' \
    "$DISPATCH_RUN_TYPES" || { echo "run-types: no run type takes harness '$h'" >&2; return 1; }
}

# run_type_item_mode <item json> -> the mode run type (kind mode) whose item_match the item satisfies, first in file
# order, or nothing for an item that is no mode's. A harness is no mode: the item's harness is run_type_of_harness's.
run_type_item_mode() {
  local k m
  run_types_ok || return 1
  while IFS=$'\t' read -r k m; do
    # The filter runs in parentheses, the position run_types_check compiled it in.
    if jq -e "($m)" <<<"$1" >/dev/null 2>&1; then echo "$k"; return 0; fi
  done < <(jq -r '.run_types | to_entries[] | select(.value.kind == "mode") | [.key, .value.item_match] | @tsv' "$DISPATCH_RUN_TYPES")
  return 0
}

# run_type_by_judge <judged_by> -> the first run type that value names, for a reader that knows who judges, not
# which type that is (fleet-bench scores the type it judges). None: rc 1 with a message.
run_type_by_judge() {
  run_types_ok || return 1
  jq -er --arg j "$1" '[.run_types | to_entries[] | select(.value.judged_by == $j) | .key] | first // empty' "$DISPATCH_RUN_TYPES" ||
    { echo "run-types: no run type is judged by '$1'" >&2; return 1; }
}

# run_type_bench_scored <run type> -> rc 0 when fleet-bench judges that type's runs, so a backfill of end_reason leaves
# them to its scorer (the item's end_reason is written when it is scored).
run_type_bench_scored() { run_types_ok && [ "$(run_type_get "$1" judged_by)" = fleet-bench ]; }

# run_type_outside_end <run type> <end reason> -> rc 0 when a run of that type that ended so is queued again
# unscored: the end says nothing about the model for that type (its `outside_ends`).
# rc 1: it does not. rc 2: it cannot tell (a bad profile file or an unknown run type), never read as "not outside".
run_type_outside_end() {
  run_types_ok || return 2
  jq -e --arg t "$1" '.run_types | has($t)' "$DISPATCH_RUN_TYPES" >/dev/null || { echo "run-types: unknown run type '$1'" >&2; return 2; }
  jq -e --arg t "$1" --arg e "${2:-none}" '.run_types[$t].outside_ends | index($e) != null' "$DISPATCH_RUN_TYPES" >/dev/null
}

# run_type_item_outside_end <item json> <end reason> -> rc 0 when the item is a mode's and its type lists that end
# as outside the model. An item that is no mode's has no such end: rc 1.
run_type_item_outside_end() {
  local t
  t=$(run_type_item_mode "$1") || return 2
  [ -n "$t" ] || return 1
  run_type_outside_end "$t" "$2"
}

# run_type_liveness <harness> -> `panel`, `process` or `none`: the witness that a run of that harness is gone (its
# run type's `liveness`). A harness no profile takes has none: nothing, rc 1.
run_type_liveness() {
  local t
  t=$(run_type_of_harness "$1" 2>/dev/null) && [ -n "$t" ] || return 1
  run_type_get "$t" liveness
}

# run_type_process_match <harness> -> the pgrep pattern of the processes a run of that harness leaves while live
# (its type's `process_match`; empty unless its liveness is `process`). Unknown harness: nothing, rc 1.
run_type_process_match() {
  local t
  t=$(run_type_of_harness "$1" 2>/dev/null) && [ -n "$t" ] || return 1
  run_type_get "$t" process_match
}

# run_type_ready_probe <harness> -> the type's `ready_probe` as one JSON line, or nothing when its type has none (or no
# profile takes the harness): what a fleet worker checks before it runs the harness.
run_type_ready_probe() {
  local t
  t=$(run_type_of_harness "$1" 2>/dev/null) && [ -n "$t" ] || return 0
  run_type_get "$t" ready_probe | jq -c 'select(. != null)'
}

# run_type_end_classifier <harness> -> which reader classifies why a run on that harness ended, for a harness whose
# map entry states none (claude): the `end_classifier` of its run type. Unknown harness: nothing, rc 1.
run_type_end_classifier() {
  local t
  t=$(run_type_of_harness "$1" 2>/dev/null) && [ -n "$t" ] || return 1
  run_type_get "$t" end_classifier
}

# run_type_jq -> the profiles as jq defs, for a reader that keys records inside jq (fleet-bench): run_type_default, the
# default profile's name; run_type_of($h), the run type of harness $h (the default for none, `unprofiled` for a harness no
# profile takes, so a record keys to exactly one name); run_type, a record's own key, from .harness (a model-lane run) or
# .agent (a queue item); run_type_harnesses, each harness type's harness list by name, so a reader keyed by harness (hub-core
# Costs) matches a run type without parsing the profiles; and run_mode_is($k), whether the item satisfies mode $k's
# item_match, each mode on its own so the file's order cannot change an answer (an unknown mode is a jq error).
run_type_jq() {
  run_types_ok || return 1
  jq -r '.run_types | to_entries as $t
    | ([$t[] | select(.value.kind == "harness") | .key as $k | .value.harnesses[] | {key: ., value: $k}] | from_entries) as $m
    | ([$t[] | select(.value.kind == "mode") | "if $k == \(.key | tojson) then (\(.value.item_match))"]) as $modes
    | "def run_type_default: \([$t[] | select(.value.default) | .key][0] | tojson);",
      "def run_type_of($h): ($h // \"\") as $h | if $h == \"\" then run_type_default else (\($m | tojson)[$h] // \"unprofiled\") end;",
      "def run_type: run_type_of(.harness // .agent);",
      "def run_type_harnesses: \([$t[] | select(.value.kind == "harness") | {key, value: .value.harnesses}] | from_entries | tojson);",
      "def run_mode_is($k): \(($modes + ["error(\"run-types: no mode \\($k)\")"]) | join(" else ") + ($modes | map(" end") | join("")));"' "$DISPATCH_RUN_TYPES"
}

# cmd_profiles [--json] -- one line per run type: its name, kind and fields; --json is the file's run_types.
cmd_profiles() {
  run_types_check || return 1
  if [ "${1:-}" = --json ]; then jq -c '.run_types' "$DISPATCH_RUN_TYPES"; return; fi
  jq -r '.run_types | to_entries[] | .value as $p
    | "\(.key)\t\($p.kind)\tharnesses=\($p.harnesses | join(",") | if . == "" then "-" else . end)\tliveness=\($p.liveness)\(if $p.process_match != "" then "(\($p.process_match))" else "" end)\tready_probe=\($p.ready_probe | if . == null then "-" else (.cmd | join(" ")) end)\tjudged_by=\($p.judged_by)\tend_classifier=\($p.end_classifier)\toutside_ends=\($p.outside_ends | join(",") | if . == "" then "-" else . end)\(if $p.default then "\tdefault" else "" end)"' "$DISPATCH_RUN_TYPES"
}
