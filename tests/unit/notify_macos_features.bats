#!/usr/bin/env bats
# On macOS notify compiles its fsevent backend unless `macos_kqueue` is on, and that backend needs the
# crates only the default `macos_fsevent` feature pulls in. `default-features = false` on notify built
# on Linux and failed on the mac-mini with E0432, no external crate objc2_core_foundation (ar-12103).

bats_require_minimum_version 1.5.0

load '../vendor/bats-support/load'
load '../vendor/bats-assert/load'

@test "no crate turns notify's default features off" {
  run grep -rnE --exclude-dir=target --include=Cargo.toml '^notify[[:space:]]*=.*default[-_]features *= *false|^\[dependencies\.notify\]' "$BATS_TEST_DIRNAME/../../.local/src"
  assert_failure 1
}
