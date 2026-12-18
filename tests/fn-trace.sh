#!/usr/bin/env bash
# fn-trace.sh - the function-to-test map tests/pick.sh reads (PICK_FN_MAP), from a traced full run.
#
#   fn-trace.sh <trace dir>... >map.tsv
#
# A trace dir is what tests/helpers/fn-trace/hook.bash wrote in one fast shard of a run with
# FN_TRACE=1 (tests.yml's fn-trace-<tier>-<index> artifacts): a file a test file run, named by its path
# under tests/ with `/` as `%` and `.trace` added, one `<path>\t<function>` line a repo function that file's run called.
# The map is for HEAD of the checkout this script sits in, which must be the commit the run tested:
#   # fn-trace <sha>
#   T\t<test>\t<blobs>            each .bats file of the fast tiers (pick-trace.sh _test_pick_trace_tests);
#                                 `-` when no trace has it (it did not run) or the hook cannot see
#                                 into its run (env -i, a copy of a scope file; see below)
#   F\t<file>\t<function>\t<sums>  each function of the trace scope (_TEST_PICK_TRACE_RE), and `(top)`
#                                 for each file's top-level code, one sum a statement (_test_pick_trace_sums)
#   C\t<test>\t<file>\t<function>  the test's run called it, its path resolved inside the repo
# Why: plan ci-queue-run-pick P5; the picker side is test_pick_trace in tests/pick-trace.sh.
set -euo pipefail

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
ROOT=$(cd "$HERE/.." && pwd -P)
# shellcheck source=../.local/lib/test-pick.sh
. "$ROOT/.local/lib/test-pick.sh"
# shellcheck source=pick-trace.sh
. "$HERE/pick-trace.sh"

[ $# -ge 1 ] || { echo "usage: fn-trace.sh <trace dir>..." >&2; exit 2; }
for d in "$@"; do [ -d "$d" ] || { echo "fn-trace: no trace dir $d" >&2; exit 2; }; done
tmp=$(mktemp -d "${TMPDIR:-/tmp}/fn-trace.XXXXXX")
trap 'rm -rf "$tmp"' EXIT

# Every trace line as `<test>\t<path>\t<function>`, and every traced test.
# A test that ran has a file, empty when it called no repo function.
find "$@" -maxdepth 1 -type f -name '*.trace' -printf '%f\n' | sed 's/\.trace$//' | tr % / | sort -u >"$tmp/ran"
find "$@" -maxdepth 1 -type f -name '*.trace' -size +0 -print0 | xargs -0 -r awk -F'\t' '
  FNR == 1 { t = FILENAME; sub(/.*\//, "", t); sub(/\.trace$/, "", t); gsub(/%/, "/", t) }
  NF == 2 { print t "\t" $0 }' | sort -u >"$tmp/raw"
# Each path as the file it is: a link (.local/bin) or a `..` inside the repo resolved.
cut -f2 "$tmp/raw" | sort -u >"$tmp/paths"
(cd "$ROOT" && xargs -r -d '\n' realpath -m --relative-to="$ROOT" -- <"$tmp/paths") >"$tmp/real"
[ "$(wc -l <"$tmp/paths")" = "$(wc -l <"$tmp/real")" ] || { echo "fn-trace: realpath dropped a path" >&2; exit 1; }
paste "$tmp/paths" "$tmp/real" >"$tmp/resolve"

# The tests the hook cannot see into: one whose text clears the environment for a process (env -i),
# or copies a scope file out of the repo, whose run then calls the copy (the hook keeps a link, which
# it resolves); or one beside a .bash file that does either (it may load it).
scope=${_TEST_PICK_TRACE_RE#^} scope=${scope%/}
git -C "$ROOT" grep -lE -e '(^|[^A-Za-z0-9_-])env[[:space:]]+(-[a-zA-Z]*i([^A-Za-z]|$)|--ignore-environment)' \
  -e "(^|[;&|({[:space:]])(cp|rsync|install|tar)[[:space:]][^#]*$scope" \
  -- tests/unit tests/integ | sed -E 's#^tests/##; s#^(.*)/[^/]*\.bash$#\1/#' | sort -u >"$tmp/blind" || true

mkdir "$tmp/sums"
_test_pick_trace_sums "$tmp/sums" >"$tmp/funcs" || { echo "fn-trace: the scope could not be read at HEAD" >&2; exit 1; }
if grep -q '^-' "$tmp/funcs"; then
  echo "fn-trace: span() cannot read $(sed -n 's/^-\t//p' "$tmp/funcs" | paste -sd' '), so the map leaves its functions out" >&2
fi

echo "# fn-trace $(git -C "$ROOT" rev-parse HEAD)"
_test_pick_trace_tests | awk -F'\t' 'FILENAME == ARGV[1] { ran[$0]; next } FILENAME == ARGV[2] { blind[$0]; next }
  { d = $1; sub(/[^\/]*$/, "", d); print "T\t" $1 "\t" (($1 in ran) && !($1 in blind) && !(d in blind) ? $2 : "-") }' "$tmp/ran" "$tmp/blind" -
awk -F'\t' '$1 != "-" { print "F\t" $1 "\t" $2 "\t" $3 }' "$tmp/funcs"
PICK_RE=$_TEST_PICK_TRACE_RE awk -F'\t' 'FILENAME == ARGV[1] { real[$1] = $2; next }
  { p = real[$2]; if (p ~ ENVIRON["PICK_RE"]) print "C\t" $1 "\t" p "\t" $3 }' "$tmp/resolve" "$tmp/raw" | sort -u
