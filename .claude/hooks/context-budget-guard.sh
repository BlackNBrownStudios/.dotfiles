#!/usr/bin/env bash
# context-budget-guard.sh - PostToolUse guard for Edit/Write on a file that loads into
# every session: the global CLAUDE.md or a repo root CLAUDE.md or AGENTS.md, or an
# auto-memory index (`memory/MEMORY.md`), whose size is paid on every turn. The budget numbers
# are in .config/context-budget/budget.conf, read here and by project-stage-check; every other
# mention links there. Lessons files have no size branch (`lessons fat` and dream cover them).
#
# Every file kind the dups corpus holds (skill-drift dup_corpus: those above, memory, lessons,
# SKILL.md, a docs/ or .claude/rules doc, an anchor, an agentctl doc, role or prompt) also gets a
# restated-instruction check (only when the edit wrote a line of 90+ chars): a line sharing
# wording with another home (skill-drift --dups --file) is named with both homes and the winner.
# A docs pair tripped chain-dup_pairs with no warning when only skills and memory were checked
# (ar-6519). SKILL_DRIFT_BIN names the scorer (default: skill-drift on PATH, else this repo's).
#
# WARNS, does not block: exit 2 feeds stderr back to the writer.
# A CONTEXT_BUDGET_* variable overrides the file's number for one run.
# CONTEXT_BUDGET_GLOBAL_FILE names the global file (default ~/.claude/CLAUDE.md).

set -uo pipefail

here="$(dirname "$(realpath "${BASH_SOURCE[0]}")")/../.."
payload=$(cat)
# Cheap exit for the common case: every Edit/Write in every session runs this.
[[ $payload == *MEMORY.md* || $payload == *CLAUDE.md* || $payload == *AGENTS.md* ||
  $payload == */.agent/lessons/* || $payload == */memory/* || $payload == *SKILL.md* ||
  $payload == *dotfiles*/docs/* || $payload == */.local/src/docs/* || $payload == */.claude/rules/* ||
  $payload == */.agent/anchors/* || $payload == */agentctl/* ]] || exit 0

path=$(jq -r '.tool_input.file_path // empty' <<<"$payload" 2>/dev/null)
[[ -n $path && -f $path ]] || exit 0

conf="$here/.config/context-budget/budget.conf"
[[ -r $conf ]] || { echo "context-budget-guard: $conf is missing, so no budget is known" >&2; exit 2; }
while IFS='=' read -r key val; do
  [[ $key == CONTEXT_BUDGET_[A-Z]* && -z ${!key:-} ]] && printf -v "$key" %s "$val"
done <"$conf"

real=$(realpath "$path")
global=$(realpath "${CONTEXT_BUDGET_GLOBAL_FILE:-$HOME/.claude/CLAUDE.md}" 2>/dev/null)

if [[ $real == "$global" || $real == */*dotfiles-private*/.claude/CLAUDE.md ]]; then
  kind="global CLAUDE.md"
  max_bytes="$CONTEXT_BUDGET_GLOBAL"
elif [[ ${path##*/} == CLAUDE.md || ${path##*/} == AGENTS.md ]] &&
  [[ $(git -C "$(dirname "$real")" rev-parse --show-toplevel 2>/dev/null) == "$(dirname "$real")" ]]; then
  kind="repo root ${path##*/}"
  max_bytes="$CONTEXT_BUDGET_REPO"
elif [[ $path == */memory/MEMORY.md ]]; then
  kind="memory index MEMORY.md"
  max_bytes="$CONTEXT_BUDGET_MEMORY"
else
  [[ $path == */memory/*.md || ${path##*/} == SKILL.md || ( ${path%/*} == */.agent/lessons && $path == *.md ) ||
    $path == *dotfiles*/docs/*.md || $path == */.local/src/docs/*.md || $path == *dotfiles*/.claude/rules/*.md ||
    $path == */.agent/anchors/*.md || $path == */agentctl/*.md || $path == */agentctl/roles/*.role ]] || exit 0
  kind=""
fi

written=$(jq -r '.tool_input | (.content // .new_string // ([.edits[]?.new_string] | join("\n")) // "")' <<<"$payload" 2>/dev/null)

bytes=0 over_budget=0
if [[ -n $kind ]]; then
  bytes=$(wc -c <"$path")
  [[ $bytes -gt $max_bytes ]] && over_budget=1
fi

# The pairs of this file whose line on this side is text the edit just wrote.
dups=""
drift="${SKILL_DRIFT_BIN:-$(command -v skill-drift 2>/dev/null || echo "$here/.local/bin/skill-drift")}"
# Only a line of 90+ characters can pair, so a short edit skips the corpus scan.
if [[ -x $drift ]] && grep -Eq '.{90}' <<<"$written"; then
  dups=$("$drift" --dups --file "$real" --json 2>/dev/null | jq -r --arg me "$real" --arg home "$HOME" --arg w "$written" '
    .items[] | (if (.a.file | sub("^~"; $home)) == $me then [.a, .b] else [.b, .a] end) as [$mine, $other]
    | select($w | contains($mine.text))
    | "    \($mine.home) line \($mine.line) restates \($other.home) \($other.file):\($other.line); winner: \(.winner)"' 2>/dev/null)
fi

[[ $over_budget == 0 && -z $dups ]] && exit 0
{
  if [[ $over_budget == 1 ]]; then
    echo "context-budget-guard: $path ($kind) is over budget."
    echo "  size $bytes bytes > $max_bytes"
    echo
    echo "Make room by deleting, not by squeezing: remove what the new text supersedes, merge"
    echo "overlapping lines, move detail or history to the doc or memory file it belongs in."
  fi
  if [[ -n $dups ]]; then
    echo "context-budget-guard: $path restates an instruction another home already holds."
    printf '%s\n' "$dups" | awk 'NR<=8'
    echo
    echo "The winner keeps the instruction: delete the losing home's line, or leave a one-line"
    echo "pointer to the winner (ranks: instruction-homes.json; on a pick, choose one and delete the other)."
  fi
} >&2
# gate: hook-context-budget-guard
exit 2
# Rust or bash: Bash: glue, a Claude hook that reads its payload and calls our tools as programs | carried by: stays | system: notes
