#!/usr/bin/env bash
# pr-files.sh - what a pull request runs for one tier, named from tests/ (where make runs).
#
#   pr-files.sh <tier> <base>       prints, sorted, for the change from <base> (its merge-base with HEAD) to HEAD:
#     unit, integ, ui   tests/broad.txt's <tier> files, the <tier> bats files the change edits (a deleted one is
#                       left out), and tests/pins.txt's <tier> files for the paths it changes (a <dir>/ key is every
#                       path under it; a <dir>/ target is every bats file under it; @notes is every <tier> file
#                       with a real-notes case, tests/needs.sh notes)
#     rust              the crates the change reaches (tests/rust-changed.sh)
#     notes             the unit and integ files above with a case that needs the notes binary (tests/needs.sh)
#                       A tier with none prints nothing.
#
# The one list: tests.yml's "The shard's files" runs it on a pull request, and `agent-land --outage` runs it
# as .agent-land/outage's pick in place of CI, refusing a change that reaches rust, notes or ui. Why: a pull
# request runs a fixed set, the merge queue every file.
set -euo pipefail

[ $# -eq 2 ] || { echo "usage: pr-files.sh <tier> <base>" >&2; exit 2; }
tier=$1 base=$2
cd "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/.."

changed=$(git diff --name-only --no-renames "$base...HEAD")

# bats_set <tier>: the tier's bats files the pull request runs.
bats_set() {
  local edited pinned notes=''
  edited=$(git diff --name-only --no-renames --diff-filter=d "$base...HEAD" -- "tests/$1/*.bats")
  pinned=$(awk -v t="$1/" '
    NR == FNR { sub(/[[:space:]]+#.*/, ""); if ($0 !~ /^#/) for (i = 2; i <= NF; i++) if ($i == "@notes") p[$1] = p[$1] " @notes"; else if (index($i, t) == 1) p[$1] = p[$1] " tests/" $i; next }
    { for (k in p) if ($0 == k || (k ~ /\/$/ && index($0, k) == 1)) print p[k] }' tests/pins.txt - <<<"$changed" | tr ' ' '\n' | sed '/^$/d; s#/$#/*.bats#' | sort -u)
  if grep -qx '@notes' <<<"$pinned"; then
    notes=$(git ls-files -- "tests/$1/*.bats" | xargs -r tests/needs.sh notes || true)
  fi
  pinned=$(sed '/^@notes$/d' <<<"$pinned" | xargs -r git ls-files --)
  { sed -n "s#^$1/[^ ]*#tests/&#; s/ .*//; /^tests/p" tests/broad.txt; echo "$edited"; echo "$pinned"; echo "$notes"; } |
    sed '/^$/d; s#^tests/##' | sort -u
}

case $tier in
  rust) tests/rust-changed.sh <<<"$changed" ;;
  notes)
    mapfile -t files < <({ bats_set unit; bats_set integ; } | sed 's#^#tests/#')
    [ ${#files[@]} -eq 0 ] || { tests/needs.sh notes "${files[@]}" || true; } | sed 's#^tests/##' ;;
  *) bats_set "$tier" ;;
esac
