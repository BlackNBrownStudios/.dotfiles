# shellcheck shell=bash
# worktree lib: creating a worktree: slots, recycling, the new, run and prepare verbs.
# Functions only, sourced by .local/src/tmux/worktree.sh, which owns the globals they read and the verbs
# that call them. No top-level side effect, so the sourcing order does not matter.

# wt_next_slot <repo-name> <main-repo> -- `N<TAB>fresh` or `N<TAB>recycle` for the
# lowest agent-N that `new` may take.
#
# fresh: the directory is gone and no session holds the name. A branch left from an earlier
# cut does not pin the slot: every cut starts on a new name (wt_branch_name), so nothing
# here ever resets an old branch, and `wt gc` prunes the merged ones.
#
# recycle: the directory is a worktree of THIS repo and wt_reap_reason passes -- clean,
# landed, no session, no pane. The same predicate that would let `gc` delete it, so reusing
# it can lose nothing that deleting it would not. Without this, a session killed any way but
# `wt done` pins its slot forever and N ratchets (unity-core-playground reached agent-15 with
# eight of those idle).
#
# RECYCLE BEATS FRESH, whatever the numbers: the lowest idle slot wins, and a fresh slot is
# cut only when no idle one exists (1 busy, 2 free, 3 idle -> 3). A fresh slot is a full
# checkout with cold build state; on unity-core-playground that is the freeze Prefix+F was
# known for plus a Unity reimport, and it was taking hole 15 while 20 and 27 sat idle. Small
# numbers are nice for agent-panel's `3:1` labels, not worth minutes per agent.
wt_next_slot() {
  local repo="$1" main="$2" n=1 path owner fresh=''
  while [ "$n" -le 99 ]; do
    path="$WT_ROOT/$repo-agent-$n"
    if [ -e "$path" ]; then
      # wt_reap_reason includes the live-session and open-pane checks, on every server, but
      # only AFTER its git work check: ~1s a slot on unity-core-playground (status across a
      # 150k-file submodule), with nothing on screen yet. A live session pins the slot either
      # way, and asking tmux first is 45ms.
      if ! wt_session_exists "$repo-agent-$n" &&
        owner=$(wt_main_repo "$path") && [ "$owner" = "$main" ] &&
        wt_reap_reason "$path" >/dev/null; then
        printf '%s\trecycle\n' "$n"
        return 0
      fi
    elif [ -z "$fresh" ] && ! wt_session_exists "$repo-agent-$n"; then
      # A live session pins its slot even with the directory gone. Its worktree can be
      # removed out from under it (an agent running `rm -rf` or `remove -f -f` past
      # wt_hold), and handing the slot out again landed the new worktree in the OLD session:
      # wt_ensure_session found the name taken and reused it, so you arrived among panes
      # still sitting in the deleted directory.
      #
      # With no session, a hold that outlived its directory is dropped here: `rm -rf` or a husk
      # reap leaves the entry, and `prune` skips a locked one, so it would pin the slot for good.
      # An unlocked entry (a reap killed after its unlock) is dropped too: unlock fails on it, so
      # it must not gate the remove, or `git worktree add` refuses the path (ar-5133).
      { git -C "$main" worktree unlock "$path"; git -C "$main" worktree remove "$path"; } 2>/dev/null || :
      fresh="$n"
    fi
    n=$((n + 1))
  done
  if [ -n "$fresh" ]; then
    printf '%s\tfresh\n' "$fresh"
    return 0
  fi
  panel_fail "no free slot: $WT_ROOT/$repo-agent-{1..99} are all taken or busy" || return 1
}

