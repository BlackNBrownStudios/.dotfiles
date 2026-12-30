# shellcheck shell=bash
# worktree lib: archive and bundle-state, and reviving a tree from its bundle.
# Functions and constants only. worktree.sh sources every part after it sets its globals (SELF, WT_ROOT, WT_SERVER, WT_LOG, WT_LOCK_DIR, WT_PROJECT_MAP)
# and the parts read them at call time, so source one on its own only after those are set; the order among parts does not matter.

# The one ref a bundle carries, in the main repo only while one is written or read back:
# branch/<name> (or detached) at the archive commit, whose tree is the tree's files and whose
# parent is its HEAD. That commit is on no remote, so `--not --remotes` never drops the ref, even
# for a tree whose only work is uncommitted on a pushed HEAD.
WT_ARCHIVE_REFS=refs/wt-archive
# Archive and revive both write the namespace, so both take this lock.
wt_archive_lock() { printf '%s/archive-%s.lock' "$WT_LOCK_DIR" "$1"; }
wt_archive_refs_clear() {
  git -C "$1" for-each-ref --format='delete %(refname)' "$WT_ARCHIVE_REFS/" | git -C "$1" update-ref --stdin
}

# bundle_rooted <file> <name> <main>: rc 3, and says so, when the bundle records a complete history
# (its header lists no prerequisite commit) in a repo that has remote refs. `--not --remotes` then
# dropped nothing: the tree's HEAD shares no commit with any remote, a foreign history. On
# 2026-12-08 two dotfiles-private trees carried the public .dotfiles history (160 MB each), which
# the agent store's backup refused. A repo with no remote ref may bundle its whole history. The
# header (v2 or v3: prerequisites are `-<oid>` lines before the first blank line) is read, not
# `git bundle verify`'s message, so a locale does not change the answer. It runs after verify.
bundle_rooted() {
  [ -n "$(git -C "$3" for-each-ref --count=1 refs/remotes/ 2>/dev/null)" ] || return 0
  [ -n "$(LC_ALL=C sed -n '/^$/q; /^-/{p;q}' "$1")" ] && return 0
  panel_fail "kept $2: its HEAD shares no history with any remote of $(panel_session_name "$3"), so its bundle would carry a whole foreign history; push its branch to save that work"
  return 3
}

