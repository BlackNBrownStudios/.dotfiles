#!/usr/bin/env bash
# pick.sh - the fast-tier files one CI run tests, one a line relative to tests/; why, on stderr.
#
#   pick.sh <unit|integ> [<base rev>]
#   pick.sh rust [<base rev>]          the crates instead, one repo-relative dir a line
#   pick.sh notes [<base rev>]         the files of tests.yml's notes job it picks; none: skip the job
#   pick.sh ui [<base rev>]            the ui tier's files it picks; none: tests.yml skips the ui job,
#                                      any: the job runs those files (UI_FILES)
#
# With no base (the schedule, a manual run) it is every file of the tier: the three-hourly schedule is
# main's full suite. With a base (a pull request's first parent, in tests.yml's weights and picks jobs) it is the files .local/lib/test-pick.sh says
# the change from base to HEAD can affect, plus the tier's lines of tests/broad.txt; a change that
# rebuilds a binary the tests run (a fleet front) counts as a change to its .local/bin link (fronts). It falls back
# to the whole tier when the diff fails or is empty, or when the change touches what runs the
# tests, since the picker cannot see what such a change affects. Two harness changes are narrower
# on the fast tiers (unit, integ): shard.sh picks the tests that name it, and tests.yml runs the
# whole tier only when the change reaches its weights, image or fast job or what sits outside every
# job (plan ar-7175 P4; a diff that cannot be read runs the whole tier). For rust it is the crates the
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
# files run in) and fast (the run). picks (the rust, notes, ui and fail-before picks) is outside on
# purpose: it reaches no unit or integ result, and ci_gate.bats and fail_before.bats, which pin it, name
# tests.yml, so they are picked. Seam: PICK_WORKFLOW_DIFF, the `git diff -U0` text, replaces the read.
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
    seen && /^  [A-Za-z0-9_-]+:([[:space:]]|$)/ { job = $0; sub(/^  /, "", job); sub(/:.*/, "", job) }
    want[NR] && (job == "" || job ~ ("^(" gate ")$")) { hit = 1 }
    END { exit(!hit) }
  '
  st=("${PIPESTATUS[@]}")
  set -e
  # awk exits 1 for no hit; a file git could not show is unreadable, which counts as reaching.
  [ "${st[0]}" -eq 0 ] && [ "${st[1]}" -eq 1 ] && return 1
  return 0
}

# dependents <crates> <picked>: the picked crates plus each of <crates> with a path dependency
# inside a picked one, at any depth, one a line. Each pass adds those of the last, until none is added.
dependents() {
  local all=$1 picked=$2 more c m dep d p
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
  printf '%s\n' "$picked" | grep . || true
}

