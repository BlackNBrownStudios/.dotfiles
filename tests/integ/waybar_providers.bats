#!/usr/bin/env bats
# providers.sh: the waybar providers chip. It shows only while a provider names an incident or is
# not read: the icon and the count not ok, red or amber by hub's level, hub's lines on the hover.
# What these pin: all clear hides the chip; the chip prints hub's verdict and computes none; an
# answer hub could not give reads ? in amber, never hidden; a name is escaped.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  MODULE="$REPO_ROOT/.config/waybar/providers.sh"
  ICON=$'\uf0c2' # nf-fa-cloud, as an escape so no editor can strip it
  Y="#ffcc2f" R="#ef5734"
  export FX="$BATS_TEST_TMPDIR" HUB="$SANDBOX/bin/hub"
  cat > "$HUB" <<'STUB'
#!/usr/bin/env bash
[ "$*" = "providers --json" ] || exit 2
[ -n "${HUB_FAIL:-}" ] && { echo "hub: boom" >&2; exit 1; }
cat "$FX/providers.json"
STUB
  chmod +x "$HUB"
}

# answer <level> <says-json> <states...>: hub_core::providers::Providers::doc, one row per state,
# its open count the rows not ok as hub-core counts them.
answer() {
  local level="$1" says="$2"
  shift 2
  printf '%s\n' "$@" | jq -Rn --arg l "$level" --argjson s "$says" \
    '[inputs | {name: "P", state: .}] | {at: 1764790000, error: null, level: $l, says: $s, open: map(select(.state != "ok")) | length, rows: .}' > "$FX/providers.json"
}

@test "all clear prints no text, so the chip hides" {
  answer ok '[]' ok ok
  run "$MODULE"
  assert_success
  assert_equal "$(jq -r .text <<< "$output")" ""
}

@test "a major incident is red with the count not ok and hub's line on the hover" {
  answer bad '["GitHub: Actions down (critical)"]' incident ok ok
  run "$MODULE"
  assert_success
  assert_equal "$(jq -r .text <<< "$output")" "<span color='$R'>$ICON 1</span>"
  assert_equal "$(jq -r .class <<< "$output")" critical
  assert_equal "$(jq -r .tooltip <<< "$output" | sed -n 2p)" "GitHub: Actions down (critical)"
}

@test "a minor incident or an unreachable feed is amber, and a name is escaped" {
  answer warn '["AWS: feed not read", "A&B: <slow> (minor)"]' unreachable incident ok
  run "$MODULE"
  assert_success
  assert_equal "$(jq -r .text <<< "$output")" "<span color='$Y'>$ICON 2</span>"
  assert_equal "$(jq -r .class <<< "$output")" warn
  assert_equal "$(jq -r .tooltip <<< "$output" | sed -n 3p)" "A&amp;B: &lt;slow&gt; (minor)"
}

@test "an answer provider-status never gave is amber ?, never hidden" {
  jq -n '{at: 0, error: "provider-status exited 127", level: "warn", open: 0, says: ["provider-status not read: provider-status exited 127"], rows: []}' > "$FX/providers.json"
  run "$MODULE"
  assert_success
  assert_equal "$(jq -r .text <<< "$output")" "<span color='$Y'>$ICON ?</span>"
  assert_output --partial "provider-status exited 127"
}

@test "hub failing or not answering reads ? in amber with why" {
  HUB_FAIL=1 run "$MODULE"
  assert_success
  assert_equal "$(jq -r .text <<< "$output")" "<span color='$Y'>$ICON ?</span>"
  assert_output --partial "hub: boom"
  echo 'not json' > "$FX/providers.json"
  run "$MODULE"
  assert_success
  assert_equal "$(jq -r .class <<< "$output")" warn
  assert_output --partial "not its answer"
}
