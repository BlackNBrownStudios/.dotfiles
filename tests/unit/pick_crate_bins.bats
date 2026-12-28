#!/usr/bin/env bats
# tests/pick.sh crate_bins: the bins of a fixture crate a change to one module reaches. A #[path]
# attribute on a code line forces every bin ('*'); the same words in a comment do not (ar-11813).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  # crate_bins and its helpers, without running pick.sh's top level.
  eval "$(sed -nE '/^(crate_bins|crate_refs|impl_edges)\(\) \{/,/^\}/p' "$BATS_TEST_DIRNAME/../pick.sh")"
  ROOT=$BATS_TEST_TMPDIR
  local c=$ROOT/kit
  mkdir -p "$c/src/bin"
  printf '[package]\nname = "kit"\n\n[[bin]]\nname = "x"\npath = "src/bin/x.rs"\n\n[[bin]]\nname = "y"\npath = "src/bin/y.rs"\n' >"$c/Cargo.toml"
  printf 'pub mod a;\npub mod b;\n' >"$c/src/lib.rs"
  printf '// see #[path] and /// #[path = "x.rs"] in the notes\npub fn a() {}\n' >"$c/src/a.rs"
  printf 'pub fn b() {}\n' >"$c/src/b.rs"
  printf 'fn main() { kit::a::a(); }\n' >"$c/src/bin/x.rs"
  printf 'fn main() { kit::b::b(); }\n' >"$c/src/bin/y.rs"
}

@test "a #[path] in a comment leaves the per-bin pick" {
  run crate_bins kit kit/src/a.rs
  assert_success
  assert_output x
}

@test "a #[path] attribute anywhere on a code line picks every bin" {
  printf '#[path = "c.rs"]\nmod c;\n' >>"$ROOT/kit/src/b.rs"
  run crate_bins kit kit/src/a.rs
  assert_output '*'
  local l
  for l in '#[cfg(test)] #[path = "b_tests.rs"] mod tests;' 'mod m { #[path = "gen.rs"] mod gen; }'; do
    printf 'pub fn b() {}\n%s\n' "$l" >"$ROOT/kit/src/b.rs"
    run crate_bins kit kit/src/a.rs
    assert_output '*'
  done
}
