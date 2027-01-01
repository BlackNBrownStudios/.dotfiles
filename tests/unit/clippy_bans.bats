#!/usr/bin/env bats
# The clippy bans on raw program starts, raw renames, current_exe (ar-12729) and environment writes (ar-13093). clippy reads the nearest
# clippy.toml up from a crate's directory, so a workspace member on fleet-base lints under
# .local/src/clippy.toml by having none of its own, and a member under fleet-base, which cannot reach
# fleet_base's runners, links to agent-core/clippy.toml, the rename and environment bans alone. A new crate that drops
# either set fails here. The clippy run itself (a planted raw call or environment write refused) is prepush_hook.bats's case.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
}

# path_deps SRC MEMBER -> the workspace crates MEMBER's [dependencies] name by path, one per line.
path_deps() {
  sed -n '/^\[dependencies\]/,/^\[/p' "$1/$2/Cargo.toml" | grep -oE 'path = "\.\./[a-z0-9-]+"' | sed 's#.*\.\./##; s#"##'
}

# on_base SRC MEMBER: MEMBER is fleet-base or builds on it, directly or through another member.
on_base() {
  local d
  [ "$2" = fleet-base ] && return 0
  for d in $(path_deps "$1" "$2"); do on_base "$1" "$d" && return 0; done
  return 1
}

# misplaced SRC -> one "<member>: <reason>" line per member whose clippy.toml is not the one its layer
# lints under; exit 1 when it printed any.
misplaced() {
  local src="$1" m bad=0
  for m in $(sed -n '/^members/,/^]/p' "$src/Cargo.toml" | grep -oE '"[a-z0-9-]+"' | tr -d '"'); do
    if on_base "$src" "$m"; then
      [ ! -e "$src/$m/clippy.toml" ] || { echo "$m: on fleet-base, so it inherits the workspace clippy.toml"; bad=1; }
    elif [ "$m" = agent-core ]; then
      [ -f "$src/$m/clippy.toml" ] && [ ! -L "$src/$m/clippy.toml" ] || { echo "$m: holds the lower layer's own file"; bad=1; }
    else
      [ "$(readlink "$src/$m/clippy.toml")" = ../agent-core/clippy.toml ] || { echo "$m: under fleet-base, so it links to agent-core/clippy.toml"; bad=1; }
    fi
  done
  return "$bad"
}

@test "every workspace member lints under its layer's clippy.toml" {
  run misplaced "$ROOT/.local/src"
  assert_success
  assert_output ''
}

@test "the workspace file bans every raw call and environment write, and agent-core's the rename and the writes alone" {
  local p
  for p in std::process::Command::output std::process::Command::status std::process::Command::spawn std::fs::rename std::env::current_exe std::env::set_var std::env::remove_var; do
    grep -qF "path = \"$p\"" "$ROOT/.local/src/clippy.toml" || fail "workspace clippy.toml does not ban $p"
  done
  for p in std::fs::rename std::env::set_var std::env::remove_var; do
    grep -qF "path = \"$p\"" "$ROOT/.local/src/agent-core/clippy.toml" || fail "agent-core/clippy.toml does not ban $p"
  done
  run grep -F 'std::process' "$ROOT/.local/src/agent-core/clippy.toml"
  assert_failure
}

@test "negative control: a member on fleet-base with a clippy.toml of its own, and one under it with none, are named" {
  local src="$BATS_TEST_TMPDIR/src" m
  mkdir -p "$src"
  printf '[workspace]\nmembers = [\n    "agent-core",\n    "fleet-base",\n    "high",\n    "low",\n]\n' >"$src/Cargo.toml"
  for m in agent-core fleet-base high low; do mkdir -p "$src/$m"; printf '[package]\nname = "%s"\n\n[dependencies]\n' "$m" >"$src/$m/Cargo.toml"; done
  printf 'agent-core = { path = "../agent-core" }\n' >>"$src/fleet-base/Cargo.toml"
  printf 'fleet-base = { path = "../fleet-base" }\n' >>"$src/high/Cargo.toml"
  printf 'agent-core = { path = "../agent-core" }\n' >>"$src/low/Cargo.toml"
  : >"$src/agent-core/clippy.toml"
  ln -s ../agent-core/clippy.toml "$src/low/clippy.toml"
  run misplaced "$src"
  assert_success
  ln -s ../agent-core/clippy.toml "$src/high/clippy.toml"
  rm "$src/low/clippy.toml"
  run misplaced "$src"
  assert_failure
  assert_line "high: on fleet-base, so it inherits the workspace clippy.toml"
  assert_line "low: under fleet-base, so it links to agent-core/clippy.toml"
}
