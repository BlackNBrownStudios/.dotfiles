#!/usr/bin/env bash
# plan-approved.sh - PostToolUse on ExitPlanMode: one line in the approved-plan ledger, so a plan's
# open phases can reach the queue after its session is gone (fleet-dispatch reap, reconcile_plans), and a plan
# with more than one open phase has its chain filed at once (file_chain below).
# The event fires only on an approved plan: a rejected one is a failed tool call. filePath is the
# plan's real path, which differs per account (~/.claude-bnb/plans, ~/.claude/plans).
# A headless run (`claude -p`) has no human to approve: its ExitPlanMode is answered by the harness,
# so it earns no ledger line (ar-6692; a dispatched plan item runs interactive in plan mode and waits
# on the human's approval, `fleet-dispatch start --mode plan`).
# Fails open: nothing here may get in the way of the session that just got its plan approved.

INPUT=$(cat)
plan=$(jq -r 'if .tool_response.isAgent == true then empty else .tool_response.filePath // empty end' <<<"$INPUT" 2>/dev/null)
[ -f "$plan" ] || exit 0
# shellcheck source=/dev/null
. "$HOME/.config/shared-hooks/project-name.sh" 2>/dev/null || exit 0

here="$(dirname "$(realpath "${BASH_SOURCE[0]}")")/../.."
# shellcheck source=/dev/null
. "$here/.local/lib/caller.sh" 2>/dev/null && caller_headless && exit 0

# shellcheck source=/dev/null
. "$here/.local/lib/agent-store.sh" 2>/dev/null || exit 0
ledger="${PLAN_LEDGER:-$(store_dir plans --write)/approved.jsonl}" || exit 0
cwd=$(jq -r '.cwd // empty' <<<"$INPUT")
# shellcheck source=/dev/null
. "$here/.local/lib/plan-phases.sh" 2>/dev/null
# The rows the plan names pick its project, as plan-standard.sh checked it; the cwd only when it names none.
project=$(declare -F plan_project >/dev/null && plan_project "$plan")
[ -n "$project" ] || project=$(resolve_project_name "${cwd:-$PWD}")
session=$(jq -r '.session_id // empty' <<<"$INPUT")
mkdir -p "$(dirname "$ledger")"
# bounded: an epoch second or a count
jq -nc --arg plan "$plan" --arg project "$project" --arg cwd "$cwd" \
  --arg session "$session" --argjson epoch "$(date +%s)" \
  '{epoch: $epoch, plan: $plan, project: $project, session: $session, cwd: $cwd}' >> "$ledger"

# Every notice goes out as one JSON document at exit: the hook's stdout is parsed as one.
said=()
tell() { said+=("$1"); }
trap '[ "${#said[@]}" -eq 0 ] || jq -nc --arg c "plan-approved: ${said[*]}" '"'"'{hookSpecificOutput: {hookEventName: "PostToolUse", additionalContext: $c}}'"'"'' EXIT

# An approval grants nothing on a hold: a grant on a hold the human set takes the human's answered
# ask (agent-hold grant --ask, ar-6046), and approving a plan is no answer about a hold.

