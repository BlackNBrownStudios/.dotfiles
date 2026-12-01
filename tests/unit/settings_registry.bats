#!/usr/bin/env bats
# The settings registry against what it describes: each row is well formed, each conf line has a row
# and each row a default that its own type and bounds take, and the public fixture copy is the private
# file (~/.config/agentctl/settings.json, in ~/.dotfiles-private). That last case needs the private
# checkout, which this repo's CI cannot see, so it skips without SETTINGS_PRIVATE_REPO; the private
# repo's CI runs it through .github/workflows/queue-doc.yml, where a skip fails.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  REG="$TESTS_DIR/fixtures/settings/settings.json"
  # shellcheck source=/dev/null
  source "$REPO_ROOT/.local/lib/settings.sh"
}

@test "every row has a namespaced key, a known type, its fields, and bounds a value can sit between" {
  run jq -r '
    .settings[] | . as $r
    | [ (if (.key | test("^[a-z][a-z0-9_-]*\\.[A-Za-z0-9_.-]+$")) then empty else "key is not <group>.<NAME>" end),
        (if (.type | IN("int", "float", "bool", "enum", "list", "locked")) then empty else "type \(.type) is not int, float, bool, enum, list or locked" end),
        (["label", "scope", "reader", "description"][] | select(($r[.] // "") == "") | "no \(.)"),
        (if (.scope | IN("fleet", "host")) then empty else "scope \(.scope) is not fleet or host" end),
        (if .type == "enum" and ((.values // []) | length) == 0 then "an enum with no values" else empty end),
        (if .min != null and .max != null and .min > .max then "min \(.min) over max \(.max)" else empty end),
        (if .type == "locked" then
            (["rule", "file", "reason"][] | select(($r[.] // "") == "") | "a locked row with no \(.)"),
            (["conf", "default", "who", "min", "max", "values"][] | . as $f | select($r | has($f)) | "a locked row with a \(.): it is never set")
          else
            (if has("conf") == has("default") then "needs exactly one of conf and default" else empty end),
            (if (.who // "") | IN("human", "any") then empty else "who is \(.who // "missing"), not human or any" end),
            (if (.rule // "") == "" then "no rule" else empty end)
          end),
        (if has("conf") and (.conf as $c | $reg.confs | has($c) | not) then "conf \(.conf) is not in confs" else empty end)
      ][] | "\($r.key): \(.)"' --argjson reg "$(cat "$REG")" "$REG"
  assert_success
  assert_output ''
  run jq -r '[.settings[].key] | group_by(.)[] | select(length > 1) | "\(.[0]) has \(length) rows"' "$REG"
  assert_output ''
  [[ "$(jq '.window_max_days' "$REG")" =~ ^[1-9][0-9]*$ ]] || fail "window_max_days is not a whole number of days"
  local f bad=""
  while IFS= read -r f; do [[ -e "$REPO_ROOT/$f" ]] || bad+="$f "; done < <(jq -r '.settings[] | select(.type == "locked") | .file' "$REG")
  [[ -z "$bad" ]] || fail "a locked row names a file this repo does not have: $bad"
}

@test "every pace.conf line has a pace.* row and every pace.* row a pace.conf line" {
  local conf="$REPO_ROOT/$(jq -r '.confs.pace.path' "$REG")"
  run diff <(sed -n 's/^\([A-Z][A-Z0-9_]*\)=.*/pace.\1/p' "$conf" | sort) \
    <(jq -r '.settings[] | select(.conf == "pace") | .key' "$REG" | sort)
  assert_success
  # negative control: a conf line with no row is caught
  run diff <({ sed -n 's/^\([A-Z][A-Z0-9_]*\)=.*/pace.\1/p' "$conf"; echo pace.NEW_KNOB; } | sort) \
    <(jq -r '.settings[] | select(.conf == "pace") | .key' "$REG" | sort)
  assert_failure
}

# The dispatch group: its conf is the stowed fleet-dispatch.conf (private), whose test copy is the fixture the sandbox
# points DISPATCH_CONF at; the private repo's CI checks the real one. The four space-separated word lists have no
# registry type, so they stay conf lines with no row.
DISPATCH_CONF_ONLY='DISPATCH_CLEANUP_PROJECTS DISPATCH_PROFILES DISPATCH_ROLLUP_BOARD DISPATCH_ROLLUP_TAGS'

dispatch_lines() { grep -oE '^DISPATCH_[A-Z0-9_]+' "$1" | grep -vxF -f <(tr ' ' '\n' <<<"$DISPATCH_CONF_ONLY") | sed 's/^DISPATCH_/dispatch./' | sort -u; }

@test "every DISPATCH_ line of fleet-dispatch.conf but the word lists has a dispatch.* row, and every row a line" {
  local conf="$DISPATCH_CONF"
  [[ -z "${SETTINGS_PRIVATE_REPO:-}" ]] || conf="$SETTINGS_PRIVATE_REPO/.config/agentctl/agents/fleet-dispatch.conf"
  [ "$(jq -r '.confs.dispatch.prefix' "$REG")" = DISPATCH_ ]
  run diff <(dispatch_lines "$conf") <(jq -r '.settings[] | select(.conf == "dispatch") | .key' "$REG" | sort)
  assert_success
  # negative control: a conf line with no row is caught
  run diff <({ cat "$conf"; echo DISPATCH_NEW_KNOB=1; } | dispatch_lines /dev/stdin) <(jq -r '.settings[] | select(.conf == "dispatch") | .key' "$REG" | sort)
  assert_failure
}

@test "every kinds.json kind has a kinds.<kind>.enabled row and every row a kind; classes.on reads classes.json" {
  run diff <(jq -r 'keys[] | "kinds.\(.).enabled"' "$REPO_ROOT/.config/fleet-dispatch/kinds.json" | sort) \
    <(jq -r '.settings[] | select(.conf == "kinds") | .key' "$REG" | sort)
  assert_success
  [ "$(jq -r '.settings[] | select(.conf == "classes") | .key' "$REG")" = classes.on ]
  [ "$(jq -r '[.confs.kinds.json, .confs.classes.json] | map(tostring) | join(" ")' "$REG")" = "true true" ]
}

# The runner group: its confs are the private agents/*.conf, which this repo's CI cannot see, so the
# cases that read them need SETTINGS_PRIVATE_REPO. The registry-only shape is checked everywhere.
@test "every runner row names a runner and a conf key of its type," {
  run jq -r '.settings[] | select(.key | startswith("runner.")) | . as $r
    | [ (if (.key | test("^runner\\.[a-z0-9-]+\\.(ENABLED|BUDGET_CALL_USD|BUDGET_DAY_USD|MAX_CALLS_HOUR)$")) then empty else "not a known runner key" end),
        (if (.key | endswith(".ENABLED")) and .type != "enum" then "ENABLED is not an enum" else empty end),
        (if (.key | test("BUDGET|MAX_CALLS")) and (.max == null or .min == null) then "a budget with no bounds" else empty end)
      ][] | "\($r.key): \(.)"' "$REG"
  assert_success
  assert_output ''
}

@test "every non-call runner conf has a runner.<id>.ENABLED row, and a row has a conf iff the conf has the line" {
  [[ -n "${SETTINGS_PRIVATE_REPO:-}" ]] || skip "needs the private checkout (SETTINGS_PRIVATE_REPO)"
  local dir="$SETTINGS_PRIVATE_REPO/.config/agentctl/agents" c id bad=""
  for c in "$dir"/*.conf; do
    id=$(basename "$c" .conf)
    grep -q '^KIND=call' "$c" && continue
    jq -e --arg k "runner.$id.ENABLED" '.settings[] | select(.key == $k)' "$REG" >/dev/null || { bad+="$id has no ENABLED row"$'\n'; continue; }
    if grep -q '^ENABLED=' "$c"; then
      [[ "$(jq -r --arg k "runner.$id.ENABLED" '.settings[] | select(.key == $k) | .conf // ""' "$REG")" == runner ]] || bad+="$id has an ENABLED line but its row has no conf"$'\n'
    else
      [[ "$(jq -r --arg k "runner.$id.ENABLED" '.settings[] | select(.key == $k) | .conf // ""' "$REG")" == "" ]] || bad+="$id has no ENABLED line but its row names the conf"$'\n'
    fi
  done
  [[ -z "$bad" ]] || fail "$bad"
}

@test "every budget line of a runner conf has its row, and the row's default is that conf line" {
  [[ -n "${SETTINGS_PRIVATE_REPO:-}" ]] || skip "needs the private checkout (SETTINGS_PRIVATE_REPO)"
  local dir="$SETTINGS_PRIVATE_REPO/.config/agentctl/agents" c id k bad=""
  for c in "$dir"/*.conf; do
    id=$(basename "$c" .conf)
    for k in BUDGET_CALL_USD BUDGET_DAY_USD MAX_CALLS_HOUR; do
      grep -q "^$k=" "$c" || continue
      jq -e --arg k "runner.$id.$k" '.settings[] | select(.key == $k and .conf == "runner")' "$REG" >/dev/null || bad+="$id.$k has no conf-backed row"$'\n'
    done
  done
  [[ -z "$bad" ]] || fail "$bad"
}

@test "each row's default is of its type and inside its bounds" {
  local k why bad="" runner_confs=1
  # a runner row's default is its runner's conf line, and those confs are private: without the checkout
  # the rows are checked for shape only (above)
  if [[ -n "${SETTINGS_PRIVATE_REPO:-}" ]]; then
    export AGENTCTL_CONF_DIR="$SETTINGS_PRIVATE_REPO/.config/agentctl/agents" DISPATCH_CONF="$SETTINGS_PRIVATE_REPO/.config/agentctl/agents/fleet-dispatch.conf"
  else runner_confs=0; fi
  # classes.on and kinds.*.enabled read the repo's own files, not the sandbox's tier3-only classes copy
  export DISPATCH_CLASSES="$REPO_ROOT/.config/fleet-dispatch/classes.json" DISPATCH_KINDS="$REPO_ROOT/.config/fleet-dispatch/kinds.json"
  while IFS= read -r k; do
    [[ "$runner_confs" == 1 || "$k" != runner.* ]] || continue
    # a locked row has no default: it is never set
    ! settings_locked "$k" || continue
    why=$(settings_check "$k" "$(settings_default "$k")") || bad+="$k: $why"$'\n'
  done < <(settings_keys)
  [[ -z "$bad" ]] || fail "$bad"
  [ "$(settings_keys | wc -l)" -eq "$(jq '.settings | length' "$REG")" ]
}

@test "the fixture is the private registry, byte for byte" {
  [[ -n "${SETTINGS_PRIVATE_REPO:-}" ]] || skip "needs the private checkout (SETTINGS_PRIVATE_REPO; queue-doc.yml runs it)"
  run cmp "$REG" "$SETTINGS_PRIVATE_REPO/.config/agentctl/settings.json"
  assert_success
}

# The private half of settings_coverage.bats (which checks the public surfaces): every runner conf line and every
# KPI bar has a registry row, settable or locked, or an entry in the registry's `pending` list, and each pending
# runner or kpi entry still matches a line with no row, so the list only shrinks. A conf line is runner.<id>.<NAME>,
# but fleet-dispatch.conf's prefixed lines are the dispatch group's; a kpi-thresholds line is kpi.<name>.
private_surfaces() {
  local dir="$SETTINGS_PRIVATE_REPO/.config/agentctl" c id k pre
  pre=$(jq -r '.confs.dispatch.prefix' "$REG")
  for c in "$dir"/agents/*.conf; do
    id=$(basename "$c" .conf)
    for k in $(grep -oE '^[A-Z_][A-Z0-9_]*=' "$c" | tr -d =); do
      if [[ "$id" == fleet-dispatch && "$k" == "$pre"* ]]; then echo "dispatch.${k#"$pre"}"
      else echo "runner.$id.$k"; fi
    done
  done
  grep -oE '^[a-z][a-z0-9_]*=' "$dir/kpi-thresholds" | tr -d = | sed 's/^/kpi./'
}

@test "every runner conf line and KPI bar has a row or a pending entry, and no pending runner or kpi entry is stale" {
  [[ -n "${SETTINGS_PRIVATE_REPO:-}" ]] || skip "needs the private checkout (SETTINGS_PRIVATE_REPO)"
  local s p bad="" uncovered=""
  while IFS= read -r s; do
    if settings_has "$s"; then continue; fi
    uncovered+="$s"$'\n'
    settings_covers "$s" || bad+="$s has no registry row and no pending entry"$'\n'
  done < <(private_surfaces | sort -u)
  [[ -z "$bad" ]] || fail "$bad(add the row, or while its phase is open a pending entry, in the registry)"
  while IFS= read -r p; do
    grep -qx -- "$(sed 's/[.]/\\./g; s/\*/.*/g' <<<"$p")" <<<"$uncovered" || bad+="pending $p matches no conf line without a row: delete it"$'\n'
  done < <(jq -r '.pending[] | select(startswith("runner.") or startswith("kpi.") or startswith("dispatch."))' "$REG")
  [[ -z "$bad" ]] || fail "$bad"
}

@test "every row's rule is a rules.jsonl id: invariant for a locked row, provisional for a settable one" {
  [[ -n "${SETTINGS_PRIVATE_REPO:-}" ]] || skip "needs the private checkout (SETTINGS_PRIVATE_REPO)"
  run jq -rn --slurpfile rules "$SETTINGS_PRIVATE_REPO/.config/agentctl/rules.jsonl" --slurpfile reg "$REG" '
    ($rules | map(select(.id != null) | {key: .id, value: .kind}) | from_entries) as $kind
    | $reg[0].settings[]
    | (if .type == "locked" then "invariant" else "provisional" end) as $want
    | if $kind[.rule] == null then "\(.key): rule \(.rule) is not an id in rules.jsonl"
      elif $kind[.rule] != $want then "\(.key): rule \(.rule) is \($kind[.rule]), a \(.type) row needs \($want)"
      else empty end'
  assert_success
  assert_output ''
}
