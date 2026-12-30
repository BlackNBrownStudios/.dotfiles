# shellcheck shell=bash
# This file is SOURCED, never executed, so it carries a shell directive rather
# than a shebang (SC2148).
#
# git-release.sh — ONE implementation of the three git questions every release
# surface asks: what shipped, what is waiting to ship, and what is open.
#
# Before this file there were SEVEN implementations of "the current release tag"
# and about eight of "list the open PRs", and no two agreed. The disagreements
# were not cosmetic:
#
#   describe vs highest-tag        `git describe` walks HEAD's ancestry, so it
#                                  misses a release tag cut on a branch HEAD
#                                  cannot reach — the normal case.
#   ..HEAD vs ..origin/develop     a checkout behind its remote reports "nothing
#                                  waiting to ship" while six merged PRs wait.
#   pathfilter sets                one skill's own doc contradicted itself about
#                                  whether infra/ counts toward a release.
#
# And one they ALL got wrong, in the same direction: prerelease tags. `sort -V`
# and git's own `--sort=-v:refname` BOTH rank `v1.10.0-rc1` above `v1.10.0`
# (verified on git 2.55; git applies semver precedence only when
# `versionsort.suffix` is configured, which none of these callers did). So every
# copy would have named a release candidate as the shipped release. The tag readers
# that settle it live in Rust (fleet's release_state::tags, `agent-core project release-tag`).
#
# None of these fail loudly. A wrong tag renders as a plausible tag; an empty
# shipping-next list renders exactly like a genuinely empty one. That is the same
# class of silent drift lab-feed.sh was written against: a
# second copy of a rule does not drift with an error, it drifts with a plausible
# answer.
#
# The reference implementation was regen-lab-feed.sh's, which had already been
# corrected on every point above.
#
# Public API:
#   git_shipping_next <repo> <tag> <branch> [pathfilter] [limit]     -> N subject lines
#   git_tag_date      <repo> <tag>                                   -> YYYY-MM-DD
#   git_version_ge    <a> <b>                                        -> 0 when a >= b
#   git_version_max   < versions                                     -> the highest line
#   git_version_next_ok <shipped> <v>                                -> 0 when v is a plausible next open version
#   git_open_prs      <repo> [title-regex] [limit]                   -> N "#num title" lines
#
# EVERY function is best-effort and degrades to EMPTY + SUCCESS. A missing repo,
# a missing `git`, a PR store that cannot answer, no tags: all of
# these are normal states for a project nobody has released yet, not errors. A
# caller running under `set -e` must be able to call these without a guard, which
# is the whole reason the private regen scripts kept growing their own copies.

# shellcheck source=origin-repo.sh
. "$(dirname "${BASH_SOURCE[0]}")/origin-repo.sh"
# shellcheck source=main-state.sh
. "$(dirname "${BASH_SOURCE[0]}")/main-state.sh"

# git_tag_version <tag> -> the bare version: `shipper-v1.11.0` -> `1.11.0`, `v2.3.4` -> `2.3.4`.
# Product prefixes come off one `-v` at a time until a digit (or `v` and a digit) leads, so a
# suffix keeps its own `-v` (`v1.2.0-vnext` -> `1.2.0-vnext`, where a greedy strip left `next`).
git_tag_version() {
  local ver="$1"
  while [[ $ver != [0-9]* && $ver != v[0-9]* && $ver == *-v* ]]; do ver="${ver#*-v}"; done
  printf '%s' "${ver#v}"
}

# git_version_ge <a> <b> - true when version <a> is at or above <b>. Either may be a tag
# (`shipper-v1.11.0`) or a bare version (`v1.11.0`, `1.11.0`); both go through git_tag_version
# first. The one version compare for shell: every `sort -V | tail -1` comparison was a copy.
git_version_ge() {
  local a b
  a="$(git_tag_version "$1")" b="$(git_tag_version "$2")"
  [ "$(printf '%s\n%s\n' "$a" "$b" | sort -V | tail -1)" = "$a" ]
}

# git_version_next_ok <shipped> <v> - true when <v> is above <shipped> and a version the
# project could ship next: the same major at most one minor up, or the next major at minor 0.
# The sheet's `Version:` is the next open version, so this is what it may hold beside its
# tag (agentctl-wave-roll's pick; fleet-bench's version_tag_drift reads its Rust twin, `version_next_ok` in
# .local/src/fleet/src/release_state/tags.rs, which a change here changes in the same PR). 2026-10-25 a stray
# `v1.16.0 (planned)` on an app tagged v0.4.0 was promoted, and the sheet ran so far ahead of
# its tags that no tag could ever roll it again.
git_version_next_ok() {
  local s v sa sb va vb
  s="$(git_tag_version "$1")" v="$(git_tag_version "$2")"
  [ "$s" != "$v" ] && git_version_ge "$v" "$s" || return 1
  sa="${s%%.*}" sb="$(cut -d. -f2 <<<"$s")" va="${v%%.*}" vb="$(cut -d. -f2 <<<"$v")"
  { [ "$va" = "$sa" ] && [ "$vb" -le $((sb + 1)) ]; } || { [ "$va" = $((sa + 1)) ] && [ "$vb" = 0 ]; }
}

