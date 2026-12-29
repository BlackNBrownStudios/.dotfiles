# shellcheck shell=bash
# What every session-preflight.sh test starts from: a repo to be the project dir and a deploy dir holding the hook.

# preflight_fixture [shared hook file]...: $REPO with one commit, exported as CLAUDE_PROJECT_DIR, and $DEPLOY holding the
# hook, its required sibling and each named file, laid out as stow does. gh, the hook's one network call, fails.
preflight_fixture() {
  local f
  gh_script 'exit 1'
  mkdir -p "$SANDBOX/repo"
  REPO="$(realpath "$SANDBOX/repo")"
  git -C "$REPO" init -q .
  git -C "$REPO" config user.email t@example.com
  git -C "$REPO" config user.name tester
  echo hello > "$REPO/a.txt"
  git -C "$REPO" add -A
  git -C "$REPO" commit -qm "first commit"
  export CLAUDE_PROJECT_DIR="$REPO"

  DEPLOY="$SANDBOX/shared-hooks"
  mkdir -p "$DEPLOY"
  for f in session-preflight.sh "$@"; do cp "$REPO_ROOT/.config/shared-hooks/$f" "$DEPLOY/"; done
  ln -s "$REPO_ROOT/.config/shared-hooks/project-name.sh" "$DEPLOY/"
}

# context: the injected additionalContext, empty if the hook printed none. $HOOK_INPUT is its stdin, empty unless a test sets it.
context() {
  printf '%s' "${HOOK_INPUT:-}" | bash "$DEPLOY/session-preflight.sh" 2>/dev/null \
    | jq -r '.hookSpecificOutput.additionalContext // empty' 2>/dev/null
}

# start_input [source] [session id]: the hook input Claude Code sends at a session start.
start_input() { printf '{"source":"%s","session_id":"%s"}' "${1:-startup}" "${2:-me-0000-0000}"; }

# item_stub <title>: an agent-queue whose item has that title, so the lessons are matched to it.
item_stub() {
  printf '#!/usr/bin/env bash\n[ "$1" = show ] && echo %s\n' "'{\"title\":\"$1\"}'" > "$SANDBOX/bin/agent-queue"
  chmod +x "$SANDBOX/bin/agent-queue"
}
