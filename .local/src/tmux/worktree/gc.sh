# shellcheck shell=bash
# worktree lib: done, gc, orphans and the picker.
# Functions only, sourced by .local/src/tmux/worktree.sh, which owns the globals they read and the verbs
# that call them. No top-level side effect, so the sourcing order does not matter.

# wt_other_claude <session> -- print "<window index> <pane id>" for each Claude agent in <session>
# other than the pane `done` was run from ($TMUX_PANE, on the caller's own server), nothing when
# there is none; rc 2 when agent-panel cannot say. `done` kills the whole session by name, so a
# second window running claude dies with it. agent-panel finds an agent by its session file in
# the pane's process tree, which holds where pane_current_command shows a version string, `node`
# or the wrapper; a read it could not finish is refused, not read as "no agent".
wt_other_claude() {
  local srv rows me=''
  srv=$(wt_session_server "$1") || return 0
  [ -z "${TMUX_PANE:-}" ] || me="$(wt_current_server)/$TMUX_PANE"
  rows=$(agent-panel list --json 2>/dev/null) || return 2
  jq -r --arg s "$srv" --arg t "$1" --arg me "$me" \
    'select((.harness // "claude") == "claude" and .server == $s and .tmux_session == $t and .pane != $me) | "\(.target | split(":")[-1]) \(.pane | split("/")[-1])"' <<<"$rows"
}

