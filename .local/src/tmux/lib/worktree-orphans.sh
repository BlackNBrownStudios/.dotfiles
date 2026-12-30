# shellcheck shell=bash
# worktree lib: orphan daemons in a Unity Library/: the live pane scopes, the keep list, cmd_orphans.
# Functions and constants only. worktree.sh sources every part after it sets its globals (SELF, WT_ROOT, WT_SERVER, WT_LOG, WT_LOCK_DIR, WT_PROJECT_MAP)
# and the parts read them at call time, so source one on its own only after those are set; the order among parts does not matter.

# WT_ORPHAN_KEEP -- what a closed pane's scope may hold that is not left over, matched against
# /proc/<pid>/comm: a tmux server started from a pane (its own panes have their own scopes, so
# ending it would end every session on it) and rbw's agent, which holds the unlocked vault that
# every session reads, and the ssh and gpg agents, which hold keys other sessions use.
WT_ORPHAN_KEEP="${WT_ORPHAN_KEEP:-tmux: server|rbw-agent|ssh-agent|gpg-agent}"
WT_SYSTEMCTL="${WT_SYSTEMCTL:-systemctl}"
WT_TMUX="${WT_TMUX:-tmux}"

# wt_live_panes -- "<server pid> <pane pid>" for each pane of each of this user's tmux servers that
# answers. One call a server, so a server lists every pane or none: one that does not answer lists
# none, and wt_closed_pane_scopes skips its scopes rather than read them as closed.
wt_live_panes() {
  local srv
  while IFS= read -r srv; do
    timeout 5 "$WT_TMUX" -L "$srv" list-panes -a -F '#{pid} #{pane_pid}' 2>/dev/null
  done < <(tmux_servers_all)
}

# wt_closed_pane_scopes -- "<unit> <cgroup>" for each pane scope whose pane is gone. tmux puts each
# pane in a scope described "tmux child pane <pid> launched by process <server pid>", and so does
# `claude-acct scope` for an agent session it moves out of one ("tmux child pane <pid> runs ...
# launched by process <server pid>"); what the pane started stays in it after the pane closes,
# whatever it is: a test run, a build, a browser.
# A scope is closed when its server answered without that pane, or its server has exited; one whose
# server is alive but did not answer is skipped, and so is the scope this process runs in. Scopes are
# listed before panes, so a pane opened in between is live, not closed. No systemctl (macOS): none.
wt_closed_pane_scopes() {
  local proc="${WT_PROC_ROOT:-/proc}" scopes live own unit pane spid cg
  command -v "$WT_SYSTEMCTL" >/dev/null 2>&1 || return 0
  scopes=$("$WT_SYSTEMCTL" --user show --property=Id,Description,ControlGroup "${AGENT_PANE_SCOPES[@]}" 2>/dev/null |
    awk -F= '$1 == "Id" { id = $2 } $1 == "ControlGroup" { cg = $2 }
      $1 == "Description" { n = split($2, w, " "); if (w[1] == "tmux" && w[3] == "pane") { pane = w[4]; spid = w[n] } }
      /^$/ { if (pane != "") print id, pane, spid, cg; id = cg = pane = spid = "" }
      END { if (pane != "") print id, pane, spid, cg }')
  live=$(wt_live_panes)
  own=$(sed -n "s/^0:://p" "$proc/$$/cgroup" 2>/dev/null)
  while read -r unit pane spid cg; do
    [ -n "$unit" ] || continue
    [ "$cg" = "$own" ] && continue
    grep -qx "$spid $pane" <<<"$live" && continue
    if ! grep -q "^$spid " <<<"$live"; then
      case "$(cat "$proc/$spid/comm" 2>/dev/null)" in tmux*) continue ;; esac # alive but silent
    fi
    printf '%s %s\n' "$unit" "$cg"
  done <<<"$scopes"
}

# wt_scope_leftovers <cgroup> -- the live pids in a closed pane's scope, but for WT_ORPHAN_KEEP. A
# zombie is already dead, waiting on its parent, so it is not one. Nor is a descendant of a tmux
# server in the scope: a server started from a pane lives in that pane's scope, and so does every
# `run-shell` job it runs, which belongs to the live server, not the closed pane. Why: wind-down's
# `run-shell -b` reap ran in the lab server's scope, and orphan-gc killed it inside `git worktree
# remove`, leaving a registered worktree with no directory that held dispatch FAILED (ar-5133).
wt_scope_leftovers() {
  local proc="${WT_PROC_ROOT:-/proc}" procs="${WT_CGROUP_ROOT:-/sys/fs/cgroup}$1/cgroup.procs" pid comm stat p d servers=' '
  while read -r pid; do
    [ "$(cat "$proc/$pid/comm" 2>/dev/null)" != 'tmux: server' ] || servers+="$pid "
  done 2>/dev/null < "$procs"
  while read -r pid; do
    comm=$(cat "$proc/$pid/comm" 2>/dev/null) stat=$(cat "$proc/$pid/stat" 2>/dev/null)
    [[ "$comm" =~ ^($WT_ORPHAN_KEEP)$ ]] && continue
    [[ "${stat##*) }" == Z* ]] && continue
    if [ "$servers" != ' ' ]; then
      p=$pid d=0
      while [ "${p:-0}" -gt 1 ] && [ "$d" -lt 64 ]; do
        p=$(awk '$1 == "PPid:" { print $2; exit }' "$proc/$p/status" 2>/dev/null) d=$((d + 1))
        [[ "$servers" == *" $p "* ]] && continue 2
      done
    fi
    printf '%s\n' "$pid"
  done 2>/dev/null < "$procs"
}

