# shellcheck shell=bash
# worktree lib: repo plumbing: the main checkout, trunk and base refs, branch names, dirty and landed checks, submodules, the editor.
# Functions and constants only. worktree.sh sources every part after it sets its globals (SELF, WT_ROOT, WT_SERVER, WT_LOG, WT_LOCK_DIR, WT_PROJECT_MAP)
# and the parts read them at call time, so source one on its own only after those are set; the order among parts does not matter.

# wt_main_repo <dir> -- the MAIN checkout of the repo containing <dir>: main_checkout (origin-repo.sh),
# the one rule, under the name every wt caller and test uses.
wt_main_repo() { main_checkout "${1:-.}"; }

# wt_repo_name <main-repo> -- the name a worktree of this repo carries.
#
# Leading dot stripped (`.dotfiles` -> `dotfiles`), interior dots folded. Same rule as every
# other session name, and it lives in panel-lib:panel_session_name -- see the note there for
# why each half matters.
wt_repo_name() { panel_session_name "$1"; }

# wt_trunk_remote <repo> -- the remote this repo lands on: its Forgejo remote when it is
# Forgejo-canonical (so_forge_remote, the rule agent-land and fleet-sessions' forge_of use), else
# origin. home-config's origin is the GitHub mirror, which lags the forge, and razer-laptop's clone
# has no origin at all: `fetch origin` failed every dispatch start there and cut each session off
# a local master 414 commits behind forgejo/master (ar-3218, 2026-11-24). Any other code (an unbuilt
# fleet-forge, 127) fails, with fleet-forge's message, and every caller fails with it: read as origin, it
# cut and reaped off that same mirror.
wt_trunk_remote() {
  local r rc=0
  r=$(so_forge_remote "$1") || rc=$?
  case "$rc" in
  0) ;;
  1) r=origin ;;
  2) panel_warn "$1 is Forgejo-canonical but no remote is on SO_FORGEJO_HOSTS; using origin"; r=origin ;;
  *) panel_warn "$1: which remote it lands on could not be read (so_forge_remote rc $rc)"; return "$rc" ;;
  esac
  printf '%s\n' "${r%% *}"
}

# wt_default_branch <main-repo> -- what this repo calls its trunk.
#
# `git config wt.trunk <branch>` wins over the trunk remote's default (merge_proof_branch), for a repo whose GitHub default is
# not where work lands. bnb/platform defaults to `main` (production manifests) but merges
# into `develop`: cutting from main put every agent on a stale base, and judging reap against
# main kept any worktree whose work had landed on develop but not been released yet.
# A repo with no remote ref to read (a local-only one) takes its local branch of a conventional name
# (merge_proof_local_branch), so its worktrees are still cut and reaped.
wt_default_branch() {
  local ref
  if ref=$(git -C "$1" config --get wt.trunk 2>/dev/null) && [ -n "$ref" ]; then
    printf '%s\n' "$ref"
    return 0
  fi
  local remote
  remote=$(wt_trunk_remote "$1") || return 1
  ref=$(MERGE_PROOF_REMOTE=$remote merge_proof_branch "$1") || ref=$(merge_proof_local_branch "$1") || return 1
  printf '%s\n' "$ref"
}

# wt_base_ref <main-repo> <branch> -- prefer <trunk remote>/<branch>; fall back to the local branch
# so this still works offline, or in a fixture repo with no remote.
wt_base_ref() {
  local remote
  remote=$(wt_trunk_remote "$1") || return 1
  if git -C "$1" rev-parse --verify --quiet "$remote/$2" >/dev/null 2>&1; then
    printf '%s/%s\n' "$remote" "$2"
  elif git -C "$1" rev-parse --verify --quiet "$2" >/dev/null 2>&1; then
    printf '%s\n' "$2"
  else
    return 1
  fi
}

# wt_is_linked <path> -- true only for a LINKED worktree (is_linked_checkout, origin-repo.sh). The
# guard that stops `reap` ever pointing at a main checkout.
wt_is_linked() { is_linked_checkout "$1"; }

