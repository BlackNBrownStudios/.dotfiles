#!/usr/bin/env bats
# remote-build-guard.py: a session compiles no Rust that its repo's pull request CI compiles (2026-12-30); elsewhere a cargo or rustc build sent to a fleet worker over ssh, or run here on a host whose
# user slice is capped, is sent to agent-core build run (epic ar-1282, ar-11404). Pure command parsing: the roster and
# the cgroup tree are stubs and nothing reaches a host.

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
  # this host's slice has no limit unless a test sets one, so the runner's own cgroup never decides a case
  export BUILD_CGROUP="$BATS_TEST_TMPDIR/cg"
  mkdir -p "$BUILD_CGROUP/user.slice/user-$(id -u).slice"
  echo max >"$BUILD_CGROUP/user.slice/user-$(id -u).slice/memory.max"
  echo max >"$BUILD_CGROUP/memory.max"
}

capped() { echo 21474836480 >"$BUILD_CGROUP/user.slice/user-$(id -u).slice/memory.max"; }

at() { jq -nc --arg c "$1" --arg d "${CWD:-/tmp}" '{tool_name:"Bash", cwd:$d, tool_input:{command:$c}}' | python3 "$HOOKS/${2:-remote-build-guard}.py"; }

denied() { assert_success; assert_output --partial '"deny"'; assert_output --partial 'remote-build-guard:'; }
allowed() { assert_success; assert_output ''; }

@test "the 2026-12-22 builds are denied and the deny names agent-core build run, the build and the host" {
  run at "ssh hp-victus 'cd ~/.worktrees/x && nice -n 19 cargo test --lib'"
  denied
  assert_output --partial '`cargo test` on hp-victus'
  assert_output --partial 'agent-core build run -- cargo test'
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
    "ssh otherhost 'ssh hp-victus cargo test'" "ssh hp-victus 'agent-core build run -- cargo build; cargo test'" \
    "ssh hp-victus -- cargo test" "ssh hp-victus -p 22 cargo test" "ssh -- hp-victus cargo test" \
    "ssh hp-victus 'if cargo build; then echo ok; fi'" "ssh hp-victus 'while ! cargo test; do :; done'" \
    "if ssh hp-victus cargo test; then echo ok; fi" "until ssh hp-victus cargo test; do :; done" \
    "agent-core build run -- ssh hp-victus 'cd ~/x/.local/src && cargo test -q -p fleet --lib'" \
    "agent-core build run -- nice ssh hp-victus cargo test" "agent-core build run -- fleet-host-run hp-victus cargo test"; do
    run at "$c"
    denied
  done
}

@test "cargo run is sent to a build under agent-core build run, then the binary outside it, so a server never holds the slot" {
  run at "ssh hp-victus 'cargo run --bin server'"
  denied
  assert_output --partial '`cargo run` on hp-victus'
  assert_output --partial 'agent-core build run -- cargo build'
  assert_output --partial 'start the built binary without `agent-core build run`'
}

@test "agent-core build run, reads, local builds on a host with no slice limit and other hosts pass (negative control)" {
  local c
  for c in "ssh hp-victus 'cd x && agent-core build run -- cargo test'" "fleet-host-run hp-victus agent-core build run -- cargo test" \
    "ssh hp-victus uptime" "ssh hp-victus" "ssh hp-victus -p 22" "ssh hp-victus -- uptime" "ssh hp-victus 'cargo --version; rustc -vV; cargo metadata'" \
    "ssh hp-victus 'ps aux | grep cargo build'" "ssh hp-victus 'nice grep cargo build'" "cargo test" \
    "nice cargo build" "ssh otherhost cargo test" "rg 'ssh hp-victus cargo test' docs" \
    "git commit -m 'ssh hp-victus cargo test'"; do
    run at "$c"
    allowed
  done
}

@test "the 2026-12-29 local builds on a capped slice are denied and the deny names agent-core build run and the cap" {
  capped
  run at "cd ~/.worktrees/dotfiles-agent-1/.local/src; timeout 590 cargo check -p hub-core 2>&1 | tail -40"
  denied
  assert_output --partial '`cargo check` here'
  assert_output --partial 'capped at 20 GiB'
  assert_output --partial 'agent-core build run -- cargo check'
  local c
  for c in "cargo test" "nice cargo build" "CARGO_BUILD_JOBS=2 cargo clippy" "bash -c 'cd x && cargo t'" "rustc -O a.rs" \
    "cargo fix --allow-dirty" "cargo package" "cargo publish --dry-run" "cargo rustdoc --open" \
    "cargo metadata >/dev/null && cargo test"; do
    run at "$c"
    denied
  done
  run at "cargo run --bin server"
  denied
  assert_output --partial 'agent-core build run -- cargo build'
  assert_output --partial 'start the built binary without `agent-core build run`'
}

@test "build run with no -- is still unwrapped, and --idle, which takes no turn or cap, is no wrap (code review, ar-12986)" {
  run at "agent-core build run ssh hp-victus 'agent-core build run --idle -- cargo test'"
  denied
  assert_output --partial 'hp-victus'
  capped
  local c
  for c in "agent-core build run --idle -- cargo build --release" "agent-core build run --idle cargo check" "nice agent-core build run --idle --quiet -- cargo test"; do
    run at "$c"
    denied
    assert_output --partial 'capped at 20 GiB'
  done
  for c in "agent-core build run --need release --cap 590 cargo build" "agent-core build run --idle -- agent-core autopull"; do
    run at "$c"
    allowed
  done
}

