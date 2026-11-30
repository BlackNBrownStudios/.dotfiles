# shellcheck shell=bash
# worktree lib: the editor, the tmux servers and sessions, and the processes inside a worktree.
# Functions only, sourced by .local/src/tmux/worktree.sh, which owns the globals they read and the verbs
# that call them. No top-level side effect, so the sourcing order does not matter.

# wt_editor_open <path> -- true when a Unity editor has <path> open. An editor holds no tmux
# pane, so the session checks miss it, and deleting a project under it loses its scene edits.
# Hub-launched editors run as unityhub-unity-editor-* with a lowercase -projectpath. An editor's
# working directory is its project, so one opened through a symlink or a differently spelled
# path counts too.
wt_editor_open() {
  local pid
  for pid in $(wt_pids_inside "$1"); do
    case "$(cat "${WT_PROC_ROOT:-/proc}/$pid/comm" 2>/dev/null)" in Unity* | unityhub-unity*) return 0 ;; esac
  done
  ps -eo comm=,args= 2>/dev/null |
    awk -v p="$1" '
      $1 !~ /^(Unity|unityhub-unity)/ { next }
      {
        # By text, not by field: a project path may hold spaces.
        at = index(tolower($0), " -projectpath ")
        if (!at) next
        rest = substr($0, at + 14)
        if (rest == p || index(rest, p " ") == 1) found = 1
      }
      END { exit !found }'
}

# EVERY SERVER, not just this one. Agents run in `lab` while you sit in `hub`
# (servers.sh), so asking only the server the key was pressed on saw a worktree with a Claude
# working in it as idle: Prefix+F from hub would recycle it and `gc` would reap it, both
# under a live agent. wt_tmux_all runs one tmux query on the current server, then on each
# other live one, and concatenates the answers.
#
# wt_current_server -- the server $TMUX points at, by name (`default` outside tmux).
wt_current_server() {
  local cur="${TMUX:-}"
  cur="${cur%%,*}"
  cur="${cur##*/}"
  printf '%s\n' "${cur:-default}"
}

# wt_other_servers -- live servers other than the one calls go to (WT_SERVER, else $TMUX's).
wt_other_servers() {
  local cur="${WT_SERVER:-$(wt_current_server)}" s
  while IFS= read -r s; do
    [ -n "$s" ] && [ "$s" != "${cur:-default}" ] && printf '%s\n' "$s"
  done < <(tmux_live_servers)
  return 0
}

wt_tmux_all() {
  local s
  tmux "$@" 2>/dev/null
  while IFS= read -r s; do
    tmux -L "$s" "$@" 2>/dev/null
  done < <(wt_other_servers)
}

wt_live_sessions() { wt_tmux_all list-sessions -F '#{session_name}'; }

# wt_session_server <name> -- the server a live session of that name is on, rc 1 if none.
wt_session_server() {
  local s
  tmux has-session -t "=$1" 2>/dev/null && { printf '%s\n' "${WT_SERVER:-$(wt_current_server)}"; return 0; }
  while IFS= read -r s; do
    tmux -L "$s" has-session -t "=$1" 2>/dev/null && { printf '%s\n' "$s"; return 0; }
  done < <(wt_other_servers)
  return 1
}

wt_session_exists() { wt_session_server "$1" >/dev/null; }

# wt_pane_inside <path> -- true when any tmux pane, in ANY session, sits in <path> or below.
# The session-name check alone misses a pane that cd'd in from elsewhere: a Claude started in
# the main checkout's session and pointed at the worktree is just as live as one in its own.
wt_pane_inside() {
  wt_tmux_all list-panes -a -F '#{pane_current_path}' |
    awk -v p="$1" '$0 == p || index($0, p "/") == 1 { found = 1 } END { exit !found }'
}

# wt_pids_inside <path> [exe] -- pids whose working directory (or, with `exe`, whose
# executable) is <path> or below. A process of another user cannot be read, and is not ours
# to keep the tree for.
wt_pids_inside() {
  local path
  path=$(printf '%s' "$1" | sed 's/[][*?\\]/\\&/g') # -lname takes a glob; the path is literal
  find "${WT_PROC_ROOT:-/proc}"/[0-9]*/"${2:-cwd}" -maxdepth 0 \( -lname "$path" -o -lname "$path/*" \) -print 2>/dev/null |
    awk -F/ '{ print $(NF - 1) }'
}

# wt_orphans_inside <path> -- daemons nobody owns: the binary is under <path>/Library, and the
# parent is init or the user manager. Unity's gamedev-mcp-server is the case: it outlives its
# editor, and from #652 to 2026-11-02 its cwd pinned merged clean trees until 11 were killed by
# hand. Its parent is systemd from the start, so this does not prove the editor is gone:
# wt_occupied_reason asks wt_editor_open first. Library/ is Unity's regenerable cache, so a
# server someone left running from a build directory is never matched.
wt_orphans_inside() {
  local proc="${WT_PROC_ROOT:-/proc}" pid ppid
  for pid in $(wt_pids_inside "$1/Library" exe); do
    ppid=$(awk '$1 == "PPid:" { print $2 }' "$proc/$pid/status" 2>/dev/null)
    if [ "$ppid" = 1 ] || [ "$(cat "$proc/$ppid/comm" 2>/dev/null)" = systemd ]; then
      printf '%s\n' "$pid"
    fi
  done
}

# wt_await_exit <pid>... -- wait for pids to exit. The timeout is a guard: the caller looks
# at what is still there afterwards.
wt_await_exit() {
  waitpid --exited --timeout "$WT_SETTLE_SECS" "$@" >/dev/null 2>&1 || :
}

# wt_end_orphans <path> -- ask the orphans in <path> to exit, once wt_reap_reason has passed.
# rc 1 when one is still there afterwards, so the tree is kept and says why.
wt_end_orphans() {
  local pids
  pids=$(wt_orphans_inside "$1")
  [ -n "$pids" ] || return 0
  # shellcheck disable=SC2086 # one pid per word
  kill -TERM $pids 2>/dev/null
  # shellcheck disable=SC2086
  wt_await_exit $pids
  [ -z "$(wt_orphans_inside "$1")" ] || panel_fail "kept $(basename "$1"): an orphan daemon outlived SIGTERM"
}

# wt_process_inside <path> -- true when any process but an orphan has its working directory
# in <path> or below. A build, a test run or a subagent's shell holds no tmux pane, and a tree
# deleted under one fails it halfway.
wt_process_inside() {
  local pids
  pids=$(wt_pids_inside "$1")
  [ -n "$pids" ] || return 1
  [ -n "$(grep -vxFf <(wt_orphans_inside "$1") <<<"$pids")" ]
}