# wt_is_husk <path> -- true when <path> has no .git and holds nothing but what a tool rewrote
# after the worktree was removed: whole cache dirs (WT_HUSK_CACHES), and a few named files
# (WT_HUSK_FILES) a Unity editor, Claude Code or pnpm writes into a project it still has open.
# Such a dir is no worktree, so nothing git-based ever reaped it, and it pinned its agent-N
# slot for good: 2026-11-03, 15 of them, eight holding a slot number. Anything else in a
# git-less dir may be someone's only copy of their work, so it stays out.
WT_HUSK_CACHES=' Library Logs Temp obj UserSettings node_modules '
WT_HUSK_FILES=' .claude/settings.local.json Packages/manifest.json Packages/packages-lock.json pnpm-lock.yaml '
wt_is_husk() {
  local e f
  [ -d "$1" ] && [ ! -e "$1/.git" ] || return 1
  for e in "$1"/* "$1"/.[!.]*; do
    [ -e "$e" ] || [ -L "$e" ] || continue
    case "$WT_HUSK_CACHES" in *" ${e##*/} "*) continue ;; esac
    # Only a named file or its parent dir is walked; any other entry, even an empty dir, is kept.
    case "$WT_HUSK_FILES" in *" ${e##*/} "* | *" ${e##*/}/"*) ;; *) return 1 ;; esac
    while IFS= read -r -d '' f; do
      case "$WT_HUSK_FILES" in *" ${f#"$1"/} "*) ;; *) return 1 ;; esac
    done < <(find "$e" ! -type d -print0 2>/dev/null)
  done
}

wt_branch_of() { git -C "$1" branch --show-current 2>/dev/null; }

# wt_branch_name <main-repo> <n> -- the branch a cut of slot <n> starts on:
# `agent-<n>-<UTC yymmdd-HHMMSS>`, a name no earlier cut used, local or on a remote (a counter
# follows when one did, as two cuts of a slot in one second do). The slot number is reused; a
# branch name never is. GitHub keeps a PR's head after the PR merges or closes, so a reused
# `agent-N` met an old origin/agent-N: the push was rejected non-fast-forward and
# `gh pr create` opened a PR on the stale head (dotfiles #1546, #1579, #1650, #1661, #1666;
# ar-1121).
wt_branch_name() {
  local stem b i=1 remote
  remote=$(wt_trunk_remote "$1") || return
  stem="agent-$2-$(date -u +%y%m%d-%H%M%S)"
  b="$stem"
  while git -C "$1" show-ref --quiet "refs/heads/$b" "refs/remotes/origin/$b" "refs/remotes/$remote/$b"; do
    i=$((i + 1))
    b="$stem-$i"
  done
  printf '%s\n' "$b"
}

# wt_dirty_count <path> -- uncommitted changes that are WORK. Two shapes are not counted. An
# srt placeholder (wt_srt_placeholder) is a mount point a dead sandbox left. The other is a
# submodule left on an older commit after its superproject moved (`SC..`: commit changed,
# nothing modified or untracked inside, nothing staged) whose checkout is already on one of
# its remotes. That is a stale pointer, not work -- `submodule update` fixes it and loses
# nothing. Counting it pinned 17 of 29 unity-core-playground slots, every one dirty only
# because the trunk bumped External/unity-core underneath it, so `new` ratcheted to agent-31.
#
# A status that FAILS is not a clean tree: rc 1, printing git's first error line. Counting its
# empty output as 0 let a razer-laptop slot whose submodule .git a canary run had overwritten
# with a bare sha read clean and landed, so dispatch picked it to recycle on every pass and
# `git switch` refused on the files the run left (ar-6220).
wt_dirty_count() {
  local n=0 kind xy sub p st
  # One run, stderr kept: a second run to read the error could pass and leave no reason.
  # Only entry lines count, so a warning on a status that passed is not work.
  if ! st=$(git -C "$1" status --porcelain=v2 2>&1); then
    printf '%s\n' "${st%%$'\n'*}"
    return 1
  fi
  while read -r kind xy sub _ _ _ _ _ p; do
    case "$kind" in 1 | 2 | u | '?') ;; *) continue ;; esac
    # An untracked path is in $xy; a further field means it held a space, which no mask has.
    if [ "$kind" = '?' ] && [ -z "$sub" ] && wt_srt_placeholder "$1" "$xy"; then
      continue
    fi
    if [ "$kind $xy $sub" = '1 .M SC..' ] && wt_submodule_pushed "$1/$p"; then
      continue
    fi
    n=$((n + 1))
  done <<<"$st"
  printf '%s\n' "$n"
}

