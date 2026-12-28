#!/usr/bin/env bats
# lint-scout: a public shell file with shellcheck warnings of a code in scout.conf becomes one trainee-sized
# board row, at most max_rows less the rows a trainee takes now. shellcheck, fleet-dispatch and notes are stubs;
# the repo is a fixture whose tests/lint-files.sh lists its files.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  SCOUT="$REPO_ROOT/.local/bin/lint-scout"
  export LINT_SCOUT_CONF="$REPO_ROOT/.config/lint-scout/scout.conf"
  export LINT_SCOUT_REPO="$BATS_TEST_TMPDIR/repo"
  export LINT_SCOUT_STATE="$BATS_TEST_TMPDIR/state"
  export LINT_SCOUT_NOW=2000000000
  export LINT_SCOUT_SHELLCHECK="$SANDBOX/bin/fake-sc" LINT_SCOUT_DISPATCH="$SANDBOX/bin/fake-fd" LINT_SCOUT_NOTES="$SANDBOX/bin/fake-notes"
  WARN="$BATS_TEST_TMPDIR/warnings"
  mkdir -p "$LINT_SCOUT_REPO/tests" "$LINT_SCOUT_REPO/web"
  : > "$WARN"
  # Seven files with one warning of a filed code each, f1.sh to f7.sh.
  for i in 1 2 3 4 5 6 7; do
    printf '#!/usr/bin/env bash\nx=1\n' > "$LINT_SCOUT_REPO/f$i.sh"
    echo "f$i.sh:2:1: warning: Declare and assign separately to avoid masking return values. [SC2155]" >> "$WARN"
  done
  printf '#!/usr/bin/env bash\ny=1\n' > "$LINT_SCOUT_REPO/unused.sh"
  echo "unused.sh:2:1: warning: y appears unused. Verify use (or export if used externally). [SC2034]" >> "$WARN"
  printf '#!/usr/bin/env bash\ncd /x\n' > "$LINT_SCOUT_REPO/web/build.sh"
  echo '{}' > "$LINT_SCOUT_REPO/web/package.json"
  ln -s f1.sh "$LINT_SCOUT_REPO/link.sh"
  echo "link.sh:2:1: warning: Declare and assign separately to avoid masking return values. [SC2155]" >> "$WARN"
  echo "web/build.sh:2:1: warning: Use 'cd ... || exit' or 'cd ... || return' in case cd fails. [SC2164]" >> "$WARN"
  printf '#!/usr/bin/env bash\ncd "$(dirname "$0")/.." && git ls-files -- "*.sh" ":!tests/"\n' > "$LINT_SCOUT_REPO/tests/lint-files.sh"
  chmod +x "$LINT_SCOUT_REPO/tests/lint-files.sh"
  git -C "$LINT_SCOUT_REPO" init -q && git -C "$LINT_SCOUT_REPO" add -A
  # shellcheck honors --include and reads only the files it is given, as the real one does; exit 1 on a warning.
  cat > "$LINT_SCOUT_SHELLCHECK" <<'E'
#!/usr/bin/env bash
printf '%s\n' "$*" >> "$BATS_TEST_TMPDIR/sc.log"
[[ -z "${FAKE_SC_RC:-}" ]] || { echo "sc broke" >&2; exit "$FAKE_SC_RC"; }
inc= files=()
for a in "$@"; do case $a in --include=*) inc=${a#--include=} ;; -*|warning|gcc) ;; *) files+=("$a") ;; esac; done
out=$(for f in "${files[@]}"; do grep -F "$f:" "$WARN"; done | grep -E "\[(${inc//,/|})\]$")
[[ -z "$out" ]] || { echo "$out"; exit 1; }
E
  cat > "$LINT_SCOUT_DISPATCH" <<'E'
#!/usr/bin/env bash
[[ "$*" == "trainee-pool --json" ]] || exit 2
[[ -z "${FAKE_POOL_RC:-}" ]] || { echo "pool broke" >&2; exit "$FAKE_POOL_RC"; }
echo "{\"rows\": 9, \"eligible\": ${FAKE_ELIGIBLE:-0}}"
E
  # FAKE_NOTES_RC answers an add; a retire succeeds
  cat > "$LINT_SCOUT_NOTES" <<'E'
#!/usr/bin/env bash
printf '%s\n' "$*" >> "$BATS_TEST_TMPDIR/notes.log"
[[ "$*" != *" --owner agent retire "* ]] || exit 0
exit "${FAKE_NOTES_RC:-0}"
E
  chmod +x "$LINT_SCOUT_SHELLCHECK" "$LINT_SCOUT_DISPATCH" "$LINT_SCOUT_NOTES"
  export WARN
  : > "$BATS_TEST_TMPDIR/notes.log"
}

