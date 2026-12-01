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
# main's full suite. With a base (a pull request's first parent, in tests.yml's weights job) it is the files .local/lib/test-pick.sh says
# the change from base to HEAD can affect, plus the tier's lines of tests/broad.txt. It falls back
# to the whole tier when the diff fails or is empty, or when the change touches what runs the
# tests, since the picker cannot see what such a change affects. Two harness changes are narrower
# on the fast tiers (unit, integ): a change to pick.sh, test-pick.sh or shard.sh picks the tests that
# name it plus a replay of the last PICK_REPLAY_N main commits through the new picker, and tests.yml
# runs the whole tier only when the change reaches its weights, image or fast job or what sits
# outside every job (plan ar-7175 P4; a history or diff that cannot be read runs the whole tier). For rust it is the crates the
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

# workflow_reaches_tier: status 0 when the change from base to HEAD touches tests.yml outside the
# jobs that cannot reach a unit or integ file's result: its lines before `jobs:`, a job added or
# removed, or any line of weights (the pick and the shard table), image (the environment the
# files run in) and fast (the run). Seam: PICK_WORKFLOW_DIFF, the `git diff -U0` text, replaces the read.
PICK_GATE_JOBS='weights|image|fast'
workflow_reaches_tier() {
  local wf=.github/workflows/tests.yml diff
  if [ -n "${PICK_WORKFLOW_DIFF+x}" ]; then
    diff=$PICK_WORKFLOW_DIFF
  else
    diff=$(git -C "$ROOT" diff -U0 --no-renames "$base" HEAD -- "$wf") || return 0
  fi
  [ -n "$diff" ] || return 0
  # A job or top-level key added, removed or edited is a change to the structure.
  grep -qE '^[-+]([A-Za-z0-9_-]+|  [A-Za-z0-9_-]+):' <<<"$diff" && return 0
  local st
  set +e
  git -C "$ROOT" show "HEAD:$wf" 2>/dev/null | PICK_WF_DIFF=$diff awk -v gate="$PICK_GATE_JOBS" '
    BEGIN {
      n = split(ENVIRON["PICK_WF_DIFF"], dl, "\n")
      for (i = 1; i <= n; i++) {
        if (dl[i] !~ /^@@ /) continue
        h = dl[i]; sub(/^@@ -[0-9,]+ \+/, "", h); sub(/ @@.*/, "", h)
        split(h, p, ","); c = (p[2] == "" ? 1 : p[2])
        # A pure deletion (count 0) sits after line p[1]: both neighbours count.
        for (k = p[1]; k < p[1] + (c == 0 ? 2 : c); k++) want[k] = 1
      }
      job = ""; seen = 0
    }
    /^jobs:/ { job = ""; seen = 1 }
    seen && /^  [A-Za-z0-9_-]+:[[:space:]]*(#.*)?$/ { job = $0; sub(/^  /, "", job); sub(/:.*/, "", job) }
    want[NR] && (job == "" || job ~ ("^(" gate ")$")) { hit = 1 }
    END { exit(!hit) }
  '
  st=("${PIPESTATUS[@]}")
  set -e
  # awk exits 1 for no hit; a file git could not show is unreadable, which counts as reaching.
  [ "${st[0]}" -eq 0 ] && [ "${st[1]}" -eq 1 ] && return 1
  return 0
}

# replay_lists <dir>: one file in <dir> for each of the last PICK_REPLAY_N commits on base's first
# parents, holding the paths that commit changed, minus any that touched the harness, a picker file or
# tests.yml (those picked the whole tier or a replay of their own). A shallow checkout is deepened
# by one fetch; a history that still falls short fails, and the caller runs the whole tier.
PICK_REPLAY_N=${PICK_REPLAY_N:-5}
replay_lists() {
  local dir=$1 sha n=0 files
  [ "$(git -C "$ROOT" rev-list --first-parent --count -n "$((PICK_REPLAY_N + 1))" "$base")" -ge "$((PICK_REPLAY_N + 1))" ] ||
    git -C "$ROOT" fetch --quiet --depth="$((PICK_REPLAY_N + 1))" origin "$(git -C "$ROOT" rev-parse "$base")" || return 1
  [ "$(git -C "$ROOT" rev-list --first-parent --count -n "$((PICK_REPLAY_N + 1))" "$base")" -ge "$((PICK_REPLAY_N + 1))" ] || return 1
  for sha in $(git -C "$ROOT" rev-list --first-parent -n "$PICK_REPLAY_N" "$base"); do
    files=$(git -C "$ROOT" diff --no-renames --name-only "$sha^" "$sha") || return 1
    n=$((n + 1))
    grep -qE "$harness|$picker|^$workflow\$" <<<"$files" && continue
    [ -n "$files" ] && printf '%s\n' "$files" >"$dir/$n"
  done
  return 0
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

harness='^(tests/(helpers|vendor|fixtures/basic)/|tests/(Makefile|run-bats\.sh|bootstrap\.sh|cpus\.sh|broad\.txt)$)'
grep -qE "$harness" <<<"$changed" && full "the change touches the test harness"

# The files that pick and shard, and the workflow that runs them. The fast tiers (unit, integ) take
# a change to one without running the whole tier (plan ar-7175 P4: 39 of 398 main commits in 48 h
# touched one and ran all 31 shards): a picker file picks the tests that name it plus a replay of
# the last PICK_REPLAY_N main commits through the new picker, and tests.yml runs the whole tier only
# when the change reaches what runs or sizes the tier. The ui and notes tiers keep the whole tier.
picker='^(tests/(pick|shard)\.sh|\.local/lib/test-pick\.sh)$'
workflow=.github/workflows/tests.yml
replay=
if [ "$tier" = unit ] || [ "$tier" = integ ]; then
  # A tests.yml change reaches the tier only through the weights, image and fast jobs or what sits
  # outside every job (its triggers, env, defaults); the jobs that run the other tiers and the
  # lint cannot change what a unit or integ file does. A diff that cannot be read counts as reaching.
  if grep -qxF "$workflow" <<<"$changed"; then
    if workflow_reaches_tier; then full "the change touches the jobs that run the fast tier"; fi
  fi
  grep -qE "$picker" <<<"$changed" && replay=1
else
  grep -qE "$picker|^$workflow\$" <<<"$changed" && full "the change touches the test harness"
fi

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
if [ -n "$replay" ]; then
  # What the new picker picks for the last few real changes: it runs the picker end to end, and a
  # crash fails open to the whole tier. It cannot say what the picker should have picked; the
  # tests that name it do (unit/pick.bats, unit/test_pick.bats).
  rdir=${PICK_REPLAY_DIR-} rout=$(mktemp -d)
  trap 'rm -rf "$rout" "${own-}"' EXIT
  if [ -z "$rdir" ]; then
    rdir=$(mktemp -d) own=$rdir
    replay_lists "$rdir" || full "the history to replay could not be read"
  fi
  pids=() lists=()
  for f in "$rdir"/*; do
    [ -f "$f" ] || continue
    lists+=("$rout/${f##*/}")
    PICK_CHANGED=$(cat "$f") PICK_REPLAY_DIR="" "$DIR/pick.sh" "$tier" "$base" >"$rout/${f##*/}" 2>/dev/null &
    pids+=($!)
  done
  for pid in "${pids[@]}"; do wait "$pid" || full "a replayed pick failed"; done
  before=$(grep -c . <<<"$picked" || true)
  picked=$(
    printf '%s\n' "$picked"
    for f in "${lists[@]}"; do cat "$f"; done
  )
  picked=$(sort -u <<<"$picked" | grep . || true)
  echo "$tier: a picker file changed: the tests that name it plus a replay of ${#lists[@]} recent main commits, $(( $(grep -c . <<<"$picked" || true) - before )) more files" >&2
fi
if [ "$tier" = notes ]; then scope="any pick runs the whole job, $tests tests"; else scope="the tier has $tests tests"; fi
echo "$tier: picked $(grep -c . <<<"$picked" || true) of $(wc -l <<<"$all") files for $(wc -l <<<"$changed") changed; $scope" >&2
printf '%s\n' "$picked" | grep . || true