# srt (sandbox-runtime) runs a sandboxed harness and its replay viewer. For each of its
# "dangerous" names the cwd lacks (.bash_profile, .profile, .mcp.json, .idea ...), bwrap needs a
# mount point, so srt creates an empty file there, and the directories above it when they are
# missing. srt deletes them when its command ends or on SIGINT/SIGTERM. A death it cannot catch
# (SIGKILL, a reboot) leaves them, untracked: on razer-laptop six such files held eight dotfiles
# trees as dirty (ar-9559). These helpers let the tree's owner tell them from work.
#
# wt_srt_masks -- set WT_SRT_MASKS to srt's mask names, one per line, relative to the cwd.
# They come from srt's own package, never a copy, so an srt upgrade cannot leave the list
# stale. With no srt, or a failed import (said on stderr), the list is empty and every
# placeholder counts as work again (fails closed). Callers run in subshells, so the list is
# kept in a cache file keyed by the module's path, inode, size and mtime (npm gives every
# file the same mtime, so the inode is what an upgrade changes); node runs once per install.
# A value set beforehand (tests) is used as is.
wt_srt_masks() {
  [ -z "${WT_SRT_MASKS+set}" ] || return 0
  local pkg src key cache="${XDG_CACHE_HOME:-$HOME/.cache}/wt/srt-masks" lines=()
  WT_SRT_MASKS=''
  pkg=$(realpath -e "$(command -v srt)" 2>/dev/null) || return 0
  src="${pkg%/dist/*}/dist/sandbox/sandbox-utils.js"
  key="$src $(stat -c '%i %s %Y' "$src" 2>/dev/null)"
  [ ! -f "$cache" ] || mapfile -t lines <"$cache"
  if [ "${lines[0]:-}" = "$key" ] && [ "${#lines[@]}" -gt 1 ]; then
    printf -v WT_SRT_MASKS '%s\n' "${lines[@]:1}"
    WT_SRT_MASKS=${WT_SRT_MASKS%$'\n'}
    return 0
  fi
  # shellcheck disable=SC2016 # JavaScript, not shell
  WT_SRT_MASKS=$(node --input-type=module -e 'const { pathToFileURL } = await import("node:url"); const m = await import(pathToFileURL(process.argv[1])); console.log([...m.DANGEROUS_FILES, ...m.getDangerousDirectories()].join("\n"))' "$src" 2>/dev/null) || WT_SRT_MASKS=''
  if [ -z "$WT_SRT_MASKS" ]; then
    printf 'wt: no mask list from srt at %s; its placeholders count as work\n' "$src" >&2
    return 0
  fi
  mkdir -p "${cache%/*}" && printf '%s\n%s\n' "$key" "$WT_SRT_MASKS" >"$cache.$$" && mv -f "$cache.$$" "$cache" || :
}

