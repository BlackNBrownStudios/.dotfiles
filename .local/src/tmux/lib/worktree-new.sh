# shellcheck shell=bash
# worktree lib: the new verb: ensure_session, cmd_new, the remote cut, hold, prepare, cmd_prepare.
# Functions and constants only. worktree.sh sources every part after it sets its globals (SELF, WT_ROOT, WT_SERVER, WT_LOG, WT_LOCK_DIR, WT_PROJECT_MAP)
# and the parts read them at call time, so source one on its own only after those are set; the order among parts does not matter.

# wt_ensure_session <name> <dir> -- panel_ensure_session, plus the one thing it cannot do.
wt_ensure_session() {
  local name="$1" dir="$2"
  [ -n "$WT_NEW_CMD" ] || {
    panel_ensure_session "$name" "$dir"
    return
  }
  tmux has-session -t "=$name" 2>/dev/null && return 0
  wt_pane_cmd "$WT_NEW_CMD" || return 1
  tmux new-session -ds "$name" -c "$dir" "$WT_PANE_RUN" || { rm -f -- "$WT_PANE_FILE"; return 1; }
}

cmd_new() {
  local dir="$PWD" detach=0 host='' pin=''
  while [ $# -gt 0 ]; do
    case "$1" in
    --base)
      pin="${2:-}"
      [ -n "$pin" ] || panel_die "--base needs a commit"
      shift 2
      ;;
    --host)
      host="${2:-}"
      [ -n "$host" ] || panel_die "--host needs a fleet worker name"
      shift 2
      ;;
    -c | --cwd)
      dir="${2:-}"
      shift 2 || panel_die "-c needs a directory"
      ;;
    --server)
      WT_SERVER="${2:-}"
      [ -n "$WT_SERVER" ] || panel_die "--server needs a tmux server name"
      shift 2
      # The session goes to that server, not the caller's, so take the outside-tmux path:
      # prepare here, then create the session detached.
      unset TMUX
      ;;
    -d | --detach)
      detach=1
      shift
      ;;
    --claude)
      WT_NEW_CMD='claude-acct run'
      shift
      ;;
    *) panel_die "new: unknown arg: $1" ;;
    esac
  done
  [ -z "$host" ] || { wt_new_remote "$host" "$dir" "$pin"; return; }
  # tmux reports a pane whose directory was deleted as `<path> (deleted)`, which is how Linux
  # reads /proc/<pid>/cwd. `new` only needs the REPO, so the same path re-created is as good
  # as the original; if nothing is there now, say so rather than "not a directory".
  case "$dir" in
  *' (deleted)')
    dir="${dir% (deleted)}"
    [ -d "$dir" ] || panel_die "this pane's directory was deleted: $dir (cd into the repo and retry)"
    ;;
  esac
  [ -d "$dir" ] || panel_die "not a directory: $dir"

  local main repo def n kind path name start cands
  main=$(main_checkout "$dir") || panel_die "not inside a git repository: $dir"
  repo=$(panel_session_name "$main")

  WT_SERVER=$(agent-core wt agent-world || printf %s "$WT_SERVER")

  # Prefix+F runs this with its output thrown away, so until the session exists the status
  # line is the only place to say anything.
  # `command tmux`: the message is for the client that pressed the key, which is on $TMUX's
  # server even when the session is headed for another.
  panel_in_tmux && command tmux display-message -d 20000 "wt: finding a free $repo slot..." 2>/dev/null

  # The slot is chosen BEFORE the fetch, against the trunk already on disk: that is what makes
  # landing instant. Safe, because the trunk only moves forward -- a worktree landed on the
  # old tip is landed on the new one.
  def=$(agent-core wt default-branch "$main") || panel_die "cannot resolve the default branch of $main"
  agent-core wt base-ref "$main" "$def" >/dev/null || panel_die "no $def in $main to branch from"
  cands=$(agent-core wt slot-candidates "$repo" "$main")
  wt_repo_lock "$repo"
  # The slot is this run's: the claim holds it and the repo lock goes, so the fetch below holds no other `wt new`.
  wt_claim_slot "$repo" "$main" "$cands" || return
  path="$WT_ROOT/$repo-agent-$n"
  name="$repo-agent-$n"

  # In tmux: create the session now, running the slow half in its first pane, and go there.
  # Doing that work in the background first meant ~20 s of nothing (a whole asset-library
  # fetch, once), then a switch-client that yanked you out of wherever you had gone since.
  # From here the live session is what claims the slot -- wt_next_slot skips any slot with
  # one -- so the claim goes on return, and a second press, already past the lock, takes the NEXT slot.
  if panel_in_tmux; then
    command tmux display-message "wt: $kind $name, opening it" 2>/dev/null
    start="$path"
    [ "$kind" = recycle ] || start="$main"
    # WT_NEW_CMD rides as an argument: the pane gets the SERVER's environment, not ours, and
    # `new-session -e` would leave it in the session's, where every later window inherits it.
    # The argument is its `wt run` (wt_pane_cmd), never the command itself, which can pass tmux's limit.
    wt_pane_cmd "$WT_NEW_CMD" || panel_die "could not stage the pane command for $name"
    tmux new-session -ds "$name" -c "$start" \
      "$(printf '%q ' "$SELF" _prepare "$main" "$path" "$n" "$kind" "$WT_PANE_RUN" "$pin")" ||
      { rm -f -- "$WT_PANE_FILE"; panel_die "could not create session $name"; }
    printf '%s\n' "$name"
    if [ "$detach" = 1 ]; then
      :
    else
      agent-core wt focus "$name"
    fi
    return 0
  fi

  wt_prepare "$main" "$path" "$n" "$kind" "$pin" || exit 1
  wt_ensure_session "$name" "$path" || panel_die "could not create session $name"
  printf '%s\n' "$name"
  [ "$detach" = 1 ] || panel_focus_session "$name"
}

