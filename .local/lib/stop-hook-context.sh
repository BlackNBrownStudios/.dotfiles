# shellcheck shell=bash
# This file is SOURCED, never executed.
#
# stop-hook-context.sh - where a .claude/hooks/stop-post.d hook gets PROJECT_DIR, PROJECT_NAME and
# SID, so no hook computes them inline, and store_dir (agent-store.sh) for the ~/.agent stores.
#
#   hook_payload             reads the Stop payload from stdin into PAYLOAD; returns 1 (the hook
#                            exits 0) when there is none, jq cannot read it or the Stop is already
#                            hook-driven (stop_hook_active true): the loop guard every blocking hook needs
#   hook_context <payload>   sets PROJECT_DIR (CLAUDE_PROJECT_DIR, else the cwd), SID (the
#                            payload's session_id) and TRANSCRIPT (its transcript_path); the two
#                            payload fields are empty when there is none or no jq
#   hook_inflight <sid>      0 while a background run of Claude session <sid> (its gate, a test run)
#                            is still going: Claude Code points one's stdout at
#                            <tmp>/claude-<uid>/<cwd>/<sid>/tasks/<id>.output, so a live run is a
#                            process holding that file open; 1 for an empty sid
#   hook_project_name        sets PROJECT_NAME from PROJECT_DIR: project-name.sh's
#                            resolve_project_name, else the directory's basename, dot stripped
#
# The name is its own call because most hooks never use it and resolving it reads the project map.
# project-name.sh is sourced only when readable: under stow --no-folding a hook can run from a
# commit that lands before the symlink does, and the basename keeps the hook working until it does.

# shellcheck source=agent-store.sh
. "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/agent-store.sh"

hook_payload() {
  PAYLOAD=""
  [ ! -t 0 ] && PAYLOAD=$(cat 2>/dev/null || true)
  [ -n "$PAYLOAD" ] || return 1
  [ "$(jq -r '.stop_hook_active // false' <<<"$PAYLOAD" 2>/dev/null)" = false ]
}

hook_context() {
  PROJECT_DIR="${CLAUDE_PROJECT_DIR:-${PWD:-.}}"
  SID="" TRANSCRIPT=""
  if [ -n "${1:-}" ] && command -v jq >/dev/null 2>&1; then
    SID=$(jq -r '.session_id // empty' <<<"$1" 2>/dev/null) || SID=""
    TRANSCRIPT=$(jq -r '.transcript_path // empty' <<<"$1" 2>/dev/null) || TRANSCRIPT=""
  fi
}

hook_inflight() {
  [ -n "${1:-}" ] || return 1
  [ -n "$(find /proc/[0-9]*/fd -lname "*/$1/tasks/*.output" -print -quit 2>/dev/null)" ]
}

hook_project_name() {
  if [ -r "$HOME/.config/shared-hooks/project-name.sh" ]; then
    # shellcheck source=/dev/null
    . "$HOME/.config/shared-hooks/project-name.sh"
  fi
  if declare -F resolve_project_name >/dev/null 2>&1; then
    PROJECT_NAME=$(resolve_project_name "$PROJECT_DIR")
  else
    PROJECT_NAME=$(basename "$PROJECT_DIR")
    PROJECT_NAME=${PROJECT_NAME#.}
  fi
}
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: sessions