# wt_srt_placeholder <tree> <rel> -- rc 0 when <rel> is an srt placeholder: an empty regular
# file at a mask name, or a directory above a mask name that holds only placeholders. Never a
# symlink. The file tests run first, so the mask list is read only for an empty file or a
# directory holding nothing but empty files and directories.
wt_srt_placeholder() {
  local rel="${2%/}" p e
  p="$1/$rel"
  if [ -L "$p" ]; then
    return 1
  elif [ -f "$p" ]; then
    [ ! -s "$p" ] || return 1
    wt_srt_masks
    [[ $'\n'"$WT_SRT_MASKS"$'\n' == *$'\n'"$rel"$'\n'* ]]
  elif [ -d "$p" ]; then
    [ -z "$(find "$p" -mindepth 1 \( -type f ! -empty -o ! -type f ! -type d \) -print -quit)" ] || return 1
    wt_srt_masks
    [[ $'\n'"$WT_SRT_MASKS" == *$'\n'"$rel"/* ]] || return 1
    while IFS= read -r -d '' e; do
      wt_srt_placeholder "$1" "$rel/${e##*/}" || return 1
    done < <(find "$p" -mindepth 1 -maxdepth 1 -print0)
  else
    return 1
  fi
}

# wt_srt_unmask <tree> -- delete the untracked srt placeholders in <tree>, so `git worktree
# remove` and `git switch` meet no untracked file. Only empty files and empty directories are
# ever deleted, the same rule srt's own cleanup follows.
wt_srt_unmask() {
  local rel
  while IFS= read -r -d '' rel; do
    rel=${rel%/}
    wt_srt_placeholder "$1" "$rel" || continue
    find "$1/$rel" -depth -empty -delete 2>/dev/null || :
  done < <(git -C "$1" ls-files -z --others --exclude-standard --directory --no-empty-directory 2>/dev/null)
}

# wt_submodule_pushed <dir> [<rev>] -- true when <rev> (default: the submodule's checked-out
# commit) is on a remote ref.
wt_submodule_pushed() {
  [ -n "$(git -C "$1" for-each-ref --count=1 --contains "${2:-HEAD}" refs/remotes 2>/dev/null)" ]
}

# wt_landed <path> <base-ref> -- has this worktree's work gone somewhere durable?
#
# Two ways to qualify, and either is enough: HEAD is already an ancestor of the trunk
# (merged), or every commit is on its upstream (pushed, PR open, review pending). A branch
# that is only ever pushed would never be reapable under the first test alone, and waiting
# for the merge to land locally would keep worktrees alive for days after they are done.
#
# A third: a PR from this branch was MERGED (wt_merged_pr_heads: the PR store), or, with none, any
# MERGED PR (a detached review checkout, or a validate tree cut from a PR head that moved on before
# the merge), and HEAD is in that PR's head, or has moved on from it by clean merges of the trunk
# only (wt_nothing_only_here). A squash merge puts a new commit on the trunk, so HEAD is never
# its ancestor, and the forge deletes the branch, so there is no upstream left either. Without this every squash-merged worktree was held as "not
# merged" forever (2026-10-23: unity-core-playground had several of those at 15-20 GB each;
# 2026-11-18: 4 of 55 home-config trees after the prune, whose PRs are on Forgejo, not the
# GitHub mirror; 2026-12-08: two detached review trees, archived as 160 MB bundles; 2026-12-13:
# four validate trees whose PR took more commits after the cut, ar-9558).
#
# A fourth: HEAD is on any remote branch, whatever the local branch tracks. A tree cut with
# `worktree add -b <b> origin/main` tracks origin/main, and a plain `git push origin <b>` never
# moves that, so its pushed work read as "unpushed" (2026-11-18: 86 of 132 held trees, every
# ref live on its server). Trusted only for a repo wt_fetch_pruned fetched with --prune in
# this run, so a branch deleted on the server is never taken for pushed work; the picker
# fetches nothing and so never applies it.
wt_landed() {
  git -C "$1" merge-base --is-ancestor HEAD "$2" 2>/dev/null && return 0
  if git -C "$1" rev-parse --verify --quiet '@{upstream}' >/dev/null 2>&1 &&
    [ -z "$(git -C "$1" rev-list '@{upstream}..HEAD' 2>/dev/null)" ]; then
    return 0
  fi
  local main
  if main=$(wt_main_repo "$1" 2>/dev/null) && printf '%s\n' "${WT_PRUNED_REPOS-}" | grep -qxF "$main" &&
    wt_submodule_pushed "$1"; then
    return 0
  fi
  ! wt_head_pass_fails "$1" || return 1
  local branch heads
  branch=$(git -C "$1" symbolic-ref --short -q HEAD) || branch=''
  heads=$(wt_merged_pr_heads "$1" "$branch") && [ -n "$heads" ] || return 1
  # shellcheck disable=SC2086 # one oid a word, each checked to be hex
  wt_nothing_only_here "$1" $heads
}

# wt_walk_heads <dir> <rev-list args>... -- `git rev-list --ignore-missing --stdin <args>` in <dir>,
# with the merged PR heads on stdin, never fetching one <dir> lacks. Every walk over the store's merged
# heads goes through here. Why: in a partial clone (platform, unity-core: blob:none) git fetched each
# missing head from the promisor, one at a time; the 2026-12-15 gc ran past its 3600s step on 16783
# heads (ar-9783), and a slot scan's walk that lacked GIT_NO_LAZY_FETCH (git 2.45.1 and later) held a
# dispatch kick, and with it every reap pass, for 4h (ar-9889). A missing head is ignored, as in a full clone.
# Only the heads <dir> holds reach rev-list (each stdin line kept when its oid, `^` stripped, is in
# <dir>'s one object listing), and a listing that fails fails the walk. Why: the store holds every
# repo's heads, and for each one a repo lacks git rescans its pack dir before it gives up; the
# playground clone has 2137 packs, so one walk of 16,937 heads (3,213 held) took 380s, 267s of it
# system time, and gc paid it for the warm walk and again for each tree that reached the head pass
# (2026-12-15, ar-9905). The listing names every object without reading one: 1.6s, the walk 0.4s.
wt_walk_heads() {
  local dir="$1" revs held=''
  shift
  revs=$(cat)
  if [ -n "$revs" ]; then
    held=$(set -o pipefail; GIT_NO_LAZY_FETCH=1 git -C "$dir" cat-file --batch-all-objects --unordered --batch-check='%(objectname)' 2>/dev/null |
      awk 'FILENAME == ARGV[1] { k = $0; sub(/^\^/, "", k); if (k != "") r[k] = $0; next } $1 in r { print r[$1] }' \
        <(printf '%s\n' "$revs") -) || return 1
  fi
  { [ -z "$held" ] || printf '%s\n' "$held"; } |
    GIT_NO_LAZY_FETCH=1 git -C "$dir" rev-list --ignore-missing --stdin "$@"
}

# wt_nothing_only_here <path> <rev>... -- true when every commit HEAD reaches past the remote
# refs and the <rev>s is a merge whose combined diff is empty. A clean merge adds nothing; a
# conflict resolution or an edit made in the merge does, and `--cc` shows it. A <rev> this repo
# lacks is ignored, which only keeps the tree. With HEAD in a <rev> the walk is empty: landed.
# The <rev>s reach git on stdin, since the head pass passes every merged PR head the store holds.
# The diff-tree below may still fetch the blobs of a merge commit's own diff.
wt_nothing_only_here() {
  local dir="$1" out c parents diff
  shift
  # --ignore-missing would drop an unborn HEAD too, and an empty walk reads as landed.
  git -C "$dir" rev-parse --verify --quiet HEAD >/dev/null || return 1
  out=$(wt_revs_not "$@" | wt_walk_heads "$dir" --parents HEAD --not --remotes 2>/dev/null) || return 1
  while read -r c parents; do
    [ -n "$c" ] || continue
    [[ "$parents" == *' '* ]] || return 1
    # A failed diff-tree prints nothing too, so its status is read apart from its output.
    diff=$(git -C "$dir" diff-tree --no-commit-id --cc "$c" 2>/dev/null) || return 1
    [ -z "$diff" ] || return 1
  done <<<"$out"
  return 0
}

# wt_revs_not <rev>... -- each <rev> as a `^<rev>` line, the exclusions `rev-list --stdin` reads.
# Stdin starts with no --not in force whatever the command line holds, so `^` always excludes.
wt_revs_not() {
  [ "$#" -eq 0 ] || printf '^%s\n' "$@"
}

# wt_fetch <main> <secs> <fetch-arg>... -- one fetch in <main> over the host's own credentials, killed
# after <secs> (0: no bound, as `timeout` reads it). A fetch that lost a ref-lock race ("cannot lock ref
# ... is at X but expected Y": another fetch in the same repo, a session's own or a second wt, moved
# the ref while this one ran) runs once more, which reads the new value and fetches the rest
# (ar-3220). On a failure it prints git's cause, its first fatal: or error: line (else its last line:
# a refused key, a 401, no route, a timeout), and returns 1, so the caller's warning tells an auth
# fault from a network one. A fetch that succeeds passes any warning git printed on to stderr.
# Fetches by wt of one repo take turns on fetch-<repo>.lock: since `wt new` lets the repo lock go at
# its slot claim, a dispatch round runs several at once, and four racing fetches can lose the race
# twice (ar-4935). git gets fd 9 closed, so a detached auto-gc it spawns does not hold the turn.
wt_fetch() {
  local main="$1" secs="$2" err rc
  shift 2
  mkdir -p "$WT_LOCK_DIR" 2>/dev/null
  {
    ! command -v flock >/dev/null 2>&1 || flock 9 # no flock (macOS): the retry below covers a race
    for _ in 1 2; do
      rc=0
      err=$(host_creds timeout "$secs" git -C "$main" fetch "$@" --quiet 2>&1 >/dev/null 9>&-) || rc=$?
      if [ "$rc" -eq 0 ]; then
        [ -z "$err" ] || printf '%s\n' "$err" >&2
        return 0
      fi
      case "$err" in *'cannot lock ref'*'but expected'*) ;; *) break ;; esac
    done
    if [ "$rc" -eq 124 ]; then
      echo "timed out after ${secs}s"
    else
      printf '%s\n' "$err" | awk '/^(fatal|error):/ && f == "" { f = $0 } NF { l = $0 } END { print (f != "" ? f : l) }'
    fi
    return 1
  } 9>"$WT_LOCK_DIR/fetch-$(wt_repo_name "$main").lock"
}

