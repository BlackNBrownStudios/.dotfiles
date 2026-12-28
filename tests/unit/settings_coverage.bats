#!/usr/bin/env bats
# Every cap the fleet runs on has a settings registry row: each cap token in the claude-acct sources file is
# a source.<name>.<opt> row, and each such row a cap still there. Hooks have no rows: each always runs, and a
# change to one is a PR (ar-11682). The private surfaces (agents/*.conf lines, kpi-thresholds bars) and
# each row's rule in rules.jsonl are settings_registry.bats's, which the private repo's CI runs. Usage:
# settings.md, "Coverage".

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
}

# source_caps FILE -> source.<name>.<opt> for each cap token on each line of a claude-acct sources
# file: the tokens claude-acct takes from settings (run_rpm, parent, host and priority are no caps)
source_caps() {
  awk '!/^#/ && NF > 3 { for (i = 4; i <= NF; i++) { split($i, t, "="); if (t[1] ~ /^(reserve|rpm|rpd|run_usd)$/) print "source." $1 "." t[1] } }' "$1" | sort -u
}

# source_rows -> each source.<name>.<opt> registry row: source.ALERT is the group's one switch, no cap on a line
source_rows() { agent-core settings keys source | grep -E '^source\.[^.]+\.[^.]+$' | sort -u; }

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
  [[ -n "$(agent-core settings default source.ALERT)" ]] || fail "source.ALERT has no default"
  names=$(awk '!/^#/ && NF { print $1 }' "$REPO_ROOT/.config/claude-acct/sources")
  for n in $(agent-core settings default source.ALERT | tr , ' '); do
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