# wt_claim_slot <repo> <main> <candidates> -- pick a slot (wt_next_slot) and claim it, setting the caller's n and kind. In
# this shell, not a subshell, as the claim's EXIT trap must live as long as `new`. A reap that took the slot's
# claim after the pick read it (wt_slot_take) keeps it, so pick again: the pick skips a claimed slot, and the
# reap's tree is gone or kept once it lets go. Bounded, as each lost race is a different reap (ar-11282).
wt_claim_slot() {
  local slot _try
  for _try in 1 2 3; do
    slot=$(agent-core wt next-slot "$1" "$2" -- $3) || return
    n="${slot%%$PANEL_TAB*}"
    kind="${slot#*$PANEL_TAB}"
    agent-core wt slot-claim "$1-agent-$n" "$1" && { trap "agent-core wt slot-drop $1-agent-$n" EXIT; return 0; }
  done
  panel_die "could not claim a $1 slot: a reap held each one picked"
}

# wt_new_remote <host> <dir> [<commit>] -- `new` (with --base <commit>) on a fleet worker (fleet-hosts.sh): the same verb runs
# there over ssh, detached (a remote session has no client here to focus), on the same tmux
# server, with WT_NEW_CMD passed as its environment. <dir> is a path on the worker. Prints the
# session name the worker printed.
wt_new_remote() {
  local host="$1" dir="$2" pin="${3:-}" out args=(new --detach -c "$dir")
  # shellcheck source=../../lib/fleet-hosts.sh
  . "${FLEET_HOSTS_LIB:-${SELF%/*}/../../lib/fleet-hosts.sh}" || exit 1
  [ -z "${WT_SERVER:-}" ] || args+=(--server "$WT_SERVER")
  # The worker's own fetch brings the commit, as here; one still missing there fails its cut (wt_prepare).
  [ -z "$pin" ] || args+=(--base "$pin")
  out=$(fleet_host_run "$host" WT_NEW_CMD="${WT_NEW_CMD:-}" wt "${args[@]}") ||
    panel_die "could not open a session on $host"
  printf '%s\n' "${out##*$'\n'}"
}

# wt_hold <path> -- git-lock a worktree, so that only `reap` can remove it.
#
# agent-core wt reap-reason binds only the callers that ask it. On 2026-11-06 a session cleaning up after
# its finished run typed `git worktree remove` on dotfiles-agent-4, 57 s after dispatch had
# re-cut that slot for another session; the tree was clean, so git let it go. A lock is the one
# check git makes itself, so it binds every harness, the WorktreeRemove hook and any script:
# `remove`, `remove --force` and `move` refuse, and `prune` skips it. Only `rm -rf` and
# `remove -f -f` get past, and wt_next_slot clears what those leave.
wt_hold() {
  local out
  out=$(git -C "$1" worktree lock --reason "$WT_HOLD_REASON" "$1" 2>&1) && return 0
  case "$out" in
  *'already locked'*) ;;
  *) panel_warn "could not lock $(basename "$1"): $out" ;;
  esac
}

