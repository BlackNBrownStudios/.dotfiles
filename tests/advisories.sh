#!/usr/bin/env bash
# No Rust compilation: cargo-deny reads the locked dependency graph and the current RustSec database.
set -euo pipefail
cd "$(dirname "$0")/.."
case "${1:-}" in
  '') exec cargo deny --manifest-path .local/src/Cargo.toml --locked --all-features check advisories ;;
  --self-test)
    log=$(mktemp)
    trap 'rm -f "$log"' EXIT
    rc=0
    cargo deny --manifest-path tests/fixtures/advisories/Cargo.toml --locked check advisories >"$log" 2>&1 || rc=$?
    cat "$log"
    if [ "$rc" -eq 0 ] || ! grep -Fq 'RUSTSEC-2021-0003' "$log"; then
      echo 'advisories: expected smallvec 0.6.13 to fail with RUSTSEC-2021-0003' >&2
      exit 1
    fi
    ;;
  *) echo 'usage: tests/advisories.sh [--self-test]' >&2; exit 2 ;;
esac