# fronts <changed>: the .local/bin link of each built binary a test runs (crate_links, crate-links.sh:
# .local/src/<crate>/target/, today the four fleet fronts tests.yml's queue-bin job builds for every
# bats job) whose binary the change rebuilds: a path in its crate's directory or in one the crate
# names as a path dependency, at any depth, or a file line of rust-inputs.txt of any of those crates
# (board-keys.sh, whose EREs fleet's build.rs embeds; priorities.json, which agent-core embeds). A
# directory line of fleet is a bash tool tree its build only hashes (its one include_str! of one sits
# in a #[test], the rust tier's), whose own tests the picker finds by verb (ar-8506). Why: a test names
# agent-queue, never src/queue/hold.rs, so #5705's hold.rs change picked no agent_queue file and
# went green while two agent_queue_holds.bats tests failed (ar-9382).
fronts() {
  local name t c l links crates seed
  # shellcheck source=../.local/lib/crate-links.sh
  . "$ROOT/.local/lib/crate-links.sh"
  links=$(
    crate_links "$ROOT" | while IFS=$'\t' read -r name t; do
      t=${t#"$ROOT/"}
      printf '%s .local/bin/%s\n' "${t%%/target/*}" "$name"
    done
  )
  [ -n "$links" ] || return 0
  crates=$("$DIR/rust-crates.sh")
  seed=$(
    for c in $crates; do
      awk -v p="$c/" 'index($0, p) == 1 { f = 1 } END { exit !f }' <<<"$1" && echo "$c"
    done
    # A file line of any crate: agent-core embeds priorities.json, and the fronts build from agent-core.
    awk 'NR == FNR { if ($1 !~ /^#/ && $2 != "" && $2 !~ /\/$/) in_[$2] = in_[$2] " " $1; next }
      ($0 in in_) { print substr(in_[$0], 2) }' "$DIR/rust-inputs.txt" - <<<"$1" | tr ' ' '\n'
  )
  [ -n "$seed" ] || return 0
  crates=$(dependents "$crates" "$(sort -u <<<"$seed")")
  while read -r c l; do
    grep -qxF "$c" <<<"$crates" && echo "$l"
  done <<<"$links"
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
  harness='^(tests/(Makefile|pick\.sh|rust\.sh|rust-crates\.sh|rust-inputs\.txt|rust-toolchain)$|\.github/workflows/tests\.yml$|\.github/actions/(cargo-cache|notes-bin)/)'
  grep -qE "$harness" <<<"$changed" && full "the change touches the rust gate"
  # A crate's inputs: its own directory, plus its lines of rust-inputs.txt (files outside it that
  # its build or tests read; unit/pick_part3.bats checks the list against the sources).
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
  picked=$(dependents "$all" "$picked")
  echo "rust: picked $(grep -c . <<<"$picked" || true) of $(wc -l <<<"$all") crates for $(wc -l <<<"$changed") changed" >&2
  printf '%s\n' "$picked" | grep . || true
  exit 0
fi

harness='^(tests/(helpers|vendor|fixtures/basic)/|tests/(Makefile|run-bats\.sh|bootstrap\.sh|cpus\.sh|pick\.sh|broad\.txt)$|\.local/lib/(test-pick|crate-links)\.sh$)'
grep -qE "$harness" <<<"$changed" && full "the change touches the test harness"

# shard.sh and tests.yml, the two harness files the fast tiers (unit, integ) take without running the
# whole tier (plan ar-7175 P4: 39 of 398 main commits in 48 h touched the harness and ran all 31
# shards; tests.yml 21, shard.sh 7). shard.sh picks the tests that name it (unit/shard*.bats). tests.yml
# runs the whole tier only when the change reaches what runs or sizes the tier. pick.sh and
# test-pick.sh stay in the harness: a picker that drops tests picks nothing to show it did, and a
# replay of past commits through the new picker could not tell (code review of #4352). The ui and
# notes tiers keep the whole tier for all of them.
workflow=.github/workflows/tests.yml
if [ "$tier" = unit ] || [ "$tier" = integ ]; then
  # A tests.yml change reaches the tier only through the weights, image and fast jobs or what sits
  # outside every job (its triggers, env, defaults); the jobs that run the other tiers and the
  # lint cannot change what a unit or integ file does. A diff that cannot be read counts as reaching,
  # and so does a change list given by PICK_CHANGED without its diff (the Makefile's local gate,
  # which lists uncommitted files that no committed diff shows).
  if grep -qxF "$workflow" <<<"$changed"; then
    if [ -n "${PICK_CHANGED+x}" ] && [ -z "${PICK_WORKFLOW_DIFF+x}" ] || workflow_reaches_tier; then
      full "the change touches the jobs that run the fast tier"
    fi
  fi
else
  grep -qE '^(tests/shard\.sh|\.github/workflows/tests\.yml)$' <<<"$changed" && full "the change touches the test harness"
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

given=$(wc -l <<<"$changed")
rebuilt=$(fronts "$changed")
if [ -n "$rebuilt" ]; then
  echo "$tier: the change rebuilds $(paste -sd' ' <<<"$rebuilt"), so the tests that run them count" >&2
  changed=$(printf '%s\n%s\n' "$changed" "$rebuilt" | sort -u)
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
echo "$tier: picked $(grep -c . <<<"$picked" || true) of $(wc -l <<<"$all") files for $given changed; $scope" >&2
printf '%s\n' "$picked" | grep . || true