# wt_recycle <path> <n> <base> -- put an idle worktree on a new branch (wt_branch_name) at <base>.
#
# In place rather than reap + add: the tree is clean, so a switch loses nothing tracked, and
# the ignored build state (Unity's Library/, node_modules) survives, which is minutes saved
# per agent. The branch it was on goes the way `reap` sends it -- `-d`, never `-D`.
wt_recycle() {
  local path="$1" branch base="$3" old main
  wt_end_orphans "$path" || return 1
  old="$(wt_branch_of "$path")"
  main=$(wt_main_repo "$path") || return 1
  branch=$(wt_branch_name "$main" "$2")
  git -C "$path" switch --quiet -c "$branch" "$base" >&2 || return 1
  # Bring the already-initialised submodules to what <base> records; wt_dirty_count waved
  # through a stale one as idle, so this is where it stops being stale. A failure that leaves a
  # checkout behind (offline, commit not fetchable) leaves the tree usable, so it warns. One
  # that leaves a submodule EMPTY does not: a session started on that tree has no engine to
  # build against, so the recycle fails and `new` starts nothing.
  #
  # NEVER smudge LFS here. A submodule's LFS store lives in ITS gitdir, one per worktree, so a
  # plain update re-downloads everything that store lacks: on unity-core-playground that was
  # 4.2 GB of External/asset-library, 20+ minutes behind Prefix+F with no output. Repos that
  # carry LFS submodules own the fetch (that one: scripts/setup/asset-library.sh, a shared
  # store plus reflinked checkout). `lfs checkout` then fills in whatever the module's
  # CONFIGURED store already holds, offline; anything it lacks stays a pointer for the repo's
  # own setup to fetch, which is exactly the state a fresh `worktree add` is in.
  #
  # And only on the files this update CHANGED. A bare `lfs checkout` scans the whole tree
  # (asset-library: 28k LFS files, 20s+); given paths it is 0.07s. wt_reap_reason already
  # proved the tree clean, so an unmoved file holds nothing its last checkout did not fill in.
  # A module with no recorded HEAD (initialised by this update) gets the full checkout.
  local heads empty=''
  wt_heal_submodule_urls "$path"
  heads=$(git -C "$path" submodule foreach --quiet --recursive \
    'printf "%s %s\n" "$displaypath" "$(git rev-parse HEAD)"' 2>/dev/null)
  # Take each new submodule commit from the MAIN checkout's copy first. wt_prepare's fetch
  # already brought it there (git fetches submodules on demand when a pointer moves), but
  # every worktree has its own submodule store, so `update` went back to the network for it:
  # ~1s of ssh to github for unity-core, against 8ms locally. Anything the main copy lacks
  # is left to `update`, which fetches it from the network as before.
  #
  # Into a REF, refs/wt/main: `update` counts a commit as present only when a ref reaches it
  # (FETCH_HEAD does not; the skip test above is that same rule), and NOT under refs/remotes, where wt_submodule_pushed would take a
  # commit that only the main checkout has for a pushed one.
  WT_MAIN="$main" git -C "$path" submodule foreach --quiet --recursive '
    git cat-file -e "$sha1^{commit}" 2>/dev/null &&
      [ -z "$(git rev-list -n 1 "$sha1" --not --all 2>/dev/null)" ] && exit 0
    [ -e "$WT_MAIN/$displaypath/.git" ] || exit 0
    git fetch --quiet --no-tags "$WT_MAIN/$displaypath" "+$sha1:refs/wt/main" >/dev/null 2>&1 || true' >&2
  # Over the credentials a headless host holds, in a subshell so nothing else here inherits them: a
  # fleet worker has no GitHub ssh key and no Forgejo entry in its store, and a submodule's clone
  # reads none of its superproject's config, so on razer-laptop every recycle of a tree with an
  # empty submodule failed (ar-3218). GitHub goes over HTTPS with gh's token (github_over_https)
  # where gh holds one (hp-victus has none, and its ssh stays as it was), a listed Forgejo host gets
  # the worker's bot token (so_forgejo_git_env).
  if ! (! wt_gh_has_token || github_over_https; so_forgejo_git_env
    GIT_LFS_SKIP_SMUDGE=1 git -C "$path" submodule update --recursive --quiet >&2); then
    empty=$(wt_empty_submodules "$path")
    [ -n "$empty" ] || panel_warn "submodules in $path are not at $base; run git submodule update there"
  fi
  if panel_have git-lfs; then
    WT_SUB_HEADS="$heads" git -C "$path" submodule foreach --quiet --recursive '
      old=$(printf "%s\n" "$WT_SUB_HEADS" | while IFS= read -r l; do
        [ "${l% *}" = "$displaypath" ] && printf %s "${l##* }"; done)
      [ -z "$old" ] && { git lfs checkout >/dev/null 2>&1 || true; exit 0; }
      # Empty means nothing to fill, and xargs without -r (not on BSD) would run a bare
      # `lfs checkout` -- the full scan -- on no input.
      [ -z "$(git diff --name-only --diff-filter=d "$old" HEAD)" ] && exit 0
      git diff --name-only -z --diff-filter=d "$old" HEAD |
        xargs -0 git lfs checkout -- >/dev/null 2>&1 || true' >&2
  fi
  if [ -n "$old" ]; then
    git -C "$main" branch -d "$old" >/dev/null 2>&1 ||
      panel_warn "kept branch $old: git will not safely delete it"
  fi
  [ -z "$empty" ] || panel_fail "$path has empty submodules: ${empty//$'\n'/, } (see the git error above)" || return 1
  return 0
}

