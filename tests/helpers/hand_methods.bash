# shellcheck shell=bash
# A skill's metadata.replaces rows, read from its real SKILL.md through hand_methods.py.

# replaces_fixture <path under .claude/skills>...: a CLAUDE_SKILLS holding only those skills. Sets REPO and GUARD.
replaces_fixture() {
  local s
  REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
  GUARD="$REPO/.claude/hooks/hand_methods.py"
  export CLAUDE_SKILLS="$BATS_TEST_TMPDIR/skills" XDG_CACHE_HOME="$BATS_TEST_TMPDIR/cache"
  mkdir -p "$CLAUDE_SKILLS"
  for s in "$@"; do ln -s "$REPO/.claude/skills/$s" "$CLAUDE_SKILLS/${s##*/}"; done
}

# hand_call <command> [cwd]: what the guard prints for that Bash call.
hand_call() { jq -nc --arg c "$1" --arg w "${2:-/home/u/wt}" '{tool_name:"Bash", cwd:$w, tool_input:{command:$c}}' | python3 "$GUARD"; }

# decision <command> [cwd]: deny, or allow when the guard prints nothing.
decision() {
  local out
  out=$(hand_call "$@")
  if [ -z "$out" ]; then echo allow; else jq -r .hookSpecificOutput.permissionDecision <<<"$out"; fi
}

# reason <command> [cwd]: the deny reason the guard prints.
reason() { hand_call "$@" | jq -r .hookSpecificOutput.permissionDecisionReason; }
