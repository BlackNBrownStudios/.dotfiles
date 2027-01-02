#!/usr/bin/env bats
# `agent-core prom publish`: how the store tools publish to node_exporter's textfile collector, and the
# start they share (store-apps.sh tool_*). A scrape must never read half a file, a failed producer must
# not replace the last good one, and a machine with no collector must be told.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  # shellcheck source=/dev/null
  source "$REPO_ROOT/.local/lib/store-apps.sh"
}

lines() { jq -cn "$GAUGE_JQ"'gauge("m"; "A help."; ([{a: "x\"y"}, 3], [{a: "gone"}, null], [{}, true]))'; }

@test "the gauges land as exposition lines, world-readable, with no temp file left" {
  mkdir -p "$PROM_TEXTFILE_DIR"
  run tool_publish x.prom lines
  assert_success
  assert_output ''
  run cat "$PROM_TEXTFILE_DIR/x.prom"
  assert_output "$(printf '# HELP m A help.\n# TYPE m gauge\nm{a="x\\"y"} 3\nm 1')"
  [ -n "$(find "$PROM_TEXTFILE_DIR/x.prom" -perm 0644)" ]
  assert_equal "$(ls -A "$PROM_TEXTFILE_DIR")" x.prom
}

@test "a producer that fails, or prints no gauge, leaves the last good file" {
  mkdir -p "$PROM_TEXTFILE_DIR"
  echo 'm 1' >"$PROM_TEXTFILE_DIR/x.prom"
  broken() { lines; return 1; }
  run tool_publish x.prom broken
  assert_failure
  assert_output 'could not build x.prom'
  run tool_publish x.prom echo 'not json'
  assert_failure
  assert_equal "$(cat "$PROM_TEXTFILE_DIR/x.prom")" 'm 1'
  assert_equal "$(ls -A "$PROM_TEXTFILE_DIR")" x.prom
}

@test "no collector directory: it fails and says so, and makes none" {
  run tool_publish x.prom lines
  assert_failure
  assert_output --partial 'no textfile directory on this machine'
  [ ! -e "$PROM_TEXTFILE_DIR" ]
}

@test "a name that is a path, or no .prom file, is refused" {
  mkdir -p "$PROM_TEXTFILE_DIR"
  for n in ../x.prom .x.prom x.txt; do
    run "$AGENT_CORE" prom publish "$n" <<<"$(lines)"
    assert_failure 64
  done
  assert_equal "$(ls -A "$PROM_TEXTFILE_DIR")" ''
}

@test "the units' ConditionPathIsDirectory lines are promtext's DIRS, so a unit skips exactly where the tool would, and dotfiles-autopull's list is the same" {
  local unit want have
  want="$(sed -n 's/^ *const DIRS: &str = "\(.*\)";$/\1/p' "$REPO_ROOT/.local/src/fleet-base/src/promtext.rs" | tr ':' '\n')"
  [ -n "$want" ] || fail "no DIRS in promtext.rs"
  for unit in fleet-local-gates claude-acct-usage; do
    have="$(sed -n 's/^ConditionPathIsDirectory=|//p' "$REPO_ROOT/.config/systemd/user/$unit.service")"
    assert_equal "$have" "$want"
  done
  have="$(sed -n 's/^ *local dirs=\(.*\)$/\1/p' "$REPO_ROOT/.local/src/dotfiles-autopull/lib/stuck.sh" | tr ':' '\n')"
  assert_equal "$have" "$want"
}

@test "tool_mode: no argument or --json is json, publish is publish, help is usage 0, anything else usage" {
  usage() { echo "usage ${1:-2}"; exit "${1:-2}"; }
  local a
  for a in "" --json; do tool_mode "$a"; assert_equal "$MODE" json; done
  tool_mode publish; assert_equal "$MODE" publish
  run tool_mode --help
  assert_success; assert_output 'usage 0'
  run tool_mode bogus
  assert_failure 2; assert_output 'usage 2'
}

@test "tool_scratch: TMP is a fresh dir the EXIT trap removes" {
  run bash -c ". '$REPO_ROOT/.local/lib/store-apps.sh'; die() { exit 1; }; tool_scratch; echo \"\$TMP\""
  assert_success
  [ -n "$output" ]
  [ ! -e "$output" ]
}
