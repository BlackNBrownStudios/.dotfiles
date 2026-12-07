#!/usr/bin/env bash
# plan-approved.sh - PostToolUse on ExitPlanMode: one line in the approved-plan ledger, so a plan's
# open phases can reach the queue after its session is gone (fleet-dispatch reap, reconcile_plans).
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
# bounded: a number (epoch seconds, count or limit), not a collection
jq -nc --arg plan "$plan" --arg project "$project" --arg cwd "$cwd" \
  --arg session "$session" --argjson epoch "$(date +%s)" \
  '{epoch: $epoch, plan: $plan, project: $project, session: $session, cwd: $cwd}' >> "$ledger"

# Every notice goes out as one JSON document at exit: the hook's stdout is parsed as one.
said=()
tell() { said+=("$1"); }
trap '[ "${#said[@]}" -eq 0 ] || jq -nc --arg c "plan-approved: ${said[*]}" '"'"'{hookSpecificOutput: {hookEventName: "PostToolUse", additionalContext: $c}}'"'"'' EXIT

# An approval grants nothing on a hold: a grant on a hold the human set takes the human's answered
# ask (agent-hold grant --ask, ar-6046), and approving a plan is no answer about a hold.

# An `epic: new` line (plan_epic_new) is proposed once through notes' one intake path (ar-7422): it waits
# in the outbox while inbox-triage reads it, and `notes ptask add` files it at once while triage is off.
# The plan reviewed its shortlist at approval (plan-standard.sh, Overlap:). Its tag (plan_epic_tag) is how plan_epic_verdict finds the verdict
# later. A filed epic's id replaces the line, so every reader sees an ordinary `epic: <id>`.
declare -F plan_epic_new >/dev/null || exit 0
title=$(plan_epic_new "$plan")
[ -n "$title" ] || exit 0
case "$(plan_epic_verdict "$plan")" in
  none) ;;
  unknown) tell "epic: new $title was not proposed: notes log --trace could not read whether it already was. Check notes, then file it with notes ptask <board> add."; exit 0 ;;
  *) exit 0 ;;
esac
board=$(project_board "$project")
[ -n "$board" ] || { tell "epic: new $title was not proposed: this project has no board. Name an epic by id on the epic: line."; exit 0; }
export CLAUDE_CODE_SESSION_ID="${CLAUDE_CODE_SESSION_ID:-$session}"
tag=$(plan_epic_tag "$plan")
text="$title $tag"
out=$(notes ptask "$board" add -- "$text" 2>&1)
rc=$?
id=''
[[ "$out" =~ '<!-- id:'([a-z][a-z0-9]*-[0-9]+)' -->' ]] && id=${BASH_REMATCH[1]}
case "$rc" in
  0) if [ -z "$id" ]; then msg="epic: new was filed on $board but its id was not in the output, so the plan still says epic: new. Find it with notes log --trace '$tag' and write epic: <id>. Output: $out"
     elif plan_epic_settle "$plan" "$id"; then msg="epic: new filed as $id on $board, and the plan's line now reads epic: $id."
     else msg="epic: new filed as $id on $board, but the plan could not be rewritten: write epic: $id on its epic: line."
     fi ;;
  4) msg="epic: new went to the outbox for inbox-triage: agent-queue add --plan holds its phases until the verdict, which notes log --trace '$tag' shows." ;;
  *) msg="epic: new was not filed (notes exit $rc). Fix the plan (name the twin on the epic: line), then run: notes ptask $board add -- \"$text\", and write its id on the epic: line. Output: $out" ;;
esac
tell "$msg"
exit 0
