# shellcheck shell=bash
# worktree lib: land, settle, reap and revive.
# Functions and constants only. worktree.sh sources every part after it sets its globals (SELF, WT_ROOT, WT_SERVER, WT_LOG, WT_LOCK_DIR, WT_PROJECT_MAP)
# and the parts read them at call time, so source one on its own only after those are set; the order among parts does not matter.

# wt_land <path> -- ensure the session for an EXISTING worktree, then go there.
wt_land() {
  local path="$1" name
  [ -d "$path" ] || panel_die "no such worktree: $path"
  name="$(basename "$path")"
  WT_SERVER=$(agent-core wt agent-world "$name" || printf %s "$WT_SERVER")
  agent-core wt ensure-session "$name" "$path" || panel_die "could not create session $name"
  agent-core wt focus "$name"
}

# wt_settle <path> -- after the kill and before the reap: let the killed session's processes
# finish exiting, so the reap does not count them. `kill-session` only SIGHUPs the panes and
# returns, and the reap ran in that same instant: from #681 to 2026-11-03, 57 of the last 60
# done.log lines were "a running process is inside it", for slots whose sessions were gone.
# A process whose BINARY lives in the tree (Unity's gamedev-mcp-server, in Library/) is
# reparented to systemd and never exits, so it is told to. Nothing is waited on or killed
# while a session or pane is still in the tree (a window-scope wind-down): reap refuses that
# anyway. waitpid's timeout is a guard; whatever is still there afterwards is what reap reports.
wt_settle() {
  local path="$1" pids
  agent-core wt session-server "$(panel_session_name "$path")" >/dev/null && return 0
  agent-core wt pane-inside "$path" && return 0
  pids=$(agent-core wt pids-inside "$path" exe)
  # shellcheck disable=SC2086 # one pid per word
  [ -z "$pids" ] || kill -TERM $pids 2>/dev/null
  pids=$( { agent-core wt pids-inside "$path"; agent-core wt pids-inside "$path" exe; } | sort -u)
  # shellcheck disable=SC2086
  [ -z "$pids" ] || agent-core wt await-exit $pids
}

# wt_reap [--after-kill] <path> -- cmd_reap, holding the slot's claim from its check to the removal, so a
# `wt new` never picks the tree while it goes (ar-11282). Every reap goes through here.
wt_reap() {
  local a=("$@") path rc=0
  [ "${a[0]:-}" != --after-kill ] || a=("${a[@]:1}")
  path="$(realpath "${a[0]:-$PWD}" 2>/dev/null)" || panel_die "no such path: ${a[0]:-$PWD}"
  agent-core wt slot-take "${path##*/}" || panel_fail "kept ${path##*/}: a wt new is preparing it" || return 1
  cmd_reap "$@" || rc=$?
  agent-core wt slot-drop "${path##*/}"
  return "$rc"
}