rows() { grep -c '^ptask agent-runtime --owner agent add' "$BATS_TEST_TMPDIR/notes.log"; }
# retired: the --keep causes of the pass's retire call, one a line; none when it made none
retired() { sed -n 's/^ptask agent-runtime --owner agent retire --origin lint-scout --within lint-scout: --keep //p' "$BATS_TEST_TMPDIR/notes.log" | tr ' ' '\n'; }

@test "seven eligible files and an empty pool file five trainee-sized rows, the rest held to the next run" {
  run "$SCOUT"
  assert_success
  [ "$(rows)" = 5 ] || fail "$(cat "$BATS_TEST_TMPDIR/notes.log")"
  assert_output --partial "f6.sh: held to the next run (at most 5 rows a run)"
  run cat "$BATS_TEST_TMPDIR/notes.log"
  assert_output --partial "--detail f1.sh:2: Declare and assign separately to avoid masking return values. [SC2155]"
  assert_output --partial "--detail Check: shellcheck -x -S warning --include=SC2155 f1.sh prints nothing."
  assert_output --partial "fix(lint): clear shellcheck SC2155 in f1.sh #size/s #pts/1 #of/ar-3691"
  refute_output --partial "Key:"   # a word naming an untracked path would turn every trainee away
  # each row carries its file's cause, so notes twins a refile of an open one; a filed file waits the refile window
  assert_output --partial "--origin lint-scout --cause lint-scout:f1.sh"
  [ "$(wc -l < "$LINT_SCOUT_STATE/filed.tsv")" = 5 ]
}

@test "a pool already holding five rows a trainee takes files none, and one holding three files two" {
  FAKE_ELIGIBLE=5 run "$SCOUT"
  assert_success
  assert_output --partial "so no row is filed"
  [ ! -s "$BATS_TEST_TMPDIR/notes.log" ]
  [ ! -e "$BATS_TEST_TMPDIR/sc.log" ] || fail "shellcheck ran with a full pool"
  FAKE_ELIGIBLE=3 run "$SCOUT"
  [ "$(rows)" = 2 ]
}

@test "a pool that cannot be read files nothing and fails the pass" {
  export AGENTCTL_NAME=lint-scout
  FAKE_POOL_RC=1 run --separate-stderr "$SCOUT"
  assert_failure 1
  [[ "$stderr" == *"trainee-pool --json failed: pool broke"* ]] || fail "$stderr"
  [ ! -s "$BATS_TEST_TMPDIR/notes.log" ]
  [ "$(cat "$AGENTCTL_STATE_DIR/lint-scout/last-outcome")" = FAILED ]
}

@test "a file sent to intake within the refile window (filed.tsv) is not checked again, and is after it" {
  mkdir -p "$LINT_SCOUT_STATE"
  for i in 1 2 3 4 5 6 7; do printf 'f%s.sh\t%s\n' "$i" "$LINT_SCOUT_NOW"; done > "$LINT_SCOUT_STATE/filed.tsv"
  run "$SCOUT"
  assert_success
  assert_output --partial "in 0 of 1 files"
  [ "$(rows)" = 0 ]
  # a file not checked keeps its row
  grep -qx lint-scout:f1.sh <<<"$(retired)" || fail "the row of a file it did not check was not kept"
  run grep -c "f1.sh" "$BATS_TEST_TMPDIR/sc.log"
  assert_output 0
  LINT_SCOUT_NOW=$((LINT_SCOUT_NOW + 8 * 86400)) run "$SCOUT"
  [ "$(rows)" = 5 ]
}