# wt_lock <path> -- take the lock at <path>, or return 1 while a live process holds it.
#
# A symlink whose target is the holder's pid: `ln -s` is atomic and carries the pid in the
# same step, where mkdir-then-write leaves a window with a lock and no owner. flock would do,
# but the Mac has none. A lock whose pid is dead (the holder was SIGKILLed past its EXIT
# trap) is taken over.
wt_lock() {
  local lock="$1" pid
  mkdir -p "${lock%/*}" 2>/dev/null || return 1
  ln -s "$$" "$lock" 2>/dev/null && return 0
  pid=$(readlink "$lock" 2>/dev/null)
  [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null && return 1
  rm -f "$lock"
  ln -s "$$" "$lock" 2>/dev/null
}

# wt_to_agent_world [<session>] -- send this run's sessions to the agent world (`@agents`, lab),
# from whichever world the key was pressed in, or from no tmux at all: every worktree session
# lives there, the human's and the dispatched ones alike, and only main checkouts sit in hub.
# A <session> already live on some server stays there: a second session on the same directory
# would be a second Claude in it. An explicit --server still wins. Inside tmux the client has to
# cross servers too, which WT_HOP tells wt_focus.
wt_to_agent_world() {
  local session="${1:-}" world=''
  [ -z "$WT_SERVER" ] || return 0
  [ -z "$session" ] || world="$(wt_session_server "$session")"
  [ -n "$world" ] || world="$(world_agents)"
  [ -n "$world" ] && [ "$world" != "$(wt_current_server)" ] || return 0
  WT_SERVER="$world"
  panel_in_tmux && WT_HOP=1
  return 0
}

# wt_focus <session> -- go there. switch-client cannot cross servers; tmx owns the hop.
wt_focus() {
  if [ "$WT_HOP" = 1 ]; then
    panel_need tmx
    tmx goto "$WT_SERVER" "$1"
  else
    panel_focus_session "$1"
  fi
}

# wt_pane_cmd <cmd> -- set WT_PANE_RUN to the short command a new pane runs for <cmd>, `wt _run
# <file>`, and WT_PANE_FILE to that file, which holds <cmd> and only this user can read; both empty
# for an empty <cmd>. tmux refuses a command over about 16 KB ("command too long"), and a dispatch
# start's command carries the item's whole brief: one of 15 KB, longer once quoted, failed every
# kick from 02:07 on 2026-11-29 and held the queue behind it (ar-6527). Not a $(...): the caller's
# cleanup needs the file.
wt_pane_cmd() {
  WT_PANE_RUN='' WT_PANE_FILE=''
  [ -n "$1" ] || return 0
  mkdir -p "$WT_CMD_DIR" || return 1
  # A pane that never ran (its session killed before it started) leaves its file behind.
  find "$WT_CMD_DIR" -maxdepth 1 -type f -name 'cmd.*' -mmin +1440 -delete 2>/dev/null
  WT_PANE_FILE=$(umask 077 && mktemp "$WT_CMD_DIR/cmd.XXXXXX") || return 1
  printf '%s' "$1" >"$WT_PANE_FILE" || { rm -f -- "$WT_PANE_FILE"; return 1; }
  WT_PANE_RUN=$(printf '%q ' "$SELF" _run "$WT_PANE_FILE")
}

# cmd_run <file> -- `_run`, a pane's first command (wt_pane_cmd): read the command, delete its
# file, and become the command, as the pane's shell would have run it given it inline.
cmd_run() {
  local cmd
  cmd=$(cat -- "$1") || exit 1
  rm -f -- "$1"
  exec "${SHELL:-/bin/sh}" -c "$cmd"
}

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
  [ -z "$host" ] || [ -z "$pin" ] || panel_die "--base does not go with --host"
  [ -z "$host" ] || { wt_new_remote "$host" "$dir"; return; }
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

  local main repo def slot n kind path name lock start
  main=$(wt_main_repo "$dir") || panel_die "not inside a git repository: $dir"
  repo=$(wt_repo_name "$main")

  wt_to_agent_world

  lock="$WT_LOCK_DIR/new-$repo.lock"
  wt_lock "$lock" || panel_die "already preparing a worktree for $repo"
  # shellcheck disable=SC2064 # expand $lock now: it is local, and gone by the time EXIT fires
  trap "rm -f $(printf '%q' "$lock")" EXIT

  # Prefix+F runs this with its output thrown away, so until the session exists the status
  # line is the only place to say anything.
  # `command tmux`: the message is for the client that pressed the key, which is on $TMUX's
  # server even when the session is headed for another.
  panel_in_tmux && command tmux display-message -d 20000 "wt: finding a free $repo slot..." 2>/dev/null

  # The slot is chosen BEFORE the fetch, against the trunk already on disk: that is what makes
  # landing instant. Safe, because the trunk only moves forward -- a worktree landed on the
  # old tip is landed on the new one.
  def=$(wt_default_branch "$main") || panel_die "cannot resolve the default branch of $main"
  wt_base_ref "$main" "$def" >/dev/null || panel_die "no $def in $main to branch from"
  slot=$(wt_next_slot "$repo" "$main") || return 1
  n="${slot%%$PANEL_TAB*}"
  kind="${slot#*$PANEL_TAB}"
  path="$WT_ROOT/$repo-agent-$n"
  name="$repo-agent-$n"

  # In tmux: create the session now, running the slow half in its first pane, and go there.
  # Doing that work in the background first meant ~20 s of nothing (a whole asset-library
  # fetch, once), then a switch-client that yanked you out of wherever you had gone since.
  # From here the live session is what claims the slot -- wt_next_slot skips any slot with
  # one -- so the lock is released on return and a second press takes the NEXT slot.
  if panel_in_tmux; then
    command tmux display-message "wt: $kind $name, opening it" 2>/dev/null
    start="$path"
    [ "$kind" = recycle ] || start="$main"
    # WT_NEW_CMD rides as an argument: the pane gets the SERVER's environment, not ours, and
    # `new-session -e` would leave it in the session's, where every later window inherits it.
    # The argument is its `_run` (wt_pane_cmd), never the command itself, which can pass tmux's limit.
    wt_pane_cmd "$WT_NEW_CMD" || panel_die "could not stage the pane command for $name"
    tmux new-session -ds "$name" -c "$start" \
      "$(printf '%q ' "$SELF" _prepare "$main" "$path" "$n" "$kind" "$WT_PANE_RUN" "$pin")" ||
      { rm -f -- "$WT_PANE_FILE"; panel_die "could not create session $name"; }
    printf '%s\n' "$name"
    if [ "$detach" = 1 ]; then
      :
    else
      wt_focus "$name"
    fi
    return 0
  fi

  wt_prepare "$main" "$path" "$n" "$kind" "$pin" || exit 1
  wt_ensure_session "$name" "$path" || panel_die "could not create session $name"
  printf '%s\n' "$name"
  [ "$detach" = 1 ] || panel_focus_session "$name"
}