# wt_fetch_pruned <main>... -- fetch every remote of each repo with --prune, at most once per run:
# each repo tried goes on WT_FETCHED_REPOS, each that fetched cleanly on WT_PRUNED_REPOS (both
# exported, so the $(...) subshells the reap policy runs in see them). A repo whose fetch fails
# stays off the second list, so its trees are judged without the remote-branch rule: offline only
# ever keeps a tree, and the fetch is not retried for every tree of that repo.
wt_fetch_pruned() {
  local main cause
  for main in "$@"; do
    printf '%s\n' "${WT_FETCHED_REPOS-}" | grep -qxF "$main" && continue
    WT_FETCHED_REPOS="${WT_FETCHED_REPOS:+$WT_FETCHED_REPOS$'\n'}$main"
    if cause=$(wt_fetch "$main" "${WT_FETCH_TIMEOUT:-120}" --all --prune); then
      WT_PRUNED_REPOS="${WT_PRUNED_REPOS:+$WT_PRUNED_REPOS$'\n'}$main"
    else
      panel_warn "fetch --prune failed in $main${cause:+ ($cause)}; its pushed-branch trees stay held this run"
    fi
  done
  export WT_FETCHED_REPOS WT_PRUNED_REPOS
}

# wt_work_reason_fetched <path> -- wt_work_reason, asked again after a pruned fetch of its repo when
# the first answer kept the work (rc 1) and that repo was not tried this run, so only a tree the
# remote-branch rule could still clear waits on the network. `reap` and `done` judge through this;
# gc fetches every repo up front, and the picker never fetches.
wt_work_reason_fetched() {
  local reason rc main
  reason=$(wt_work_reason "$1")
  rc=$?
  if [ "$rc" -eq 1 ] && main=$(wt_main_repo "$1" 2>/dev/null) &&
    ! printf '%s\n' "${WT_FETCHED_REPOS-}" | grep -qxF "$main"; then
    wt_fetch_pruned "$main"
    reason=$(wt_work_reason "$1")
    rc=$?
  fi
  [ -z "$reason" ] || printf '%s\n' "$reason"
  return "$rc"
}

