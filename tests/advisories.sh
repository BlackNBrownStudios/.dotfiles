#!/usr/bin/env bash
# No Rust compilation: cargo-deny reads the locked dependency graph and the current RustSec database.
set -euo pipefail
cd "$(dirname "$0")/.."
case "${1:-}" in
  '') exec cargo deny --manifest-path .local/src/Cargo.toml --locked --all-features check advisories ;;
  --self-test)
    dir=$(mktemp -d)
    trap 'rm -rf "$dir"' EXIT
    log=$dir/log
    for f in Cargo.toml Cargo.lock; do cp "tests/fixtures/advisories/$f.in" "$dir/$f"; done
    : >"$dir/lib.rs"
    rc=0
    cargo deny --manifest-path "$dir/Cargo.toml" --locked check advisories >"$log" 2>&1 || rc=$?
    cat "$log"
    if [ "$rc" -eq 0 ] || ! grep -Fq 'RUSTSEC-2021-0003' "$log"; then
      echo 'advisories: expected smallvec 0.6.13 to fail with RUSTSEC-2021-0003' >&2
      exit 1
    fi
    ;;
  *) echo 'usage: tests/advisories.sh [--self-test]' >&2; exit 2 ;;
esac
