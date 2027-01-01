#!/usr/bin/env bats
# tests/lint-dead-code.py, the match behind tests/lint.sh rule 15: dead code no compiler reports fails unless
# tests/dead-code.baseline names it, and a baseline line that no dead item needs fails too (ar-10441). Each case
# builds a small git repo, so the tree's own code never decides a case.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  LINT="$BATS_TEST_DIRNAME/../lint-dead-code.py"
  R="$BATS_TEST_TMPDIR/repo"
  mkdir -p "$R/.local/lib" "$R/.local/bin" "$R/.local/src/k/src" "$R/tests"
  printf '%s\n' 'gone_fn() { :; }' 'used_fn() {' '  gone_fn' '}' >"$R/.local/lib/a.sh"
  printf '%s\n' 'used_fn' 'cargo run --manifest-path .local/src/k/Cargo.toml' >"$R/.local/bin/tool"
  printf '%s\n' 'Run `tool`.' >"$R/README.md"
  printf '%s\n' 'pub fn live_rs() {}' >"$R/.local/src/k/src/lib.rs"
  printf '%s\n' 'fn main() { k::live_rs(); }' >"$R/.local/src/k/src/main.rs"
  B="$BATS_TEST_TMPDIR/base"
  : >"$B"
}

lint() { git -C "$R" init -q && git -C "$R" add -A && run python3 -I "$LINT" --root "$R" --baseline "$B"; }

rs() { printf '%s\n' "$@" >>"$R/.local/src/k/src/lib.rs"; }

@test "a function called from outside tests passes, and one called from another lib function does too" {
  lint
  assert_success
  assert_output ''
}

@test "sh-fn, the negative control: a function nothing calls fails, and adding a caller passes it" {
  printf '%s\n' 'dead_fn() { :; }' >>"$R/.local/lib/a.sh"
  lint
  assert_failure
  assert_output 'sh-fn dead_fn: defined in .local/lib, called nowhere outside tests/ (.local/lib/a.sh): delete it, or give it a caller'
  printf '%s\n' 'x=$(dead_fn)' >>"$R/.local/bin/tool"
  lint
  assert_success
}

@test "sh-fn: a test, a comment line, a .md file or an Owners row is no caller" {
  printf '%s\n' 'dead_fn() { :; }' >>"$R/.local/lib/a.sh"
  printf '%s\n' 'dead_fn' >"$R/tests/t.bats"
  printf '%s\n' '  # dead_fn is described here' '// dead_fn in a Rust comment' >>"$R/.local/bin/tool"
  printf '%s\n' 'Run `dead_fn`.' >"$R/doc.md"
  mkdir -p "$R/.config/fact-owners"
  printf '%s\n' '{"rows": [{"writer": "`.local/lib/a.sh:dead_fn`"}]}' >"$R/.config/fact-owners/owners.json"
  lint
  assert_failure
  assert_output --partial 'sh-fn dead_fn: defined'
}

@test "sh-fn: a longer name is not a call, and a backslash escape ends a word" {
  printf '%s\n' 'pre_fn() { :; }' 'wp_main() { :; }' >>"$R/.local/lib/a.sh"
  printf '%s\n' 'pre_fn_set' "bash -c \"\$lib\"\$'\\nwp_main' x" >>"$R/.local/bin/tool"
  lint
  assert_failure
  assert_output --partial 'sh-fn pre_fn: defined'
  refute_output --partial 'wp_main'
}

@test "sh-fn: a case arm or a --flag line is not a comment" {
  printf '%s\n' 'chk_fn() { :; }' 'arg_fn() { :; }' >>"$R/.local/lib/a.sh"
  printf '%s\n' '  --retag) chk_fn "$2" ;;' '    --arg s "$(arg_fn)"' >>"$R/.local/bin/tool"
  lint
  assert_success
}

@test "rs-pub, the negative control: a library pub fn only its cfg(test) mod calls fails; a caller in a bin passes it" {
  rs 'pub fn dead_rs() -> u8 { 1 }' '#[cfg(test)]' 'mod tests {' '    #[test]' '    fn t() { assert_eq!(super::dead_rs(), 1); }' '}'
  lint
  assert_failure
  assert_output 'rs-pub dead_rs: a pub fn in a library crate, called nowhere outside test code (.local/src/k/src/lib.rs): delete it, or give it a caller'
  printf '%s\n' 'fn other() { let _ = k::dead_rs(); }' >>"$R/.local/src/k/src/main.rs"
  lint
  assert_success
}

@test "rs-pub: code after a mid-file cfg(test) item still calls, and a brace in a string or char does not end the item" {
  rs 'pub fn after_rs() {}' '#[cfg(test)]' 'const T: &str = "{ ; }";' '#[cfg(test)]' 'fn helper() { let _ = (r#"{"a":"}"#, '"'{'"'); }' 'pub fn caller() { after_rs(); }'
  printf '%s\n' 'fn x() { k::caller(); }' >>"$R/.local/src/k/src/main.rs"
  lint
  assert_success
}