@test "a file whose only warnings are SC2034, that sits in an npm tree, or that links to another is never filed" {
  run "$SCOUT"
  assert_success
  run bash -c 'grep -- "--owner agent add" "$1"; cat "$2"' _ "$BATS_TEST_TMPDIR/notes.log" "$BATS_TEST_TMPDIR/sc.log"
  refute_output --partial "unused.sh:"
  refute_output --partial "web/build.sh"
  refute_output --partial "link.sh"
  for i in 1 2 3 4 5 6 7; do rm "$LINT_SCOUT_REPO/f$i.sh"; done
  rm "$LINT_SCOUT_REPO/link.sh"
  git -C "$LINT_SCOUT_REPO" add -A
  : > "$BATS_TEST_TMPDIR/notes.log"
  run "$SCOUT"
  assert_success
  assert_output --partial "0 warnings of SC2155 SC2164 SC2178 in 0 of 1 files"
  [ "$(rows)" = 0 ]
}

@test "a file with more warnings than a #size/s row holds is not filed" {
  for l in 3 4 5 6 7; do echo "f1.sh:$l:1: warning: Use 'cd ... || exit' or 'cd ... || return' in case cd fails. [SC2164]" >> "$WARN"; done
  run "$SCOUT"
  assert_success
  assert_output --partial "f1.sh: 6 warnings, more than a #size/s row (5), not filed"
  run grep -c "in f1.sh " "$BATS_TEST_TMPDIR/notes.log"
  assert_output 0
}

@test "-n says what it would file and files nothing; a broken shellcheck fails the pass" {
  run "$SCOUT" -n
  assert_success
  assert_output --partial "would file: fix(lint): clear shellcheck SC2155 in f1.sh"
  [ "$(rows)" = 0 ]
  run grep -c -- '--owner agent retire .* --dry-run$' "$BATS_TEST_TMPDIR/notes.log"
  assert_output 1
  [ ! -s "$LINT_SCOUT_STATE/filed.tsv" ]
  FAKE_SC_RC=2 run --separate-stderr "$SCOUT"
  assert_failure 1
  [[ "$stderr" == *"shellcheck exit 2: sc broke"* ]] || fail "$stderr"
}

@test "a row a paused board refuses is held unstamped, so the next run files it; under agentctl the pass is NOOP" {
  export AGENTCTL_NAME=lint-scout
  cat > "$LINT_SCOUT_NOTES" <<'E'
#!/usr/bin/env bash
printf '%s\n' "$*" >> "$BATS_TEST_TMPDIR/notes.log"
[[ "$*" != *" --owner agent retire "* ]] || exit 0
echo "agent-runtime is paused for intake (#intake/paused): ..." >&2; exit 6
E
  run "$SCOUT"
  assert_success
  assert_output --partial "held by the board's intake, filed again next run"
  [ ! -s "$LINT_SCOUT_STATE/filed.tsv" ]
  [ "$(cat "$AGENTCTL_STATE_DIR/lint-scout/last-outcome")" = NOOP ]
}

@test "a row the outbox takes (notes exit 4) is reported as sent to intake, not filed, and stamped; the pass is WORKED (ar-8948)" {
  export AGENTCTL_NAME=lint-scout
  FAKE_NOTES_RC=4 run "$SCOUT"
  assert_success
  assert_output --partial "sent to intake: fix(lint): clear shellcheck SC2155 in f1.sh"
  refute_output --partial "row: fix(lint)"
  [ "$(wc -l < "$LINT_SCOUT_STATE/filed.tsv")" = 5 ]
  [ "$(cat "$AGENTCTL_STATE_DIR/lint-scout/last-outcome")" = WORKED ]
}

# P6 (ar-9812): the scout's row carries its file's cause, so the whole read retires the row of a file now clean.
@test "a cleared scout cause closes its row: a clean file leaves the keep list, a file with warnings stays on it (P6)" {
  sed -i '/^f1.sh:/d' "$WARN"
  run "$SCOUT"
  assert_success
  run retired
  refute_line lint-scout:f1.sh
  assert_line lint-scout:f2.sh
  assert_line lint-scout:f7.sh   # held to the next run by the row cap: its warning stands
  # NEGATIVE CONTROL: a shellcheck that cannot read retires nothing
  : > "$BATS_TEST_TMPDIR/notes.log"
  FAKE_SC_RC=2 run "$SCOUT"
  assert_failure
  run retired
  assert_output ''
}
