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
  # One marker speaks for one default: a line of two needs a row or a line each.
  run lint two $'# mechanism: retry count\nw=$(( ${A_TRIES:-3} * ${B_SECS:-600} ))'
  assert_failure 1
  run lint assign ': "${NEW_CAP:=10}"'
  assert_failure 1
  assert_output --partial "assign:1: NEW_CAP"
}

@test "a row of the file's tool covers a default by its env name or the variable it is assigned to" {
  jq '.settings += [{key: "runner.x.NEW_CAP", type: "int", reader: "row-tool run"}, {key: "land.MY_TRIES", type: "locked", file: "row-tool"}]' "$REG" >"$D/reg.json"
  REG="$D/reg.json" run lint row-tool 'cap="${NEW_CAP:-10}"'
  assert_success
  assert_output --partial "1 settings rows"
  REG="$D/reg.json" run lint row-tool 'MY_TRIES="${AGENT_MY_TRIES:-3}"'
  assert_success
  # A conf prefix: dispatch.X is the DISPATCH_X line of fleet-dispatch.conf.
  jq '.settings += [{key: "dispatch.NEW_CAP", type: "int", conf: "dispatch", reader: "row-tool"}]' "$REG" >"$D/pre.json"
  REG="$D/pre.json" run lint row-tool 'cap="${DISPATCH_NEW_CAP:-10}"'
  assert_success
}

@test "a row of another tool, or an alias on a line of two defaults, covers nothing" {
  jq '.settings += [{key: "hook.x.MAX", type: "int", reader: "other-tool"}]' "$REG" >"$D/reg.json"
  REG="$D/reg.json" run lint row-tool 'MAX="${SOME_LIMIT:-50}"'
  assert_failure 1
  assert_output --partial "row-tool:1: SOME_LIMIT"
  jq '.settings += [{key: "hook.x.MAX", type: "int", reader: "row-tool"}]' "$REG" >"$D/reg2.json"
  REG="$D/reg2.json" run lint row-tool 'MAX=$(( ${A_TRIES:-3} * ${B_SECS:-600} ))'
  assert_failure 1
  assert_output --partial "A_TRIES"
  assert_output --partial "B_SECS"
}

@test "a Rust int or float const is a default; a str const, one under tests/, in a tests.rs file or in a cfg(test) mod is not" {
  run lint lib.rs $'const PAGE_ROWS: usize = 20;\nconst NAME: &str = "x";\nconst SHARE: f64 = 0.8;'
  assert_failure 1
  assert_output --partial "lib.rs:1: PAGE_ROWS"
  assert_output --partial "lib.rs:3: SHARE"
  refute_output --partial NAME
  run lint lib.rs $'#[cfg(test)]\nfn helper() {}\nconst RETRY_MS: u64 = 500;'
  assert_failure 1
  assert_output --partial "lib.rs:3: RETRY_MS"
  run lint lib.rs $'pub(crate) const PAGE_ROWS: u64 = 20; // mechanism: one screen'
  assert_success
  run lint lib.rs $'fn f() {}\n#[cfg(test)]\n#[allow(dead_code)]\nmod tests {\n    const NOW: i64 = 5;\n}'
  assert_success
  mkdir -p "$D/tests"
  run lint tests/it.rs 'const NOW: i64 = 5;'
  assert_success
  run lint tests.rs 'const NOW: i64 = 5;'
  assert_success
  run lint every_watch_tests.rs 'const NOW: i64 = 5;'
  assert_success
  run lint contests.rs 'const NOW: i64 = 5;'
  assert_failure 1
}

@test "a baseline line covers its default, and a line no default needs fails: the baseline only shrinks" {
  printf '%s NEW_CAP\n' "$D/base1" >"$D/bl"
  run lint base1 'cap="${NEW_CAP:-10}"' --baseline "$D/bl"
  assert_success
  assert_output --partial "1 in the baseline"
  run lint base1 'cap="${NEW_CAP:-10}" # mechanism: retry count' --baseline "$D/bl"
  assert_failure 1
  assert_output --partial "only shrinks, delete it"
  # A line per default: a second one of the same name in the file is not covered by the first's line.
  run lint base1 $'cap="${NEW_CAP:-10}"\nother="${NEW_CAP:-14}"' --baseline "$D/bl"
  assert_failure 1
  assert_output --partial "1 more than the baseline"
  printf 'just-one-word\n' >"$D/bad"
  run lint base1 'x=1' --baseline "$D/bad"
  assert_failure 2
  run python3 "$LINT" --registry "$REG" --baseline "$D/empty" "$D/no-such-file"
  assert_failure 2
}

@test "with --base, a baseline line the base did not have fails" {
  local r="$D/repo"
  mkdir -p "$r/tests" "$r/.local/bin"
  cp "$LINT" "$r/tests/"
  cp "$REG" "$r/reg.json"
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

# start FILE TEXT -> the lint over one file holding TEXT on the start path (fleet-dispatch), empty baselines
start() {
  mkdir -p "$D/.local/src/fleet-dispatch"
  local f="$D/.local/src/fleet-dispatch/$1"
  printf '%s\n' "$2" >"$f"
  python3 "$LINT" --registry "$REG" --baseline "$D/empty" --start-baseline "$D/empty" "$f"
}

@test "start path: #5454's guessed deadline under a mechanism: marker fails, naming its line" {
  run start fd $'WORKER_PULL_SECS=60   # measured: a full sync, p99 16s\nSSH_DEADLINE=$((WORKER_PULL_SECS + 30))   # mechanism: derived from the longest bound a worker call carries'
  assert_failure 1
  assert_output --partial "fd:2: SSH_DEADLINE"
  assert_output --partial "no measured: marker"
}

@test "start path: a measured: marker with its p99 passes a limit, on its line or in the comment block above" {
  run start same ': "${START_S:=300}"   # measured: 452 starts, p99 67s'
  assert_success
  run start above $'# measured: 452 starts, p99 67s\n: "${START_S:=300}"'
  assert_success
  run start arith $'# measured: worker calls, p99 16s\nSSH_DEADLINE=$((WORKER_PULL_SECS + 30))\nWORKER_PULL_SECS=60   # measured: a full sync, p99 16s'
  assert_success
  run start block $'# measured: 452 starts, p99 67s\n# the tail is censored at 90 s\n: "${START_S:=300}"'
  assert_success
}

@test "start path: a limit under twice its measured p99, a literal timeout and a bare setting row fail; 0 is no limit" {
  run start short ': "${START_S:=90}"   # measured: 452 starts, p99 67s'
  assert_failure 1
  assert_output --partial "under twice its measured p99 67s"
  run start lit 'timeout 20 ssh host true'
  assert_failure 1
  assert_output --partial "lit:1: timeout"
  run start zero 'd=${FLEET_SSH_DEADLINE:-0}   # mechanism: 0 is no deadline'
  assert_success
  # Off the start path the old rule stands: a mechanism: marker passes a time default.
  run lint off 'w="${SOME_WAIT_S:-20}" # mechanism: poll'
  assert_success
  # Off the start path nothing checks a p99, so measured: is no marker there.
  run lint offm 'n="${SOME_CAP:-50}" # measured: guess'
  assert_failure 1
}