cmd_reap() {
  local settle=0 path reason main name branch
  [ "${1:-}" = --after-kill ] && settle=1 && shift
  path="$(realpath "${1:-$PWD}" 2>/dev/null)" || panel_die "no such path: ${1:-$PWD}"
  [ "$settle" -eq 0 ] || wt_settle "$path"
  if reason=$(wt_work_reason_fetched "$path") && reason=$(agent-core wt occupied-reason "$path"); then
    :
  else
    panel_fail "kept $(basename "$path"): $reason" || return 1
  fi
  agent-core wt end-leftovers "$path" || return 1

  name="$(basename "$path")"
  # A husk or a clone under the root has no worktree for git to remove, and the work and occupied
  # reasons above have just proved nothing is only there and nobody is in it.
  if reason=$(agent-core wt whole-dir "$path"); then
    rm -rf -- "$path" || panel_fail "could not remove $path" || return 1
    printf 'reaped %s (%s)\n' "$name" "$reason"
    return 0
  fi

  main=$(main_checkout "$path") || panel_die "cannot resolve the repo for $path"
  # Captured BEFORE the removal -- afterwards there is no worktree left to ask.
  branch="$(git -C "$path" branch --show-current 2>/dev/null)"

  # From the MAIN repo, never from inside the directory being removed. git's own dirty check
  # runs again here, which is a second lock on the same door -- deliberately, because
  # agent-core wt reap-reason's snapshot and this moment are not the same instant.
  #
  # Except for submodules: git refuses ANY worktree with an initialised submodule ("working
  # trees containing submodules cannot be moved or removed"), clean or not, so `done` never
  # removed a unity-core-playground worktree and they piled up at 15-20 GB each. agent-core wt dirty-count
  # already counts edits, untracked files and unpushed commits inside submodules, so a tree it
  # calls clean is safe to remove with --force; the count is taken again right before.
  #
  # The policy passed above, so the hold's lock comes off here, and a refusal puts it back: the
  # tree is staying. A tree that never had one fails the unlock harmlessly. Another tool's lock
  # stays on even if it appeared after the policy check, so git refuses the removal below.
  local out dirty
  agent-core wt foreign-lock "$path" >/dev/null || git -C "$main" worktree unlock "$path" 2>/dev/null || :
  if ! out=$(git -C "$main" worktree remove "$path" 2>&1); then
    case "$out" in
    *'containing submodules'*)
      if ! dirty=$(agent-core wt dirty-count "$path"); then
        out="git status fails: $dirty"
      elif [ "$dirty" -eq 0 ]; then
        out=$(git -C "$main" worktree remove --force "$path" 2>&1) && out=''
      fi
      ;;
    esac
    if [ -n "$out" ]; then
      agent-core wt hold "$path"
      panel_fail "git worktree remove refused $path: $out" || return 1
    fi
  fi

  # Take the branch with it: every cut starts a new one (agent-core wt branch-name), so a branch reap
  # leaves behind is never used again.
  #
  # `-d`, never `-D`. git's own safe-delete refuses a branch that is not merged into HEAD or
  # its upstream -- which is very nearly reap's own "landed" rule, enforced independently by
  # git. If it refuses, the branch stays and we say so; there is no forcing here either.
  if [ -n "$branch" ] && [ "$branch" != '(detached)' ]; then
    if git -C "$main" branch -d "$branch" >/dev/null 2>&1; then
      printf 'reaped %s (branch %s deleted)\n' "$name" "$branch"
    else
      printf 'reaped %s (branch %s kept: git will not safely delete it)\n' "$name" "$branch"
    fi
    return 0
  fi

  printf 'reaped %s\n' "$name"
}