# wt_done_arm <path> <name> -- arm the wind-down teardown for the Claude session `done` was
# run from, when that is the session being cleaned up: a Claude session (its id is in the
# env) whose pane is in <name>'s session, at <path>. Anything else (the keybinding, a plain
# shell, `done <other>`) has no Stop hook to wait for and takes the timed kill below.
wt_done_arm() {
  local sess cwd top
  [ -n "${CLAUDE_CODE_SESSION_ID:-}" ] && [ -n "${TMUX_PANE:-}" ] || return 1
  # arm records the worktree to reap only under WT_ROOT; without it the kill would run and no reap.
  case "$1" in "$WT_ROOT"/*) ;; *) return 1 ;; esac
  sess="$(tmux display-message -p -t "$TMUX_PANE" '#{session_name}' 2>/dev/null)"
  cwd="$(tmux display-message -p -t "$TMUX_PANE" '#{pane_current_path}' 2>/dev/null)"
  [ "$sess" = "$2" ] && [ -n "$cwd" ] || return 1
  top="$(git -C "$cwd" rev-parse --show-toplevel 2>/dev/null)" && [ "$top" = "$1" ] || return 1
  "${SELF%/*}/wind-down.sh" arm --session >/dev/null
}

# done [<name|path>] -- the whole cleanup, from INSIDE the session it is cleaning up.
#
# You cannot do this by hand, and that is the entire reason this verb exists: `tmux
# kill-session` takes your own shell with it, so any `wt reap` you chained after it never
# runs. The work has to be handed to something that outlives you, and the tmux SERVER is
# right there -- `run-shell -b` is a persistent daemon's job queue. wind-down has done it
# this way since the macOS nohup bug; this is the same trick with a name.
#
# The safety checks happen HERE, before anything is killed, because afterwards there is no
# terminal left to print a refusal to. A worktree holding real work must be refused while
# you can still read why.
cmd_done() {
  local target="${1:-$PWD}" path name reason other

  case "$target" in
  */*) path="$(realpath "$target" 2>/dev/null)" ;;
  *) path="$(realpath "$WT_ROOT/$target" 2>/dev/null)" ;; # a bare name means a worktree
  esac
  [ -n "$path" ] && [ -d "$path" ] || panel_die "no such worktree: $target"

  # Climb to the worktree ROOT. The keybinding passes #{pane_current_path}, which is wherever
  # you happened to cd to -- and from <worktree>/tests, basename gives "tests", so the kill
  # would miss and `git worktree remove` would simply error. wind-down learned this the same
  # way; --show-toplevel is the answer in both.
  path="$(git -C "$path" rev-parse --show-toplevel 2>/dev/null)" ||
    panel_die "not inside a git worktree: $target"
  name="$(basename "$path")"

  # Ask about the WORK, not the session -- the session is the thing we are about to kill, so
  # wt_reap_reason would refuse every time by design.
  reason=$(wt_work_reason_fetched "$path") || panel_die "kept $name: $reason"

  # The kill below is by session name, and a session can hold more than the window `done` was
  # run from: a second window running claude would die with it, mid-turn. Refused here, while
  # the reason can still be read; close this window alone (wind-down, no --session) and run
  # `done` from the last one.
  other=$(wt_other_claude "$name") || panel_die "kept $name: agent-panel could not say whether another window runs claude"
  other=${other%%$'\n'*}
  [ -z "$other" ] || panel_die "kept $name: window ${other% *} (pane ${other#* }) still runs claude; close only this window, then run done from the last one"

  if ! panel_in_tmux && ! wt_session_exists "$name"; then
    # Nothing to defer around: no session to kill and no shell to lose.
    cmd_reap "$path"
    return
  fi

  # Run from a Claude session in its own worktree session, the kill is the Stop hook's, not
  # a timer's: a `sleep 1` kill lands mid-turn, before the session's Stop hooks (register,
  # plan sync, spend, the wind-down fire) have run. Arming the wind-down sentinel hands the
  # kill and the reap to the Stop pipeline, last in line, and `fire` runs `reap --after-kill`.
  if wt_done_arm "$path" "$name"; then
    printf 'done: armed %s; its session closes at the next clean Stop, then its worktree is reaped unless something still holds it (log: %s)\n' \
      "$name" "$HOME/.agent/spin-down/fire.log"
    return
  fi

  local me logf
  me="$(printf '%q' "$SELF")"
  logf="$WT_LOG"
  mkdir -p "$(dirname "$logf")" 2>/dev/null

  # kill THEN reap, in one chain on the server. The deferred reap re-runs the FULL policy
  # including the live-session check -- which passes honestly by then, because the session it
  # would have objected to is the one just killed. Nothing is waived anywhere.
  #
  # `-c /` is load-bearing. A run-shell job starts in the cwd of the client that asked for it,
  # which is this shell, inside the tree: the chain and the reap it starts then held the tree
  # themselves, wt_process_inside saw them, and every `done` since #652 was kept.
  #
  # The whole chain writes to $logf and exits 0. A refused reap exits 1, and tmux shows any
  # run-shell output or non-zero status in the active pane, even with -b: the refusal reason
  # is in done.log already, so nothing else may reach the pane.
  tmux run-shell -b -c / "{ sleep 1; $(printf '%q' "${SELF%/*}/close.sh") session '$name'; $me reap --after-kill '$path'; } >> '$logf' 2>&1; true" 2>/dev/null ||
    panel_die "could not schedule the teardown on the tmux server"

  printf 'done: killing %s, then reaping its worktree unless something still holds it (log: %s)\n' "$name" "$logf"
}

# wt_prune_branches <main> <dry> -- delete the slot branches (agent-N, agent-N-<stamp>,
# worktree-agent-*) that
# are merged into the trunk and checked out in no worktree, which `reap` leaves when `-d`
# refused at the time (2026-11-06: 11 in dotfiles, 5 in private). `-d`, never `-D`, so git
# re-checks every one. Prints one line per branch: "deleted <b>" or "kept <b>".
wt_prune_branches() {
  local main="$1" dry="$2" def base b wtpath
  def=$(wt_default_branch "$main") || return 0
  base=$(wt_base_ref "$main" "$def") || return 0
  while IFS=' ' read -r b wtpath; do
    [ -z "$wtpath" ] || continue
    case "$b" in
    agent-[0-9] | agent-[0-9][0-9] | worktree-agent-*) ;;
    agent-[0-9]-[0-9][0-9][0-9][0-9][0-9][0-9]-[0-9][0-9][0-9][0-9][0-9][0-9]*) ;;
    agent-[0-9][0-9]-[0-9][0-9][0-9][0-9][0-9][0-9]-[0-9][0-9][0-9][0-9][0-9][0-9]*) ;;
    *) continue ;;
    esac
    if [ "$dry" -eq 1 ]; then
      printf 'would delete %s\n' "$b"
    elif git -C "$main" branch -d "$b" >/dev/null 2>&1; then
      printf 'deleted %s\n' "$b"
    else
      printf 'kept %s\n' "$b"
    fi
  done < <(git -C "$main" branch --merged "$base" --format='%(refname:short) %(worktreepath)' 2>/dev/null)
}

cmd_gc() {
  local dry=0 tsv=0 repo='' arg
  for arg in "$@"; do
    case "$arg" in
    -n | --dry-run) dry=1 ;;
    --tsv) tsv=1 ;;
    -*) panel_die "gc: unknown flag: $arg" ;;
    *) repo="$arg" ;;
    esac
  done

  local -a candidates=()
  local d line path
  if [ -n "$repo" ]; then
    [ -d "$repo" ] || panel_die "not a directory: $repo"
    repo=$(wt_main_repo "$repo") || panel_die "not inside a git repository: $repo"
    while IFS= read -r line; do
      candidates+=("${line%%$PANEL_TAB*}")
    done < <(wt_worktrees_of "$repo")
  else
    # A submodule's worktree goes first: it pins the superproject tree its git dir lives in,
    # so reaping it first frees that tree in this pass rather than the next night's.
    local -a later=()
    for d in "$WT_ROOT"/* "$WT_ROOT"/.[!.]*; do
      [ -d "$d" ] || continue
      # A dot dir is a tool's (.preview, .xdg-agent18) unless it is a linked worktree (.git
      # FILE): judged by wt_work_reason alone, a git-less one with only caches would read as a
      # reapable husk, and one holding a clone would be listed as kept every night.
      case "${d##*/}" in .*) [ -f "$d/.git" ] || continue ;; esac
      if [ -f "$d/.git" ] && [[ "$(<"$d/.git")" == 'gitdir: '*/modules/*/worktrees/* ]]; then
        candidates+=("$d")
      else
        later+=("$d")
      fi
    done
    candidates+=(${later[@]+"${later[@]}"})
  fi

  # An empty candidate list is a RESULT, not a success. Every silent-success bug in this
  # tree has looked exactly like a sweep that ran over nothing and said "done".
  if [ "${#candidates[@]}" -eq 0 ]; then
    # A repo whose every tree is gone can still hold merged slot branches `-d` refused earlier.
    if [ -n "$repo" ]; then
      wt_prune_branches "$repo" "$dry" | sed "s|^|${repo##*/}: |" >&2
    fi
    if [ "$tsv" -eq 1 ]; then
      panel_hint "no worktrees to consider${repo:+ in $repo}" >&2
    else
      panel_hint "no worktrees to consider${repo:+ in $repo}"
    fi
    return 0
  fi

  # One pruned fetch per repo before any tree is judged, so wt_landed's remote-branch rule
  # reads the servers' branches as they are now. Never through a symlink: gc skips those, so it
  # does not fetch in the repo one points into.
  local main
  for path in "${candidates[@]}"; do
    [ ! -L "$path" ] && [ -f "$path/.git" ] && main=$(wt_main_repo "$path" 2>/dev/null) || continue
    wt_fetch_pruned "$main"
  done

  # Each tree gets one state (wt_state) and one action. HELD is the tree nobody will come back
  # for: kept for its work (dirty, unlanded) by an owner that is gone, so gc names it every
  # night rather than keeping it silently (2026-11-02: 30 of 70 playground trees, some for weeks).
  # A symlink, a main checkout or a dir git cannot resolve is NOT-A-WORKTREE and is skipped, so
  # it no longer inflates that count (2026-11-06: 12 of 44 "stranded" were such entries).
  local reaped=0 skipped=0 line state action hue reason ends out states='' w by=''
  local -a mains=()
  for path in "${candidates[@]}"; do
    line=$(wt_state "$path")
    state=${line%%$'\t'*} reason=${line#*$'\t'}
    # The repos whose branches get pruned, taken before the reap (afterwards the tree is gone).
    # Never through a not-a-worktree entry: a symlink or a plain dir with its own clone is not
    # a repo gc manages.
    if [ "$state" != not-a-worktree ] && main=$(wt_main_repo "$path" 2>/dev/null); then
      [[ " ${mains[*]-} " == *" $main "* ]] || mains+=("$main")
    fi
    action=kept hue=$C_INP
    case "$state" in
    landed | husk)
      # gc runs unattended, so a daemon it ends goes in the log by pid.
      ends=$(wt_orphans_inside "$path" | paste -sd, -)
      if [ "$dry" -eq 1 ]; then
        action='would reap' hue=$C_SEL reaped=$((reaped + 1))
      elif out=$(cmd_reap "$path" 2>&1 >/dev/null); then
        action=reaped hue=$C_SEL reaped=$((reaped + 1))
      else
        # Still the state it was judged in; the reason says why the reap refused.
        reason=$out
      fi
      [ -z "$ends" ] || reason+="${reason:+ }(orphan daemon $ends)"
      ;;
    not-a-worktree)
      action=skipped
      skipped=$((skipped + 1))
      ;;
    esac
    states+="$state"$'\n'

    if [ "$tsv" -eq 1 ]; then
      printf '%s\t%s\t%s\t%s\t%s\n' "$state" "$action" "${path##*/}" "$path" "$reason"
    else
      printf '%s%-10s%s  %-28s %-14s %s%s%s\n' "$hue" "$action" "$C_OFF" "${path##*/}" "$state" "$C_DIM" "$reason" "$C_OFF"
    fi
  done

  # After the loop, so a branch whose tree was reaped just now (and kept by `-d`) is seen too.
  local pruned='' got
  for main in ${mains[@]+"${mains[@]}"}; do
    got=$(wt_prune_branches "$main" "$dry" | sed "s|^|${main##*/}: |")
    [ -z "$got" ] || pruned+="${pruned:+$'\n'}$got"
  done

  if [ "$tsv" -eq 1 ]; then
    [ -z "$pruned" ] || printf '%s\n' "$pruned" >&2
    return 0
  fi
  [ -z "$pruned" ] || printf '\nbranches:\n%s\n' "$pruned"
  for w in $WT_GC_STATES; do
    by+="${by:+, }$w $(grep -cx -- "$w" <<<"$states")"
  done
  printf '\n%s of %s reapable, %s kept, %s skipped; %s%s\n' "$reaped" "${#candidates[@]}" \
    "$((${#candidates[@]} - reaped - skipped))" "$skipped" "$by" \
    "$([ "$dry" -eq 1 ] && printf ' (dry run, nothing removed)')"
}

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
    wt_editor_open "$root" && continue
    pids=$(wt_orphans_inside "$root" | paste -sd, -)
    [ -n "$pids" ] || continue
    n=$((n + 1))
    if [ "$dry" -eq 1 ]; then
      printf 'would end %s  %s\n' "$pids" "$root"
    elif wt_end_orphans "$root" 2>/dev/null; then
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
    wt_await_exit $pids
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
      wt_await_exit $left
      left=$(wt_scope_leftovers "$cg")
    fi
    local round=0
    while [ -n "$left" ] && [ "$round" -lt "$WT_KILL_ROUNDS" ]; do
      # shellcheck disable=SC2086
      kill -KILL $left 2>/dev/null
      # shellcheck disable=SC2086
      wt_await_exit $left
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

cmd_pick() {
  panel_need fzf
  panel_fzf_opts
  panel_fzf_table
  panel_fzf_layout

  local me picked
  me="$(printf '%q' "$SELF")"

  picked="$(cmd_list | fzf "${PANEL_FZF_OPTS[@]}" "${PANEL_FZF_TABLE[@]}" \
    --with-nth=5 \
    --prompt='worktree > ' \
    --header='enter land · ctrl-n new · ctrl-x reap · ctrl-r reload' \
    --bind="ctrl-n:become($me new)" \
    --bind="ctrl-x:execute($me reap {1} || (printf '\n[any key]'; read -r -n1))+reload($me --list)" \
    --bind="ctrl-r:reload($me --list)" \
    "${PANEL_FZF_LAYOUT[@]}" \
    --preview="$me preview {1}" |
    cut -f1)"

  [ -n "$picked" ] || return 0
  wt_land "$picked"
}
