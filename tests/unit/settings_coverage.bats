#!/usr/bin/env bats
# Every switch the fleet runs on has a settings registry row, settable or locked, or an entry in the
# registry's `pending` list, the surfaces still waiting on their phase (plan deep-bubbling-barto P11 to
# P15), which only shrinks. This file checks the public surfaces: each hook wired in .claude/settings.json
# and .config/codex/hooks.json, each GUARDS entry of walker-guards.py, and each stop-checks.d and
# stop-post.d script, and each cap token in the claude-acct sources file (a source.<name>.<opt> row). The private ones (agents/*.conf lines, kpi-thresholds bars) and each row's rule in
# rules.jsonl are settings_registry.bats's, which the private repo's CI runs. Usage: settings.md, "Coverage".

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  # shellcheck source=/dev/null
  source "$REPO_ROOT/.local/lib/settings.sh"
}

# hook_surfaces ROOT -> the key each public surface under ROOT would have, hook.<name>: its file's name
# less the extension and an NN- order prefix, _ as -. walker-guards.py and pre-stop-checks.sh are left
# out: each only runs others, and those (its GUARDS, its .d scripts) are the surfaces.
hook_surfaces() {
  local h="$1/.claude/hooks"
  {
    jq -r '.. | .command? // empty' "$1/.claude/settings.json" "$1/.config/codex/hooks.json" \
      | awk '{for (i = 1; i <= NF; i++) if ($i ~ /\//) {print $i; break}}'
    sed -n '/^GUARDS = (/,/)/p' "$h/walker-guards.py" | grep -oE '"[a-z0-9-]+"' | tr -d '"'
    ls "$h/stop-checks.d" "$h/stop-post.d" | grep -E '\.(sh|py)$'
  } | sed -E 's#.*/##; s/\.(sh|py)$//; s/^[0-9]+-//; s/_/-/g; s/^/hook./' \
    | grep -vxE 'hook\.(walker-guards|pre-stop-checks)' | sort -u
}

# source_caps FILE -> source.<name>.<opt> for each cap token on each line of a claude-acct sources
# file: the tokens claude-acct takes from settings (run_rpm, parent and host are no caps)
source_caps() {
  awk '!/^#/ && NF > 3 { for (i = 4; i <= NF; i++) { split($i, t, "="); if (t[1] ~ /^(reserve|rpm|rpd|run_usd|priority)$/) print "source." $1 "." t[1] } }' "$1" | sort -u
}

# source_rows -> each source.<name>.<opt> registry row: source.ALERT is the group's one switch, no cap on a line
source_rows() { settings_keys source | grep -E '^source\.[^.]+\.[^.]+$' | sort -u; }

# has_row KEY -> exit 0 when a registry row is KEY or under it; a guard's row may drop the -guard
has_row() { _settings_core has-row "$1" || _settings_core has-row "${1%-guard}"; }

# uncovered ROOT -> each surface under ROOT with no row and no pending entry
uncovered() {
  local s
  while IFS= read -r s; do
    has_row "$s" || settings_covers "$s" || echo "$s"
  done < <(hook_surfaces "$1")
}

@test "every hook, guard and stop script has a registry row or a pending entry" {
  [ "$(hook_surfaces "$REPO_ROOT" | wc -l)" -gt 20 ] || fail "the surface scan found too few: $(hook_surfaces "$REPO_ROOT")"
  run uncovered "$REPO_ROOT"
  assert_success
  assert_output ''
}

@test "negative control: a planted stop script with no row fails, and a pending entry or a row covers it" {
  local root="$SANDBOX/repo"
  mkdir -p "$root/.claude" "$root/.config/codex"
  cp -r "$REPO_ROOT/.claude/hooks" "$root/.claude/"
  cp "$REPO_ROOT/.claude/settings.json" "$root/.claude/"
  cp "$REPO_ROOT/.config/codex/hooks.json" "$root/.config/codex/"
  : > "$root/.claude/hooks/stop-post.d/99-planted_check.sh"
  run uncovered "$root"
  assert_output 'hook.planted-check'
  jq '.pending += ["hook.planted-check"]' "$SETTINGS_REGISTRY" > "$SANDBOX/pending.json"
  SETTINGS_REGISTRY="$SANDBOX/pending.json" run uncovered "$root"
  assert_output ''
  jq '.settings += [{key: "hook.planted-check.MODE", type: "enum", values: ["deny", "off"]}]' "$SETTINGS_REGISTRY" > "$SANDBOX/row.json"
  SETTINGS_REGISTRY="$SANDBOX/row.json" run uncovered "$root"
  assert_output ''
}

@test "each pending hook entry is a surface that still has no row: the list only shrinks" {
  local p bad="" open
  open=$(while IFS= read -r s; do has_row "$s" || echo "$s"; done < <(hook_surfaces "$REPO_ROOT"))
  while IFS= read -r p; do
    grep -qx -- "$(sed 's/[.]/\\./g; s/\*/.*/g' <<<"$p")" <<<"$open" || bad+="pending $p is no surface without a row: delete it"$'\n'
  done < <(jq -r '.pending[] | select(startswith("hook."))' "$SETTINGS_REGISTRY")
  [[ -z "$bad" ]] || fail "$bad"
}

@test "each cap in the claude-acct sources file is a source.<name>.<opt> row, and each source row a cap still there" {
  local caps rows
  caps=$(source_caps "$REPO_ROOT/.config/claude-acct/sources")
  [ "$(wc -l <<<"$caps")" -gt 10 ] || fail "the sources scan found too few caps: $caps"
  rows=$(source_rows)
  run comm -3 <(echo "$caps") <(echo "$rows")
  assert_success
  assert_output ''
}

@test "each name in source.ALERT's default is a source in the claude-acct sources file" {
  local names bad=""
  [[ -n "$(settings_default source.ALERT)" ]] || fail "source.ALERT has no default"
  names=$(awk '!/^#/ && NF { print $1 }' "$REPO_ROOT/.config/claude-acct/sources")
  for n in $(settings_default source.ALERT | tr , ' '); do
    [[ "$n" == all || "$n" == none ]] || grep -qxF -- "$n" <<<"$names" || bad+="$n "
  done
  [[ -z "$bad" ]] || fail "source.ALERT names no source: $bad"
}

@test "negative control: a planted cap with no row is named, and so is a row whose cap is gone" {
  local caps rows
  cp "$REPO_ROOT/.config/claude-acct/sources" "$SANDBOX/sources"
  sed -i '/^nim /s/$/ rpd=99/' "$SANDBOX/sources"
  caps=$(source_caps "$SANDBOX/sources")
  rows=$(source_rows)
  run comm -23 <(echo "$caps") <(echo "$rows")
  assert_output 'source.nim.rpd'
  sed -i '/^go /s/ run_usd=[^ ]*//' "$SANDBOX/sources"
  caps=$(source_caps "$SANDBOX/sources")
  run comm -13 <(echo "$caps") <(echo "$rows")
  assert_output 'source.go.run_usd'
}
