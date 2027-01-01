#!/usr/bin/env bats
# tests/lint-policy-defaults.py: the hard-coded policy lint behind tests/lint.sh house rule 5. A shell
# ${NAME:-<number>} or a Rust const NAME: <int> under .local/{bin,lib,src} is a settings row, carries a
# mechanism: marker, or was uncovered in its file at the base already: the uncovered ones only shrink (plan
# deep-bubbling-barto P16), counted against the base and not a shared baseline file (ar-10691). A limit, time or count
# switch is set by something or is a constant (plan failed-jobs-graceful-parasol P4).

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  LINT="$BATS_TEST_DIRNAME/../lint-policy-defaults.py"
  REG="$BATS_TEST_DIRNAME/../fixtures/settings/settings.json"
  GATES="$BATS_TEST_DIRNAME/../../.config/fleet-dispatch/gates.tsv"
  D="$BATS_TEST_TMPDIR"
  : >"$D/empty"
}

# sets TEXT -> $D/sets, an export of every NAME a shell default in TEXT reads, so a case of another rule is not
# also a switch nothing sets
sets() {
  { printf 'export'; grep -oE '\$\{[A-Z_][A-Z0-9_]*:[-=]' <<<"$1" | sed -E 's/^\$\{(.*):.$/ \1/' | tr -d '\n'; echo; } >"$D/sets"
}

# lint FILE TEXT [args...] -> the lint over one file holding TEXT (named files have no base: every uncovered one fails)
lint() {
  local f="$D/$1" text=$2
  shift 2
  printf '%s\n' "$text" >"$f"
  sets "$text"
  python3 "$LINT" --registry "$REG" "$@" "$f" "$D/sets"
}

