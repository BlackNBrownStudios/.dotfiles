#!/usr/bin/env bash
# deploy-bins.sh <dir> - build every Rust tool a deploy installs, at the release profile a machine's own build has, and
# put the binaries in <dir>. Runs in the test image (main-bins.yml); dotfiles-autopull installs the result.
#
# Two cargo runs for the workspace: fleet's default `front` feature fails hub-core's build when one run selects both
# (.local/src/Cargo.toml), and each run after the first compiles the fleet lib again.
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:?usage: deploy-bins.sh <dir>}
# tests/cargo-ci.env's opt-level 0 is for the fronts only tests run.
unset CARGO_PROFILE_RELEASE_OPT_LEVEL

front=() rest=()
while IFS= read -r m; do
  grep -qx '\[\[bin\]\]' ".local/src/$m/Cargo.toml" || continue
  pkg=$(sed -n '/^\[package\]$/,/^name = /s/^name = "\(.*\)"$/\1/p' ".local/src/$m/Cargo.toml")
  case $m in fleet | notes-cli) front+=(-p "$pkg") ;; *) rest+=(-p "$pkg") ;; esac
done < <(sed -n 's/^ *"\([^"]*\)",$/\1/p' .local/src/Cargo.toml)

cargo build --release --locked --bins --manifest-path .local/src/Cargo.toml "${front[@]}"
cargo build --release --locked --bins --manifest-path .local/src/Cargo.toml "${rest[@]}"
cargo build --release --locked --bins --manifest-path .local/src/timebox/Cargo.toml

mkdir -p "$out"
find .local/src/target/release .local/src/timebox/target/release -maxdepth 1 -type f -perm -u+x ! -name '*.so' -exec cp -t "$out" {} +
# A tool the installer lists and this did not build would keep its old binary on a machine that compiles nothing.
missing=''
while IFS=: read -r name _; do [ -x "$out/$name" ] || missing+=" $name"; done <.local/src/installation_scripts/local-rust-tools.list
[ -z "$missing" ] || { echo "deploy-bins: not built:$missing" >&2; exit 1; }
