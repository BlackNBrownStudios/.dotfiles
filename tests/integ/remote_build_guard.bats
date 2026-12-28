#!/usr/bin/env bats
# remote-build-guard.py: a cargo or rustc build sent to a fleet worker over ssh is sent to build-run
# (epic ar-1282). Pure command parsing: the roster is a stub and nothing reaches a host.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  HOOKS="$BATS_TEST_DIRNAME/../../.claude/hooks"
  mkdir "$BATS_TEST_TMPDIR/bin"
  cat >"$BATS_TEST_TMPDIR/bin/agent-core" <<'SH'
#!/bin/sh
[ "$*" = "hosts list" ] || exit 2
echo '{"name":"hp-victus","dest":"u@203.0.113.7","port":22}'
echo '{"name":"razer-laptop","dest":"u@203.0.113.8","port":22}'
SH
  chmod +x "$BATS_TEST_TMPDIR/bin/agent-core"
  PATH="$BATS_TEST_TMPDIR/bin:$PATH"
}

at() { jq -nc --arg c "$1" '{tool_name:"Bash", cwd:"/tmp", tool_input:{command:$c}}' | python3 "$HOOKS/${2:-remote-build-guard}.py"; }

denied() { assert_success; assert_output --partial '"deny"'; assert_output --partial 'remote-build-guard:'; }
allowed() { assert_success; assert_output ''; }

@test "the 2026-12-22 builds are denied and the deny names build-run, the build and the host" {
  run at "ssh hp-victus 'cd ~/.worktrees/x && nice -n 19 cargo test --lib'"
  denied
  assert_output --partial '`cargo test` on hp-victus'
  assert_output --partial '/.local/bin/build-run cargo test'
  run at "ssh hp-victus 'systemd-run --user --unit p225-test -p MemoryMax=3G --wait bash -lc \"cd x; cargo test\"'"
  denied
}

@test "every way to send a build to a worker is denied" {
  local c
  for c in "ssh hp-victus cargo build" "ssh u@203.0.113.7 cargo b" "ssh hp-victus-lan cargo t" \
    "ssh -p 22 -o BatchMode=yes hp-victus 'cargo +nightly check'" "timeout 600 ssh hp-victus cargo test" \
    "ssh hp-victus 'CARGO_BUILD_JOBS=2 cargo --color never clippy'" "ssh hp-victus '~/.cargo/bin/cargo run'" \
    "ssh hp-victus 'timeout -k 5 10m cargo bench'" "ssh hp-victus 'env A=1 rustc -O a.rs'" \
    "ssh hp-victus 'ionice -c 3 nice sh -c \"cargo test\"'" "ssh hp-victus 'systemd-run --user --scope cargo test'" \
    "fleet-host-run hp-victus cargo test" "fleet-host-run razer-laptop bash -c 'cd x && cargo test'" \
    "ssh otherhost 'ssh hp-victus cargo test'" "ssh hp-victus 'build-run cargo build; cargo test'" \
    "ssh hp-victus -- cargo test" "ssh hp-victus -p 22 cargo test" "ssh -- hp-victus cargo test" \
    "ssh hp-victus 'if cargo build; then echo ok; fi'" "ssh hp-victus 'while ! cargo test; do :; done'" \
    "if ssh hp-victus cargo test; then echo ok; fi" "until ssh hp-victus cargo test; do :; done"; do
    run at "$c"
    denied
  done
}

@test "cargo run is sent to a build under build-run, then the binary outside it, so a server never holds the slot" {
  run at "ssh hp-victus 'cargo run --bin server'"
  denied
  assert_output --partial '`cargo run` on hp-victus'
  assert_output --partial '/.local/bin/build-run cargo build'
  assert_output --partial 'start the built binary without build-run'
}

@test "build-run, reads, local builds and other hosts pass (negative control)" {
  local c
  for c in "ssh hp-victus 'cd x && ~/.local/bin/build-run cargo test'" "fleet-host-run hp-victus build-run cargo test" \
    "ssh hp-victus uptime" "ssh hp-victus" "ssh hp-victus -p 22" "ssh hp-victus -- uptime" "ssh hp-victus 'cargo --version; rustc -vV; cargo metadata'" \
    "ssh hp-victus 'ps aux | grep cargo build'" "ssh hp-victus 'nice grep cargo build'" "cargo test" \
    "nice cargo build" "ssh otherhost cargo test" "rg 'ssh hp-victus cargo test' docs" \
    "git commit -m 'ssh hp-victus cargo test'"; do
    run at "$c"
    allowed
  done
}

@test "with no roster to read the build passes: the guard fails open" {
  printf '#!/bin/sh\nexit 127\n' >"$BATS_TEST_TMPDIR/bin/agent-core"
  run at "ssh hp-victus cargo test"
  allowed
}

@test "walker-guards.py runs it with the others" {
  run at "ssh hp-victus cargo test" walker-guards
  denied
}