# git_version_max < versions -> the highest, as given (`v1.10.0` beats `v1.9.3`). Bare versions
# with or without a leading `v`, one a line; blank lines skipped, nothing in, nothing out.
git_version_max() {
  local l
  while IFS= read -r l; do
    [ -n "$l" ] && printf '%s\t%s\n' "${l#v}" "$l"
  done | sort -V -k1,1 | tail -1 | cut -f2
}

# git_checkout <dir> - whether <dir> is a checkout of its own, which every read here needs: its
# .git is a directory, or a submodule's file naming its git dir under the parent's .git/modules/.
# A worktree's .git file names .git/worktrees/ and is none. fleet's release_state::tags::has_git
# is the same rule in Rust.
git_checkout() {
  [ -n "${1:-}" ] || return 1
  [ ! -d "$1/.git" ] || return 0
  local line=""
  [ -f "$1/.git" ] && { IFS= read -r line < "$1/.git" || [ -n "$line" ]; } || return 1
  case "$line" in
    */worktrees/*) return 1 ;;
    "gitdir: "*.git/modules/*) return 0 ;;
  esac
  return 1
}

# git_shipping_next <repo> <tag> <branch> [pathfilter] [limit] — merged since the
# last tag, i.e. the built-but-unshipped scope.
#
# Prefers `origin/$branch` over the local `$branch`, falling back only when the
# remote ref is absent. A local checkout is routinely behind its remote, and the
# copy of this that ranged `${tag}..HEAD` reported an empty release scope on a
# repo with six merged PRs waiting — the failure looked exactly like a quiet week.
#
# Filters to PR-numbered subjects `(#N)` and drops release/deploy plumbing merges,
# because the output is read as "what a human would call a change".
git_shipping_next() {
  local repo="$1" tag="$2" branch="$3" pf="${4:-}" limit="${5:-6}" ref
  [ -n "$repo" ] && git_checkout "$repo" && [ -n "$tag" ] && command -v git >/dev/null 2>&1 || return 0

  ref="origin/$branch"
  git -C "$repo" rev-parse --verify -q "$ref" >/dev/null 2>&1 || ref="$branch"
  git -C "$repo" rev-parse --verify -q "$ref" >/dev/null 2>&1 || return 0

  _gr_subjects "$repo" "${tag}..${ref}" "$pf" "$limit"
}

# _gr_subjects <repo> <range> <pathfilter> <limit> - the PR-numbered subjects in a range.
# One filter for "what changed", shared by what is waiting to ship and what a tag shipped.
_gr_subjects() {
  local repo="$1" range="$2" pf="${3:-}" limit="${4:-6}" since="${5:-}"
  # One filter that reads to the end and prints the first <limit>: a reader that quits early leaves
  # its writer a broken pipe, printed when the launcher leaves SIGPIPE ignored.
  # shellcheck disable=SC2086  # $pf is a deliberate multi-path filter, not one word
  git -C "$repo" log ${since:+--since="$since"} "$range" --pretty='%s' -- ${pf:-.} 2>/dev/null \
    | awk -v n="$limit" '/\(#[0-9]+\)/ && !/^Merge |release\/|deploy\// { if (c++ < n) print }' || true
}

# git_tag_date <repo> <tag> -> the day of the tag's creatordate (an annotated tag's tagger date, a
# lightweight tag's commit date), in the tag's own timezone,
# YYYY-MM-DD, or "". git formats it, so no platform `date` is involved.
git_tag_date() {
  [ -n "$1" ] && git_checkout "$1" && [ -n "$2" ] && command -v git >/dev/null 2>&1 || return 0
  git -C "$1" for-each-ref --count=1 --format='%(creatordate:short)' "refs/tags/$2" 2>/dev/null || true
}

# git_open_prs <repo> [title-regex] [limit] - open, non-draft PRs as "#N title", newest first.
#
# Answers "what is open in THIS repo", which is a different question from the
# `--author=@me` cross-repo sweeps in the daily/* commands. Do not fold those in.
#
# Read from the PR store (pr_store), keyed by origin_store_name. A repo the store does not list, or
# whose rows are stale, reads as none. In a monorepo the optional title regex keeps one
# app's surface from listing another app's PRs.
git_open_prs() {
  local repo="$1" filt="${2:-}" limit="${3:-4}" name
  [ -n "$repo" ] && git_checkout "$repo" || return 0
  command -v jq >/dev/null 2>&1 || return 0
  name=$(origin_store_name "$repo") || return 0
  # bounded: a number, flag or timestamp
  { pr_store "$name" --state open 2>/dev/null || true; } \
    | jq -r --arg f "$filt" --argjson n "$limit" '[.[] | select(.draft | not) | select($f=="" or (.title|test($f))) | "#\(.number) \(.title)"] | .[:$n][]' 2>/dev/null || true
}
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: dispatch
