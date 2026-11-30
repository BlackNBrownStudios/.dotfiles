#!/usr/bin/env bats
# .local/bin/fleet-split: splits a monolith fleet script into a tool folder by the concern map and
# proves the split moved nothing (identical declare -f, same top-level lines, bash -n) (ar-6698).

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  SUBJECT="$BATS_TEST_DIRNAME/../../.local/bin/fleet-split"
  R="$BATS_TEST_TMPDIR/repo"
  mkdir -p "$R/.local/bin" "$R/docs"
  cat > "$R/.local/bin/demo" <<'DEMO'
#!/usr/bin/env bash
# demo: a fixture tool
set -euo pipefail
BIN=${SPLIT_BIN:-$(dirname "$(readlink -f "$0")")}

# greet says hello
greet() {
  echo "hello $1"
}
helper() { echo "helper $BIN"; }
if [ -n "${NESTED:-}" ]; then
  late() { echo late; }
fi
case "${1:-}" in
  greet) greet "${2:-x}" ;;
  *) helper ;;
esac
DEMO
  chmod +x "$R/.local/bin/demo"
  cp "$R/.local/bin/demo" "$BATS_TEST_TMPDIR/demo.old"
  printf 'demo\tgreet\t.local/src/demo/lib/core.sh\ndemo\thelper\t.local/src/demo/lib/util.sh\nother\tx\t.local/src/other/lib/core.sh\n' > "$R/docs/fleet-code.tsv"
  git -C "$R" init -q
}

@test "a split writes the entry, the libs and the link, and says declare -f is identical" {
  run --separate-stderr "$SUBJECT" demo --root "$R"
  assert_success
  assert_output --regexp "demo: [0-9]+ functions in 2 libs"
  [ -L "$R/.local/bin/demo" ]
  [ "$(readlink "$R/.local/bin/demo")" = ../src/demo/demo ]
  grep -q '^greet() {' "$R/.local/src/demo/lib/core.sh"
  grep -q '^# greet says hello' "$R/.local/src/demo/lib/core.sh"
  grep -q '^helper() ' "$R/.local/src/demo/lib/util.sh"
  # late is defined inside a top-level if: it stays in the entry, and the proof counts it with the other two.
  ! grep -q '^greet() ' "$R/.local/src/demo/demo"
  # The split tool behaves as the monolith did.
  run "$R/.local/bin/demo" greet w
  assert_output "hello w"
  run "$R/.local/bin/demo" other
  assert_output "helper $R/.local/src/demo/../../bin"
}

@test "a function the map does not name exits 2 and writes nothing; --unmapped places it" {
  printf 'extra() { echo extra; }\n' >> "$R/.local/bin/demo"
  run --separate-stderr "$SUBJECT" demo --root "$R"
  [ "$status" -eq 2 ]
  [[ $stderr == *"the map does not name"*extra* ]] || fail "stderr: $stderr"
  [ ! -e "$R/.local/src/demo" ]
  [ ! -L "$R/.local/bin/demo" ]
  run "$SUBJECT" demo --root "$R" --unmapped lib/misc.sh
  assert_success
  grep -q '^extra() ' "$R/.local/src/demo/lib/misc.sh"
}

@test "the proof fails a lib that changed a function, or holds a command (negative controls)" {
  "$SUBJECT" demo --root "$R" --source "$BATS_TEST_TMPDIR/demo.old" >/dev/null
  run "$SUBJECT" --prove demo --root "$R" --source "$BATS_TEST_TMPDIR/demo.old"
  assert_success
  sed -i 's/hello/howdy/' "$R/.local/src/demo/lib/core.sh"
  run --separate-stderr "$SUBJECT" --prove demo --root "$R" --source "$BATS_TEST_TMPDIR/demo.old"
  [ "$status" -eq 1 ]
  [[ $stderr == *"declare -f"* ]] || fail "stderr: $stderr"
  sed -i 's/howdy/hello/' "$R/.local/src/demo/lib/core.sh"
  echo 'echo side effect' >> "$R/.local/src/demo/lib/util.sh"
  run --separate-stderr "$SUBJECT" --prove demo --root "$R" --source "$BATS_TEST_TMPDIR/demo.old"
  [ "$status" -eq 1 ]
  [[ $stderr == *"top-level command"* ]] || fail "stderr: $stderr"
}

@test "the proof fails an entry whose top-level lines differ from the monolith's" {
  "$SUBJECT" demo --root "$R" --source "$BATS_TEST_TMPDIR/demo.old" >/dev/null
  sed -i 's/^set -euo pipefail/set -eu/' "$R/.local/src/demo/demo"
  run --separate-stderr "$SUBJECT" --prove demo --root "$R" --source "$BATS_TEST_TMPDIR/demo.old"
  [ "$status" -eq 1 ]
  [[ $stderr == *"top-level lines differ"* ]] || fail "stderr: $stderr"
}

@test "an open PR's copy is split again with its added function placed by --unmapped" {
  # The rerun docs/architecture.md "Splitting a tool" gives: split the PR's copy, not a rebase.
  cp "$BATS_TEST_TMPDIR/demo.old" "$R/.local/bin/demo"
  printf 'added() { echo added; }\n' >> "$BATS_TEST_TMPDIR/demo.old"
  run "$SUBJECT" demo --root "$R" --source "$BATS_TEST_TMPDIR/demo.old" --unmapped lib/util.sh
  assert_success
  grep -q '^added() ' "$R/.local/src/demo/lib/util.sh"
}

