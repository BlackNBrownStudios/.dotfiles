#!/usr/bin/env bats
# tests/pick.sh mods_only: a change to a crate's lib.rs that only declares modules rebuilds no
# binary, and one to a lib.rs that holds code rebuilds every binary. A fixture crate of two binaries.
# shard-seconds: 20 (nine fixture picks of about 2 s each; tests/shard.sh reads it until main's table lists this file)

bats_require_minimum_version 1.5.0
load 'pick'

commit() { git -C "$FIX" add -A && git -C "$FIX" -c user.name=t -c user.email=t@t commit -qm "$1"; }

# lib <line>...: the fixture's lib.rs, its two modules and these lines.
lib() { printf '%s\n' '//! A crate.' '#![warn(unused_crate_dependencies)]' '' 'pub mod a;' 'pub mod b;' "$@" >"$K/src/lib.rs"; }

# picks <want>: what the last commit rebuilds, as pick.sh names it (empty: nothing).
picks() {
  run --separate-stderr "$FIX/tests/pick.sh" unit HEAD~1
  assert_success
  [[ "$stderr" != *full:* ]] || fail "stderr: $stderr"
  local got=''
  [[ "$stderr" =~ rebuilds\ ([^,]*), ]] && got=${BASH_REMATCH[1]}
  assert_equal "$got" "$1"
}

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  # One fixture a test: bats --jobs runs a file's tests side by side.
  FIX="$BATS_TEST_TMPDIR/repo"
  K="$FIX/.local/src/k"
  mkdir -p "$FIX/tests/unit" "$FIX/tests/helpers" "$K/src/bin"
  cp "$BATS_TEST_DIRNAME"/../{pick,pick-trace,rust-crates}.sh "$FIX/tests/"
  picker_libs "$FIX" crate-links
  : >"$FIX/tests/broad.txt"
  : >"$FIX/tests/rust-inputs.txt"
  printf '[workspace]\nmembers = [\n    "k",\n]\n' >"$FIX/.local/src/Cargo.toml"
  printf '[package]\nname = "k"\n' >"$K/Cargo.toml"
  local b
  for b in a b; do
    printf '\n[[bin]]\nname = "tool-%s"\npath = "src/bin/tool-%s.rs"\n' "$b" "$b" >>"$K/Cargo.toml"
    printf 'pub fn run() {}\n' >"$K/src/$b.rs"
    printf 'fn main() {\n    k::%s::run();\n}\n' "$b" >"$K/src/bin/tool-$b.rs"
    ln -s "../src/target/release/tool-$b" "$FIX/.local/bin/tool-$b"
    printf '@test "t" {\n  run tool-%s\n}\n' "$b" >"$FIX/tests/unit/$b.bats"
  done
  lib
  git -C "$FIX" init -q -b main
  commit base
}

BOTH='.local/bin/tool-a .local/bin/tool-b'

@test "a new mod line rebuilds no binary, and the module it comes with only the ones that reach it" {
  lib '#[cfg(test)]' 'pub(crate) mod c; // shared by the tests'
  commit mod
  picks ''
  refute_output --partial unit/a.bats
  lib 'pub mod d;'
  printf 'pub fn run() {\n    crate::d::go();\n}\n' >"$K/src/a.rs"
  printf 'pub fn go() {}\n' >"$K/src/d.rs"
  commit module
  picks .local/bin/tool-a
  assert_line unit/a.bats
  refute_line unit/b.bats
}

# NEGATIVE CONTROL: each of these lines is code, or can carry it, so the change reaches every binary.
@test "a lib.rs with a function, a re-export, an inline module or a macro rebuilds every binary" {
  local l
  for l in 'pub fn f() {}' 'pub use a::run;' 'mod e { pub fn f() {} }' 'pub mod e; fn f() {}' '#[macro_use]' 'macro_rules! m { () => {} }'; do
    lib "$l"
    commit "$l"
    picks "$BOTH"
    assert_line unit/a.bats
    assert_line unit/b.bats
  done
}

@test "code taken out of lib.rs rebuilds every binary, since the base's lib.rs held it" {
  lib 'pub use a::run;'
  commit code
  lib
  commit out
  picks "$BOTH"
}
