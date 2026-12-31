#!/usr/bin/env bash
# rust-changed.sh - the crates a change reaches: each crate (tests/rust-crates.sh) whose directory, or one of
# its tests/rust-inputs.txt inputs, prefixes a changed path. Changed paths come one per line on stdin, from the
# repo root; the crates print one per line. Exit 1 when the crate list, rust-inputs.txt or a Cargo.toml
# cannot be read.
#
#   rust-changed.sh           direct crates only (the pre-push hook and tests/pr-files.sh)
#   rust-changed.sh --deps    direct crates plus transitive reverse workspace dependents, and every crate
#                             when a Rust CI harness file changed (tests.yml pull_request rust scope)
set -euo pipefail
cd "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/.."

with_deps=0
if [ "${1:-}" = --deps ]; then
  with_deps=1
  shift
fi
[ $# -eq 0 ] || { echo "usage: rust-changed.sh [--deps]" >&2; exit 2; }

changed=$(cat)
all=$(tests/rust-crates.sh) && [ -r tests/rust-inputs.txt ] || exit 1
[ -n "$all" ] || exit 1

if [ "$with_deps" = 1 ] && [ -n "$changed" ]; then
  # Harness or workflow changes fail open to every tracked crate.
  if grep -qE '^(tests/(rust\.sh|rust-crates\.sh|rust-changed\.sh|rust-inputs\.txt|rust-toolchain|cargo-ci\.env|cargo-prune\.sh|Dockerfile|docker\.sh|agent-web/)|\.github/(workflows/tests\.yml|actions/cargo-cache/))' <<<"$changed"; then
    printf '%s\n' "$all"
    exit 0
  fi
fi

direct=()
while read -r c; do
  [ -n "$c" ] || continue
  prefixes=$(printf '%s/\n' "$c"; sed -n "s#^${c}[[:space:]]\{1,\}\([^[:space:]#]*\).*#\1#p" tests/rust-inputs.txt)
  if awk 'NR == FNR { p[++n] = $0; next } { for (i = 1; i <= n; i++) if (index($0, p[i]) == 1) f = 1 } END { exit !f }' \
    <(printf '%s\n' "$prefixes") - <<<"$changed"; then
    direct+=("$c")
  fi
done <<<"$all"

if [ "$with_deps" = 0 ] || [ ${#direct[@]} -eq 0 ]; then
  [ ${#direct[@]} -eq 0 ] || printf '%s\n' "${direct[@]}"
  exit 0
fi

# Close over reverse workspace path dependencies (`path = "../<dep>"` in each tracked crate's Cargo.toml).
declare -A want=()
for c in "${direct[@]}"; do want[$c]=1; done

declare -A deps_of=()
while read -r c; do
  [ -n "$c" ] || continue
  [ -r "$c/Cargo.toml" ] || { echo "rust-changed: cannot read $c/Cargo.toml" >&2; exit 1; }
  parent=${c%/*}
  while read -r rel; do
    [ -n "$rel" ] || continue
    deps_of[$c]+=" $parent/$rel"
  done < <(sed -nE 's/.*path *= *"\.\.\/([^"]+)".*/\1/p' "$c/Cargo.toml")
done <<<"$all"

moved=1
while [ "$moved" = 1 ]; do
  moved=0
  while read -r c; do
    [ -n "$c" ] && [ -z "${want[$c]+x}" ] || continue
    for dep in ${deps_of[$c]:-}; do
      if [ -n "${want[$dep]+x}" ]; then
        want[$c]=1
        moved=1
        break
      fi
    done
  done <<<"$all"
done

while read -r c; do
  [ -n "$c" ] && [ -n "${want[$c]+x}" ] && printf '%s\n' "$c"
done <<<"$all"
exit 0