# wt_scope_keeps <cgroup> -- true when the scope holds a process WT_ORPHAN_KEEP spares, so
# cgroup.kill, which ends every process in it, is off.
wt_scope_keeps() {
  local proc="${WT_PROC_ROOT:-/proc}" pid
  while read -r pid; do
    [[ "$(cat "$proc/$pid/comm" 2>/dev/null)" =~ ^($WT_ORPHAN_KEEP)$ ]] && return 0
  done 2>/dev/null < "${WT_CGROUP_ROOT:-/sys/fs/cgroup}$1/cgroup.procs"
  return 1
}

# WT_KILL_ROUNDS -- how many times a scope with a kept process is read and SIGKILLed by pid: a
# leftover that forks between the read and the kill leaves a child the next round ends.
WT_KILL_ROUNDS="${WT_KILL_ROUNDS:-3}"

# cmd_orphans [-n] -- end what nobody owns any more on this node: a Unity daemon whose editor is
# gone, in any project with ProjectSettings/ (the plugin stops its gamedev-mcp-server only on a
# clean quit, and reap ends one only in a landed tree, ar-228), and whatever a closed tmux pane
# left running, of any kind (wt_closed_pane_scopes; bats runs of ended sessions ran 25 hours,
# ar-3269). Each gets SIGTERM and WT_SETTLE_SECS to exit; a closed pane's leftover that outlives
# it gets SIGKILL. The orphan-gc runner runs this on a cadence: nothing signals the exit of a
# process that is not our child, and a pane can end with its whole server. rc 1 when one outlived
# its last signal, named by pid and project or scope.
cmd_orphans() {
  local dry=0 arg root pids rc=0 n=0
  for arg in "$@"; do
    case "$arg" in
    -n | --dry-run) dry=1 ;;
    *) panel_die "orphans: unknown argument: $arg" ;;
    esac
  done
  while IFS= read -r root; do
    [ -d "$root/ProjectSettings" ] || continue
    agent-core wt editor-open "$root" && continue
    pids=$(agent-core wt orphans-inside "$root" | paste -sd, -)
    [ -n "$pids" ] || continue
    n=$((n + 1))
    if [ "$dry" -eq 1 ]; then
      printf 'would end %s  %s\n' "$pids" "$root"
    elif agent-core wt end-orphans "$root" 2>/dev/null; then
      printf 'ended %s  %s\n' "$pids" "$root"
    else
      printf 'failed %s  %s: outlived SIGTERM\n' "$pids" "$root"
      rc=1
    fi
  # Each dir above a /Library/ in a binary's path is a candidate root; ProjectSettings/ picks the
  # project, so one under a dir named Library is still found.
  done < <(find "${WT_PROC_ROOT:-/proc}"/[0-9]*/exe -maxdepth 0 -lname '*/Library/*' -printf '%l\n' 2>/dev/null |
    awk -F'/Library/' '{ p = $1; print p; for (i = 2; i < NF; i++) { p = p "/Library/" $i; print p } }' | sort -u)
  local unit cg what pid left
  while read -r unit cg; do
    pids=$(wt_scope_leftovers "$cg")
    [ -n "$pids" ] || continue
    n=$((n + 1))
    what=$(for pid in $pids; do cat "${WT_PROC_ROOT:-/proc}/$pid/comm" 2>/dev/null; done | sort | uniq -c |
      awk '{ c = $1; $1 = ""; sub(/^ /, ""); printf "%s%s x%d", sep, $0, c; sep = ", " }')
    if [ "$dry" -eq 1 ]; then
      printf 'would end %s  %s (%s)\n' "$(paste -sd, - <<<"$pids")" "$unit" "$what"
      continue
    fi
    # shellcheck disable=SC2086 # one pid per word
    kill -TERM $pids 2>/dev/null
    # shellcheck disable=SC2086
    agent-core wt await-exit $pids
    left=$(wt_scope_leftovers "$cg")
    if [ -z "$left" ]; then
      printf 'ended %s  %s (%s)\n' "$(paste -sd, - <<<"$pids")" "$unit" "$what"
      continue
    fi
    # What outlives SIGTERM gets SIGKILL: bats sandboxes that respawned each other ran on past every
    # SIGTERM pass (ar-4050). A scope that holds nothing kept takes cgroup.kill, which ends all of it
    # at once, forks included; one with a kept process, or a kernel with no cgroup.kill, SIGKILL by
    # pid, read again each round for what forked between the read and the kill.
    if ! wt_scope_keeps "$cg" && { echo 1 > "${WT_CGROUP_ROOT:-/sys/fs/cgroup}$cg/cgroup.kill"; } 2>/dev/null; then
      # shellcheck disable=SC2086
      agent-core wt await-exit $left
      left=$(wt_scope_leftovers "$cg")
    fi
    local round=0
    while [ -n "$left" ] && [ "$round" -lt "$WT_KILL_ROUNDS" ]; do
      # shellcheck disable=SC2086
      kill -KILL $left 2>/dev/null
      # shellcheck disable=SC2086
      agent-core wt await-exit $left
      left=$(wt_scope_leftovers "$cg") round=$((round + 1))
    done
    if [ -z "$left" ]; then
      printf 'ended %s  %s (%s) by SIGKILL\n' "$(paste -sd, - <<<"$pids")" "$unit" "$what"
    else
      printf 'failed %s  %s: outlived SIGKILL\n' "$(paste -sd, - <<<"$left")" "$unit"
      rc=1
    fi
  done < <(wt_closed_pane_scopes)
  [ "$n" -gt 0 ] || panel_hint 'no orphans'
  return "$rc"
}
# Rust or bash: Bash: git and tmux glue for `wt` (10 to 22 outside-program lines per 100, no store) | carried by: stays | system: dispatch
