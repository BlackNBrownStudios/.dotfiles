# shellcheck shell=bash
# worktree lib: reaping, reviving, archiving and bundling a worktree.
# Functions only, sourced by .local/src/tmux/worktree.sh, which owns the globals they read and the verbs
# that call them. No top-level side effect, so the sourcing order does not matter.

# wt_land <path> -- ensure the session for an EXISTING worktree, then go there.
wt_land() {
  local path="$1" name
  [ -d "$path" ] || panel_die "no such worktree: $path"
  name="$(basename "$path")"
  wt_to_agent_world "$name"
  wt_ensure_session "$name" "$path" || panel_die "could not create session $name"
  wt_focus "$name"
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
  wt_session_exists "$(panel_session_name "$path")" && return 0
  wt_pane_inside "$path" && return 0
  pids=$(wt_pids_inside "$path" exe)
  # shellcheck disable=SC2086 # one pid per word
  [ -z "$pids" ] || kill -TERM $pids 2>/dev/null
  pids=$( { wt_pids_inside "$path"; wt_pids_inside "$path" exe; } | sort -u)
  # shellcheck disable=SC2086
  [ -z "$pids" ] || wt_await_exit $pids
}

cmd_reap() {
  local settle=0 path reason main name branch
  [ "${1:-}" = --after-kill ] && settle=1 && shift
  path="$(realpath "${1:-$PWD}" 2>/dev/null)" || panel_die "no such path: ${1:-$PWD}"
  [ "$settle" -eq 0 ] || wt_settle "$path"
  if reason=$(wt_reap_reason "$path" --fetch); then
    :
  else
    panel_fail "kept $(basename "$path"): $reason" || return 1
  fi
  wt_end_orphans "$path" || return 1

  name="$(basename "$path")"
  # A husk has no worktree for git to remove, and wt_reap_reason has just proved it holds
  # nothing but tool caches and nobody is in it.
  if wt_is_husk "$path"; then
    rm -rf -- "$path" || panel_fail "could not remove $path" || return 1
    printf 'reaped %s (no git, tool caches only)\n' "$name"
    return 0
  fi

  main=$(wt_main_repo "$path") || panel_die "cannot resolve the repo for $path"
  # Captured BEFORE the removal -- afterwards there is no worktree left to ask.
  branch="$(wt_branch_of "$path")"

  # From the MAIN repo, never from inside the directory being removed. git's own dirty check
  # runs again here, which is a second lock on the same door -- deliberately, because
  # wt_reap_reason's snapshot and this moment are not the same instant.
  #
  # Except for submodules: git refuses ANY worktree with an initialised submodule ("working
  # trees containing submodules cannot be moved or removed"), clean or not, so `done` never
  # removed a unity-core-playground worktree and they piled up at 15-20 GB each. wt_dirty_count
  # already counts edits, untracked files and unpushed commits inside submodules, so a tree it
  # calls clean is safe to remove with --force; the count is taken again right before.
  #
  # The policy passed above, so wt_hold's lock comes off here, and a refusal puts it back: the
  # tree is staying. A tree that never had one fails the unlock harmlessly. Another tool's lock
  # stays on even if it appeared after the policy check, so git refuses the removal below.
  local out dirty
  wt_foreign_lock "$path" >/dev/null || git -C "$main" worktree unlock "$path" 2>/dev/null || :
  if ! out=$(git -C "$main" worktree remove "$path" 2>&1); then
    case "$out" in
    *'containing submodules'*)
      if ! dirty=$(wt_dirty_count "$path"); then
        out="git status fails: $dirty"
      elif [ "$dirty" -eq 0 ]; then
        out=$(git -C "$main" worktree remove --force "$path" 2>&1) && out=''
      fi
      ;;
    esac
    if [ -n "$out" ]; then
      wt_hold "$path"
      panel_fail "git worktree remove refused $path: $out" || return 1
    fi
  fi

  # Take the branch with it: every cut starts a new one (wt_branch_name), so a branch reap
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
    repo=$(wt_repo_name "$main")
    case "$1" in "$repo"-?*) [ "${#repo}" -le "$len" ] || { best="$main" len=${#repo}; } ;; esac
  done < <(wt_scan_repos)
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
  local path='' branch='' name main repo n def base lock remote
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
    wt_is_linked "$path" && { [ -z "$branch" ] || [ "$(wt_branch_of "$path")" = "$branch" ]; } ||
      panel_die "$name is taken: another tree is there now"
    printf 'kept %s\n' "$name"
    return 0
  fi
  [ "${path%/*}" = "$WT_ROOT" ] || panel_die "not a worktree path: $path is not directly under $WT_ROOT"
  ! wt_session_exists "$name" || panel_die "$name is taken: a live session holds the name"
  main=$(wt_repo_of_name "$name") || panel_die "no repo cuts worktrees named like $name"
  repo=$(wt_repo_name "$main")
  lock="$WT_LOCK_DIR/new-$repo.lock"
  wt_lock "$lock" || panel_die "already preparing a worktree for $repo"
  # shellcheck disable=SC2064 # expand $lock now: it is local, and gone by the time EXIT fires
  trap "rm -f $(printf '%q' "$lock")" EXIT
  remote=$(wt_trunk_remote "$main")
  git -C "$main" fetch "$remote" --quiet || panel_warn "fetch failed; reviving off the local refs"
  # A registration that outlived its directory (`rm -rf` past wt_hold) would make git refuse the
  # add: wt's own hold comes off and prune drops it. Another tool's lock stays, and the add fails.
  local held
  held=$(git -C "$main" worktree list --porcelain 2>/dev/null | awk -v w="worktree $path" \
    '$0 == w { f = 1; next } /^worktree / { f = 0 } f && /^locked/ { sub(/^locked ?/, ""); print; exit }')
  [[ "$held" != "${WT_HOLD_REASON%%:*}:"* ]] || git -C "$main" worktree unlock "$path" 2>/dev/null || :
  git -C "$main" worktree prune 2>/dev/null || :
  def=$(wt_default_branch "$main") || panel_die "cannot resolve the default branch of $main"
  [ "$branch" != "$def" ] || branch=''
  mkdir -p "$WT_ROOT" || panel_die "cannot create $WT_ROOT"
  if [ -n "$branch" ] && git -C "$main" show-ref --verify --quiet "refs/heads/$branch"; then
    git -C "$main" worktree add --quiet "$path" "$branch" >&2 || panel_die "git worktree add failed: $path"
  elif [ -n "$branch" ] && git -C "$main" show-ref --verify --quiet "refs/remotes/$remote/$branch"; then
    git -C "$main" worktree add --quiet "$path" -b "$branch" "$remote/$branch" >&2 || panel_die "git worktree add failed: $path"
  elif [ -n "$branch" ] && git -C "$main" show-ref --verify --quiet "refs/remotes/origin/$branch"; then
    git -C "$main" worktree add --quiet "$path" -b "$branch" "origin/$branch" >&2 || panel_die "git worktree add failed: $path"
  else
    base=$(wt_base_ref "$main" "$def") || panel_die "no $def in $main to branch from"
    n="${name#"$repo"-}"
    branch=$(wt_branch_name "$main" "${n#agent-}")
    git -C "$main" worktree add --quiet "$path" -b "$branch" "$base" >&2 || panel_die "git worktree add failed: $path"
  fi
  wt_heal_submodule_urls "$path"
  wt_hold "$path"
  printf 'revived %s on %s\n' "$name" "$branch"
}

# Archive and revive both write the namespace, so both take this lock.
wt_archive_lock() { printf '%s/archive-%s.lock' "$WT_LOCK_DIR" "$1"; }

wt_archive_refs_clear() {
  git -C "$1" for-each-ref --format='delete %(refname)' "$WT_ARCHIVE_REFS/" | git -C "$1" update-ref --stdin
}

# cmd_archive <path> -- save a held tree's work to a verified bundle, then remove the tree: the
# end of a tree nobody is in whose work exists nowhere else (README "Worktree states", held).
# Uncommitted changes, untracked files included and ignored ones (Library/, builds, .env) not,
# go into the archive commit through a temporary index, so the tree's own index is not touched.
# The bundle holds that commit and its history minus what any remote has, at
# $WT_ARCHIVE_DIR/<repo>/<name>@<UTC stamp>.bundle; `wt revive <bundle>` puts it back. The tree
# goes only once `git bundle verify` passes. rc 1 when the policy keeps the tree (landed,
# claimed, a submodule holds work, a nested repo is no submodule), 2 when its state cannot be read or the bundle could not be
# written or verified.
cmd_archive() {
  local path name work rc occ main repo out sub lock
  [ ! -L "${1:?usage: wt archive <path>}" ] || panel_die "not a worktree: $1 is a symlink"
  path="$(realpath "$1" 2>/dev/null)" || panel_die "no such path: $1"
  name=${path##*/}
  work=$(wt_work_reason_fetched "$path")
  case $? in
  0) panel_fail "kept $name: its work has landed, so wt reap removes it"; return 1 ;;
  1) ;;
  *) panel_fail "kept $name: $work"; return 2 ;;
  esac
  occ=$(wt_occupied_reason "$path") || { panel_fail "kept $name: $occ"; return 1; }
  ! out=$(wt_submodule_worktrees "$path") || { panel_fail "kept $name: a submodule worktree lives off it: $out"; return 1; }
  # A bundle of the superproject holds none of a submodule's own commits or edits.
  while IFS=$'\t' read -r _ sub; do
    [ -e "$path/$sub/.git" ] || continue
    [ -z "$(git -C "$path/$sub" status --porcelain 2>/dev/null)" ] && wt_submodule_pushed "$path/$sub" ||
      { panel_fail "kept $name: submodule $sub holds work its bundle would not save"; return 1; }
  done < <(wt_submodule_list "$path")

  main=$(wt_main_repo "$path") || { panel_fail "kept $name: cannot resolve its repo"; return 2; }
  repo=$(wt_repo_name "$main")
  lock=$(wt_archive_lock "$repo")
  wt_lock "$lock" || { panel_fail "kept $name: another archive or revive of $repo is running"; return 2; }
  wt_archive_refs_clear "$main"
  wt_archive_tree "$path" "$main" "$repo"
  rc=$?
  wt_archive_refs_clear "$main"
  rm -f "$lock"
  return "$rc"
}