# wt_prepare <main> <path> <n> <recycle|fresh> [<commit>] -- the slow half of `new`: fetch, then start a
# new branch (agent-core wt branch-name) at the trunk, or at <commit> when one is pinned (`new --base`: it must
# exist after the fetch, else the cut fails rather than falling back to the trunk), by resetting the
# idle worktree in place or cutting a fresh one.
wt_prepare() {
  local main="$1" path="$2" n="$3" kind="$4" pin="${5:-}" def base cause remote branch
  remote=$(agent-core wt trunk-remote "$main") || return 1
  # Best-effort: an offline machine still gets a worktree, just off the last-known trunk.
  cause=$(host_creds repo_fetch "$main" 0 "$remote") || panel_warn "fetch failed${cause:+ ($cause)}; cutting off the local trunk"
  if [ -n "$pin" ]; then
    base=$(git -C "$main" rev-parse --verify --quiet "$pin^{commit}") ||
      panel_fail "--base $pin is no commit in $main after the fetch" || return 1
  else
    def=$(agent-core wt default-branch "$main") || panel_fail "cannot resolve the default branch of $main" || return 1
    base=$(agent-core wt base-ref "$main" "$def") || panel_fail "no $def in $main to branch from" || return 1
  fi

  if [ "$kind" = recycle ]; then
    host_creds agent-core wt recycle "$path" "$n" "$base" || panel_fail "could not reset idle worktree $path onto $base" || return 1
    panel_warn "reusing idle $(basename "$path"), reset onto $base"
  else
    mkdir -p "$WT_ROOT" || panel_fail "cannot create $WT_ROOT" || return 1
    branch=$(agent-core wt branch-name "$main" "$n") || panel_fail "no branch name for $path (its trunk remote, above)" || return 1
    host_creds git -C "$main" worktree add "$path" -b "$branch" "$base" >&2 ||
      panel_fail "git worktree add failed: $path" || return 1
    # A fresh tree leaves its submodules to the repo's own setup, which needs a working URL.
    agent-core wt heal-submodule-urls "$path"
  fi
  wt_link_vendor "$main" "$path"
  # A tracked link into a crate's build (dotfiles' .local/bin/agent-queue) dangles until the crate is
  # built, so the tree borrows the main checkout's build, which dotfiles-autopull keeps current (ar-8514).
  crate_borrow "$main" "$path" || panel_warn "a crate build named above does not run in $(basename "$path"); cargo build --release in its crate builds it"
  wt_hold "$path"
}

# wt_link_vendor <main> <path> -- link the tree's tests/vendor (bats and its helpers, git-ignored,
# cloned once into the main checkout by `make -C tests bootstrap`) to the main checkout's, so
# tests/run-bats.sh runs there with no search. Sessions in trees without it hunted for bats with
# `find /` (109 hand-methods denies in 7 days to 2026-11-23). Nothing to do when the main checkout
# has none, the tree has one already, or the repo does not ignore the path (a link would be dirt).
wt_link_vendor() {
  local src="$1/tests/vendor" v="$2/tests/vendor"
  [ -d "$src" ] && [ -d "$2/tests" ] && [ ! -e "$v" ] && [ ! -L "$v" ] || return 0
  git -C "$2" check-ignore -q tests/vendor || return 0
  ln -s -- "$src" "$v" || panel_warn "could not link $v to $src"
  return 0
}

# cmd_prepare <main> <path> <n> <kind> [<cmd>] -- `_prepare`, the first pane of a session
# `new` opened inside tmux. Not for typing: it does wt_prepare in the foreground, then BECOMES
# the pane's command (`new`'s WT_NEW_CMD) or shell -- in the worktree on success, in the main
# checkout on failure with the error left on screen.
cmd_prepare() {
  local main="$1" path="$2" n="$3" kind="$4" cmd="${5:-}" pin="${6:-}" what
  what="cutting $(basename "$path")"
  [ "$kind" = recycle ] && what="reusing idle $(basename "$path")"
  printf '%swt: %s, fetching and checking out...%s\n' "$C_DIM" "$what" "$C_OFF"
  if wt_prepare "$main" "$path" "$n" "$kind" "$pin"; then
    printf '%swt: ready.%s\n' "$C_SEL" "$C_OFF"
    cd "$path" || exit 1
    [ -n "$cmd" ] && exec "${SHELL:-/bin/sh}" -c "$cmd"
    exec "${SHELL:-/bin/sh}" -l
  fi
  printf '\n%swt: %s FAILED, see above. This shell is in %s.%s\n' "$C_ERR" "$what" "$main" "$C_OFF"
  cd "$main" || exit 1
  exec "${SHELL:-/bin/sh}" -l
}
# Rust or bash: Bash: git and tmux glue for `wt` (10 to 22 outside-program lines per 100, no store) | carried by: stays | system: dispatch
