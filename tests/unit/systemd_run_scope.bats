#!/usr/bin/env bats
# Every systemd-run --scope call passes --expand-environment=no (ar-11567). systemd 262 otherwise expands the
# command it is given: ${X} becomes the manager's value or empty and $$ becomes $, so a bash -c body, a prompt or
# an env value reaches the program rewritten (the old bash build-run printed an empty ${PIPESTATUS[0]} on hp-victus).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$BATS_TEST_DIRNAME/../.."
}

# scan FILE... -> file:line of each systemd-run call whose argv names --scope without --expand-environment=no.
# A call is a systemd-run on a line that is not a comment, read with the 6 lines after it up to a blank line, so a
# shell continuation or a Rust argv over several lines counts as one call.
scan() {
  awk '
    function flush() { if (scope && !expand) print file ":" start; open = 0 }
    FNR == 1 { if (open) flush() }
    /^[[:space:]]*(#|\/\/)/ { next }
    open && (/^[[:space:]]*$/ || FNR - start > 6) { flush() }
    /^[[:space:]]*"systemd-run"[[:space:]]*=>/ { next }
    /systemd-run/ { if (open) flush(); open = 1; file = FILENAME; start = FNR; scope = 0; expand = 0 }
    open { if ($0 ~ /--scope([^-[:alnum:]_]|$)/) scope = 1; if ($0 ~ /--expand-environment=no/) expand = 1 }
    END { if (open) flush() }
  ' "$@"
}

@test "the matcher flags a --scope call without the flag and passes the fixed and unrelated forms" {
  local d="$BATS_TEST_TMPDIR"
  printf '%s\n' 'x=1' 'systemd-run --user --scope --quiet bash -c "$cmd"' >"$d/bad.sh"
  printf '%s\n' 'let mut c = Command::new("systemd-run");' 'c.args([' '    "--user",' '    "--scope",' '    "--quiet",' ']);' >"$d/bad.rs"
  printf '%s\n' 'systemd-run --user --scope --expand-environment=no --quiet true' \
    'let a = vec![' '    "systemd-run",' '    "--scope",' '    "--expand-environment=no",' '];' \
    '' '"systemd-run" => {' '    !has("--scope")' '}' '' \
    '# a comment naming systemd-run --scope' 'systemd-run --user --unit x --collect true' '' 'set --scope "$2"' >"$d/ok.sh"
  run scan "$d/bad.sh" "$d/bad.rs" "$d/ok.sh"
  assert_output "$d/bad.sh:2"$'\n'"$d/bad.rs:1"
}

@test "every systemd-run --scope call in the tree passes --expand-environment=no" {
  cd "$ROOT"
  local files
  mapfile -t files < <(git ls-files -- ':!tests/**' ':!*.md' | xargs -d '\n' grep -lI systemd-run)
  [ "${#files[@]}" -gt 0 ] || fail "no tracked file calls systemd-run: the scan read nothing"
  run scan "${files[@]}"
  assert_output ''
}

@test "the tree scan accepts a command classifier that checks scope without launching it" {
  local d="$BATS_TEST_TMPDIR/repo"
  mkdir -p "$d/tests/unit"
  # Read the committed scanner: fail-before overlays this test file onto the base tree.
  git -C "$ROOT" show HEAD:tests/unit/systemd_run_scope.bats >"$d/tests/unit/systemd_run_scope.bats"
  ln -s "$(cd "$ROOT/tests/vendor" && pwd)" "$d/tests/vendor"
  printf '%s\n' 'match cmd {' '    "systemd-run" => {' '        !has("--scope")' '    }' '}' >"$d/classifier.rs"
  git -C "$d" init -q
  git -C "$d" add classifier.rs
  run "$ROOT/tests/vendor/bats-core/bin/bats" --filter '^every systemd-run --scope call' "$d/tests/unit/systemd_run_scope.bats"
  assert_success
}
