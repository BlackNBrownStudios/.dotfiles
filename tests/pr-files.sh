#!/usr/bin/env bash
# pr-files.sh - the fast-tier files a pull request runs for one tier, named from tests/ (where make runs).
#
#   pr-files.sh <tier> <base>       prints, sorted, tests/broad.txt's <tier> files, the <tier> bats files the
#                                   change from <base> (its merge-base with HEAD) to HEAD edits (a deleted one is left out), and tests/pins.txt's
#                                   <tier> files for the paths it changes (a <dir>/ entry is every bats file under it).
#                                   A tier with none prints nothing.
#
# The one list: tests.yml's "The shard's files" runs it on a pull request, and `agent-land --outage` runs it
# as .agent-land/outage's pick in place of CI. Why: a pull request runs a fixed set, the merge queue every file.
set -euo pipefail

[ $# -eq 2 ] || { echo "usage: pr-files.sh <tier> <base>" >&2; exit 2; }
tier=$1 base=$2
cd "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/.."

changed=$(git diff --name-only --no-renames "$base...HEAD")
edited=$(git diff --name-only --no-renames --diff-filter=d "$base...HEAD" -- "tests/$tier/*.bats")
pinned=$(awk -v t="$tier/" '
  NR == FNR { sub(/[[:space:]]+#.*/, ""); if ($0 !~ /^#/) for (i = 2; i <= NF; i++) if (index($i, t) == 1) p[$1] = p[$1] " tests/" $i; next }
  $0 in p { print p[$0] }' tests/pins.txt - <<<"$changed" | tr ' ' '\n' | sed '/^$/d; s#/$#/*.bats#' | sort -u | xargs -r git ls-files --)
{ sed -n "s#^$tier/[^ ]*#tests/&#; s/ .*//; /^tests/p" tests/broad.txt; echo "$edited"; echo "$pinned"; } |
  sed '/^$/d; s#^tests/##' | sort -u
