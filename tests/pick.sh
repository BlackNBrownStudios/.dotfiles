#!/usr/bin/env bash
# pick.sh - the fast-tier files one CI run tests, one a line relative to tests/; why, on stderr.
#
#   pick.sh <unit|integ> [<base rev>]
#   pick.sh rust [<base rev>]          the crates instead, one repo-relative dir a line
#   pick.sh notes [<base rev>]         the files of tests.yml's notes job it picks; none: skip the job
#   pick.sh ui [<base rev>]            the ui tier's files it picks; none: tests.yml skips the ui job,
#                                      any: the job runs the whole tier
#
# With no base (the schedule, a manual run) it is every file of the tier: the daily schedule is
# main's full suite. With a base (a pull request's first parent, or for a push to main the commit
# of the newest green main run, tests.yml's weights job) it is the files .local/lib/test-pick.sh says
# the change from base to HEAD can affect, plus the tier's lines of tests/broad.txt. It falls back
# to the whole tier when the diff fails or is empty, or when the change touches what runs the
# tests, since the picker cannot see what such a change affects. For rust it is the crates the
# change touches (its directory and its tests/rust-inputs.txt lines), plus every crate that names
# one of them as a path dependency, at any depth; only the rust gate's own files count as harness.
# For notes it is the bats files the notes job names in its FILES (tests.yml): every one when the
# rust pick takes notes-cli (its sources, a crate it builds from, the rust gate) or the change
# touches the bats or image harness, else the ones test_picked takes; an empty pick skips the job,
# which took 4 to 7 minutes on a docs-only PR (ar-5836). ui picks like unit and integ, and takes the
# whole tier when the change touches the image, the tier's suite setup (tests/ui/*.bash, which no
# file names) or anything the rust pick says reaches the agent-panel binary the job builds for it
# (agent-core, .local/src/tmux/ too); the job ran on every pull request,
# p90 356 s of a pool pod (plan ar-7120 P5).
# Why: on 2026-11-10 every PR ran all 4,623 tests, a 9-minute gate, for changes that could
# affect a few files (~/.local/src/docs/ci.md, "the gate runs what the change can affect").
set -euo pipefail

DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
[ $# -ge 1 ] && { [ "${1-}" = rust ] || [ "${1-}" = notes ] || [ -d "$DIR/${1-}" ]; } || {
  echo "usage: pick.sh <unit|integ|ui|rust|notes> [<base rev>]" >&2
  exit 2
}
tier=$1 base=${2-}
ROOT=$(cd "$DIR/.." && pwd -P)
if [ "$tier" = rust ]; then
  all=$("$DIR/rust-crates.sh")
  what=crates
elif [ "$tier" = notes ]; then
  all=$(sed -n '/^  notes:$/,/^  [a-z][a-z-]*:$/ s/.* FILES="\([^"]*\)".*/\1/p' "$ROOT/.github/workflows/tests.yml" | tr ' ' '\n' | grep . | sort -u)
  [ -n "$all" ] || { echo "pick.sh: no FILES read from tests.yml's notes job" >&2; exit 2; }
  tests=$(cd "$DIR" && cat $all | grep -c '^@test' || true)
  what="files of the notes job, $tests tests"
else
  # A tool's files sit one folder down, tests/<tier>/<tool>/*.bats (the fleet tool folders, epic ar-6688).
  all=$(cd "$DIR" && shopt -s nullglob && printf '%s\n' "$tier"/*.bats "$tier"/*/*.bats)
  tests=$(cd "$DIR" && cat $all | grep -c '^@test' || true)
  what="files, $tests tests"
fi

full() {
  echo "$tier: all $(wc -l <<<"$all") $what (full: $*)" >&2
  printf '%s\n' "$all"
  exit 0
}

[ -n "$base" ] || full "not a pull request"
# Seam: PICK_CHANGED (newline list of repo-relative paths) replaces the git read.
if [ -n "${PICK_CHANGED+x}" ]; then
  changed=$PICK_CHANGED
else
  # --no-renames: a moved file lists both paths, so the tests of the old one are picked too, and a
  # partial clone fetches no blobs to pair them (ar-5655).
  changed=$(git -C "$DIR" diff --no-renames --name-only "$base" HEAD) || full "git diff $base failed"
fi
[ -n "$changed" ] || full "no change against $base"