@test "rs-pub: a use line, a comment or a tests/ file is no caller; a string is (serde's serialize_with)" {
  rs 'pub fn reexp_rs() {}' 'pub use crate::reexp_rs as again;' '// reexp_rs in a comment' 'pub fn ser_rs() {}' '#[serde(serialize_with = "crate::ser_rs")]' 'pub struct S;'
  mkdir -p "$R/.local/src/k/tests"
  printf '%s\n' 'fn t() { k::reexp_rs(); }' >"$R/.local/src/k/tests/it.rs"
  lint
  assert_failure
  assert_output 'rs-pub reexp_rs: a pub fn in a library crate, called nowhere outside test code (.local/src/k/src/lib.rs): delete it, or give it a caller'
}

@test "rs-pub: a file a cfg(test) mod declares, and an item gated on test and a feature, are test code" {
  mkdir -p "$R/.local/src/k/src/inner"
  rs 'mod inner;' 'pub use inner::*;'
  printf '%s\n' '#[cfg(test)]' 'mod test_util;' '#[cfg(any(test, feature = "fixtures"))]' 'pub fn fixture_rs() {}' >"$R/.local/src/k/src/inner/mod.rs"
  printf '%s\n' 'pub fn tmpfile() {}' >"$R/.local/src/k/src/inner/test_util.rs"
  lint
  assert_success
}

@test "rs-pub: a file an inline cfg(test) mod declares is test code; the same file under a plain mod is not" {
  mkdir -p "$R/.local/src/k/src/fixtures"
  rs '#[cfg(any(test, feature = "fixtures"))]' 'pub mod fixtures {' '    pub mod calls;' '}'
  printf '%s\n' 'pub fn napped_rs() {}' >"$R/.local/src/k/src/fixtures/calls.rs"
  lint
  assert_success
  # NEGATIVE CONTROL: with no gate the module is shipped code, and its uncalled pub fn fails
  sed -i '/cfg(any(test/d' "$R/.local/src/k/src/lib.rs"
  lint
  assert_failure
  assert_output --partial 'rs-pub napped_rs'
}

@test "rs-pub: a bin's own pub fn is rustc's to report, not this lint's" {
  printf '%s\n' 'pub fn bin_only() {}' >>"$R/.local/src/k/src/main.rs"
  mkdir -p "$R/.local/src/k/src/bin"
  printf '%s\n' 'pub fn other_bin() {}' 'fn main() {}' >"$R/.local/src/k/src/bin/b.rs"
  lint
  assert_success
}

@test "py-fn: a top-level def nothing outside tests names fails, a private one and a nested one are not checked" {
  printf '%s\n' 'def dead_py():' '    def inner(): pass' 'def live_py(): pass' 'def _private(): pass' >"$R/.local/lib/m.py"
  printf '%s\n' 'live_py' >>"$R/.local/bin/tool"
  printf '%s\n' 'dead_py' >"$R/tests/test_m.py"
  lint
  assert_failure
  assert_output 'py-fn dead_py: a top-level def, called nowhere outside tests/ (.local/lib/m.py): delete it, or give it a caller'
}

@test "py-fn: a bare call line is a caller, not a shell definition" {
  printf '%s\n' 'def helper(): pass' 'def main():' '    helper()' 'main()' >"$R/.local/lib/m.py"
  lint
  assert_success
}

@test "bin and src-dir: one nothing names fails; a doc that names it, or a dotted name, passes it" {
  printf '%s\n' x >"$R/.local/bin/dead-tool"
  printf '%s\n' x >"$R/.local/bin/unit-tool"
  mkdir -p "$R/.local/src/gone"
  printf '%s\n' 'gone gone' >"$R/.local/src/gone/x"
  printf '%s\n' 'dead-tool-x gone-x' >"$R/tests/t.bats"
  printf '%s\n' 'ExecStart=unit-tool.sh' >"$R/a.service"
  lint
  assert_failure
  assert_line 'bin dead-tool: in .local/bin, named by no other tracked file outside tests/ (.local/bin/dead-tool): delete it, or give it a caller'
  assert_line 'src-dir gone: in .local/src, named by no tracked file outside it and tests/ (.local/src/gone): delete it, or give it a caller'
  refute_output --partial 'unit-tool'
  printf '%s\n' 'Run `dead-tool`; it reads .local/src/gone.' >"$R/doc.md"
  lint
  assert_success
}

@test "the baseline excuses a dead item by kind, and a line no dead item needs fails" {
  printf '%s\n' 'dead_fn() { :; }' >>"$R/.local/lib/a.sh"
  printf '%s\n' '# why each stays' 'sh-fn dead_fn  # private: a caller this lint cannot read' >"$B"
  lint
  assert_success
  printf '%s\n' 'sh-fn used_fn  # stale' 'rs-pub dead_fn' >>"$B"
  lint
  assert_failure
  assert_line 'sh-fn used_fn: in ../base but no longer dead: delete its line'
  assert_line 'rs-pub dead_fn: in ../base but no longer dead: delete its line'
}

