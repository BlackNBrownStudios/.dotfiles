#!/usr/bin/env bats
# One state dir, one env name: AGENTCTL_STATE_DIR (agentctl@.service exports it).
#
# The writer (`agentctl`) once read AGENTCTL_STATE while every reader read
# AGENTCTL_STATE_DIR. That is invisible while both are unset, because both default
# to the same path; set one and the writer publishes where no reader looks, and
# both report success. The second name is gone, so these tests pin that the
# writer's file is where the reader looks, and that the retired name moves neither.
# They assert on the FILESYSTEM rather than on a printed path, because the
# contract is the location.
#
# Subprocess-level, throwaway dirs under $BATS_TEST_TMPDIR, no daemon.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic

  # sandbox_init exports AGENTCTL_STATE_DIR; each test sets what it is about, from a clean slate.
  unset AGENTCTL_STATE_DIR

  A="$SANDBOX/state-a"
  B="$SANDBOX/state-b"
  export A B
}

# The two halves go through the real entry points:
#   writer  `agentctl report`  -> <state>/probe/status
#   reader  `proof_report`     -> <state>/probe/last-outcome
# The invariant is that the two files land in the SAME directory.
write_status() { "$AGENTCTL_BIN" report --name probe item=hello; }

write_outcome() {
  # shellcheck source=/dev/null
  ( source "$REPO_ROOT/.local/lib/agent-proof.sh" && proof_report probe WORKED "t" )
}

# Where the pair actually landed, as a set of directories. One entry = agreement.
# NUL-delimited and parenthesised: $SANDBOX contains a space on purpose, and the
# first version of this helper was split by xargs on it -- which is exactly the
# class of bug that space exists to catch.
landed_dirs() {
  find "$SANDBOX" "$HOME/.local/state" \
       \( -name status -o -name last-outcome \) -print0 2>/dev/null \
    | xargs -0 -r -n1 dirname | sort -u
}

# ------------------------------------------------------------------ the invariant

@test "AGENTCTL_STATE_DIR alone: writer and reader use the same directory" {
  export AGENTCTL_STATE_DIR="$A"
  write_status
  write_outcome
  run landed_dirs
  assert_output "$A/probe"
}

# The retired name: a leftover AGENTCTL_STATE in an old unit's environment moves neither half.
@test "AGENTCTL_STATE (retired) is ignored by writer and reader alike" {
  export AGENTCTL_STATE="$A"
  write_status
  write_outcome
  run landed_dirs
  assert_output "$HOME/.local/state/agentctl/probe"
}

@test "neither set: both fall back to the same default under HOME" {
  write_status
  write_outcome
  run landed_dirs
  assert_output "$HOME/.local/state/agentctl/probe"
}

# ------------------------------------------------------------------ negative control
#
# A test that cannot fail is not a test. If write_status silently did nothing --
# a broken stub, a bad path, a refusing binary -- every assertion above would
# still pass, because "the file is not in the wrong place" is also true when the
# file is nowhere. This proves the writer really writes and that the assertions
# above are discriminating between two real directories.
@test "the writer really writes, and only to the directory it was pointed at" {
  export AGENTCTL_STATE_DIR="$A"
  write_status
  assert [ -f "$A/probe/status" ]
  assert [ ! -e "$B/probe/status" ]

  # ...and pointing it elsewhere moves the file, rather than always hitting $A.
  export AGENTCTL_STATE_DIR="$B"
  write_status
  assert [ -f "$B/probe/status" ]
}