# A plan with more than one open phase is a chain (planning.md, Chain:): its phases go to the queue now, at the
# event that makes them work, so no later scan has to find the plan (ar-8289). A human's own session with no queue
# item keeps the first open phase: it is filed running under that session (add --plan --keep), so dispatch never
# starts it and no second item is filed for it. A dispatched or item-carrying session keeps none: its item is
# its record, and every phase goes to a fresh session. A plan with one open phase files nothing: that work is
# this session's own. A plan with an `epic: new` line files at once once its proposal is through (file_chain nokeep below),
# keeping none: its session should not start phase 1 on its own. Filed in that call, the epic's id is on the plan and the
# chain queues now; sent to the outbox, the add holds it (exit 5, a held line) and reconcile_plans files it after the verdict. Re-approving a filed plan files nothing new (add --plan refuses a plan already queued).
# Every outcome is one line in the chain log beside the ledger, with the open-phase count at approval, so reap and
# fleet-bench can tell a chain filed here from one given up on; the started line goes first, so a hook killed past
# its timeout still leaves one. The add is bounded well under the hook's 120 s timeout, which six lock tries of two
# LOCK_WAITs filled exactly, so a busy queue killed the hook with nothing told or logged (ar-9990).
CHAIN_LOCK_TRIES=2   # mechanism: two tries of two 10 s lock waits, 40 s, under CHAIN_ADD_TIMEOUT
CHAIN_ADD_TIMEOUT=60 # mechanism: the add's hard bound, half the hook's 120 s timeout in settings.json
chain_log="$(dirname "$ledger")/approved-chains.jsonl"
# chain_note <outcome> <open phases> [rc] [seconds]
chain_note() {
  # bounded: an epoch second and a phase count
  jq -nc --argjson epoch "$(date +%s)" --arg plan "$plan" --arg project "$project" --arg session "$session" \
    --arg outcome "$1" --argjson open "$2" --arg rc "${3-}" --arg secs "${4-}" \
    '{epoch: $epoch, plan: $plan, project: $project, session: $session, open: $open, outcome: $outcome}
      + (if $rc == "" then {} else {rc: ($rc | tonumber)} end) + (if $secs == "" then {} else {secs: ($secs | tonumber)} end)' \
    >> "$chain_log" 2>/dev/null || true
}
open_phases() {
  declare -F plan_phase_list >/dev/null || return 1
  plan_phase_list "$plan" | jq -r '[.[] | select(.state == "open" and (.n | type) == "number") | .n] | "\(length) \(first // "")"' 2>/dev/null
}
file_chain() {
  local open count first keep='' out rc=0 t0 secs sig=''
  open=$(open_phases) || return 0
  read -r count first <<<"$open"
  [ "${count:-0}" -gt 1 ] || { chain_note "not a chain" "${count:-0}"; return 0; }
  if [ -z "${1-}" ] && declare -F caller_human_session >/dev/null && caller_human_session && [ -z "$(caller_item)" ]; then keep="$first"; fi
  # A hook stopped mid-add (the human interrupts the approval) still logs why: the trap keeps bash alive past
  # the signal, so the add's own outcome is logged, and one the signal ended logs interrupted (ar-10005).
  trap 'sig=1' TERM INT HUP
  chain_note started "$count"
  t0=$SECONDS
  out=$(AGENT_QUEUE_START=0 AGENT_QUEUE_PLAN_LOCK_TRIES=$CHAIN_LOCK_TRIES timeout -k 5 "$CHAIN_ADD_TIMEOUT" \
    agent-queue add --plan "$plan" --project "$project" --from auto:plans ${keep:+--keep "$keep"} 2>&1) || rc=$?
  secs=$((SECONDS - t0))
  # said whatever the exit: only the human can raise that row
  local unraised
  unraised=$(grep -F 'is not raised to #urgent' <<<"$out") && tell "$unraised"
  if [ -n "$sig" ] && [ "$rc" != 0 ]; then
    chain_note interrupted "$count" "$rc" "$secs"
    tell "the chain of $(basename "$plan") was not queued: the hook was stopped during the add (exit $rc). Run agent-queue add --plan $plan --project $project --from auto:plans now; it keeps what is queued. Otherwise fleet-dispatch reap files it (reconcile_plans)."
    return 0
  fi
  case "$rc:$out" in
    0:*) chain_note filed "$count" 0 "$secs"
         tell "the chain of $(basename "$plan") is in the queue${keep:+, phase $keep running under this session}." ;;
    5:*) chain_note held "$count" 5 "$secs" ;;  # its epic proposal waits for a verdict, the next add files it
    *"already queued or filed"*) chain_note "already queued" "$count" "$rc" "$secs" ;; # approved again: nothing new
    75:* | 124:* | 137:*)                       # the lock stayed busy past its tries, or the add ran past its bound
      chain_note "timed out" "$count" "$rc" "$secs"
      tell "the chain of $(basename "$plan") was not queued: agent-queue gave up after ${secs}s (exit $rc, $([ "$rc" = 75 ] && echo "the queue stayed locked" || echo "past ${CHAIN_ADD_TIMEOUT}s")). Run agent-queue add --plan $plan --project $project --from auto:plans now; it keeps what is queued. Otherwise fleet-dispatch reap files it (reconcile_plans) once this session has ended and sat quiet an hour." ;;
    *) chain_note refused "$count" "$rc" "$secs"
       tell "the chain of $(basename "$plan") was not queued (agent-queue exit $rc): $(tail -n 3 <<<"$out" | tr '\n' ' ' | cut -c1-400). File it with agent-queue add --plan $plan --from auto:plans." ;;
  esac
}

# An `epic: new` line (plan_epic_new) is proposed once through notes' one intake path (ar-7422): it waits
# in the outbox while inbox-triage reads it, and `notes ptask add` files it at once while triage is off.
# The plan reviewed its shortlist at approval (plan-standard.sh, Overlap:). Its tag (plan_epic_tag) is how plan_epic_verdict finds the verdict
# later. A filed epic's id replaces the line, so every reader sees an ordinary `epic: <id>`.
# The chain goes to the queue right after the proposal: the add files it when the epic was filed and holds it while the
# epic waits in the outbox, so either way the chain log has a line; a plan with no `epic: new` line files at once.
declare -F plan_epic_new >/dev/null || exit 0
title=$(plan_epic_new "$plan")
[ -n "$title" ] || { file_chain; exit 0; }
case "$(plan_epic_verdict "$plan")" in
  none) ;;
  unknown)
    count=0
    open=$(open_phases) && read -r count _ <<<"$open" || true
    chain_note "epic unknown" "${count:-0}"
    tell "epic: new $title was not proposed: notes log --trace could not read whether it already was$([ "${count:-0}" -gt 1 ] && echo ", so the chain of $(basename "$plan") was not queued"). Check notes, file the epic with notes ptask <board> add and write its id on the plan's epic: line$([ "${count:-0}" -gt 1 ] && echo ", then run agent-queue add --plan $plan --project $project --from auto:plans")."
    exit 0 ;;
  *) exit 0 ;;
esac
export CLAUDE_CODE_SESSION_ID="${CLAUDE_CODE_SESSION_ID:-$session}"
# The proposal is told either way; a failed one queues no chain, as its epic is not there.
if msg=$(plan_epic_propose "$plan" "$project" "$title"); then tell "$msg"; file_chain nokeep; else tell "$msg"; fi
exit 0
# Rust or bash: Rust: plan phase reads and the plan hooks' decisions over the plan store | carried by: outbox: the plan hooks and plan-phases.sh in Rust | system: dispatch
