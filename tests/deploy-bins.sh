#!/usr/bin/env bash
# deploy-bins.sh - build every Rust tool a deploy installs, at the release profile a machine's own build has. Runs in the
# test image (main-bins.yml), and dotfiles-autopull installs the result.
#
#   deploy-bins.sh build front|rest <dir>   build that half and put its binaries in <dir>
#   deploy-bins.sh check <dir>              fail, naming it, when a tool the installer lists is not in <dir>
#
# Two halves: fleet's default `front` feature fails hub-core's build when one cargo run selects both
# (.local/src/Cargo.toml), so the fleet lib compiles twice either way, and main-bins.yml runs them side by side.
set -euo pipefail
cd "$(dirname "$0")/.."

build_half() {
  local half=$1 out=$2 m pkg mine pkgs=()
  # tests/cargo-ci.env's opt-level 0 is for the fronts only tests run.
  unset CARGO_PROFILE_RELEASE_OPT_LEVEL
  while IFS= read -r m; do
    grep -qx '\[\[bin\]\]' ".local/src/$m/Cargo.toml" || continue
    case $m in fleet | notes-cli) mine=front ;; *) mine=rest ;; esac
    [ "$mine" = "$half" ] || continue
    pkg=$(sed -n '/^\[package\]$/,/^name = /s/^name = "\(.*\)"$/\1/p' ".local/src/$m/Cargo.toml")
    pkgs+=(-p "$pkg")
  done < <(sed -n 's/^ *"\([^"]*\)",$/\1/p' .local/src/Cargo.toml)
  cargo build --release --locked --bins --manifest-path .local/src/Cargo.toml "${pkgs[@]}"
  [ "$half" != rest ] || cargo build --release --locked --bins --manifest-path .local/src/timebox/Cargo.toml
  mkdir -p "$out"
  for m in .local/src/target/release .local/src/timebox/target/release; do
    [ ! -d "$m" ] || find "$m" -maxdepth 1 -type f -perm -u+x ! -name '*.so' -exec cp -t "$out" {} +
  done
}

# A tool this build lacks would keep its old binary on a machine that compiles nothing.
check_tools() {
  local name missing=''
  while IFS=: read -r name _; do [ -f "$1/$name" ] || missing+=" $name"; done <.local/src/installation_scripts/local-rust-tools.list
  while IFS= read -r name; do [ -f "$1/$name" ] || missing+=" $name"; done < <(sed -n '/^\[\[bin\]\]$/,/^name = /s/^name = "\(.*\)"$/\1/p' .local/src/{fleet,notes-cli}/Cargo.toml)
  [ -z "$missing" ] || { echo "deploy-bins: not built:$missing" >&2; return 1; }
}

case ${1:-} in
  build) build_half "${2:?front or rest}" "${3:?a dir}" ;;
  check) check_tools "${2:?a dir}" ;;
  *) echo 'usage: deploy-bins.sh build front|rest <dir> | check <dir>' >&2; exit 2 ;;
esac