# wt_new_remote <host> <dir> -- `new` on a fleet worker (fleet-hosts.sh): the same verb runs
# there over ssh, detached (a remote session has no client here to focus), on the same tmux
# server, with WT_NEW_CMD passed as its environment. <dir> is a path on the worker. Prints the
# session name the worker printed.
wt_new_remote() {
  local host="$1" dir="$2" out args=(new --detach -c "$dir")
  # shellcheck source=../../lib/fleet-hosts.sh
  . "${FLEET_HOSTS_LIB:-${SELF%/*}/../../lib/fleet-hosts.sh}" || exit 1
  [ -z "${WT_SERVER:-}" ] || args+=(--server "$WT_SERVER")
  out=$(fleet_host_run "$host" WT_NEW_CMD="${WT_NEW_CMD:-}" wt "${args[@]}") ||
    panel_die "could not open a session on $host"
  printf '%s\n' "${out##*$'\n'}"
}

# wt_hold <path> -- git-lock a worktree, so that only `reap` can remove it.
#
# wt_reap_reason binds only the callers that ask it. On 2026-11-06 a session cleaning up after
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
# new branch (wt_branch_name) at the trunk, or at <commit> when one is pinned (`new --base`: it must
# exist after the fetch, else the cut fails rather than falling back to the trunk), by resetting the
# idle worktree in place or cutting a fresh one.
wt_prepare() {
  local main="$1" path="$2" n="$3" kind="$4" pin="${5:-}" def base
  # Best-effort: an offline machine still gets a worktree, just off the last-known trunk.
  git -C "$main" fetch "$(wt_trunk_remote "$main")" --quiet || panel_warn "fetch failed; cutting off the local trunk"
  if [ -n "$pin" ]; then
    base=$(git -C "$main" rev-parse --verify --quiet "$pin^{commit}") ||
      panel_fail "--base $pin is no commit in $main after the fetch" || return 1
  else
    def=$(wt_default_branch "$main") || panel_fail "cannot resolve the default branch of $main" || return 1
    base=$(wt_base_ref "$main" "$def") || panel_fail "no $def in $main to branch from" || return 1
  fi

  if [ "$kind" = recycle ]; then
    wt_recycle "$path" "$n" "$base" || panel_fail "could not reset idle worktree $path onto $base" || return 1
    panel_warn "reusing idle $(basename "$path"), reset onto $base"
  else
    mkdir -p "$WT_ROOT" || panel_fail "cannot create $WT_ROOT" || return 1
    git -C "$main" worktree add "$path" -b "$(wt_branch_name "$main" "$n")" "$base" >&2 ||
      panel_fail "git worktree add failed: $path" || return 1
    # A fresh tree leaves its submodules to the repo's own setup, which needs a working URL.
    wt_heal_submodule_urls "$path"
  fi
  wt_link_vendor "$main" "$path"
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