# wt_unsaved_gitlinks <path> <tree> -- each gitlink path in <tree> that <path>'s .gitmodules does
# not name; cmd_archive has checked each named one clean and pushed. quotePath off keeps a
# non-ASCII path raw, as .gitmodules has it; a path git still quotes (a tab, a quote) never
# matches, so it is refused, never passed.
wt_unsaved_gitlinks() {
  local ls
  ls=$(git -C "$1" -c core.quotePath=false ls-tree -r "$2") || return 1
  # The leading blank line keeps the first file non-empty, so NR == FNR never spills into the second.
  awk -F'\t' 'NR == FNR { ok[$0] = 1; next } substr($1, 1, 7) == "160000 " && !($2 in ok) { print $2 }' \
    <(echo; wt_submodule_list "$1" | cut -f2) <(printf '%s\n' "$ls")
}

# wt_archive_tree <path> <main> <repo> -- cmd_archive's bundle-verify-remove, under its lock.
wt_archive_tree() {
  local path="$1" main="$2" repo="$3" name branch head ref tree idx snap dir file out rc
  name=${path##*/}
  branch=$(wt_branch_of "$path")
  head=$(git -C "$path" rev-parse HEAD) || { panel_fail "kept $name: no HEAD"; return 2; }
  if [ -n "$branch" ]; then ref="$WT_ARCHIVE_REFS/branch/$branch"; else ref="$WT_ARCHIVE_REFS/detached"; fi
  idx=$(mktemp) || return 2
  # A copy of the tree's own index keeps its stat cache, so add -A hashes only what changed (a
  # Unity tree is 15-20 GB); a tree with no index starts from HEAD.
  if { cp "$(git -C "$path" rev-parse --path-format=absolute --git-path index)" "$idx" 2>/dev/null ||
    GIT_INDEX_FILE=$idx git -C "$path" read-tree HEAD; } && out=$(GIT_INDEX_FILE=$idx git -C "$path" add -A 2>&1) &&
    tree=$(GIT_INDEX_FILE=$idx git -C "$path" write-tree); then
    rm -f "$idx"
  else
    rm -f "$idx"
    # A nested repo with no commit fails add -A ("does not have a commit checked out"); name it.
    out=$(grep -m1 -e '^error:' -e '^fatal:' <<<"$out")
    panel_fail "kept $name: could not snapshot its uncommitted work${out:+: $out}"
    return 2
  fi
  # add -A stores a nested repo that is no submodule as a bare gitlink, its files and history
  # left out, and the forced remove below would delete them (ar-3313).
  out=$(wt_unsaved_gitlinks "$path" "$tree") || { panel_fail "kept $name: cannot list the repos nested in it"; return 2; }
  [ -z "$out" ] || {
    panel_fail "kept $name: nested git repo ${out//$'\n'/, } is no submodule, so its bundle would not save it; push and remove it, or make it a submodule"
    return 1
  }
  # Made even when the files match HEAD: an empty commit still names HEAD as its parent.
  snap=$(git -C "$path" commit-tree "$tree" -p "$head" -m "wt archive: $name, uncommitted work included") &&
    git -C "$main" update-ref "$ref" "$snap" ||
    { panel_fail "kept $name: could not commit its uncommitted work"; return 2; }

  dir="${WT_ARCHIVE_DIR:-$HOME/.agent/archive/worktrees}"
  mkdir -p "$dir/$repo" && chmod 700 "$dir" || { panel_fail "kept $name: cannot create $dir/$repo"; return 2; }
  file="$dir/$repo/$name@$(date -u +%Y%m%dT%H%M%SZ).bundle"
  out=$(git -C "$main" bundle create "$file" "$ref" --not --remotes 2>&1) &&
    out=$(git -C "$main" bundle verify "$file" 2>&1)
  rc=$?
  if [ "$rc" -ne 0 ]; then
    rm -f "$file"
    panel_fail "kept $name: its bundle did not verify: ${out##*$'\n'}"
    return 2
  fi

  # The bundle holds the work, so the removal is forced past the edits it saved; another tool's
  # lock was refused above, and wt's own hold comes off here.
  git -C "$main" worktree unlock "$path" 2>/dev/null || :
  out=$(git -C "$main" worktree remove --force "$path" 2>&1) ||
    { wt_hold "$path"; panel_fail "kept $name (bundle kept at $file): git worktree remove refused: $out"; return 2; }
  [ -z "$branch" ] || git -C "$main" branch -D "$branch" >/dev/null 2>&1 || :
  printf 'archived %s to %s\n' "$name" "$file"
}

# cmd_bundle_state <file.bundle> -- whether the commits an archive bundle holds have landed, read
# from the repo the bundle was cut from, so the runner that prunes old bundles never deletes the
# only copy of unlanded work (ar-4470). Landed: the tree's HEAD at archive time is on the trunk,
# on a remote branch, or is the head of a merged PR (a squash merge leaves the commits on no remote).
# Prints `landed`, `unlanded<TAB><commits><TAB><branch|detached>` or `unknown<TAB><why>`; rc 0, 1, 2.
# Uncommitted work in the bundle is not counted: only unlanded commits are the trap's subject.
cmd_bundle_state() {
  local file="${1:?usage: wt bundle-state <file.bundle>}" name main repo heads ref branch='' head def base n what lock rc=0
  [ -f "$file" ] || { printf 'unknown\tno such bundle\n'; return 2; }
  name=${file##*/}
  name=${name%@*}
  main=$(wt_repo_of_name "$name") || { printf 'unknown\tno repo cuts worktrees named like %s\n' "$name"; return 2; }
  repo=$(wt_repo_name "$main")
  git -C "$main" bundle verify -q "$file" >/dev/null 2>&1 || { printf 'unknown\tthe bundle does not verify against %s\n' "$main"; return 2; }
  heads=$(git -C "$main" bundle list-heads "$file") || { printf 'unknown\tcannot read the bundle\n'; return 2; }
  ref=$(awk -v p="$WT_ARCHIVE_REFS/" '$2 ~ "^" p "(branch/|detached$)" { print $2; exit }' <<<"$heads")
  [ -n "$ref" ] || { printf 'unknown\tnot a wt archive\n'; return 2; }
  case "$ref" in "$WT_ARCHIVE_REFS"/branch/*) branch=${ref#"$WT_ARCHIVE_REFS"/branch/} ;; esac
  lock=$(wt_archive_lock "$repo")
  wt_lock "$lock" || { printf 'unknown\tan archive or revive of %s is running\n' "$repo"; return 2; }
  wt_archive_refs_clear "$main"
  if git -C "$main" fetch -q "$file" "+$ref:$ref" 2>/dev/null &&
    head=$(git -C "$main" rev-parse --verify "$ref^" 2>/dev/null); then
    def=$(wt_default_branch "$main") && base=$(wt_base_ref "$main" "$def") || base=''
    n=$(git -C "$main" rev-list --count "$head" --not --remotes 2>/dev/null) || n=''
    if [ -z "$n" ]; then
      printf 'unknown\tcannot count its commits\n'
      rc=2
    else
      # The archive commit sits on HEAD with the uncommitted files in its tree: that work is on no
      # remote whatever HEAD's state, so it alone keeps the bundle.
      what=''
      if [ "$n" -gt 0 ] && ! { [ -n "$base" ] && git -C "$main" merge-base --is-ancestor "$head" "$base"; } &&
        ! { [ -n "$branch" ] && wt_pr_merged_at "$main" "$branch" "$head"; }; then
        what="$n commits"
      fi
      git -C "$main" diff --quiet "$head" "$ref" 2>/dev/null || what="${what:+$what and }uncommitted work"
      if [ -z "$what" ]; then
        printf 'landed\n'
      else
        printf 'unlanded\t%s\t%s\n' "$what" "${branch:-detached}"
        rc=1
      fi
    fi
  else
    printf 'unknown\tcannot read the archive commit\n'
    rc=2
  fi
  wt_archive_refs_clear "$main"
  rm -f "$lock"
  return "$rc"
}

# wt_revive_bundle <bundle> -- put an archived tree back at $WT_ROOT/<name> from the bundle
# `wt archive` wrote: its branch (or detached HEAD) at the archived commit, and its uncommitted
# work back in the files, uncommitted again. The bundle stays, its mtime reset so the runner's
# retention counts from this revive.
wt_revive_bundle() {
  local file="$1" name path main repo heads ref branch='' snap base lock alock
  name=${file##*/}
  name=${name%@*}
  path="$WT_ROOT/$name"
  { [ ! -e "$path" ] && [ ! -L "$path" ]; } || panel_die "$name is taken: another tree is there now"
  ! wt_session_exists "$name" || panel_die "$name is taken: a live session holds the name"
  main=$(wt_repo_of_name "$name") || panel_die "no repo cuts worktrees named like $name"
  repo=$(wt_repo_name "$main")
  git -C "$main" bundle verify -q "$file" >/dev/null 2>&1 || panel_die "$file does not verify against $main"
  heads=$(git -C "$main" bundle list-heads "$file") || panel_die "cannot read $file"
  ref=$(awk -v p="$WT_ARCHIVE_REFS/" '$2 ~ "^" p "(branch/|detached$)" { print $2; exit }' <<<"$heads")
  [ -n "$ref" ] || panel_die "$file is not a wt archive"
  case "$ref" in "$WT_ARCHIVE_REFS"/branch/*) branch=${ref#"$WT_ARCHIVE_REFS"/branch/} ;; esac
  lock="$WT_LOCK_DIR/new-$repo.lock"
  alock=$(wt_archive_lock "$repo")
  wt_lock "$lock" || panel_die "already preparing a worktree for $repo"
  wt_lock "$alock" || { rm -f "$lock"; panel_die "an archive or revive of $repo is running"; }
  # shellcheck disable=SC2064 # expand now: these are local, and gone by the time EXIT fires
  trap "wt_archive_refs_clear $(printf '%q' "$main"); rm -f $(printf '%q %q' "$lock" "$alock")" EXIT
  wt_archive_refs_clear "$main"
  git -C "$main" fetch -q "$file" "+$ref:$ref" || panel_die "cannot fetch from $file"
  snap=$(git -C "$main" rev-parse --verify "$ref^{commit}") && base=$(git -C "$main" rev-parse --verify "$snap^") ||
    panel_die "$file holds no archive commit"
  mkdir -p "$WT_ROOT" || panel_die "cannot create $WT_ROOT"
  if [ -z "$branch" ]; then
    git -C "$main" worktree add --quiet --detach "$path" "$base" >&2 || panel_die "git worktree add failed: $path"
  elif git -C "$main" show-ref --verify --quiet "refs/heads/$branch"; then
    [ "$(git -C "$main" rev-parse "refs/heads/$branch")" = "$base" ] ||
      panel_die "branch $branch exists here at another commit; revive it by hand from $file"
    git -C "$main" worktree add --quiet "$path" "$branch" >&2 || panel_die "git worktree add failed: $path"
  else
    git -C "$main" worktree add --quiet -b "$branch" "$path" "$base" >&2 || panel_die "git worktree add failed: $path"
  fi
  git -C "$path" restore --source="$snap" --worktree -- . || panel_warn "could not put back the uncommitted work; it is commit $snap"
  touch -- "$file"
  wt_heal_submodule_urls "$path"
  wt_hold "$path"
  printf 'revived %s from %s on %s\n' "$name" "$file" "${branch:-a detached HEAD}"
}
