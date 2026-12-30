#!/usr/bin/env bash
# Emit the list of Rust crates cargo should be run in, one per line.
#
# Sibling of lint-files.sh, and the same single-source-of-truth argument: both
# `make -C tests test-rust` and the CI rust job read this, so the two cannot drift.
#
# Selection is by `git ls-files`, which means target/ is excluded for free (gitignored)
# and a newly added crate is picked up with no edit here.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.." || exit 1

# Fail LOUDLY when git cannot answer, instead of emitting an empty list -- same failure
# mode lint-files.sh documents: from a git worktree inside the container, `.git` is a file
# pointing outside the bind mount, `git ls-files` fails, and every crate silently
# disappears. A gate that checked nothing must not report success.
git rev-parse --git-dir >/dev/null 2>&1 || {
  echo "rust-crates: not a usable git repository from $PWD" >&2
  echo "  (in a container, a git worktree needs its parent .git dir mounted too)" >&2
  exit 1
}

# The dotfiles workspace (.local/src/Cargo.toml, ar-10965) is no crate: each member is picked on its own,
# so a hub-tui change does not pick fleet. The picked members share one `cargo test` (cargo_runs in
# tests/rust.sh, ar-11425, names the few that run alone); clippy and fmt still take each member alone. Its own Cargo.toml and Cargo.lock reach every
# member through tests/rust-inputs.txt.
git ls-files '*Cargo.toml' | grep -vxF .local/src/Cargo.toml | sed 's#/Cargo.toml$##' | sort
