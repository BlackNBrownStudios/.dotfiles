# shellcheck shell=bash
# worktree lib: done (the cleanup from inside a session), branch pruning and gc.
# Functions and constants only. worktree.sh sources every part after it sets its globals (SELF, WT_ROOT, WT_SERVER, WT_LOG, WT_LOCK_DIR, WT_PROJECT_MAP)
# and the parts read them at call time, so source one on its own only after those are set; the order among parts does not matter.

# wt_other_agent <session> -- print "<window index> <pane id> <harness>" for each agent, of any harness, in <session>
# other than the pane `done` was run from ($TMUX_PANE, on the caller's own server), nothing when
# there is none; rc 2 when agent-panel cannot say. `done` kills the whole session by name, so a
# second window running an agent dies with it. agent-panel finds an agent by its session file in
# the pane's process tree, which holds where pane_current_command shows a version string, `node`
# or the wrapper; a read it could not finish is refused, not read as "no agent".
wt_other_agent() {
  local srv rows me=''
  srv=$(agent-core wt session-server "$1") || return 0
  [ -z "${TMUX_PANE:-}" ] || me="$(agent-core wt current-server)/$TMUX_PANE"
  rows=$(agent-panel list --json 2>/dev/null) || return 2
  jq -r --arg s "$srv" --arg t "$1" --arg me "$me" \
    'select(.server == $s and .tmux_session == $t and .pane != $me) | "\(.target | split(":")[-1]) \(.pane | split("/")[-1]) \(.harness // "claude")"' <<<"$rows"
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
  "${SELF%/*}/../../bin/wind-down" arm --session >/dev/null
}

# wt_done_close_cmd <name> -- the command that closes session <name>, naming its server when it is
# not the caller's: agents run in `lab`, and a close from `hub` with no -L found nothing and left
# the window, and so the tree, for good.
wt_done_close_cmd() {
  local srv on=''
  srv=$(agent-core wt session-server "$1") && [ "$srv" != "$(agent-core wt current-server)" ] && on="-L '$srv' "
  printf "%q %ssession '%s'" "${SELF%/*}/../../bin/tmux-close" "$on" "$1"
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
  # A main checkout and a clone stop here too: the kill below is by name, and a clone's is its repo's session.
  path="$(git -C "$path" rev-parse --show-toplevel 2>/dev/null)" && is_linked_checkout "$path" ||
    panel_die "not inside a git worktree: $target (a main checkout or a clone is not one; wt reap removes a landed clone)"
  name="$(basename "$path")"

  # Ask about the WORK, not the session -- the session is the thing we are about to kill, so
  # agent-core wt reap-reason would refuse every time by design.
  reason=$(wt_work_reason_fetched "$path") || panel_die "kept $name: $reason"

  # The kill below is by session name, and a session can hold more than the window `done` was
  # run from: a second window running claude would die with it, mid-turn. Refused here, while
  # the reason can still be read; close this window alone (wind-down, no --session) and run
  # `done` from the last one.
  other=$(wt_other_agent "$name") || panel_die "kept $name: agent-panel could not say whether another window runs an agent"
  other=${other%%$'\n'*}
  [ -z "$other" ] || panel_die "kept $name: window ${other%% *} (pane $(cut -d' ' -f2 <<<"$other")) still runs ${other##* }; close only this window, then run done from the last one"

  if ! panel_in_tmux && ! agent-core wt session-server "$name" >/dev/null; then
    # Nothing to defer around: no session to kill and no shell to lose.
    wt_reap "$path"
    return
  fi

  # Run from a Claude session in its own worktree session, the kill is the Stop hook's, not
  # a timer's: a `sleep 1` kill lands mid-turn, before the session's Stop hooks (register,
  # plan sync, spend, the wind-down fire) have run. Arming the wind-down sentinel hands the
  # kill and the reap to the Stop pipeline, last in line, and `fire` runs `reap --after-kill`.
  if wt_done_arm "$path" "$name"; then
    printf 'done: armed %s; its session closes at the next clean Stop, then its worktree is reaped unless something still holds it (log: %s)\n' \
      "$name" "$(store_dir spin-down)/fire.log"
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
  # themselves, the running-process check saw them, and every `done` since #652 was kept.
  #
  # The whole chain writes to $logf and exits 0. A refused reap exits 1, and tmux shows any
  # run-shell output or non-zero status in the active pane, even with -b: the refusal reason
  # is in done.log already, so nothing else may reach the pane.
  tmux run-shell -b -c / "{ sleep 1; $(wt_done_close_cmd "$name"); $me reap --after-kill '$path'; } >> '$logf' 2>&1; true" 2>/dev/null ||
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
  def=$(agent-core wt default-branch "$main") || return 0
  base=$(agent-core wt base-ref "$main" "$def") || return 0
  while IFS=' ' read -r b wtpath; do
    [ -z "$wtpath" ] || continue
    [[ "$b" == worktree-agent-* || "$b" =~ ^agent-[0-9]+(-[0-9]{6}-[0-9]{6}.*)?$ ]] || continue
    if [ "$dry" -eq 1 ]; then
      printf 'would delete %s\n' "$b"
    elif git -C "$main" branch -d "$b" >/dev/null 2>&1; then
      printf 'deleted %s\n' "$b"
    else
      printf 'kept %s\n' "$b"
    fi
  done < <(git -C "$main" branch --merged "$base" --format='%(refname:short) %(worktreepath)' 2>/dev/null)
}

