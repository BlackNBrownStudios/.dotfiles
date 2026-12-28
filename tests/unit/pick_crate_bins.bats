#!/usr/bin/env bats
# tests/pick.sh crate_bins: which [[bin]]s of a crate a change to its own files reaches. A real
# #[path] attribute line forces every bin ('*'); the words #[path] in a comment or a string do not,
# since that is what made every fleet module change rebuild every fleet bin (ar-11813, from ar-11679).
# The functions are read out of pick.sh and run against a fixture crate: the whole script needs the
# repo's crates and a built agent-core.

bats_require_minimum_version 1.5.0

load '../vendor/bats-support/load'
load '../vendor/bats-assert/load'

setup() {
  local f
  for f in crate_bins crate_refs impl_edges; do
    eval "$(sed -n "/^$f() {\$/,/^}\$/p" "$BATS_TEST_DIRNAME/../pick.sh")"
    declare -F "$f" >/dev/null || fail "pick.sh has no $f()"
  done
  ROOT=$BATS_TEST_TMPDIR
  C="$ROOT/k"
  mkdir -p "$C/src/bin"
  cat >"$C/Cargo.toml" <<'EOF'
[package]
name = "k"

[[bin]]
name = "k-a"
path = "src/bin/a.rs"

[[bin]]
name = "k-b"
path = "src/bin/b.rs"
EOF
  printf 'pub mod a;\npub mod b;\n' >"$C/src/lib.rs"
  printf 'pub fn a() {}\n' >"$C/src/a.rs"
  printf 'pub fn b() {}\n' >"$C/src/b.rs"
  printf 'fn main() { k::a::a() }\n' >"$C/src/bin/a.rs"
  printf 'fn main() { k::b::b() }\n' >"$C/src/bin/b.rs"
}

@test "a module change picks only the bin that reaches it" {
  run crate_bins k k/src/a.rs
  assert_success
  assert_output k-a
}

@test "#[path] in a comment or a string still picks per bin" {
  printf '// see #[path] in tests/pick.sh\npub fn a() {}\n' >"$C/src/a.rs"
  printf '//! a #[path = "x.rs"] module would force every bin\npub const S: &str = "#[path = \\"y.rs\\"]";\npub fn b() {}\n' >"$C/src/b.rs"
  run crate_bins k k/src/a.rs
  assert_success
  assert_output k-a
}

@test "a #[path] attribute line picks every bin" {
  local line
  for line in '#[path = "c.rs"] mod c;' '    #[path="c.rs"]' '#[cfg(test)] #[path = "c.rs"] mod c;' \
    'mod t { #[path = "c.rs"] mod c; }' '#[path'; do
    printf '%s\npub fn b() {}\n' "$line" >"$C/src/b.rs"
    run crate_bins k k/src/a.rs
    assert_success
    assert_output '*' || fail "line: $line"
  done
}

@test "a macro_rules! anywhere still picks every bin" {
  printf '// macro_rules! in a comment\npub fn b() {}\n' >"$C/src/b.rs"
  run crate_bins k k/src/a.rs
  assert_success
  assert_output '*'
}
