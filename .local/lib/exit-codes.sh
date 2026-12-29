# shellcheck shell=bash
# This file is SOURCED, never executed.
#
# exit-codes.sh - the exit codes the fleet tools share, so a caller that tests one reads the name
# and not a copy of the number (sysexits.h).
#
#   EX_TEMPFAIL  75  nothing was done and the same call can be tried again: a lock stayed busy, a
#                    pane or a budget held the call; `wt new` found no free worktree slot
#   EX_CONFIG    78  the tool's own configuration is missing or wrong, so it stops rather than guess
#
# Sourced by agent-queue (LOCK_BUSY), agent-land (QUEUE_BUSY), agent-run (EX_BUDGET, role_die), agent-ask,
# fleet-dispatch, fleet-shepherd, priority.sh and wt (worktree.sh).

EX_TEMPFAIL=75
EX_CONFIG=78
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: dispatch
