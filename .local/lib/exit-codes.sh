# shellcheck shell=bash
# This file is SOURCED, never executed.
#
# exit-codes.sh - the exit codes the fleet tools share, so a caller that tests one reads the name
# and not a copy of the number (sysexits.h).
#
#   EX_TEMPFAIL  75  nothing was done and the same call can be tried again: a lock stayed busy, a
#                    pane or a budget held the call; `wt new` found no free worktree slot
#   EX_BUDGET    75  EX_TEMPFAIL, read as a budget stop: a named model call over its day or hour cap
#                    was not made (agentctl-run, budget.rs)
#   EX_CAPPED    76  a model call stopped at its per-call cap (agentctl-run, calls.rs); a batching
#                    caller halves its next batch
#   EX_CONFIG    78  the tool's own configuration is missing or wrong, so it stops rather than guess
#
# Sourced by agent-queue (LOCK_BUSY), agent-land (QUEUE_BUSY), agentctl-inbox-triage and
# agentctl-inbox-plan (EX_BUDGET, EX_CAPPED), agent-ask, fleet-dispatch (EX_BUDGET), fleet-shepherd,
# priority.sh and wt (worktree.sh).

EX_TEMPFAIL=75
# shellcheck disable=SC2034 # read by the scripts that source this
EX_BUDGET=$EX_TEMPFAIL
EX_CAPPED=76
EX_CONFIG=78
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: dispatch
