#!/usr/bin/env bash
# rust-changed.sh - the crates a change reaches: each crate (tests/rust-crates.sh) whose directory, or one of
# its tests/rust-inputs.txt inputs, prefixes a changed path. Changed paths come one per line on stdin, from the
# repo root; the crates print one per line. Exit 1 when the crate list or rust-inputs.txt cannot be read.
#
# Read by the pre-push hook (which crates it checks) and tests/pr-files.sh's rust tier (what `agent-land
# --outage` refuses). Why one home: the two must agree on what reaches a crate.
set -euo pipefail
cd "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/.."

changed=$(cat)
all=$(tests/rust-crates.sh) && [ -r tests/rust-inputs.txt ] || exit 1
while read -r c; do
  [ -n "$c" ] || continue
  prefixes=$(printf '%s/\n' "$c"; sed -n "s#^${c}[[:space:]]\{1,\}\([^[:space:]#]*\).*#\1#p" tests/rust-inputs.txt)
  awk 'NR == FNR { p[++n] = $0; next } { for (i = 1; i <= n; i++) if (index($0, p[i]) == 1) f = 1 } END { exit !f }' \
    <(printf '%s\n' "$prefixes") - <<<"$changed" && echo "$c"
done <<<"$all"
exit 0