@test "a baseline line with no kind is an error, not a silent pass" {
  printf '%s\n' 'dead_fn  # the old form' >"$B"
  lint
  assert_failure
  assert_output --partial "want '<kind> <name>  # why'"
}

@test "--callers: another checkout's files call this one's items but define none of their own" {
  C="$BATS_TEST_TMPDIR/other"
  mkdir -p "$C/.local/bin" "$C/.local/lib"
  printf '%s\n' 'dead_fn() { :; }' >>"$R/.local/lib/a.sh"
  printf '%s\n' x >"$R/.local/bin/their-tool"
  printf '%s\n' 'dead_fn; their-tool' >"$C/.local/bin/runner"
  printf '%s\n' 'only_theirs() { :; }' >"$C/.local/lib/b.sh"
  git -C "$C" init -q && git -C "$C" add -A
  lint
  assert_failure
  assert_line --partial 'sh-fn dead_fn:'
  assert_line --partial 'bin their-tool:'
  run python3 -I "$LINT" --root "$R" --callers "$C" --baseline "$B"
  assert_success
  assert_output ''
}

# fleet_cli -> a fleet crate whose agent-core group `grp` answers `one` and `two`, and a store op `old-op`, in the repo
fleet_cli() {
  local f="$R/.local/src/fleet/src"
  mkdir -p "$f/core_cli" "$f/bench"
  printf '%s\n' 'match g {' '    "grp" => grp::run(rest),' '}' >"$f/core_cli/mod.rs"
  printf '%s\n' '//! `agent-core grp two` is described here' 'fn run(rest: &[&str]) {' '    match rest {' \
    '        ["one", x] => { say(x); 0 }' '        ["two"] => 0,' '    }' '}' '#[cfg(test)]' \
    'mod tests { fn t() { core("grp", "two"); } }' >"$f/core_cli/grp.rs"
  printf '%s\n' 'match c.op.as_str() {' '    "old-op" => 0,' '}' >"$f/bench/cli.rs"
  printf '%s\n' 'cargo run --manifest-path .local/src/fleet/Cargo.toml' 'agent-core grp one x' 'fleet-bench store old-op' >>"$R/.local/bin/tool"
}

@test "verb, the negative control: a verb only its own module, its unit test and a comment name fails; a bats case or a skill's command passes it" {
  fleet_cli
  printf '%s\n' '# agent-core grp two' >>"$R/.local/bin/tool"
  lint
  assert_failure
  assert_output 'verb agent-core:grp:two: a CLI verb no tracked file calls (.local/src/fleet/src/core_cli/grp.rs): delete it, or give it a caller'
  printf '%s\n' '  run "$BIN/agent-core" grp two' >"$R/tests/t.bats"
  lint
  assert_success
  rm "$R/tests/t.bats"
  printf '%s\n' 'The grp two words, with no command before them, are prose.' >"$R/doc.md"
  lint
  assert_failure
  printf '%s\n' 'Run `agent-core grp two`.' >"$R/doc.md"
  lint
  assert_success
}

@test "verb: an argv list and a shell helper that forwards to the group are callers" {
  fleet_cli
  printf '%s\n' 'f = ["agent-core", "grp", "two"]' >"$R/.local/bin/argv"
  printf '%s\n' 'argv' >>"$R/README.md"
  lint
  assert_success
  printf '%s\n' 'grp_rs() {' '  agent-core grp "$@"' '}' 'grp_rs two' >"$R/.local/bin/argv"
  lint
  assert_success
}

@test "verb: a store op nothing calls fails, and one Rust names in process passes" {
  fleet_cli
  sed -i '/store old-op/d' "$R/.local/bin/tool"
  printf '%s\n' 'agent-core grp two' >>"$R/.local/bin/tool"
  lint
  assert_failure
  assert_output --partial 'verb fleet-bench:store:old-op: a CLI verb no tracked file calls (.local/src/fleet/src/bench/cli.rs)'
  printf '%s\n' 'fn f() { call("old-op"); }' >"$R/.local/src/fleet/src/main.rs"
  lint
  assert_success
}

@test "verb: the other checkout's call counts, and the baseline excuses one by its full name" {
  fleet_cli
  lint
  assert_failure
  printf '%s\n' 'verb agent-core:grp:two  # run by hand' >"$B"
  lint
  assert_success
  : >"$B"
  local other="$BATS_TEST_TMPDIR/other"
  mkdir -p "$other"
  printf '%s\n' 'agent-core grp two' >"$other/x"
  git -C "$other" init -q && git -C "$other" add -A
  run python3 -I "$LINT" --root "$R" --baseline "$B" --callers "$other"
  assert_success
}