# wt_merged_pr_heads <dir> <branch> -- the head oid of each MERGED PR from <branch>, one a line,
# read from the PR store (pr_store) under the key of the forge <dir> lands on (so_checkout_store_key:
# Forgejo for home-config, whose origin is the GitHub mirror with no PRs, 2026-11-18), or, when the
# branch read finds none, every MERGED PR head the store holds, any repo's: the caller walks HEAD
# against them, so a tree whose HEAD is in a merged PR's history reads landed. That head pass answers
# for a PR whose branch the store lacks (a Forgejo PR first read after the merge deleted it, fj_pr_row),
# for a detached tree, whose PR may be another repo's (a review checkout in the wrong repo's slot,
# 2026-12-08), and for a validate tree cut from a PR head that took more commits before the merge
# (ar-9558). A merged PR's head is on its forge, as the branch read already trusts. It reads every
# repo's rows, a stale repo's too (pr_store --partial): a merge the store holds stays true. Fails
# closed: no jq, a store that cannot answer or an oid that is not hex prints nothing, which keeps a
# tree; a merge the store has not read yet keeps it until the next gc.
wt_merged_pr_heads() {
  local key heads=''
  panel_have jq || return 1
  if [ -n "$2" ] && key=$(so_checkout_store_key "$1" 2>/dev/null); then
    heads=$(pr_store "$key" --state merged --branch "$2" 2>/dev/null |
      jq -r --arg b "$2" '.[] | select(.state == "MERGED" and .branch == $b) | .head_sha // empty' 2>/dev/null |
      grep -E '^[0-9a-f]{40,64}$')
  fi
  [ -n "$heads" ] || heads=$(wt_merged_heads_all | sort -u)
  [ -z "$heads" ] || printf '%s\n' "$heads"
  return 0
}

# wt_merged_heads_all -- the head oid of every MERGED PR in every repo's store rows (pr_store --partial),
# one a line; nothing, and pr_store's non-zero status, when the store cannot answer. Inside a scan that
# called wt_merged_heads_warm it prints that one read. Why: the store is 11 MB of JSON on a worker, and the
# slot scan read it once per held tree, 13.6s of a 28s `wt new` on hp-victus, which under load ran past
# fleet-dispatch's 90s ssh deadline and failed the start (ar-9172).
wt_merged_heads_all() {
  if [ -n "${WT_MERGED_HEADS_READ-}" ]; then
    [ -z "${WT_MERGED_HEADS_ALL-}" ] || printf '%s\n' "$WT_MERGED_HEADS_ALL"
    return 0
  fi
  pr_store --partial all --state merged 2>/dev/null |
    jq -r '.[] | select(.state == "MERGED") | .head_sha // empty' 2>/dev/null |
    grep -E '^[0-9a-f]{40,64}$'
  return "${PIPESTATUS[0]}"
}