if [ "$tier" = rust ]; then
  # The rust gate's own files, not the bats harness: a helper change cannot reach a crate. The
  # cargo cache's action is one: only a full run restores and saves through all of it.
  harness='^(tests/(Makefile|pick\.sh|rust\.sh|rust-crates\.sh|rust-inputs\.txt|rust-toolchain)$|\.github/workflows/tests\.yml$|\.github/actions/cargo-cache/)'
  grep -qE "$harness" <<<"$changed" && full "the change touches the rust gate"
  # A crate's inputs: its own directory, plus its lines of rust-inputs.txt (files outside it that
  # its build or tests read; unit/pick.bats checks the list against the sources).
  picked=$(
    while read -r c; do
      prefixes=$(printf '%s/\n' "$c"; sed -n "s#^${c}[[:space:]]\{1,\}\([^[:space:]#]*\).*#\1#p" "$DIR/rust-inputs.txt")
      while read -r f; do
        while read -r p; do
          case "$f" in "$p"*) echo "$c" && break 2 ;; esac
        done <<<"$prefixes"
      done <<<"$changed"
    done <<<"$all"
  )
  # Each pass adds the crates with a path dependency inside a picked one, until none is added.
  while :; do
    more=$(
      for c in $all; do
        grep -qxF "$c" <<<"$picked" && continue
        for m in $(git -C "$ROOT" ls-files "$c" | grep '/Cargo.toml$'); do
          for dep in $(sed 's/#.*//' "$ROOT/$m" | grep -oE 'path *= *"[^"]*"' | cut -d'"' -f2); do
            d=$(cd "$ROOT/${m%/Cargo.toml}/$dep" 2>/dev/null && pwd -P) || continue
            while read -r p; do
              [ -n "$p" ] && case "$d/" in "$ROOT/$p"/*) echo "$c" ;; esac
            done <<<"$picked"
          done
        done
      done | sort -u
    )
    [ -n "$more" ] || break
    picked=$(printf '%s\n%s\n' "$picked" "$more" | grep . | sort -u)
  done
  echo "rust: picked $(grep -c . <<<"$picked" || true) of $(wc -l <<<"$all") crates for $(wc -l <<<"$changed") changed" >&2
  printf '%s\n' "$picked" | grep . || true
  exit 0
fi

harness='^(tests/(helpers|vendor|fixtures/basic)/|tests/(Makefile|run-bats\.sh|bootstrap\.sh|cpus\.sh|shard\.sh|pick\.sh|broad\.txt)$|\.github/workflows/tests\.yml$|\.local/lib/test-pick\.sh$)'
grep -qE "$harness" <<<"$changed" && full "the change touches the test harness"

if [ "$tier" = notes ] || [ "$tier" = ui ]; then
  # The image the job builds and runs in, and the actions that load it.
  grep -qE '^(tests/(docker\.sh|Dockerfile)|\.github/actions/(test-image|bats-vendor)/)' <<<"$changed" && full "the change touches the test image"
fi
if [ "$tier" = ui ]; then
  grep -qE '^tests/ui/[^/]*\.bash' <<<"$changed" && full "the change touches the ui suite setup"
fi
if [ "$tier" = notes ] || [ "$tier" = ui ]; then
  # The binary the job builds: notes-cli for notes, agent-panel for ui, each with every crate and
  # input it builds from (the rust pick's own closure over rust-inputs.txt and path dependencies).
  crate=.local/src/notes-cli bin=notes
  [ "$tier" = notes ] || crate=.local/src/agent-panel bin=agent-panel
  crates=$(PICK_CHANGED=$changed "$DIR/pick.sh" rust "$base" 2>/dev/null) || full "the rust pick failed"
  grep -qxF "$crate" <<<"$crates" && full "the change can reach the $bin binary"
fi

# shellcheck source=../.local/lib/test-pick.sh
. "$DIR/../.local/lib/test-pick.sh"
# The base lets the picker read a changed lib's diff, so a sourcer joins only when it calls a
# function the change touched (_test_pick_touched).
TEST_PICK_BASE=$base
picked=$(
  cd "$DIR"
  for t in $all; do test_picked "$changed" "tests/$t" <"$t" && echo "$t"; done
  sed -n "s#^\($tier/[^[:space:]#]*\.bats\).*#\1#p" broad.txt
)
picked=$(sort -u <<<"$picked" | grep . || true)
if [ "$tier" = notes ]; then scope="any pick runs the whole job, $tests tests"; else scope="the tier has $tests tests"; fi
echo "$tier: picked $(grep -c . <<<"$picked" || true) of $(wc -l <<<"$all") files for $(wc -l <<<"$changed") changed; $scope" >&2
printf '%s\n' "$picked" | grep . || true