# wt_gc_all_trees -- every entry under WT_ROOT gc judges, one path a line.
wt_gc_all_trees() {
  # A submodule's worktree goes first: it pins the superproject tree its git dir lives in,
  # so reaping it first frees that tree in this pass rather than the next night's.
  local d
  local -a later=()
  for d in "$WT_ROOT"/* "$WT_ROOT"/.[!.]*; do
    [ -d "$d" ] || continue
    # A dot dir is a tool's (.preview, .xdg-agent18) unless it is a linked worktree (.git
    # FILE): judged by `agent-core wt work-reason` alone, a git-less one with only caches would read as a
    # reapable husk, and one holding a clone would be listed as kept every night.
    case "${d##*/}" in .*) [ -f "$d/.git" ] || continue ;; esac
    if [ -f "$d/.git" ] && [[ "$(<"$d/.git")" == 'gitdir: '*/modules/*/worktrees/* ]]; then
      printf '%s\n' "$d"
    else
      later+=("$d")
    fi
  done
  [ "${#later[@]}" -eq 0 ] || printf '%s\n' "${later[@]}"
}

# wt_gc_idle <path> <reason> <dry> -- for a claimed tree whose session is only an idle prompt, close
# the session and print the tree's new `<state><TAB><action><TAB><reason>`: landed work is then
# reaped, unlanded work is held like any other. rc 1, printing nothing, when somebody is there.
wt_gc_idle() {
  local idle out line why words
  idle=$(agent-core wt idle-prompt "$1") || return 1
  if [ "$3" -eq 1 ]; then
    printf 'claimed\twould close\tan idle prompt, then %s\n' "${2/#its tmux session is live/reaped if nothing else is in it}"
    return 0
  fi
  # idle is `<server> [pid]...`: close the session (tmux-close refuses a world session), then wait for its
  # shells to go, so the tree is judged with nobody in it.
  read -ra words <<<"$idle"
  if ! out=$("${SELF%/*}/../../bin/tmux-close" -L "${words[0]}" session "$(panel_session_name "$1")" 2>&1); then
    printf 'claimed\tkept\t%s\n' "${out//$'\n'/ }"
    return 0
  fi
  [ "${#words[@]}" -le 1 ] || agent-core wt await-exit "${words[@]:1}"
  line=$(agent-core wt state "$1") why=${line#*$'\t'}
  printf '%s\tkept\t%s(idle prompt closed)\n' "${line%%$'\t'*}" "${why:+$why }"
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

  local -a candidates=() mains=() fetched=()
  local line path main
  if [ -n "$repo" ]; then
    [ -d "$repo" ] || panel_die "not a directory: $repo"
    repo=$(main_checkout "$repo") || panel_die "not inside a git repository: $repo"
    while IFS= read -r line; do
      candidates+=("${line%%$PANEL_TAB*}")
    done < <(agent-core wt worktrees-of "$repo")
  else
    while IFS= read -r line; do
      candidates+=("$line")
    done < <(wt_gc_all_trees)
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

  # One pruned fetch per repo before any tree is judged, so agent-core wt landed's remote-branch rule
  # reads the servers' branches as they are now. Never through a symlink: gc skips those, so it
  # does not fetch in the repo one points into.
  for path in "${candidates[@]}"; do
    [ ! -L "$path" ] && [ -e "$path/.git" ] && main=$(main_checkout "$path" 2>/dev/null) || continue
    [[ " ${fetched[*]-} " == *" $main "* ]] || { wt_fetch_pruned "$main"; fetched+=("$main"); }
  done

  # Each tree gets one state (agent-core wt state) and one action. HELD is the tree nobody will come back
  # for: kept for its work (dirty, unlanded) by an owner that is gone, so gc names it every
  # night rather than keeping it silently (2026-11-02: 30 of 70 playground trees, some for weeks).
  # A symlink or a dir git cannot resolve is NOT-A-WORKTREE and is skipped, so
  # it no longer inflates that count (2026-11-06: 12 of 44 "stranded" were such entries).
  local reaped=0 skipped=0 line state action hue reason ends out states='' w by=''
  local -x WT_SCAN_FILE
  wt_scan_open "${fetched[@]}" || panel_die "no scan file for the head pass"
  for path in "${candidates[@]}"; do
    line=$(agent-core wt state "$path")
    state=${line%%$'\t'*} reason=${line#*$'\t'}
    # The repos whose branches get pruned, taken before the reap (afterwards the tree is gone).
    # Never through a not-a-worktree entry, nor a clone's own: gc prunes no branch in either.
    if [ "$state" != not-a-worktree ] && main=$(main_checkout "$path" 2>/dev/null) && ! [ "$main" -ef "$path" ]; then
      [[ " ${mains[*]-} " == *" $main "* ]] || mains+=("$main")
    fi
    action=kept hue=$C_INP
    if [ "$state" = claimed ] && line=$(wt_gc_idle "$path" "$reason" "$dry"); then
      IFS=$'\t' read -r state action reason <<<"$line"
    fi
    case "$state" in
    landed | husk)
      # gc runs unattended, so a daemon it ends goes in the log by pid.
      ends=$(agent-core wt orphans-inside "$path" | paste -sd, -)
      if [ "$dry" -eq 1 ]; then
        action='would reap' hue=$C_SEL reaped=$((reaped + 1))
      elif out=$(wt_reap "$path" 2>&1 >/dev/null); then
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
  for w in $(agent-core wt gc-states); do
    by+="${by:+, }$w $(grep -cx -- "$w" <<<"$states")"
  done
  printf '\n%s of %s reapable, %s kept, %s skipped; %s%s\n' "$reaped" "${#candidates[@]}" \
    "$((${#candidates[@]} - reaped - skipped))" "$skipped" "$by" \
    "$([ "$dry" -eq 1 ] && printf ' (dry run, nothing removed)')"
}
# Rust or bash: Bash: git and tmux glue for `wt` (10 to 22 outside-program lines per 100, no store) | carried by: stays | system: dispatch