@test "a container's own limit counts when the user slice has none" {
  echo 6442450944 >"$BUILD_CGROUP/memory.max"
  run at "cargo test"
  denied
  assert_output --partial 'capped at 6 GiB'
}

@test "on a capped slice agent-core build run and reads pass (negative control)" {
  capped
  local c
  for c in "cd x && agent-core build run -- cargo test" "timeout 590 agent-core build run -- cargo check -p hub-core" \
    "cargo --version; rustc -vV; cargo metadata" "cargo fmt --check" "rg 'cargo test' docs" "git commit -m 'cargo test'"; do
    run at "$c"
    allowed
  done
}

# ci_checkout: a checkout whose pull request workflow runs cargo, at $CI
ci_checkout() {
  CI="$BATS_TEST_TMPDIR/ci"
  mkdir -p "$CI/.git" "$CI/.github/workflows" "$CI/src/deep"
  printf 'on:\n  pull_request:\njobs:\n  rust:\n    steps:\n      - run: cargo test\n' >"$CI/.github/workflows/tests.yml"
}

@test "the 2026-12-30 builds are denied where CI compiles them, filtered or under agent-core build run too, and the deny sends them to the PR" {
  ci_checkout
  run at "cd $CI/src/deep && timeout 590 cargo clippy -p fleet --all-targets -- -D warnings"
  denied
  assert_output --partial '`cargo clippy`'
  assert_output --partial 'open the PR'
  refute_output --partial 'Put `agent-core build run --`'
  local c
  for c in "cargo check --tests" "nice cargo build --release -p fleet" "cargo test -p fleet --lib store_sync::" "cargo test --no-run" \
    "cargo fix --lib" "cargo package" "cargo run --bin x" "cargo nextest run a" "agent-core build run -- cargo test a" "timeout 590 agent-core build run -- cargo check" \
    "bash -c 'cargo t'" "ssh hp-victus 'cd $CI/src && agent-core build run -- cargo test'" \
    "cargo install --path ." "cargo install --path=." 'cd "$WT" && cargo test' 'cd "$(git rev-parse --show-toplevel)" && cargo clippy' \
    "agent-core build run -- nice cargo test" "agent-core build run -- timeout 600 cargo clippy" "agent-core build run -- env A=1 cargo test" "agent-core build run -- bash -c 'cargo test'" \
    "agent-core build run cargo clippy -p fleet" "agent-core build run --need test --wait 60 cargo test" "agent-core build run --idle -- cargo build"; do
    CWD="$CI/src" run at "$c"
    denied
    assert_output --partial 'open the PR'
  done
  run at "cargo test --manifest-path $CI/src/Cargo.toml"
  denied
  run at "cargo install --path $CI/src"
  denied
}

@test "in such a checkout fmt, reads and a tool install pass, and so does a build where no pull request runs cargo (negative control)" {
  ci_checkout
  local c
  for c in "cargo fmt" "cargo fmt --check" "cargo metadata" "cargo add fixedbitset" "cargo clippy-driver-x" "cargo install ripgrep" "rg 'cargo test' ." \
    "git commit -m 'cargo test'" "cd /tmp && cargo test" "cargo install --path /tmp/tool" \
    "ssh otherhost 'cd /srv/other && cargo build'" "ssh otherhost 'cd $CI && cargo build'"; do
    CWD="$CI/src" run at "$c"
    allowed
  done
  # a comment or a step that names pull_request is no trigger
  printf 'on: # no pull_request trigger\n  push:\njobs: {a: {if: "github.event_name != pull_request", steps: [{run: cargo build}]}}\n' >"$CI/.github/workflows/tests.yml"
  CWD="$CI/src" run at "cargo test"
  allowed
  printf 'on: push\njobs: {a: {steps: [{run: cargo build}]}}\n' >"$CI/.github/workflows/tests.yml"
  CWD="$CI/src" run at "cargo test"
  allowed
}

@test "this repo's own pull request CI is seen, so its crates are covered" {
  CWD="$BATS_TEST_DIRNAME" run at "cargo check"
  denied
  assert_output --partial 'open the PR'
}

@test "a directory the guard cannot read still meets the capped slice's rule" {
  capped
  run at 'cd "$WT" && cargo test'
  denied
  assert_output --partial 'agent-core build run -- cargo test'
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

@test "the guard's list of agent-core build run options that take a value is the one its parse reads (ar-12986)" {
  local rust guard
  rust=$(awk '/^fn parse\(/ { on = 1 } on && /^}/ { exit } on' "$BATS_TEST_DIRNAME/../../.local/src/fleet/src/core_cli/build.rs" |
    awk '/^ *"--[a-z]+" => / { name = $1 } /val\(&mut it, a\)/ { print name }' | tr -d '"' | sort)
  guard=$(grep '^BUILD_RUN_ARG = ' "$HOOKS/remote-build-guard.py" | grep -oE -- '--[a-z]+' | sort)
  [ -n "$rust" ] || fail 'read no option from build.rs'
  assert_equal "$guard" "$rust"
}
