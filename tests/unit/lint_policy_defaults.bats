#!/usr/bin/env bats
# tests/lint-policy-defaults.py: the hard-coded policy lint behind tests/lint.sh house rule 5. A shell
# ${NAME:-<number>} or a Rust const NAME: <int> under .local/{bin,lib,src} is a settings row, carries a
# mechanism: marker, or is in tests/policy-defaults.baseline, which only shrinks (plan
# deep-bubbling-barto P16).

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  LINT="$BATS_TEST_DIRNAME/../lint-policy-defaults.py"
  REG="$BATS_TEST_DIRNAME/../fixtures/settings/settings.json"
  D="$BATS_TEST_TMPDIR"
  : >"$D/empty"
}

# lint FILE TEXT [args...] -> the lint over one file holding TEXT, with an empty baseline unless args name one
lint() {
  local f="$D/$1" text=$2
  shift 2
  printf '%s\n' "$text" >"$f"
  python3 "$LINT" --registry "$REG" --baseline "$D/empty" "$@" "$f"
}

@test "negative control: a planted default with no row and no marker fails, naming its line" {
  run lint planted $'#!/bin/sh\ncap="${NEW_CAP:-10}"'
  assert_failure 1
  assert_output --partial "planted:2: NEW_CAP"
}

@test "a mechanism: marker on the line or the comment line above passes it; a bare marker does not" {
  run lint same 'cap="${NEW_CAP:-10}" # mechanism: retry count'
  assert_success
  assert_output --partial "1 marked mechanism"
  run lint above $'# mechanism: retry count\ncap="${NEW_CAP:-10}"'
  assert_success
  run lint bare 'cap="${NEW_CAP:-10}" # mechanism:'
  assert_failure 1
  run lint gap $'# mechanism: retry count\n\ncap="${NEW_CAP:-10}"'
  assert_failure 1
}

@test "a registry row covers a default by its env name or the variable it is assigned to" {
  jq '.settings += [{key: "runner.x.NEW_CAP", type: "int"}, {key: "land.MY_TRIES", type: "locked"}]' "$REG" >"$D/reg.json"
  REG="$D/reg.json" run lint row 'cap="${NEW_CAP:-10}"'
  assert_success
  assert_output --partial "1 settings rows"
  REG="$D/reg.json" run lint alias 'MY_TRIES="${AGENT_MY_TRIES:-3}"'
  assert_success
  # A conf prefix: dispatch.X is the DISPATCH_X line of fleet-dispatch.conf.
  jq '.settings += [{key: "dispatch.NEW_CAP", type: "int", conf: "dispatch"}]' "$REG" >"$D/pre.json"
  REG="$D/pre.json" run lint prefix 'cap="${DISPATCH_NEW_CAP:-10}"'
  assert_success
}

@test "a Rust int const is a default; a non-int const, one under tests/ or past #[cfg(test)] is not" {
  run lint lib.rs $'const PAGE_ROWS: usize = 20;\nconst NAME: &str = "x";'
  assert_failure 1
  assert_output --partial "lib.rs:1: PAGE_ROWS"
  refute_output --partial NAME
  run lint lib.rs $'pub(crate) const PAGE_ROWS: u64 = 20; // mechanism: one screen'
  assert_success
  run lint lib.rs $'fn f() {}\n#[cfg(test)]\nmod tests {\n    const NOW: i64 = 5;\n}'
  assert_success
  mkdir -p "$D/tests"
  run lint tests/it.rs 'const NOW: i64 = 5;'
  assert_success
}

@test "a baseline line covers its default, and a line no default needs fails: the baseline only shrinks" {
  printf '%s NEW_CAP\n' "$D/base1" >"$D/bl"
  run lint base1 'cap="${NEW_CAP:-10}"' --baseline "$D/bl"
  assert_success
  assert_output --partial "1 in the baseline"
  run lint base1 'cap="${NEW_CAP:-10}" # mechanism: retry count' --baseline "$D/bl"
  assert_failure 1
  assert_output --partial "only shrinks, delete it"
  printf 'just-one-word\n' >"$D/bad"
  run lint base1 'x=1' --baseline "$D/bad"
  assert_failure 2
}

@test "with --base, a baseline line the base did not have fails" {
  local r="$D/repo"
  mkdir -p "$r/tests" "$r/.local/bin"
  cp "$LINT" "$r/tests/"
  cp "$REG" "$r/reg.json"
  for i in $(seq 1 100); do echo "x=$i" >"$r/.local/bin/f$i"; done
  echo 'a="${OLD_CAP:-1}"' >"$r/.local/bin/f1"
  echo '.local/bin/f1 OLD_CAP' >"$r/tests/policy-defaults.baseline"
  git -C "$r" init -q
  git -C "$r" add -A
  git -C "$r" -c user.name=t -c user.email=t@t commit -qm base
  run python3 "$r/tests/lint-policy-defaults.py" --registry "$r/reg.json" --base HEAD
  assert_success
  echo 'b="${NEW_CAP:-2}"' >"$r/.local/bin/f2"
  echo '.local/bin/f2 NEW_CAP' >>"$r/tests/policy-defaults.baseline"
  git -C "$r" add -A
  run python3 "$r/tests/lint-policy-defaults.py" --registry "$r/reg.json" --base HEAD
  assert_failure 1
  assert_output --partial "the baseline grew against HEAD"
  assert_output --partial ".local/bin/f2 NEW_CAP"
}

@test "the tree is clean against its baseline" {
  run python3 "$LINT"
  assert_success
  assert_output --partial "in the baseline"
}
