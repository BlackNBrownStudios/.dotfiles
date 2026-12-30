#!/usr/bin/env bats
# The harness testing itself. Every other file here trusts sandbox_init to have detached
# from the real machine; nothing asserted that it had.
#
# It had not. From 2026-07-26 to 08-09 this suite wrote fixtures into LIVE agentctl state
# on every headless Stop, because rewriting $HOME is not enough: agentctl@.service exports
# an absolute state dir (systemd expands %h at unit-load time) and AGENTCTL_NAME, and
# `agentctl` prefers those over the $HOME fallback the sandbox relies on. The assertions
# read the sandbox while the forked real binary wrote production, so the suite passed from
# a terminal and corrupted state from inside a runner -- which is why it was never
# reproduced locally for two weeks.
#
# These tests pin the detachment itself. They are cheap and they are the control on every
# other file in the suite.

# runner_exports -> the names a fleet-shepherd pass writes into its .pass.sh (launch.rs: its
# CARRIED list and its `export X=` lines) and agentctl-run (run/mod.rs, run/agent.rs) exports for its agent. Read from the
# launchers, so a name added there is checked here without a second list. PATH is kept and
# AGENTCTL_STATE_DIR re-pointed into the sandbox, so neither is a leak.
runner_exports() {
  local root="${BATS_TEST_DIRNAME}/../.."
  {
    local launch="$root/.local/src/fleet/src/shepherd/launch.rs"
    awk '/^const CARRIED/ {l = 1; next} l && /^\];/ {exit} l' "$launch" | tr -d ' ",'
    grep -oE '"export [A-Z_]+=' "$launch" | grep -oE '[A-Z_]+=$' | tr -d =
    # the AGENT*/ROUTE* names the Rust agentctl-run sets for its harness and agent (run/mod.rs set(), agent.rs export())
    grep -hoE '(set|set_var)\("[A-Z_]+"|^ *\("[A-Z_]+", ' "$root"/.local/src/fleet/src/run/*.rs |
      grep -oE '[A-Z][A-Z_]+' | grep -E '^(AGENT|ROUTE)'
  } | tr ' ' '\n' | grep -E '^[A-Z][A-Z_]+$' | grep -vxE 'PATH|AGENTCTL_STATE_DIR' | sort -u
}

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'

  # An inherited agentctl identity, exactly as a runner unit would present it. Set BEFORE
  # sandbox_init so the test observes what init does about it.
  export LEAK_DIR="${BATS_TEST_TMPDIR}/inherited-state"
  mkdir -p "$LEAK_DIR"
  export AGENTCTL_STATE_DIR="$LEAK_DIR"
  export AGENTCTL_NAME=inherited-runner
  # A Claude session exports this to every tool subprocess, the Stop-hook suite included.
  export NTFY_URL=http://127.0.0.1:9/inherited-topic
  # A dispatched run (agentctl-run) carries this; a suite run from inside one would read it as its own.
  export AGENTCTL_MODEL=inherited-model
  export NO_COLOR=1 PANEL_NO_COLOR=1
  # Everything a fleet-shepherd pass and agentctl-run export, as a suite run from one inherits it,
  # plus the Claude session's own account dir.
  local v
  for v in $(runner_exports) CLAUDE_CONFIG_DIR LANE; do [ -n "${!v+x}" ] || export "$v=inherited-$v"; done

  load '../helpers/sandbox'
  sandbox_init basic
}

@test "sandbox_init detaches from an inherited agentctl identity" {
  [ "${AGENTCTL_STATE_DIR:-}" != "$LEAK_DIR" ]
  [ -z "${AGENTCTL_NAME:-}" ]
}

# agent_run_route.bats and agent_run_codex.bats expect the model to come from the conf or the
# route, which an inherited AGENTCTL_MODEL outranks.
@test "sandbox_init detaches from an inherited AGENTCTL_MODEL" {
  [ -z "${AGENTCTL_MODEL:-}" ]
}

# A shepherd pass runs the Stop-hook suite with its lane, account and state paths exported, and a
# Claude session with its CLAUDE_CONFIG_DIR, and a runner unit with its conf (LANE); each one turned unrelated suites red.
@test "sandbox_init detaches from every name a shepherd pass or agentctl-run exports" {
  local v left=()
  for v in $(runner_exports) CLAUDE_CONFIG_DIR LANE; do [ -z "${!v+x}" ] || left+=("$v"); done
  assert_equal "${left[*]}" ""
}

@test "runner_exports reads the launchers, not an empty list" {
  run runner_exports
  assert_line MODEL
  assert_line FLEET_SHEPHERD_HOLDER
  assert_line AGENTCTL_ACCOUNT
  assert_line AGENT_CALL_CONTEXT
}

# panel_lib.bats and questions_panel.bats assert on colour escapes, which either
# switch blanks.
@test "sandbox_init detaches from an inherited NO_COLOR and PANEL_NO_COLOR" {
  [ -z "${NO_COLOR+x}" ]
  [ -z "${PANEL_NO_COLOR+x}" ]
}

# The one that matters. The env assertions above would pass against a sandbox that merely
# re-exported the variables somewhere harmless; this drives the REAL binary down the same
# path the leak took and proves where the bytes land.
@test "agentctl report writes inside the sandbox, never an inherited AGENTCTL_STATE_DIR" {
  run "$AGENTCTL_BIN" report --name probe state=ok project=fixture item='fixture row'
  assert_success

  [ -f "$AGENTCTL_STATE_DIR/probe/status" ]
  run cat "$AGENTCTL_STATE_DIR/probe/status"
  assert_output --partial 'project=fixture'

  # Nothing at all may appear under the inherited path.
  run bash -c 'ls -A "$LEAK_DIR"'
  assert_output ''
}

# AGENTCTL_NAME is the worse half of the leak and deserves its own assertion: fleet-shepherd
# publishes under `${AGENTCTL_NAME:-shepherd}`, so an inherited name lands fixture values
# on the SUPERVISING runner's own row, and the fleet view renders them as real. A default of
# `shepherd` is correct here; `inherited-runner` would mean the identity survived.
@test "an unset AGENTCTL_NAME falls back to the subject's own default, not the runner's" {
  run bash -c 'printf "%s" "${AGENTCTL_NAME:-shepherd}"'
  assert_output 'shepherd'
}

# From 2026-10-28 every Stop-hook run paged the human's phone: wave_roll_outcome.bats drives a
# roll that fails, the subject calls agent-notify by name, the real one was next on PATH, and
# NTFY_URL was inherited. Either half alone sends the page, so both are pinned.
@test "sandbox_init detaches from an inherited NTFY_URL" {
  [ -z "${NTFY_URL:-}" ]
}

@test "agent-notify resolves to the sandbox stub and records, never the real script" {
  [ "$(command -v agent-notify)" = "$SANDBOX/bin/agent-notify" ]
  run agent-notify -p high -t probe 'fixture page'
  assert_success
  assert_called 'agent-notify -p high -t probe fixture page'
}

# A Rust-whole tool keeps a folder of docs (agent-queue: docs/, migrate/), and a per-test copy of its front
# filled a 163-test shard's 1 GB tmpfs /tmp (#6631): its front is the run's one copy, hard linked.
@test "sandbox_split_tool lays a Rust-whole tool's front as the run's one copy, even with a docs folder" {
  [ -x "$REPO_ROOT/.local/src/target/release/agent-queue" ] || skip "the Rust fronts are not built"
  [ -d "$REPO_ROOT/.local/src/agent-queue" ] && [ ! -e "$REPO_ROOT/.local/src/agent-queue/agent-queue" ]
  sandbox_split_tool agent-queue
  [ "$(stat -c %h "$SANDBOX/src/target/release/agent-queue")" -gt 1 ]
}

# sandbox_split_tool copied a crate's git-ignored cargo target/ (agent-core's, about 240 MB) into every
# test's sandbox, and one bats run filled the 8 GB /tmp tmpfs (2026-12-20, ar-10898).
@test "sandbox_split_tool copies a tool's folder without its cargo target/" {
  local root="$BATS_TEST_TMPDIR/repo"
  mkdir -p "$root/.local/src/faketool/src" "$root/.local/src/faketool/target/release" "$root/.local/bin"
  printf '#!/bin/sh\n' > "$root/.local/src/faketool/faketool"
  : > "$root/.local/src/faketool/src/lib.rs"
  : > "$root/.local/src/faketool/target/release/faketool"
  REPO_ROOT="$root" sandbox_split_tool faketool
  [ -f "$SANDBOX/src/faketool/faketool" ]
  [ -f "$SANDBOX/src/faketool/src/lib.rs" ]
  [ ! -e "$SANDBOX/src/faketool/target" ]
}

# bats keeps every test's directory in the 1g /tmp until the run ends: a per-test copy of agent-queue's Rust
# front (its folder kept docs/ and migrate/, so it took the cp branch) and agent-core's crate source added up
# to a full /tmp in unit shards (runs 50716929381, 50714840571; ar-10898 follow-up). A front is one hard
# link of a per-run master; a folder with no bash entry is not copied.
@test "sandbox_split_tool and sandbox_stubs put under 256 KB of their own files in a sandbox" {
  local root="$BATS_TEST_TMPDIR/repo" t
  mkdir -p "$root/.local/bin" "$root/.local/src/target/release" "$root/.local/src/faq/docs" "$root/.local/src/faq/migrate" "$root/.local/src/agent-core/src"
  for t in faq agent-ask agent-core; do
    truncate -s 5M "$root/.local/src/target/release/$t"
    chmod +x "$root/.local/src/target/release/$t"
    ln -s "../src/target/release/$t" "$root/.local/bin/$t"
  done
  : > "$root/.local/src/faq/docs/contract.md"
  truncate -s 512K "$root/.local/src/faq/migrate/001.sql" "$root/.local/src/agent-core/src/lib.rs"
  : > "$root/.local/src/agent-core/Cargo.toml"
  (
    SANDBOX="$BATS_TEST_TMPDIR/fresh" REPO_ROOT=$root BATS_RUN_TMPDIR="$BATS_TEST_TMPDIR/run"   # its own masters, not the run's real ones
    mkdir -p "$SANDBOX/bin" "$BATS_RUN_TMPDIR"
    sandbox_stubs
    sandbox_split_tool faq
    [ ! -e "$SANDBOX/src/faq" ]
    [ ! -e "$SANDBOX/src/agent-core" ]
    [ "$SANDBOX/src/target/release/faq" -ef "$BATS_RUN_TMPDIR/front-faq" ]
    grep -q "exec \"$SANDBOX/src/target/release/faq\"" "$SANDBOX/bin/faq"
    own=$(find "$SANDBOX" -type f -links 1 -printf '%s\n' | awk '{s += $1} END {print s + 0}')
    echo "files owned only by the sandbox: $own bytes"
    [ "$own" -lt 262144 ]
  )
}
