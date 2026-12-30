#!/usr/bin/env bats
# The settings registry against what it describes: each row is well formed, each pace.conf line has a row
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
        (if (.type | IN("int", "float", "bool", "enum", "list", "model", "locked")) then empty else "type \(.type) is not int, float, bool, enum, list, model or locked" end),
        (["label", "scope", "reader", "description"][] | select(($r[.] // "") == "") | "no \(.)"),
        (if (.description // "") | (length > 80 or test("\n")) then "description is over 80 characters or has a newline: the longer text goes in detail" else empty end),
        (if has("detail") and (.detail // "") == "" then "detail is present but empty" else empty end),
        (if has("raise_needs_end") and (.raise_needs_end != true or (.type | IN("int", "float") | not)) then "raise_needs_end is only true, on an int or float" else empty end),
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

@test "a source, class, kind, worker or model lane has no registry row: its own file is the one home of its values" {
  run jq -r '[.settings[], (.confs | keys[] | {key: "\(.).", conf: .}) | select((.key | split(".")[0]) | IN("source", "classes", "kinds", "workers", "human", "model")) | .key] | join(" ")' "$REG"
  assert_output ''
}

# A runner's budget and tunables are lines of its conf and the buzz budget a line of kpi-thresholds, each changed
# by a PR (ar-11759); a runner's on/off is the implicit switch of every conf (settings.bats, "a runner with a conf
# and no row"), so the runner conf group stays and no row may name a runner, notify or kpi key.
no_runner_rows() {
  jq -r '[.settings[], (.confs | keys[] | select(. != "runner") | {key: "\(.)."}) | select((.key | split(".")[0]) | IN("runner", "notify", "kpi")) | .key] | join(" ")' "$1"
}

@test "a runner, notify or kpi value has no registry row, and the runner conf group stays for the switch" {
  run no_runner_rows "$REG"
  assert_output ''
  [[ "$(jq -r '.confs.runner.file' "$REG")" == '{id}.conf' ]] || fail "the runner conf group is gone: on/off reads it"
  # negative control: a planted runner row and a kpi conf group are each named
  jq '.settings += [{key: "runner.dream.BUDGET_CALL_USD"}] | .confs.kpi = {path: "x"}' "$REG" > "$BATS_TEST_TMPDIR/planted.json"
  run no_runner_rows "$BATS_TEST_TMPDIR/planted.json"
  assert_output 'runner.dream.BUDGET_CALL_USD kpi.'
}

@test "each row's default is of its type and inside its bounds" {
  local k why bad=""
  [[ -z "${SETTINGS_PRIVATE_REPO:-}" ]] || export DISPATCH_CONF="$SETTINGS_PRIVATE_REPO/.config/agentctl/agents/fleet-dispatch.conf"
  # classes.* reads the repo's own file, not the sandbox's tier3-only classes copy
  export DISPATCH_CLASSES="$REPO_ROOT/.config/fleet-dispatch/classes.json"
  while IFS= read -r k; do
    # a locked row has no default: it is never set
    ! agent-core settings locked "$k" || continue
    why=$(agent-core settings check "$k" "$(agent-core settings default "$k")") || bad+="$k: $why"$'\n'
  done < <(agent-core settings keys)
  [[ -z "$bad" ]] || fail "$bad"
  [ "$(agent-core settings keys | wc -l)" -eq "$(jq '.settings | length' "$REG")" ]
}

@test "the fixture is the private registry, byte for byte" {
  [[ -n "${SETTINGS_PRIVATE_REPO:-}" ]] || skip "needs the private checkout (SETTINGS_PRIVATE_REPO; queue-doc.yml runs it)"
  # diff, not cmp: every drifted row is in the output, so agent-land's overlay gate reads more drift as a new red (ar-11865).
  run diff "$REG" "$SETTINGS_PRIVATE_REPO/.config/agentctl/settings.json"
  assert_success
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