# wt_merged_heads_warm [<mains>] -- read the store once into WT_MERGED_HEADS_ALL and set WT_MERGED_HEADS_READ,
# for a caller that scans many trees. For each <main> (<mains> is one per line) it also walks those heads once, into WT_MERGED_ONLY
# (`<main> <oid>` lines: the commits a merged PR head holds and no remote ref does) and WT_MERGED_ONLY_MAINS,
# which wt_head_pass_fails reads. The caller declares all four `local`, so the read lasts exactly its scan
# (bash locals reach the functions and subshells it calls) and a later scan reads the store afresh. A
# read that failed with no rows is not kept, so each tree then reads for itself and a store busy for a
# moment pins no merged tree for the whole scan; a partial read (a stale repo, exit 1 with rows) is kept,
# since every later read would answer the same. A <main> whose walk fails is left out, and its trees walk
# for themselves. Always returns 0.
wt_merged_heads_warm() {
  local heads main only
  heads=$(wt_merged_heads_all) || [ -n "$heads" ] || return 0
  WT_MERGED_HEADS_ALL=$heads
  WT_MERGED_HEADS_READ=1
  [ -n "$heads" ] || return 0
  while IFS= read -r main; do
    [ -n "$main" ] || continue
    only=$(printf '%s\n' "$heads" | wt_walk_heads "$main" --not --remotes 2>/dev/null) || continue
    WT_MERGED_ONLY_MAINS+="$main"$'\n'
    [ -z "$only" ] || WT_MERGED_ONLY+=$(printf '%s\n' "$only" | awk -v m="$main" '{ print m " " $0 }')$'\n'
  done <<<"${1-}"
  return 0
}

# wt_head_pass_fails <dir> -- true when the scan's walk (wt_merged_heads_warm <main>) already shows that
# wt_landed's head pass fails for <dir>: HEAD reaches, past the remote refs, a commit no MERGED PR head
# holds that is not a clean merge. The branch read only narrows the heads to a subset, so a tree that
# fails against every head fails against its branch's too. False when the scan walked nothing for <dir>'s
# repo, HEAD does not resolve, or every such commit is held or a clean merge: the caller then judges the
# tree the exact way. A remote ref pruned or a PR merged after the walk can only keep a tree, for that
# scan. Membership is a string match, never `printf | grep -q`: under pipefail a held list past the pipe
# buffer makes that read SIGPIPE and call a held commit unheld. Why: on hp-victus each held tree that
# reached the head pass cost a branch read and a walk against all 16,796 merged heads (about 0.65s), 13s of
# the 24s slot scan every parallel `wt new` in a dispatch round ran, and starts took 85 to 148s
# (2026-12-15, ar-9795). This walk is 10ms a tree.
wt_head_pass_fails() {
  local dir="$1" main out held c parents diff
  [ -n "${WT_MERGED_ONLY_MAINS-}" ] && main=$(wt_main_repo "$dir" 2>/dev/null) &&
    [[ $'\n'"$WT_MERGED_ONLY_MAINS" == *$'\n'"$main"$'\n'* ]] || return 1
  out=$(git -C "$dir" rev-list --parents HEAD --not --remotes 2>/dev/null) || return 1
  held=$'\n'$(printf '%s\n' "${WT_MERGED_ONLY-}" | grep -xF -f <(printf '%s\n' "$out" | awk -v m="$main" 'NF { print m " " $1 }'))$'\n'
  while read -r c parents; do
    [ -n "$c" ] || continue
    [[ "$held" == *$'\n'"$main $c"$'\n'* ]] && continue
    [[ "$parents" == *' '* ]] || return 0
    diff=$(git -C "$dir" diff-tree --no-commit-id --cc "$c" 2>/dev/null) || return 0
    [ -z "$diff" ] || return 0
  done <<<"$out"
  return 1
}

