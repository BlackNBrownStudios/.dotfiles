# shellcheck shell=bash
# This file is SOURCED, never executed.
#
# human-ask.sh - the one home of "did the human ask for this", read by agent-queue and fleet-dispatch.
#
# Two questions, never mixed:
#   the caller   who is adding right now: headless_run, hand_caller, human_at_hand (shell, from the environment)
#   the item     whose work this is: HUMAN_ASK_JQ's defs for jq (dispatch's pass order, floors and caps) and
#                human_work for shell (agent-queue's cancel guard). requested_tag and the jq `requested` def
#                are one test written twice; tests/unit/human_ask.bats pins the two to one truth table.
#
# The item questions, in jq (every def reads one queue item):
#   human_from      `from` is the human, which is also the default of an item with none
#   human_ask       the item came from a #requested row whose words are the human's: dispatch copies the tag
#                   onto it and stamps `asker:` at promote from notes' ingest record (asker_map). An
#                   `asker: agent` item's #requested came from an agent: a session's `--want human` follow-up,
#                   the outbox, an ask sweep. notes puts #requested on every `--want`, so on 2026-11-23 the 75%
#                   fleet share passed its 30% cap on a session's leftovers (plan fleet-product-work-first P3).
#                   No asker (a row the record does not reach, or an item from before it) keeps the tag's word.
#   human_urgent_item  an urgent item the human queued
#   human_plan_item    a phase of a plan the human queued (agent-queue admits no machine filer's plan as approved)
#   human_work      (shell only) the work the human asked for, as agent-queue's cancel guard protects it: from
#                   human, or any #requested row, the asker not read. Wider than human_ask on purpose: a guard
#                   errs toward keeping the work, a priority rule toward not promoting an agent's follow-up. It
#                   reads an item with no `from` as not the human's, where human_from reads it as the human's.
#   fresh_ask($now; $h)  a human_ask whose row was asked in the last $h hours: `asked:` is the row's own created
#                   date (the board feed's `since`), stamped at promote, so its asked day ends inside the window.
#                   Not `queued`: the requested floor promotes week-old rows, which would read as asked today.
#                   Not `from: human`: that is agent-queue's default for an add with no --from, so a session's
#                   own follow-ups carry it too (all 21 fresh ones, 2026-11-18). Not a bare #requested either:
#                   an agent's `--want` stamps it too. An item with no `asked:` is no fresh ask.
#
# The caller questions need two functions of the sourcing script: find_item and fm_get (agent-queue's).

# shellcheck disable=SC2016
HUMAN_ASK_JQ='def requested: ((" " + (.tags // "") + " ") | test(" #?requested "));
def human_from: (.from // "human") == "human";
def human_ask: requested and (.asker // "") != "agent";
def human_urgent_item: .priority == "urgent" and human_from;
def human_plan_item: (.plan // "") != "" and human_from;
def fresh_ask($now; $h): ((.asked // "") | try ("\(.)T00:00:00Z" | fromdateiso8601) catch null) as $t
  | $h > 0 and $t != null and ($t + 86400) > ($now - $h * 3600) and human_ask;'

# requested_tag <tags> -> whether the item came from a row the human asked for (#requested; dispatch
# copies it onto the item as `requested`).
requested_tag() { [[ " $1 " == *" requested "* || " $1 " == *" #requested "* ]]; }

# human_work <from> <tags> -> whether the human asked for this work: added --from human, or a #requested row.
human_work() { [ "$1" = human ] || requested_tag "$2"; }

# headless_run -- the caller runs under a headless Claude run: Claude sets CLAUDE_CODE_ENTRYPOINT to sdk-cli for
# `claude -p` (every agentctl runner and private launch) and sdk-* for an SDK host, and to cli in a session
# with a pane. No human sits at one, so what it adds is an agent's, with or without a queue item (ar-3887).
headless_run() { [[ "${CLAUDE_CODE_ENTRYPOINT:-}" == sdk-* ]]; }

# hand_caller <from> <from_given> -> true for the human: no --from but `human`, not a headless Claude run,
# and no queue item, or one whose session the human opened (origin hand or resume). A finished or
# unknown item is an agent's.
hand_caller() {
  [ -z "$2" ] || [ "$1" = human ] || return 1
  ! headless_run || return 1
  [ -n "${AGENT_QUEUE_ITEM:-}" ] || return 0
  local f; f="$(find_item "$AGENT_QUEUE_ITEM")"
  [ -n "$f" ] || return 1
  case "$(fm_get "$f" origin)" in hand | resume) return 0 ;; esac
  return 1
}

# human_at_hand <from> -- the human filed this, by hand or through a session they sit in: from human,
# no dispatched session's $AGENT_QUEUE_ITEM (a hand_caller whose item is the human's own session is not
# at hand), and not a headless run. A hand start skips the load and run-unit gates, so a machine
# filer, or an unattended session that took the default from, waits for a dispatch pass.
human_at_hand() { [ "$1" = human ] && [ -z "${AGENT_QUEUE_ITEM:-}" ] && ! headless_run; }

# human_session -- the caller is an interactive Claude session (a headless `claude -p` sets another entrypoint).
human_session() { [ "${CLAUDE_CODE_ENTRYPOINT:-}" = cli ]; }
