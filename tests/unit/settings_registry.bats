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
}

@test "every row has a namespaced key, a known type, its fields, and bounds a value can sit between" {
  run jq -r '
    . as $reg | .settings[] | . as $r
    | [ (if (.key | test("^[a-z][a-z0-9_-]*\\.[A-Za-z0-9_.-]+$")) then empty else "key is not <group>.<NAME>" end),
        (if (.type | IN("int", "float", "bool", "enum", "list", "locked")) then empty else "type \(.type) is not int, float, bool, enum, list or locked" end),
        (["label", "scope", "reader", "description"][] | select(($r[.] // "") == "") | "no \(.)"),
        (if (.description // "") | (length > 80 or test("\n")) then "description is over 80 characters or has a newline: the longer text goes in detail" else empty end),
        (if has("detail") and (.detail // "") == "" then "detail is present but empty" else empty end),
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
      ][] | "\($r.key): \(.)"' "$REG"
  assert_success
  assert_output ''
  run jq -r '[.settings[].key] | group_by(.)[] | select(length > 1) | "\(.[0]) has \(length) rows"' "$REG"
  assert_output ''
  # a pending entry is a key with * globs and nothing else: agent-core settings covers joins them into one @(a|b) pattern
  run jq -r '(.pending // [])[] | select(test("^[a-z][a-z0-9_-]*\\.[A-Za-z0-9_.*-]+$") | not) | "pending \(.): not <group>.<NAME> with * globs"' "$REG"
  assert_success
  assert_output ''
  [[ "$(jq '.window_max_days' "$REG")" =~ ^[1-9][0-9]*$ ]] || fail "window_max_days is not a whole number of days"
  local f bad=""
  # a file under ~/.dotfiles-private/ (model-lane's lanes.yaml) is checked in that checkout, when there is one
  while IFS= read -r f; do
    if [[ "$f" == "~/.dotfiles-private/"* ]]; then [[ -z "${SETTINGS_PRIVATE_REPO:-}" || -e "$SETTINGS_PRIVATE_REPO/${f#\~/.dotfiles-private/}" ]] || bad+="$f "
    else [[ -e "$REPO_ROOT/$f" ]] || bad+="$f "; fi
  done < <(jq -r '.settings[] | select(.type == "locked") | .file' "$REG")
  [[ -z "$bad" ]] || fail "a locked row names a file this repo does not have: $bad"
}

@test "human.in_loop is one who: human off/on row, off by default, with its reason (ar-8563)" {
  run jq -r '.settings[] | select(.key == "human.in_loop") | [.type, (.values | join("/")), .who, .default, .rule, ((.detail // .description) | test("Why it is human only"))] | join(" ")' "$REG"
  assert_success
  assert_output 'enum off/on human off settings-who-human true'
  run jq -r '[.settings[] | select(.key | startswith("human."))] | length' "$REG"
  assert_output 1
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
# points DISPATCH_CONF at; the private repo's CI checks the real one. The five space-separated word lists have no
# registry type, so they stay conf lines with no row.
DISPATCH_CONF_ONLY='DISPATCH_CLEANUP_PROJECTS DISPATCH_PLAN_RULES DISPATCH_PROFILES DISPATCH_ROLLUP_BOARD DISPATCH_ROLLUP_TAGS'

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

@test "every kinds.json kind has a kinds.<kind>.enabled row and every row a kind; the json confs are marked json" {
  run diff <(jq -r 'keys[] | "kinds.\(.).enabled"' "$REPO_ROOT/.config/fleet-dispatch/kinds.json" | sort) \
    <(jq -r '.settings[] | select(.conf == "kinds") | .key' "$REG" | sort)
  assert_success
  [ "$(jq -r '[.confs.kinds.json, .confs.classes.json, .confs.workers.json] | map(tostring) | join(" ")' "$REG")" = "true true true" ]
}

# classes.json: its top-level numbers and, per class, share and (where the class has one) min_live; workers.json:
# each worker's max_tier. A row's `path` names the element, an array's by its `name`.
classes_keys() {
  jq -r '"classes.on", "classes.window_days", "classes.starve_days",
    (.classes[] | .name as $n | "classes.\($n).share", (select(.min_live != null) | "classes.\($n).min_live"))' "$REPO_ROOT/.config/fleet-dispatch/classes.json" | sort
}

@test "every class of classes.json has its share row (and min_live row when it sets one), every worker its max_tier row, and no row is left over" {
  run diff <(classes_keys) <(jq -r '.settings[] | select(.conf == "classes") | .key' "$REG" | sort)
  assert_success
  run diff <(jq -r 'to_entries[] | select(.value.max_tier != null) | "workers.\(.key).max_tier"' "$REPO_ROOT/.config/fleet-dispatch/workers.json" | sort) \
    <(jq -r '.settings[] | select(.conf == "workers") | .key' "$REG" | sort)
  assert_success
  # a per-class row names its path, which is its key
  run jq -r '.settings[] | select(.conf == "classes" and (.key | split(".") | length) == 3) | select(.path != .key) | "\(.key): path \(.path)"' "$REG"
  assert_output ''
  # negative control: a class with no row is caught
  run diff <({ classes_keys; echo classes.newclass.share; } | sort) <(jq -r '.settings[] | select(.conf == "classes") | .key' "$REG" | sort)
  assert_failure
}

# The runner group: its confs are the private agents/*.conf, which this repo's CI cannot see, so the
# cases that read them need SETTINGS_PRIVATE_REPO. The registry-only shape is checked everywhere.
@test "every runner row names a runner and a conf key of its type," {
  run jq -r '.settings[] | select(.key | startswith("runner.")) | . as $r
    | [ (if (.key | test("^runner\\.[a-z0-9-]+\\.[A-Z][A-Z0-9_]*$")) then empty else "not runner.<id>.<NAME>" end),
        (if (.key | endswith(".ENABLED")) and .type != "enum" then "ENABLED is not an enum" else empty end),
        (if (.key | test("BUDGET|MAX_CALLS")) and (.max == null or .min == null) then "a budget with no bounds" else empty end)
      ][] | "\($r.key): \(.)"' "$REG"
  assert_success
  assert_output ''
}

@test "every runner conf has a runner.<id>.ENABLED row, and a row has a conf iff the conf has the line" {
  [[ -n "${SETTINGS_PRIVATE_REPO:-}" ]] || skip "needs the private checkout (SETTINGS_PRIVATE_REPO)"
  local dir="$SETTINGS_PRIVATE_REPO/.config/agentctl/agents" c id bad=""
  for c in "$dir"/*.conf; do
    id=$(basename "$c" .conf)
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

@test "every runner row that is not a budget or ENABLED row names a line its conf has" {
  [[ -n "${SETTINGS_PRIVATE_REPO:-}" ]] || skip "needs the private checkout (SETTINGS_PRIVATE_REPO)"
  local dir="$SETTINGS_PRIVATE_REPO/.config/agentctl/agents" k id name bad=""
  while IFS= read -r k; do
    id=${k#runner.}; id=${id%%.*}; name=${k##*.}
    grep -q "^$name=" "$dir/$id.conf" 2>/dev/null || bad+="$k: $id.conf has no $name line"$'\n'
  done < <(jq -r '.settings[] | select(.conf == "runner" and (.key | test("\\.(ENABLED|BUDGET_CALL_USD|BUDGET_DAY_USD|MAX_CALLS_HOUR)$") | not)) | .key' "$REG")
  [[ -z "$bad" ]] || fail "$bad"
}

@test "each row's default is of its type and inside its bounds" {
  local k why bad="" runner_confs=1
  # a runner row's default is its runner's conf line, and those confs are private: without the checkout
  # the rows are checked for shape only (above)
  if [[ -n "${SETTINGS_PRIVATE_REPO:-}" ]]; then
    export AGENTCTL_CONF_DIR="$SETTINGS_PRIVATE_REPO/.config/agentctl/agents" AGENTCTL_KPI_DIR="$SETTINGS_PRIVATE_REPO/.config/agentctl" DISPATCH_CONF="$SETTINGS_PRIVATE_REPO/.config/agentctl/agents/fleet-dispatch.conf"
    export MODEL_LANE_YAML="$SETTINGS_PRIVATE_REPO/.claude/skills/ops/model-lane/lanes.yaml"
  else runner_confs=0; fi
  # classes.*, workers.* and kinds.*.enabled read the repo's own files, not the sandbox's tier3-only classes copy
  export DISPATCH_CLASSES="$REPO_ROOT/.config/fleet-dispatch/classes.json" DISPATCH_KINDS="$REPO_ROOT/.config/fleet-dispatch/kinds.json" DISPATCH_WORKERS="$REPO_ROOT/.config/fleet-dispatch/workers.json"
  while IFS= read -r k; do
    # the kpi conf (the KPI thresholds file) and the model conf (model-lane's lanes.yaml) are private too
    [[ "$runner_confs" == 1 || ( "$k" != runner.* && ! "$(jq -r --arg k "$k" '.settings[] | select(.key == $k) | .conf // ""' "$REG")" =~ ^(kpi|model)$ ) ]] || continue
    # a locked row has no default: it is never set
    ! agent-core settings locked "$k" || continue
    why=$(agent-core settings check "$k" "$(agent-core settings default "$k")") || bad+="$k: $why"$'\n'
  done < <(agent-core settings keys)
  [[ -z "$bad" ]] || fail "$bad"
  [ "$(agent-core settings keys | wc -l)" -eq "$(jq '.settings | length' "$REG")" ]
}

@test "session.KEEP_HAND_OPEN defaults to false: a stay or chat session closes once its work is queued (ar-8545)" {
  [ "$(agent-core settings default session.KEEP_HAND_OPEN)" = false ]
}

@test "the fixture is the private registry, byte for byte" {
  [[ -n "${SETTINGS_PRIVATE_REPO:-}" ]] || skip "needs the private checkout (SETTINGS_PRIVATE_REPO; queue-doc.yml runs it)"
  run cmp "$REG" "$SETTINGS_PRIVATE_REPO/.config/agentctl/settings.json"
  assert_success
}

# The private half of settings_coverage.bats (which checks the public surfaces): every runner conf line and every
# KPI bar has a registry row, settable or locked, or an entry in the registry's `pending` list, and each pending
# runner or kpi entry still matches a line with no row, so the list only shrinks.

# private_surfaces -> one line per private switch, `<key> <file>:<name>`: each agents/*.conf line as
# runner.<id>.<NAME> (a fleet-dispatch DISPATCH_ line as dispatch.<NAME>) and each kpi-thresholds bar as
# kpi.<name>. The key is what a pending entry names; the file:name is what a row's conf resolves to.
private_surfaces() {
  local dir="$SETTINGS_PRIVATE_REPO/.config/agentctl" c id k pre
  pre=$(jq -r '.confs.dispatch.prefix' "$REG")
  for c in "$dir"/agents/*.conf; do
    id=$(basename "$c" .conf)
    for k in $(grep -oE '^[A-Z_][A-Z0-9_]*=' "$c" | tr -d =); do
      if [[ "$id" == fleet-dispatch && "$k" == "$pre"* ]]; then echo "dispatch.${k#"$pre"} $c:$k"
      else echo "runner.$id.$k $c:$k"; fi
    done
  done
  for k in $(grep -oE '^[a-z][a-z0-9_]*=' "$dir/kpi-thresholds" | tr -d =); do echo "kpi.$k $dir/kpi-thresholds:$k"; done
}

@test "every runner conf line and KPI bar has a row or a pending entry, and no pending runner or kpi entry is stale" {
  [[ -n "${SETTINGS_PRIVATE_REPO:-}" ]] || skip "needs the private checkout (SETTINGS_PRIVATE_REPO)"
  export AGENTCTL_CONF_DIR="$SETTINGS_PRIVATE_REPO/.config/agentctl/agents" AGENTCTL_KPI_DIR="$SETTINGS_PRIVATE_REPO/.config/agentctl" DISPATCH_CONF="$SETTINGS_PRIVATE_REPO/.config/agentctl/agents/fleet-dispatch.conf"
  local s at k n p bad="" uncovered=""
  local -A rows=()
  # a row covers the conf line its default resolves to, whatever its group (notify.buzzes_per_day_max
  # is the kpi bar buzzes_per_day_max); a runner ENABLED row with a registry default covers by its key.
  # A set, looked up once per surface: under bats each shell command is costly.
  while IFS= read -r k; do
    n=$(agent-core settings conf-name "$k")
    if [[ -n "$n" ]]; then rows["$(agent-core settings conf-file "$k"):$n"]=1; fi
  done < <(agent-core settings keys)
  while read -r s at; do
    if agent-core settings has "$s" || [[ -n "${rows[$at]-}" ]]; then continue; fi
    uncovered+="$s"$'\n'
    agent-core settings covers "$s" || bad+="$s has no registry row and no pending entry"$'\n'
  done < <(private_surfaces | sort -u)
  [[ -z "$bad" ]] || fail "$bad(add the row, or while its phase is open a pending entry, in the registry)"
  while IFS= read -r p; do
    grep -qx -- "$(sed 's/[.]/\\./g; s/\*/.*/g' <<<"$p")" <<<"$uncovered" || bad+="pending $p matches no conf line without a row: delete it"$'\n'
  done < <(jq -r '.pending[] | select(startswith("runner.") or startswith("kpi.") or startswith("dispatch."))' "$REG")
  [[ -z "$bad" ]] || fail "$bad"
}

# The model group (P14): each lane of model-lane's lanes.yaml that runs a trial split has its model.TRIAL_SHARE row, so a
# lane added with a trial_share is settable too (the default check above proves each row's path is a line the file has).
@test "every lanes.yaml lane with a trial_share has its model.TRIAL_SHARE.<lane> row" {
  [[ -n "${SETTINGS_PRIVATE_REPO:-}" ]] || skip "needs the private checkout (SETTINGS_PRIVATE_REPO)"
  local lane bad=""
  while IFS= read -r lane; do
    jq -e --arg k "model.TRIAL_SHARE.$lane" '.settings[] | select(.key == $k and .conf == "model")' "$REG" >/dev/null || bad+="$lane "
  done < <(python3 -I -c 'import sys, yaml; [print(k) for k, v in yaml.safe_load(open(sys.argv[1]))["lanes"].items() if "trial_share" in v]' "$SETTINGS_PRIVATE_REPO/.claude/skills/ops/model-lane/lanes.yaml")
  [[ -z "$bad" ]] || fail "lanes with a trial_share and no model.TRIAL_SHARE row: $bad"
}

# A locked row is a safety switch under an invariant rule or a tuned bar under a provisional one (model-lane's promote
# and trainee bars: numbers with revisit triggers, changed by a PR; ask BCjIGj), so either kind fits it; a settable
# row is a provisional rule's number, never an invariant's.
@test "every row's rule is a rules.jsonl id: provisional for a settable row, either kind for a locked one" {
  [[ -n "${SETTINGS_PRIVATE_REPO:-}" ]] || skip "needs the private checkout (SETTINGS_PRIVATE_REPO)"
  run jq -rn --slurpfile rules "$SETTINGS_PRIVATE_REPO/.config/agentctl/rules.jsonl" --slurpfile reg "$REG" '
    ($rules | map(select(.id != null) | {key: .id, value: .kind}) | from_entries) as $kind
    | $reg[0].settings[]
    | if $kind[.rule] == null then "\(.key): rule \(.rule) is not an id in rules.jsonl"
      elif .type != "locked" and $kind[.rule] != "provisional" then "\(.key): rule \(.rule) is \($kind[.rule]), a \(.type) row needs provisional"
      else empty end'
  assert_success
  assert_output ''
}