# cmd_archive <path> -- save a held tree's work to a verified bundle, then remove the tree: the
# end of a tree nobody is in whose work exists nowhere else (README "Worktree states", held).
# Uncommitted changes, untracked files included and ignored ones (Library/, builds, .env) not,
# go into the archive commit through a temporary index, so the tree's own index is not touched.
# The bundle holds that commit and its history minus what any remote has, at
# $WT_ARCHIVE_DIR/<repo>/<name>@<UTC stamp>.bundle, which stays on this machine: the agent
# store's .gitignore keeps bundles out of its git (ar-9646). `wt revive <bundle>` puts it back.
# The tree goes only once `git bundle verify` passes. rc 1 when the policy keeps the tree (landed,
# claimed, a submodule holds work, a nested repo is no submodule, the bundle holds a foreign history) or no tree is there, 2 when its state cannot be read or the bundle could not be
# written or verified. A bare name (no `/`, not . or ..) that names a tree under $WT_ROOT is that tree wherever wt
# runs, so a caller on another host passes the slot name and that host resolves its own root (fleet-dispatch reap_archive).
cmd_archive() {
  local path name work rc occ main repo out sub lock
  [[ "${1:?usage: wt archive <path|name>}" == */* || "$1" == . || "$1" == .. || ! -e "$WT_ROOT/$1" ]] || set -- "$WT_ROOT/$1"
  [ ! -L "$1" ] || panel_die "not a worktree: $1 is a symlink"
  path="$(realpath "$1" 2>/dev/null)" || { panel_fail "no such path: $1"; return 2; }
  name=${path##*/}
  # A slot missing from a root that is there is a final answer: the reap marks rc 1 and stops trying (ar-9749).
  # A root that is not there (unmounted, another WT_ROOT) proves nothing, so that stays rc 2 and is tried again.
  if [ ! -d "$path" ]; then
    local root=${path%/*}
    [[ "$1" == */* ]] || root=$WT_ROOT
    [ -d "$root" ] || { panel_fail "kept $name: no such directory, and its root $root is not there either"; return 2; }
    panel_fail "nothing to archive: no tree at $path"; return 1
  fi
  work=$(wt_work_reason_fetched "$path")
  case $? in
  0) panel_fail "kept $name: its work has landed, so wt reap removes it"; return 1 ;;
  1) ;;
  *) panel_fail "kept $name: $work"; return 2 ;;
  esac
  occ=$(agent-core wt occupied-reason "$path") || { panel_fail "kept $name: $occ"; return 1; }
  ! out=$(agent-core wt submodule-worktrees "$path") || { panel_fail "kept $name: a submodule worktree lives off it: $out"; return 1; }
  # A bundle of the superproject holds none of a submodule's own commits or edits.
  while IFS=$'\t' read -r _ sub; do
    [ -e "$path/$sub/.git" ] || continue
    [ -z "$(git -C "$path/$sub" status --porcelain 2>/dev/null)" ] && agent-core wt submodule-pushed "$path/$sub" ||
      { panel_fail "kept $name: submodule $sub holds work its bundle would not save"; return 1; }
  done < <(agent-core wt submodule-list "$path")

  main=$(main_checkout "$path") || { panel_fail "kept $name: cannot resolve its repo"; return 2; }
  repo=$(panel_session_name "$main")
  lock=$(wt_archive_lock "$repo")
  agent-core wt lock "$lock" || { panel_fail "kept $name: another archive or revive of $repo is running"; return 2; }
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
    <(echo; agent-core wt submodule-list "$1" | cut -f2) <(printf '%s\n' "$ls")
}

# wt_snapshot_tree <path> -- prints the tree of <path>'s working files, uncommitted work included,
# built in a scratch index. On failure it prints git's first error line and returns 1. Run it in
# $(...): its EXIT trap removes the index on a kill (add -A takes minutes on a large tree) and ends
# with the subshell, so the caller's own EXIT trap is untouched.
wt_snapshot_tree() {
  local path=$1 gidx idx out tree
  gidx=$(git -C "$path" rev-parse --path-format=absolute --git-path index) || return 1
  idx=$(mktemp) || return 1
  # shellcheck disable=SC2064 # the path is fixed now
  trap "rm -f $(printf '%q' "$idx")" EXIT
  # A copy of the tree's own index keeps its stat cache, so add -A hashes only what changed (a
  # Unity tree is 15-20 GB); a tree with no index starts from HEAD.
  if { cp "$gidx" "$idx" 2>/dev/null || GIT_INDEX_FILE=$idx git -C "$path" read-tree HEAD; } &&
    out=$(GIT_INDEX_FILE=$idx git -C "$path" add -A 2>&1) && tree=$(GIT_INDEX_FILE=$idx git -C "$path" write-tree); then
    printf '%s\n' "$tree"
  else
    grep -m1 -e '^error:' -e '^fatal:' <<<"$out"
    tree=
  fi
  rm -f "$idx"; trap - EXIT
  [ -n "$tree" ]
}

