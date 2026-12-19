# shellcheck shell=bash
# submodule-follow.sh - after a merge moves submodule pins, move the checkouts still on the old ones;
# before one, list the pins a head would move behind its base's (submodule_pins_back, below).
#
#   submodule_follow <old-rev> [<new-rev>]    run anywhere in the superproject; <new-rev> defaults to HEAD
#
# A merge updates the gitlinks but not the submodule checkouts, so a local build after it reads the
# old code. Why: agent-land's catch_up merged 42 commits into ucp-671 PR #2506 and the next
# compile-check failed with CS0117 against a stale External/unity-core. For each submodule whose pin
# the two revs change: an uninitialized one is skipped; a checkout already on the new pin is left;
# a detached one on the old pin with no tracked changes moves to the new pin, its initialized nested
# submodules with it (`git submodule update --checkout --recursive`, which fetches a missing commit);
# a dirty one, one on a branch, or one on any other commit is somebody's work and stays where it is.
# One "submodule:" line for each one moved or left; it always returns 0, so a caller never fails on it.

# shellcheck source=origin-repo.sh
declare -F repo_fetch >/dev/null || . "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/origin-repo.sh" || return 1 # repo_fetch, for submodule_pins_back

submodule_follow() {
  local old=$1 new=${2:-HEAD} top meta path omode nmode osha nsha at out
  top=$(git rev-parse --show-toplevel 2>/dev/null) || return 0
  if ! git -C "$top" rev-parse -q --verify "$old^{commit}" >/dev/null; then
    echo "submodule: no pins compared, $old is not a commit: check the submodules by hand (git submodule status)"
    return 0
  fi
  # Paths in the diff are relative to the toplevel, so every read and update runs from there.
  while IFS= read -r -d '' meta && IFS= read -r -d '' path; do
    read -r omode nmode osha nsha _ <<<"${meta#:}"
    [ "$omode $nmode" = '160000 160000' ] && [ -e "$top/$path/.git" ] || continue
    at=$(git -C "$top/$path" rev-parse -q --verify HEAD 2>/dev/null) || at=unknown
    [ "$at" != "$nsha" ] || continue
    if [ "$at" != "$osha" ]; then
      echo "submodule: left $path on ${at:0:8}, neither the old pin ${osha:0:8} nor the new ${nsha:0:8}: move it by hand (git -C $path checkout $nsha)"
    elif out=$(git -C "$top/$path" symbolic-ref -q --short HEAD); then
      echo "submodule: left $path on branch $out at the old pin ${osha:0:8}: move it by hand to the new pin ${nsha:0:8}"
    elif [ -n "$(git -C "$top/$path" status --porcelain --untracked-files=no 2>/dev/null)" ]; then
      echo "submodule: left $path on the old pin ${osha:0:8}: it has uncommitted changes (git -C $path status); the new pin is ${nsha:0:8}"
    elif out=$(git -C "$top" submodule update --quiet --checkout --recursive -- "$path" 2>&1); then
      echo "submodule: moved $path from ${osha:0:8} to the new pin ${nsha:0:8}"
    else
      echo "submodule: left $path on the old pin ${osha:0:8}: git submodule update failed: $(printf '%s' "$out" | tail -n 1)"
    fi
  done < <(git -C "$top" diff --raw -z --no-abbrev --no-renames --diff-filter=M "$old" "$new" 2>/dev/null)
  return 0
}

# submodule_pins_back <base-rev> [<head-rev> [init]]    <head-rev> defaults to HEAD; with init, an unpopulated submodule is initialised to be read
#
# Each submodule pin <head-rev> changes in its own diff (from its merge base with <base-rev>, so a
# branch merely behind <base-rev> changes none) whose commit does not contain <base-rev>'s pin at that
# path: merged, it would take back the submodule commits the base landed. Why: #4432, a stale branch,
# put .local/src/muxpoon back from b335dfa to 40c0d50 and undid #4381 unseen (ar-8166). One line each,
# "<verdict> <head pin> <base pin> <path>": back (an ancestor of the base's pin), apart (neither
# contains the other) or unread (no checkout of the submodule, or none that init could make, or a pin missing from it after a fetch).
# A pin equal to the base's, or descended from it, prints nothing; so does a path the base pins no
# submodule at. Returns 1, with the reason on stderr, when the head's own diff cannot be read (no merge
# base, an unknown rev), so a caller never reads an unread diff as no pin moved; else 0, the caller decides.
submodule_pins_back() {
  local base=$1 head=${2:-HEAD} init=${3:-} top='' meta path nmode nsha bsha sub verdict
  git merge-base "$base" "$head" >/dev/null 2>&1 || {
    echo "no merge base of $base and $head, so the pins $head moves cannot be read" >&2
    return 1
  }
  # The diff and ls-tree --full-tree name paths from the toplevel wherever they run; the toplevel is read
  # only for a pin that moves, so a diff with none costs this one git call.
  while IFS= read -r -d '' meta && IFS= read -r -d '' path; do
    [[ "$meta" == :* ]] || continue
    read -r _ nmode _ nsha _ <<<"${meta#:}"
    [ "$nmode" = 160000 ] || continue
    bsha=$(git ls-tree --full-tree "$base" -- "$path" 2>/dev/null | awk '$1 == "160000" { print $3 }')
    [ -n "$bsha" ] && [ "$bsha" != "$nsha" ] || continue
    [ -n "$top" ] || top=$(git rev-parse --show-toplevel 2>/dev/null) || { echo "no toplevel to find $path in" >&2; return 1; }
    sub="$top/$path"
    # With init (agent-land's own clone, which registers each submodule without populating it): init it, blobless, so
    # the pins compare (ar-8499). A failed or timed-out init, a head pin the submodule's remote lacks included, is the
    # unread verdict it always was. A caller's own checkout is read, never changed.
    [ -n "$init" ] && [ ! -e "$sub/.git" ] &&
      GIT_TERMINAL_PROMPT=0 timeout 600 git -C "$top" submodule update --init --filter=blob:none -q -- "$path" >/dev/null 2>&1 || true
    if [ ! -e "$sub/.git" ]; then
      verdict=unread
    else
      has_commits "$sub" "$nsha" "$bsha" || GIT_TERMINAL_PROMPT=0 repo_fetch "$sub" 0 >/dev/null 2>&1 || true
      if ! has_commits "$sub" "$nsha" "$bsha"; then
        verdict=unread
      elif git -C "$sub" merge-base --is-ancestor "$bsha" "$nsha"; then
        continue
      elif git -C "$sub" merge-base --is-ancestor "$nsha" "$bsha"; then
        verdict=back
      else
        verdict=apart
      fi
    fi
    printf '%s %s %s %s\n' "$verdict" "$nsha" "$bsha" "$path"
  done < <(git diff --raw -z --no-abbrev --no-renames "$base...$head" 2>/dev/null)
  return 0
}

# has_commits <repo> <rev>...: every <rev> is a commit <repo> holds.
has_commits() {
  local repo=$1 r
  shift
  for r; do git -C "$repo" cat-file -e "$r^{commit}" 2>/dev/null || return 1; done
}