# wt_in_merged_pr <dir> <branch> <rev> -- true when every commit <rev> reaches past the remote refs
# is in the head of a MERGED PR on <branch>, or of any MERGED PR (wt_merged_pr_heads), by its
# fail-closed answer. bundle-state's question, asked of a rev that is not <dir>'s HEAD.
wt_in_merged_pr() {
  local heads out
  # --ignore-missing would drop a <rev> this repo lacks too, and an empty walk reads as landed.
  git -C "$1" rev-parse --verify --quiet "$3^{commit}" >/dev/null || return 1
  heads=$(wt_merged_pr_heads "$1" "$2") && [ -n "$heads" ] || return 1
  # shellcheck disable=SC2086 # one oid a word, each checked to be hex
  out=$(wt_revs_not $heads | wt_walk_heads "$1" -n 1 "$3" --not --remotes 2>/dev/null) || return 1
  [ -z "$out" ]
}

# wt_submodule_list <path> -- `<name><TAB><path>` for each submodule in <path>'s .gitmodules.
wt_submodule_list() {
  local key sub
  git -C "$1" config -z -f .gitmodules --get-regexp '^submodule\..*\.path$' 2>/dev/null |
    while IFS=$'\n' read -r -d '' key sub; do
      key=${key#submodule.}
      printf '%s\t%s\n' "${key%.path}" "$sub"
    done
}

# wt_heal_submodule_urls <path> -- restore from .gitmodules any submodule URL that names a
# module store under a .git dir. That config is shared by every worktree, a store is one
# clone's private state and never a remote, and git refuses a local path for a submodule clone,
# so one such value broke every clone in the repo (2026-11-08, unity-core-playground). Any other
# URL, a deliberate local mirror included, is left alone.
wt_heal_submodule_urls() {
  local name sub url
  while IFS=$'\t' read -r name sub; do
    url=$(git -C "$1" config --get "submodule.$name.url") || continue
    case "$url" in */.git/*modules/*) ;; *) continue ;; esac
    panel_warn "$sub had the URL $url in the shared git config; restoring the one in .gitmodules"
    git -C "$1" submodule sync --quiet -- "$sub" >&2 || panel_warn "could not restore the URL of $sub"
  done < <(wt_submodule_list "$1")
}

# wt_empty_submodules <path> -- the submodules git was asked to fill (a URL in the config) that
# have no checkout in <path>. A module with no index was cloned but never checked out: the
# clone landed and the pinned commit was not in it.
wt_empty_submodules() {
  local name sub
  while IFS=$'\t' read -r name sub; do
    git -C "$1" config --get "submodule.$name.url" >/dev/null 2>&1 || continue
    # The .git test first: without one, git -C answers for the enclosing worktree.
    [ -e "$1/$sub/.git" ] &&
      [ -e "$(git -C "$1/$sub" rev-parse --path-format=absolute --git-path index 2>/dev/null)" ] ||
      printf '%s\n' "$sub"
  done < <(wt_submodule_list "$1")
}

# wt_submodule_worktrees <path> -- print the first linked worktree of any initialised
# submodule of <path>; nothing, and rc 1, when there are none. A worktree cut from a
# submodule (`git -C External/unity-core worktree add ~/.worktrees/unity-core-x`) keeps its
# git dir INSIDE this worktree's .git/modules, so removing this one orphans that one.
#
# One whose dir is gone (git marks it prunable) holds nothing but its HEAD, so it counts only
# while that commit is on no remote ref. Counting every one kept a tree for good over a scratch
# worktree deleted with its /tmp dir (2026-11-07: unity-core-playground-unity63b, two pushed).
# The main worktree is the first record, skipped by position: git names a submodule's by its
# .git/modules dir.
wt_submodule_worktrees() {
  local sub path head prunable
  while read -r _ sub _; do
    [ -e "$1/$sub/.git" ] || continue
    while IFS=$'\t' read -r path head prunable; do
      if [ "$prunable" != prunable ]; then
        printf '%s\n' "$path"
        return 0
      fi
      wt_submodule_pushed "$1/$sub" "$head" && continue
      printf '%s (its dir is gone and %s is on no remote)\n' "$path" "${head:0:12}"
      return 0
    done < <(git -C "$1/$sub" worktree list --porcelain 2>/dev/null |
      awk 'BEGIN { RS = ""; FS = "\n" }
        NR > 1 {
          p = ""; h = pr = "-" # a placeholder, as read collapses an empty tab-split field
          for (i = 1; i <= NF; i++) {
            if ($i ~ /^worktree /) p = substr($i, 10)
            else if ($i ~ /^HEAD /) h = substr($i, 6)
            else if ($i ~ /^prunable/) pr = "prunable"
          }
          print p "\t" h "\t" pr
        }')
  done < <(git -C "$1" submodule status 2>/dev/null)
  return 1
}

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
