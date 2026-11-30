# shellcheck shell=bash
# live-sessions.sh - which Claude sessions are running now: the one reader of the per-process registry.
#
#   . live-sessions.sh; live_session_ids | live_session_alive <id>... | live_session_files
#
# Claude writes ~/.claude*/sessions/<pid>.json for each process (every account has its own dir, and some
# dirs are links to one). A session is running when its file's pid is alive, is not a zombie, and, when the
# file records procStart, started when the file says, so a reused pid is not a session. agent-ask, fleet-dispatch,
# agent-usage, tmux/scratch.sh and the private reapers (agentctl-tmp-gc, agentctl-cache-scratch-scan) all read
# this one rule; the Owners row in fleet-states.md fails a second loop over the registry.
#
# Each file is read alone and in bash, so one half-written file hides no other. Safe under a caller's set -e. A caller sources this from its
# own real path. LIVE_SESSIONS_PROC is the /proc a test points at a fake one.

# live_pid_alive <pid> [procStart] -- exit 0 when the process runs and is not a zombie; with procStart, also
# when /proc/<pid>/stat field 22 equals it.
live_pid_alive() {
  local stat rest start
  local -a f
  [[ "${1:-}" =~ ^[0-9]+$ ]] || return 1
  read -r stat 2>/dev/null <"${LIVE_SESSIONS_PROC:-/proc}/$1/stat" || return 1
  rest="${stat##*) }"      # after "comm) ": [0] state, [19] starttime
  read -ra f <<<"$rest"
  [ -n "${f[0]:-}" ] && [ "${f[0]}" != Z ] || return 1
  [ -z "${2:-}" ] || [ "${f[19]:-}" = "$2" ]
}

# live_session_rows -- one "<file><TAB><pid><TAB><session id>" per registry file whose process is running. The
# file path is the real one, so an account dir that links to another's sessions/ lists each file once. The
# pid is the file's own `pid` (else its name, which must be a number); the id may be empty.
# A reader that closes the pipe early ends the listing at once and quietly: under systemd SIGPIPE is ignored, so a bare printf would log a
# write error into the runner's stderr (ar-6991). Any write failure ends it the same way; every reader here is a pipe.
live_session_rows() {
  local d f name body pid sid start
  local -A seen=()
  local pid_re='"pid": *([0-9]+)' sid_re='"sessionId": *"([^"]*)"' start_re='"procStart": *"?([0-9]+)'
  for d in "$HOME"/.claude*/sessions; do
    d="$(readlink -f "$d")" || continue
    [ -z "${seen[$d]:-}" ] || continue
    seen[$d]=1
    for f in "$d"/*.json; do
      [ -f "$f" ] || continue
      name="${f##*/}"; name="${name%.json}"
      [[ "$name" =~ ^[0-9]+$ ]] || continue   # Claude names each file for its pid; anything else is no registry file
      body=""   # a file gone since the test above leaves no body, not the last file's
      IFS= read -r -d '' body 2>/dev/null <"$f" || true   # no trailing newline: read ends at EOF with status 1, which a caller's set -e must not see
      [ -n "$body" ] || continue
      pid="$name" sid="" start=""
      [[ "$body" =~ $pid_re ]] && pid="${BASH_REMATCH[1]}"
      [[ "$body" =~ $start_re ]] && start="${BASH_REMATCH[1]}"
      [[ "$body" =~ $sid_re ]] && sid="${BASH_REMATCH[1]}"
      live_pid_alive "$pid" "$start" || continue
      printf '%s\t%s\t%s\n' "$f" "$pid" "$sid" 2>/dev/null || return 0   # the reader closed the pipe (live_session_alive stops at its first match): stop, quietly
    done
  done
  return 0
}

# live_session_files -- the registry file of each running session, one path per line.
live_session_files() {
  local f
  while IFS=$'\t' read -r f _; do printf '%s\n' "$f"; done < <(live_session_rows)
}

# live_session_ids -- the id of each running session, one per line, sorted, once.
live_session_ids() {
  local sid
  while IFS=$'\t' read -r _ _ sid; do [ -z "$sid" ] || printf '%s\n' "$sid"; done < <(live_session_rows) | sort -u
}

# live_session_alive <id>... -- exit 0 when a running process holds one of those session ids.
live_session_alive() {
  local f pid sid want
  [ "$#" -gt 0 ] || return 1
  while IFS=$'\t' read -r f pid sid; do
    [ -n "$sid" ] || continue
    for want in "$@"; do [ "$sid" != "$want" ] || return 0; done
  done < <(live_session_rows)
  return 1
}