@test "a re-split keeps the description on a lib's header line; a new lib gets none" {
  run "$SUBJECT" demo --root "$R"
  assert_success
  assert_equal "$(sed -n 2p "$R/.local/src/demo/lib/core.sh")" "# demo lib/core.sh"
  sed -i '2s|.*|# demo lib/core.sh: greetings, kept across splits|' "$R/.local/src/demo/lib/core.sh"
  cp "$BATS_TEST_TMPDIR/demo.old" "$R/.local/bin/demo"
  printf 'fresh() { echo fresh; }\n' >> "$BATS_TEST_TMPDIR/demo.old"
  run "$SUBJECT" demo --root "$R" --source "$BATS_TEST_TMPDIR/demo.old" --unmapped lib/fresh.sh
  assert_success
  assert_equal "$(sed -n 2p "$R/.local/src/demo/lib/core.sh")" "# demo lib/core.sh: greetings, kept across splits"
  assert_equal "$(sed -n 2p "$R/.local/src/demo/lib/fresh.sh")" "# demo lib/fresh.sh"
}

# undescribed <root>: each lib docs/fleet-code.tsv maps whose second line is not
# `# <tool> lib/<lib>: <what it holds>` (docs/architecture.md "Fleet code").
undescribed() {
  local lib tool
  for lib in $(grep -v '^#' "$1/docs/fleet-code.tsv" | cut -f3 | sort -u); do
    tool=${lib#.local/src/}; tool=${tool%%/*}
    sed -n 2p "$1/$lib" 2>/dev/null | grep -qE "^# $tool lib/${lib##*/}: ." || echo "$lib"
  done
}

@test "every lib the function map names says what it holds on its header line" {
  run undescribed "$BATS_TEST_DIRNAME/../.."
  assert_success
  assert_output ""
}

@test "negative: a split lib with no description on its header line is named" {
  run "$SUBJECT" demo --root "$R"
  assert_success
  run undescribed "$R"
  assert_line ".local/src/demo/lib/core.sh"
  assert_line ".local/src/demo/lib/util.sh"
  sed -i '2s|$|: greetings|' "$R/.local/src/demo/lib/core.sh"
  run undescribed "$R"
  refute_line ".local/src/demo/lib/core.sh"
}

@test "a column-0 } inside a multi-line string does not end the function" {
  # agent-ask's judge prompt holds `}${older:+` and a lone `}` line; ending the function at either cut it in two.
  printf 'quoted() {\n  echo "a${X:+\nb\n}${Y:+\nc\n}\nd"\n}\n' >> "$R/.local/bin/demo"
  printf 'demo\tquoted\t.local/src/demo/lib/util.sh\n' >> "$R/docs/fleet-code.tsv"
  run "$SUBJECT" demo --root "$R"
  assert_success
  run "$R/.local/bin/demo" other
  assert_success
  bash -n "$R/.local/src/demo/lib/util.sh"
}

@test "a tool already split is refused as a source" {
  "$SUBJECT" demo --root "$R" >/dev/null
  run --separate-stderr "$SUBJECT" demo --root "$R"
  [ "$status" -eq 2 ]
  [[ $stderr == *"not a monolith file"* ]] || fail "stderr: $stderr"
}

@test "a split that fails its proof leaves the monolith, not a link to the broken split" {
  # A command on the line of a one-line function lands in its lib, which only holds definitions.
  printf 'tricky() { echo a; }; echo top\n' >> "$R/.local/bin/demo"
  printf 'demo	tricky	.local/src/demo/lib/core.sh
' >> "$R/docs/fleet-code.tsv"
  cp "$R/.local/bin/demo" "$BATS_TEST_TMPDIR/before"
  run --separate-stderr "$SUBJECT" demo --root "$R"
  [ "$status" -eq 1 ] || fail "status $status, stderr: $stderr"
  [ ! -L "$R/.local/bin/demo" ]
  cmp "$R/.local/bin/demo" "$BATS_TEST_TMPDIR/before"
  [ ! -e "$R/.local/src/demo" ]
}

@test "a map row that names another tool's lib writes it there, and the entry leaves it to that tool's entry" {
  printf 'demo\tgreet\t.local/src/sibling/lib/acts.sh\n' > "$R/docs/fleet-code.tsv"
  printf 'demo\thelper\t.local/src/demo/lib/util.sh\n' >> "$R/docs/fleet-code.tsv"
  run "$SUBJECT" demo --root "$R"
  assert_success
  grep -q '^greet() {' "$R/.local/src/sibling/lib/acts.sh"
  [ -z "$(grep sibling "$R/.local/src/demo/demo")" ]
  run "$SUBJECT" --prove demo --root "$R" --source "$BATS_TEST_TMPDIR/demo.old"
  assert_success
}

@test "a failed split puts the other tool's folder back as it was" {
  mkdir -p "$R/.local/src/sibling/lib"
  echo keep > "$R/.local/src/sibling/lib/keep.sh"
  printf 'tricky() { echo a; }; echo top\n' >> "$R/.local/bin/demo"
  printf 'demo\tgreet\t.local/src/sibling/lib/acts.sh\ndemo\ttricky\t.local/src/demo/lib/core.sh\ndemo\thelper\t.local/src/demo/lib/util.sh\n' > "$R/docs/fleet-code.tsv"
  run "$SUBJECT" demo --root "$R"
  [ "$status" -eq 1 ]
  [ ! -e "$R/.local/src/sibling/lib/acts.sh" ]
  [ "$(cat "$R/.local/src/sibling/lib/keep.sh")" = keep ]
}