# unset FILE TEXT [FILE TEXT]... -> the lint over these files alone, nothing else setting a switch
unset_lint() {
  local files=()
  while [ $# -ge 2 ]; do
    mkdir -p "$(dirname "$D/$1")"
    printf '%s\n' "$2" >"$D/$1"
    files+=("$D/$1")
    shift 2
  done
  python3 "$LINT" --registry "$REG" "${files[@]}"
}

# lint_gates ROW -> the lint over a gates table holding ROW
lint_gates() {
  printf '%s\n' "$1" >"$D/gates"
  python3 "$LINT" --registry "$REG" --gates "$D/gates" "$D/empty"
}

@test "negative control: a planted default with no row and no marker fails, naming its line" {
  run lint planted $'#!/bin/sh\ncap="${NEW_TRIES:-10}"'
  assert_failure 1
  assert_output --partial "planted:2: NEW_TRIES"
}

@test "a mechanism: marker on the line or the comment line above passes it; a bare marker does not" {
  run lint same 'cap="${NEW_TRIES:-10}" # mechanism: retry count'
  assert_success
  assert_output --partial "1 marked mechanism"
  run lint above $'# mechanism: retry count\ncap="${NEW_TRIES:-10}"'
  assert_success
  run lint bare 'cap="${NEW_TRIES:-10}" # mechanism:'
  assert_failure 1
  run lint gap $'# mechanism: retry count\n\ncap="${NEW_TRIES:-10}"'
  assert_failure 1
  # One marker speaks for one default: a line of two needs a row or a line each.
  run lint two $'# mechanism: retry count\nw=$(( ${A_TRIES:-3} * ${B_SECS:-600} ))'
  assert_failure 1
  run lint assign ': "${NEW_TRIES:=10}"'
  assert_failure 1
  assert_output --partial "assign:1: NEW_TRIES"
}

@test "a row of the file's tool covers a default by its env name or the variable it is assigned to" {
  jq '.settings += [{key: "runner.x.NEW_TRIES", type: "int", reader: "row-tool run"}, {key: "land.MY_TRIES", type: "locked", file: "row-tool"}]' "$REG" >"$D/reg.json"
  REG="$D/reg.json" run lint row-tool 'cap="${NEW_TRIES:-10}"'
  assert_success
  assert_output --partial "1 settings rows"
  REG="$D/reg.json" run lint row-tool 'MY_TRIES="${AGENT_MY_TRIES:-3}"'
  assert_success
  # A conf prefix: dispatch.X is the DISPATCH_X line of fleet-dispatch.conf.
  jq '.settings += [{key: "dispatch.NEW_TRIES", type: "int", conf: "dispatch", reader: "row-tool"}]' "$REG" >"$D/pre.json"
  REG="$D/pre.json" run lint row-tool 'cap="${DISPATCH_NEW_TRIES:-10}"'
  assert_success
}

@test "a row of another tool, or an alias on a line of two defaults, covers nothing" {
  jq '.settings += [{key: "hook.x.TRIES", type: "int", reader: "other-tool"}]' "$REG" >"$D/reg.json"
  REG="$D/reg.json" run lint row-tool 'TRIES="${SOME_TRIES:-50}"'
  assert_failure 1
  assert_output --partial "row-tool:1: SOME_TRIES"
  jq '.settings += [{key: "hook.x.TRIES", type: "int", reader: "row-tool"}]' "$REG" >"$D/reg2.json"
  REG="$D/reg2.json" run lint row-tool 'TRIES=$(( ${A_TRIES:-3} * ${B_SECS:-600} ))'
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
  # the form that lends a crate's fixtures to its dependents is test code too; another feature's mod is not
  run lint lib.rs $'#[cfg(any(test, feature = "fixtures"))]\npub mod test_util {\n    const NOW: i64 = 5;\n}'
  assert_success
  run lint lib.rs $'#[cfg(feature = "extra")]\npub mod extra {\n    const NOW: i64 = 5;\n}'
  assert_failure 1
  # a test mod in its own file ends nothing here: the code below its declaration is still this file's
  run lint lib.rs $'#[cfg(test)]\nmod tests;\nconst RETRY_MS: u64 = 500;'
  assert_failure 1
  assert_output --partial "lib.rs:3: RETRY_MS"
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

@test "a named file that cannot be read, or the whole tree with neither --base nor --no-base, refuses" {
  run python3 "$LINT" --registry "$REG" "$D/no-such-file"
  assert_failure 2
  run python3 "$LINT" --registry "$REG"
  assert_failure 2
  assert_output --partial "counted against --base REV"
  # --no-base skips the count, says so, and still runs the start-path rule
  run python3 "$LINT" --no-base
  assert_success
  assert_output --partial "no base, so the count against it skipped"
}

# baserepo: a scratch repo with the lint and its registry where the tree has them, one uncovered default committed.
baserepo() {
  R="$D/repo"
  mkdir -p "$R/tests/fixtures/settings" "$R/.local/bin" "$R/.local/lib" "$R/.config/fleet-dispatch"
  cp "$GATES" "$R/.config/fleet-dispatch/"
  cp "$LINT" "$BATS_TEST_DIRNAME/../ratchet_git.py" "$R/tests/"
  cp "$BATS_TEST_DIRNAME/../../.local/lib/rust_tests.py" "$R/.local/lib/"
  cp "$REG" "$R/tests/fixtures/settings/settings.json"
  echo 'a="${OLD_TRIES:-1}"' >"$R/.local/bin/f1"
  # a file with no default, so deleting f1 leaves a listing (an empty one is a broken gate, exit 2)
  echo 'true' >"$R/.local/bin/f0"
  git -C "$R" init -q
  git -C "$R" add -A
  git -C "$R" -c user.name=t -c user.email=t@t commit -qm base
}

@test "with --base, an uncovered default the base had passes, and a shrink passes with nothing to edit" {
  baserepo
  run python3 "$R/tests/lint-policy-defaults.py" --base HEAD
  assert_success
  assert_output --partial "1 uncovered, 1 settings nothing sets, none new against HEAD"
  echo 'a="${OLD_TRIES:-1}" # mechanism: retry count' >"$R/.local/bin/f1"
  run python3 "$R/tests/lint-policy-defaults.py" --base HEAD
  assert_success
  assert_output --partial "0 uncovered"
  git -C "$R" rm -q -f .local/bin/f1
  run python3 "$R/tests/lint-policy-defaults.py" --base HEAD
  assert_success
}

@test "with --base, a new uncovered default fails naming the base count, a second of a NAME too" {
  baserepo
  echo 'b="${NEW_TRIES:-2}"' >"$R/.local/bin/f2"
  git -C "$R" add -A
  run python3 "$R/tests/lint-policy-defaults.py" --base HEAD
  assert_failure 1
  assert_output --partial ".local/bin/f2:1: NEW_TRIES: 1 uncovered here, 0 at HEAD"
  git -C "$R" rm -q -f .local/bin/f2
  printf 'a="${OLD_TRIES:-1}"\nb="${OLD_TRIES:-3}"\n' >"$R/.local/bin/f1"
  run python3 "$R/tests/lint-policy-defaults.py" --base HEAD
  assert_failure 1
  assert_output --partial ".local/bin/f1:1: OLD_TRIES: 2 uncovered here, 1 at HEAD"
}

@test "with --base, a default moved between one tool's files passes, as a split does; one moved to another tool fails" {
  baserepo
  mkdir -p "$R/.local/src/tool/src" "$R/.local/src/other/src"
  echo 'const MOVE_TRIES: usize = 3;' >"$R/.local/src/tool/src/a.rs"
  echo 'const MOVE_CAP: usize = 4;' >>"$R/.local/src/tool/src/a.rs"
  git -C "$R" add -A
  git -C "$R" -c user.name=t -c user.email=t@t commit -qm tool
  mkdir -p "$R/.local/src/tool/src/a"
  printf 'const MOVE_TRIES: usize = 3;\nconst MOVE_CAP: usize = 4;\n' >"$R/.local/src/tool/src/a/b.rs"
  echo 'mod b;' >"$R/.local/src/tool/src/a.rs"
  git -C "$R" add -A
  run python3 "$R/tests/lint-policy-defaults.py" --base HEAD
  assert_success
  # a second copy in the tool is a gain, not a move
  echo 'const MOVE_TRIES: usize = 3;' >"$R/.local/src/tool/src/a.rs"
  run python3 "$R/tests/lint-policy-defaults.py" --base HEAD
  assert_failure 1
  assert_output --partial ".local/src/tool/src/a/b.rs:1: MOVE_TRIES: 1 uncovered here, 0 at HEAD"
  # another tool's file is a new default there
  echo 'mod b;' >"$R/.local/src/tool/src/a.rs"
  git -C "$R" mv .local/src/tool/src/a/b.rs .local/src/other/src/b.rs
  run python3 "$R/tests/lint-policy-defaults.py" --base HEAD
  assert_failure 1
  assert_output --partial ".local/src/other/src/b.rs:1: MOVE_TRIES: 1 uncovered here, 0 at HEAD"
  assert_output --partial ".local/src/other/src/b.rs:2: MOVE_CAP: 1 with no class here, 0 at HEAD"
}

@test "with --base, the base's registry speaks for the base: dropping the row that covered a default fails" {
  baserepo
  echo 'c="${ROW_TRIES:-4}"' >"$R/.local/bin/f3"
  jq '.settings += [{key: "x.ROW_TRIES", type: "int", file: ".local/bin/f3"}]' "$REG" >"$R/tests/fixtures/settings/settings.json"
  git -C "$R" add -A
  git -C "$R" -c user.name=t -c user.email=t@t commit -qm row
  run python3 "$R/tests/lint-policy-defaults.py" --base HEAD
  assert_success
  cp "$REG" "$R/tests/fixtures/settings/settings.json"
  run python3 "$R/tests/lint-policy-defaults.py" --base HEAD
  assert_failure 1
  assert_output --partial ".local/bin/f3:1: ROW_TRIES: 1 uncovered here, 0 at HEAD"
}

@test "the tree is clean against its own head" {
  run python3 "$LINT" --base HEAD
  assert_success
  assert_output --partial "none new against HEAD"
}

@test "a limit passes only with a class from the closed list, never a mechanism: marker or a settings row" {
  jq '.settings += [{key: "runner.x.FOO_MAX", type: "int", reader: "row-tool"}]' "$REG" >"$D/reg.json"
  local line
  for line in 'FOO_MAX=3 # mechanism: a safety cap' 'n="${FOO_MAX:-3}" # mechanism: a safety cap' \
    'n="${FOO_MAX:-3}"' 'FIX_CAP = 4' 'n="${FOO_MAX:-3}" # limit(safety): too many' 'n="${FOO_MAX:-3}" # limit(load):'; do
    REG="$D/reg.json" run lint row-tool "$line"
    assert_failure 1
    assert_output --partial "a limit with no class"
  done
  run lint lib.rs 'const OPEN_LIMIT: usize = 12; // mechanism: a safety cap'
  assert_failure 1
  run lint ok 'MAX_LOAD="${MAX_LOAD:-16}" # limit(load): the machine stays responsive'
  assert_success
  assert_output --partial "1 limits with a class"
  run lint above $'# limit(size): one prompt, the rest go in the next batch\nBATCH_MAX=40'
  assert_success
  # A word that only contains one is no limit.
  run lint word 'n="${CAPTURE_TRIES:-3}" # mechanism: retry count'
  assert_success
}

@test "with --base, an old limit with no class passes, a new one fails even with its mechanism: marker" {
  baserepo
  echo 'FOO_MAX=3 # mechanism: old' >"$R/.local/bin/f1"
  git -C "$R" add -A
  git -C "$R" -c user.name=t -c user.email=t@t commit -qm limit
  run python3 "$R/tests/lint-policy-defaults.py" --base HEAD
  assert_success
  echo 'BAR_CAP=3 # mechanism: new' >"$R/.local/bin/f2"
  git -C "$R" add -A
  run python3 "$R/tests/lint-policy-defaults.py" --base HEAD
  assert_failure 1
  assert_output --partial ".local/bin/f2:1: BAR_CAP: 1 with no class here, 0 at HEAD"
}

@test "with --base, an old limit moved to another path passes (a module moved to another crate); a copy left behind fails" {
  baserepo
  echo 'FOO_MAX=3 # mechanism: old' >"$R/.local/bin/f1"
  git -C "$R" add -A
  git -C "$R" -c user.name=t -c user.email=t@t commit -qm limit
  mkdir -p "$R/.local/lib/moved"
  git -C "$R" mv .local/bin/f1 .local/lib/moved/f1
  run python3 "$R/tests/lint-policy-defaults.py" --base HEAD
  assert_success
  # negative control: the old path keeps its copy, so the moved one is new
  echo 'FOO_MAX=3 # mechanism: old' >"$R/.local/bin/f1"
  git -C "$R" add -A
  run python3 "$R/tests/lint-policy-defaults.py" --base HEAD
  assert_failure 1
  assert_output --partial "FOO_MAX: 1 with no class here, 0 at HEAD"
}

@test "a dispatch gate whose class is not load, cost, order or fact fails, and so does one with no class" {
  run lint_gates $'machine\titem\tload\tthe machine is full'
  assert_success
  run lint_gates $'github\titem\tother\ttoo few calls left'
  assert_failure 1
  assert_output --partial "github: class other"
  run lint_gates $'github\titem\ttoo few calls left'
  assert_failure 1
  assert_output --partial "github: class missing"
}

# start FILE TEXT -> the lint over one file holding TEXT on the start path (fleet-dispatch), empty baselines
start() {
  mkdir -p "$D/.local/src/fleet-dispatch"
  local f="$D/.local/src/fleet-dispatch/$1"
  printf '%s\n' "$2" >"$f"
  sets "$2"
  python3 "$LINT" --registry "$REG" --start-baseline "$D/empty" "$f" "$D/sets"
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

@test "start path: the Rust ssh layer is held to it: an unmeasured or short const fails, text or number; a cadence and a test const pass" {
  local d="$D/.local/src/fleet/src"
  mkdir -p "$d"
  rs() { printf '%s\n' "$1" >"$d/host_ssh.rs"; python3 "$LINT" --registry "$REG" --start-baseline "$D/empty" "$d/host_ssh.rs"; }
  run rs 'const SSH_SECS: &str = "5"; // mechanism: the default'
  assert_failure 1
  assert_output --partial "host_ssh.rs:1: SSH_SECS"
  run rs 'pub const FETCH_SECS: u64 = 20; // mechanism: read as it is'
  assert_failure 1
  assert_output --partial "no measured: marker"
  run rs $'// measured: 66 handshakes, p99 4s\nconst SSH_SECS: &str = "5";'
  assert_failure 1
  assert_output --partial "under twice its measured p99 4s"
  run rs $'// measured: 66 handshakes, p99 1.60s\nconst SSH_SECS: &str = "5";'
  assert_success
  run rs 'const ROSTER_RETRY_SECS: u64 = 60; // mechanism: one retry a minute'
  assert_success
  run rs $'#[cfg(test)]\nmod tests {\n    const WAIT_SECS: u64 = 1;\n}'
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
  run lint offm 'n="${SOME_TRIES:-50}" # measured: guess'
  assert_failure 1
}

@test "negative control: a limit, time or count switch nothing sets fails; a setter in another file or a set-by: marker passes" {
  run unset_lint planted 'n="${NEW_TRIES:-10}" # mechanism: retry count'
  assert_failure 1
  assert_output --partial "a limit, time or count switch, that nothing in the tree sets or documents"
  assert_output --partial "planted:1: NEW_TRIES"
  # A line that reads the NAME sets nothing: X="${X:-5}" is a default, not a setter.
  run unset_lint self 'NEW_TRIES="${NEW_TRIES:-10}" # mechanism: retry count'
  assert_failure 1
  assert_output --partial "self:1: NEW_TRIES"
  run unset_lint planted 'n="${NEW_TRIES:-10}" # mechanism: retry count' caller 'NEW_TRIES=3 run'
  assert_success
  assert_output --partial "0 settings nothing sets"
  # An export list sets every NAME in it, across a continued line too.
  run unset_lint planted 'n="${NEW_TRIES:-10}" # mechanism: retry count' caller $'export A_X \\\n  NEW_TRIES B_Y'
  assert_success
  run unset_lint planted 'n="${NEW_TRIES:-10}" # mechanism: retry count # set-by: home-config fleet.service'
  assert_success
  run unset_lint above $'# set-by: home-config fleet.service\nn="${NEW_TRIES:-10}" # mechanism: retry count'
  assert_success
  # A NAME with no limit, time or count word is no switch.
  run unset_lint color 'n="${NEW_COLOR:-10}" # mechanism: the palette index'
  assert_success
}

@test "a Rust or Python env read of a switch nothing sets fails; fleet-bench's conf:: table and a test mod do not" {
  run unset_lint requests.rs 'let h = std::env::var("BENCH_WINDOW_H").ok();'
  assert_failure 1
  assert_output --partial "requests.rs:1: BENCH_WINDOW_H"
  run unset_lint helper.rs 'let s = env_secs("LAND_RUN_SECS", RUN_S);'
  assert_failure 1
  assert_output --partial "helper.rs:1: LAND_RUN_SECS"
  run unset_lint requests.rs 'let h = std::env::var("BENCH_WINDOW_H").ok();' set.rs 'cmd.env("BENCH_WINDOW_H", "24");'
  assert_success
  run unset_lint bench.rs 'let h = conf::whole("BENCH_WINDOW_H")?;'
  assert_success
  run unset_lint lib.rs $'fn f() {}\n#[cfg(test)]\nmod tests {\n    fn t() { let _ = std::env::var("BENCH_WINDOW_H"); }\n}'
  assert_success
  run unset_lint cfg.py 'PAGES = int(os.environ.get("SYNC_MAX_PAGES", "20"))'
  assert_failure 1
  assert_output --partial "cfg.py:1: SYNC_MAX_PAGES"
  run unset_lint cfg.py 'PAGES = int(os.environ.get("SYNC_MAX_PAGES", "20"))' t.py 'os.environ["SYNC_MAX_PAGES"] = "3"'
  assert_success
}

@test "negative control: any Rust env read nothing sets or documents fails, through env_set, a local helper or a DEFAULTS row" {
  # No limit, time or count word: in Rust every unset setting is a constant written as a knob.
  run unset_lint dir.rs 'let d = crate::env_set("NEW_COLOR_DIR");'
  assert_failure 1
  assert_output --partial "dir.rs:1: NEW_COLOR_DIR"
  # env_set reads, so a second env_set of the NAME sets nothing.
  run unset_lint dir.rs 'let d = crate::env_set("NEW_COLOR_DIR");' other.rs 'let e = crate::env_set("NEW_COLOR_DIR");'
  assert_failure 1
  # A local fn that hands its &str to an env read is one too, at each call.
  run unset_lint knob.rs $'fn knob(name: &str, or: u64) -> u64 {\n    fleet_base::var(name).parse().unwrap_or(or)\n}\nfn f() -> u64 {\n    knob("NEW_COLOR_DIR", 3)\n}'
  assert_failure 1
  assert_output --partial "knob.rs:5: NEW_COLOR_DIR"
  # A row of a DEFAULTS table is a read the environment overrides.
  run unset_lint conf.rs $'pub const DEFAULTS: &[(&str, &str)] = &[\n    ("NEW_COLOR_DIR", "/tmp"),\n];'
  assert_failure 1
  assert_output --partial "conf.rs:2: NEW_COLOR_DIR"
  # A Command's envs pair sets it, split by rustfmt or not; so does a doc that names it, which the human may set by hand.
  run unset_lint dir.rs 'let d = crate::env_set("NEW_COLOR_DIR");' set.rs 'cmd.envs([("NEW_COLOR_DIR", d)]);'
  assert_success
  run unset_lint dir.rs 'let d = crate::env_set("NEW_COLOR_DIR");' set.rs $'let e = [\n    (\n        "NEW_COLOR_DIR",\n        d,\n    ),\n];'
  assert_success
  run unset_lint dir.rs 'let d = crate::env_set("NEW_COLOR_DIR");' README.md '`NEW_COLOR_DIR` moves the palette.'
  assert_success
  # A markdown doc documents only a NAME written as code; a bare word in prose is none.
  run unset_lint dir.rs 'let d = crate::env_set("NEW_COLOR_DIR");' README.md 'NEW_COLOR_DIR was removed.'
  assert_failure 1
  # A row of a const or static table, or a tuple in a test module, sets nothing.
  run unset_lint dir.rs 'let d = crate::env_set("NEW_COLOR_DIR");' reg.rs $'const ROWS: &[(&str, &str)] = &[\n    ("NEW_COLOR_DIR", "x"),\n];'
  assert_failure 1
  # A DEFAULTS row rustfmt splits is a read too.
  run unset_lint conf.rs $'pub const DEFAULTS: &[(&str, &str)] = &[\n    (\n        "NEW_COLOR_DIR",\n        "/a/long/default",\n    ),\n];'
  assert_failure 1
  assert_output --partial "conf.rs:3: NEW_COLOR_DIR"
  run unset_lint dir.rs 'let d = crate::env_set("NEW_COLOR_DIR"); // set-by: fzf'
  assert_success
  # A local fn that hands its &str to set_var sets, at each call; a plain call with a NAME first sets nothing.
  run unset_lint dir.rs 'let d = crate::env_set("NEW_COLOR_DIR");' set.rs $'fn set(k: &str, v: &str) {\n    std::env::set_var(k, v);\n}\nfn f() {\n    set("NEW_COLOR_DIR", "x");\n}'
  assert_success
  run unset_lint dir.rs 'let d = crate::env_set("NEW_COLOR_DIR");' other.rs 'show("NEW_COLOR_DIR", 3);'
  assert_failure 1
  # A split call is a read, not a pair: `(` must stand alone on the line above.
  run unset_lint dir.rs $'let d = crate::var_or(\n    "NEW_COLOR_DIR",\n    "x",\n);' other.rs 'let e = crate::env_set("NEW_COLOR_DIR");'
  assert_failure 1
}

@test "with --base, a switch the base read unset passes, a new one fails naming both counts, and real code's setter passes it" {
  baserepo
  run python3 "$R/tests/lint-policy-defaults.py" --base HEAD
  assert_success
  echo 'b="${NEW_TRIES:-2}" # mechanism: retry count' >"$R/.local/bin/f2"
  git -C "$R" add -A
  run python3 "$R/tests/lint-policy-defaults.py" --base HEAD
  assert_failure 1
  assert_output --partial ".local/bin/f2:1: NEW_TRIES: 1 here, 0 at HEAD"
  echo 'NEW_TRIES=4 f2' >"$R/.local/bin/f3"
  git -C "$R" add -A
  run python3 "$R/tests/lint-policy-defaults.py" --base HEAD
  assert_success
}