# wt_repo_of_name <basename> -- the main repo whose worktrees are named `<repo>-...` with this
# basename, the longest repo name winning (`dotfiles-private-agent-1` is not dotfiles'). A reaped
# tree leaves git nothing to ask, so the name is all there is to go on.
wt_repo_of_name() {
  local main repo best='' len=0
  while IFS= read -r main; do
    [ -n "$main" ] || continue
    repo=$(panel_session_name "$main")
    case "$1" in "$repo"-?*) [ "${#repo}" -le "$len" ] || { best="$main" len=${#repo}; } ;; esac
  done < <(agent-core wt scan-repos)
  [ -n "$best" ] && printf '%s\n' "$best"
}

# cmd_revive <path> [--branch <b>] -- put a reaped worktree back at <path>, for a conversation
# that has to resume there: `claude --resume` finds a session by the directory it ran in, and a
# session that closed over its own ask had its clean tree reaped by wind-down (agent-ask reopen).
# On <b> when that branch is still here, on its trunk remote or on origin, else on a new branch off the trunk, as
# `new` cuts one; held like any tree `new` makes. Under `new`'s lock, so a cut cannot take the
# slot mid-add. A tree already at <path> on <b> is left as it is; anything else there, or a
# live session under the name, is another session's slot now, and is refused.
cmd_revive() {
  local path='' branch='' name main repo n def base remote cause
  while [ $# -gt 0 ]; do
    case "$1" in
    --branch) branch="${2:-}"; shift 2 || panel_die "--branch needs a value" ;;
    *) path="$1"; shift ;;
    esac
  done
  [ -n "$path" ] || panel_die "usage: wt revive <path> [--branch <b>]"
  case "$path" in
  *.bundle)
    [ -f "$path" ] || panel_die "no such bundle: $path"
    [ -z "$branch" ] || panel_die "--branch does not apply to a bundle: it revives on its own branch"
    wt_revive_bundle "$(realpath "$path")"
    return
    ;;
  esac
  # A conversation started in a subdirectory revives the whole tree.
  case "$path" in "$WT_ROOT"/*/*) path="${path#"$WT_ROOT"/}" && path="$WT_ROOT/${path%%/*}" ;; esac
  name="${path##*/}"
  [ "$branch" != HEAD ] || branch=''
  # A tree still there is kept unless it is on another branch: then `new` re-cut the slot.
  if [ -e "$path" ] || [ -L "$path" ]; then
    is_linked_checkout "$path" && { [ -z "$branch" ] || [ "$(git -C "$path" branch --show-current 2>/dev/null)" = "$branch" ]; } ||
      panel_die "$name is taken: another tree is there now"
    printf 'kept %s\n' "$name"
    return 0
  fi
  [ "${path%/*}" = "$WT_ROOT" ] || panel_die "not a worktree path: $path is not directly under $WT_ROOT"
  ! agent-core wt session-server "$name" >/dev/null || panel_die "$name is taken: a live session holds the name"
  main=$(wt_repo_of_name "$name") || panel_die "no repo cuts worktrees named like $name"
  repo=$(panel_session_name "$main")
  wt_repo_lock "$repo"
  ! agent-core wt slot-claimed "$name" || panel_die "$name is taken: a wt new is preparing it"
  remote=$(agent-core wt trunk-remote "$main") || panel_die "cannot tell which remote $main lands on"
  cause=$(host_creds repo_fetch "$main" 0 "$remote") || panel_warn "fetch failed${cause:+ ($cause)}; reviving off the local refs"
  # A registration that outlived its directory (`rm -rf` past the hold) would make git refuse the
  # add: wt's own hold comes off and prune drops it. Another tool's lock stays, and the add fails.
  local held
  held=$(git -C "$main" worktree list --porcelain 2>/dev/null | awk -v w="worktree $path" \
    '$0 == w { f = 1; next } /^worktree / { f = 0 } f && /^locked/ { sub(/^locked ?/, ""); print; exit }')
  [[ "$held" != "${WT_HOLD_REASON%%:*}:"* ]] || git -C "$main" worktree unlock "$path" 2>/dev/null || :
  git -C "$main" worktree prune 2>/dev/null || :
  def=$(agent-core wt default-branch "$main") || panel_die "cannot resolve the default branch of $main"
  [ "$branch" != "$def" ] || branch=''
  mkdir -p "$WT_ROOT" || panel_die "cannot create $WT_ROOT"
  if [ -n "$branch" ] && git -C "$main" show-ref --verify --quiet "refs/heads/$branch"; then
    host_creds git -C "$main" worktree add --quiet "$path" "$branch" >&2 || panel_die "git worktree add failed: $path"
  elif [ -n "$branch" ] && git -C "$main" show-ref --verify --quiet "refs/remotes/$remote/$branch"; then
    host_creds git -C "$main" worktree add --quiet "$path" -b "$branch" "$remote/$branch" >&2 || panel_die "git worktree add failed: $path"
  elif [ -n "$branch" ] && git -C "$main" show-ref --verify --quiet "refs/remotes/origin/$branch"; then
    host_creds git -C "$main" worktree add --quiet "$path" -b "$branch" "origin/$branch" >&2 || panel_die "git worktree add failed: $path"
  else
    base=$(agent-core wt base-ref "$main" "$def") || panel_die "no $def in $main to branch from"
    n="${name#"$repo"-}"
    branch=$(agent-core wt branch-name "$main" "${n#agent-}")
    host_creds git -C "$main" worktree add --quiet "$path" -b "$branch" "$base" >&2 || panel_die "git worktree add failed: $path"
  fi
  agent-core wt heal-submodule-urls "$path"
  agent-core wt hold "$path"
  printf 'revived %s on %s\n' "$name" "$branch"
}
# Rust or bash: Bash: git and tmux glue for `wt` (10 to 22 outside-program lines per 100, no store) | carried by: stays | system: dispatch