# wt_archive_tree <path> <main> <repo> -- cmd_archive's bundle-verify-remove, under its lock.
wt_archive_tree() {
  local path="$1" main="$2" repo="$3" name branch head ref tree snap dir file out rc
  name=${path##*/}
  branch=$(git -C "$path" branch --show-current 2>/dev/null)
  head=$(git -C "$path" rev-parse HEAD) || { panel_fail "kept $name: no HEAD"; return 2; }
  if [ -n "$branch" ]; then ref="$WT_ARCHIVE_REFS/branch/$branch"; else ref="$WT_ARCHIVE_REFS/detached"; fi
  # A nested repo with no commit fails add -A ("does not have a commit checked out"); out names it.
  if ! tree=$(wt_snapshot_tree "$path"); then
    out=$tree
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

  dir="${WT_ARCHIVE_DIR:-$(store_dir archive --write)/worktrees}" || { panel_fail "kept $name: no archive store"; return 2; }
  mkdir -p "$dir/$repo" && chmod 700 "$dir" || { panel_fail "kept $name: cannot create $dir/$repo"; return 2; }
  file="$dir/$repo/$name@$(date -u +%Y%m%dT%H%M%SZ).bundle"
  # A bundle in a git store must be one it ignores (the agent store's .gitignore, ar-9646): a
  # committed one went to the store's backup, which refuses a file over 100 MB (ar-9633).
  git -C "$dir" check-ignore -q -- "$file" 2>/dev/null
  [ $? != 1 ] || { panel_fail "kept $name: the git repo at $dir does not ignore $file, so it would commit the bundle; ignore archive/worktrees/**/*.bundle there"; return 2; }
  out=$(git -C "$main" bundle create "$file" "$ref" --not --remotes 2>&1) &&
    out=$(git -C "$main" bundle verify "$file" 2>&1) && bundle_rooted "$file" "$name" "$main"
  rc=$?
  if [ "$rc" -ne 0 ]; then
    rm -f "$file"; [ "$rc" != 3 ] || return 1
    panel_fail "kept $name: its bundle did not verify: ${out##*$'\n'}"
    return 2
  fi

  # The bundle holds the work, so the removal is forced past the edits it saved; another tool's
  # lock was refused above, and wt's own hold comes off here.
  git -C "$main" worktree unlock "$path" 2>/dev/null || :
  out=$(git -C "$main" worktree remove --force "$path" 2>&1) ||
    { agent-core wt hold "$path"; panel_fail "kept $name (bundle kept at $file): git worktree remove refused: $out"; return 2; }
  [ -z "$branch" ] || git -C "$main" branch -D "$branch" >/dev/null 2>&1 || :
  printf 'archived %s to %s\n' "$name" "$file"
}

# cmd_bundle_state <file.bundle> -- whether the commits an archive bundle holds have landed, read
# from the repo the bundle was cut from, so the runner that prunes old bundles never deletes the
# only copy of unlanded work (ar-4470). Landed: the tree's HEAD at archive time is on the trunk,
# on a remote branch, or is in the head of a merged PR, branch or detached (a squash merge leaves the
# commits on no remote).
# Prints `landed`, `unlanded<TAB><commits><TAB><branch|detached>` or `unknown<TAB><why>`; rc 0, 1, 2.
# Uncommitted work in the bundle is not counted: only unlanded commits are the trap's subject.
cmd_bundle_state() {
  local file="${1:?usage: wt bundle-state <file.bundle>}" name main repo heads ref branch='' head def base n what lock rc=0
  [ -f "$file" ] || { printf 'unknown\tno such bundle\n'; return 2; }
  name=${file##*/}
  name=${name%@*}
  main=$(wt_repo_of_name "$name") || { printf 'unknown\tno repo cuts worktrees named like %s\n' "$name"; return 2; }
  repo=$(panel_session_name "$main")
  git -C "$main" bundle verify -q "$file" >/dev/null 2>&1 || { printf 'unknown\tthe bundle does not verify against %s\n' "$main"; return 2; }
  heads=$(git -C "$main" bundle list-heads "$file") || { printf 'unknown\tcannot read the bundle\n'; return 2; }
  ref=$(awk -v p="$WT_ARCHIVE_REFS/" '$2 ~ "^" p "(branch/|detached$)" { print $2; exit }' <<<"$heads")
  [ -n "$ref" ] || { printf 'unknown\tnot a wt archive\n'; return 2; }
  case "$ref" in "$WT_ARCHIVE_REFS"/branch/*) branch=${ref#"$WT_ARCHIVE_REFS"/branch/} ;; esac
  lock=$(wt_archive_lock "$repo")
  agent-core wt lock "$lock" || { printf 'unknown\tan archive or revive of %s is running\n' "$repo"; return 2; }
  wt_archive_refs_clear "$main"
  if git -C "$main" fetch -q "$file" "+$ref:$ref" 2>/dev/null &&
    head=$(git -C "$main" rev-parse --verify "$ref^" 2>/dev/null); then
    def=$(agent-core wt default-branch "$main") && base=$(agent-core wt base-ref "$main" "$def") || base=''
    n=$(git -C "$main" rev-list --count "$head" --not --remotes 2>/dev/null) || n=''
    if [ -z "$n" ]; then
      printf 'unknown\tcannot count its commits\n'
      rc=2
    else
      # The archive commit sits on HEAD with the uncommitted files in its tree: that work is on no
      # remote whatever HEAD's state, so it alone keeps the bundle.
      what=''
      if [ "$n" -gt 0 ] && ! { [ -n "$base" ] && git -C "$main" merge-base --is-ancestor "$head" "$base"; } &&
        ! agent-core wt in-merged-pr "$main" "$branch" "$head"; then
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
  ! agent-core wt session-server "$name" >/dev/null || panel_die "$name is taken: a live session holds the name"
  main=$(wt_repo_of_name "$name") || panel_die "no repo cuts worktrees named like $name"
  repo=$(panel_session_name "$main")
  git -C "$main" bundle verify -q "$file" >/dev/null 2>&1 || panel_die "$file does not verify against $main"
  heads=$(git -C "$main" bundle list-heads "$file") || panel_die "cannot read $file"
  ref=$(awk -v p="$WT_ARCHIVE_REFS/" '$2 ~ "^" p "(branch/|detached$)" { print $2; exit }' <<<"$heads")
  [ -n "$ref" ] || panel_die "$file is not a wt archive"
  case "$ref" in "$WT_ARCHIVE_REFS"/branch/*) branch=${ref#"$WT_ARCHIVE_REFS"/branch/} ;; esac
  lock="$WT_LOCK_DIR/new-$repo.lock"
  alock=$(wt_archive_lock "$repo")
  agent-core wt lock "$lock" || panel_die "already preparing a worktree for $repo"
  agent-core wt lock "$alock" || { rm -f "$lock"; panel_die "an archive or revive of $repo is running"; }
  # shellcheck disable=SC2064 # expand now: these are local, and gone by the time EXIT fires
  trap "wt_archive_refs_clear $(printf '%q' "$main"); rm -f $(printf '%q %q' "$lock" "$alock")" EXIT
  ! agent-core wt slot-claimed "$name" || panel_die "$name is taken: a wt new is preparing it"
  wt_archive_refs_clear "$main"
  git -C "$main" fetch -q "$file" "+$ref:$ref" || panel_die "cannot fetch from $file"
  snap=$(git -C "$main" rev-parse --verify "$ref^{commit}") && base=$(git -C "$main" rev-parse --verify "$snap^") ||
    panel_die "$file holds no archive commit"
  mkdir -p "$WT_ROOT" || panel_die "cannot create $WT_ROOT"
  if [ -z "$branch" ]; then
    host_creds git -C "$main" worktree add --quiet --detach "$path" "$base" >&2 || panel_die "git worktree add failed: $path"
  elif git -C "$main" show-ref --verify --quiet "refs/heads/$branch"; then
    [ "$(git -C "$main" rev-parse "refs/heads/$branch")" = "$base" ] ||
      panel_die "branch $branch exists here at another commit; revive it by hand from $file"
    host_creds git -C "$main" worktree add --quiet "$path" "$branch" >&2 || panel_die "git worktree add failed: $path"
  else
    host_creds git -C "$main" worktree add --quiet -b "$branch" "$path" "$base" >&2 || panel_die "git worktree add failed: $path"
  fi
  host_creds git -C "$path" restore --source="$snap" --worktree -- . || panel_warn "could not put back the uncommitted work; it is commit $snap"
  touch -- "$file"
  agent-core wt heal-submodule-urls "$path"
  agent-core wt hold "$path"
  printf 'revived %s from %s on %s\n' "$name" "$file" "${branch:-a detached HEAD}"
}
# Rust or bash: Bash: git and tmux glue for `wt` (10 to 22 outside-program lines per 100, no store) | carried by: stays | system: dispatch
