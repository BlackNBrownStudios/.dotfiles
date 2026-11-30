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
        (if (.type | IN("int", "float", "bool", "enum", "list")) then empty else "type \(.type) is not int, float, bool, enum or list" end),
        (["label", "scope", "reader", "description"][] | select(($r[.] // "") == "") | "no \(.)"),
        (if (.scope | IN("fleet", "host")) then empty else "scope \(.scope) is not fleet or host" end),
        (if .type == "enum" and ((.values // []) | length) == 0 then "an enum with no values" else empty end),
        (if .min != null and .max != null and .min > .max then "min \(.min) over max \(.max)" else empty end),
        (if has("conf") == has("default") then "needs exactly one of conf and default" else empty end),
        (if has("conf") and (.conf as $c | $reg.confs | has($c) | not) then "conf \(.conf) is not in confs" else empty end)
      ][] | "\($r.key): \(.)"' --argjson reg "$(cat "$REG")" "$REG"
  assert_success
  assert_output ''
  run jq -r '[.settings[].key] | group_by(.)[] | select(length > 1) | "\(.[0]) has \(length) rows"' "$REG"
  assert_output ''
  [[ "$(jq '.window_max_days' "$REG")" =~ ^[1-9][0-9]*$ ]] || fail "window_max_days is not a whole number of days"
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

@test "each row's default is of its type and inside its bounds" {
  local k why bad=""
  while IFS= read -r k; do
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
