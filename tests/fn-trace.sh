#!/usr/bin/env bash
# fn-trace.sh - the function-to-test map tests/pick.sh reads (PICK_FN_MAP), from a traced full run.
#
#   fn-trace.sh --junit <junit dir> <trace dir>... >map.tsv
#
# A trace dir is what tests/helpers/fn-trace/hook.bash wrote in one fast shard of a run with
# FN_TRACE=1 (tests.yml's fn-trace-<tier>-<index> artifacts): a file a test file run, named by its path
# under tests/ with `/` as `%` and `.trace` added, one `<path>\t<function>` line a repo function that file's run called.
# The junit dir holds the same run's bats JUnit report.xml files (tests.yml's junit-<tier>-<index>); a
# test file's trace counts only when a suite there names it with no failure and no cut (tests/shard.sh
# --unfinished): a failed or unfinished file's trace stops early and would understate what it reaches,
# so it gets `-` and no C line, and pick.sh judges it by the read. Why: the map was built only from a
# sweep whose every test passed, so one red file withheld it from every PR (ar-10250).
# The map is for HEAD of the checkout this script sits in, which must be the commit the run tested:
#   # fn-trace <sha>
#   T\t<test>\t<blobs>            each .bats file of the fast tiers (pick-trace.sh _test_pick_trace_tests);
#                                 `-` when no trace has it (it did not run), JUnit does not say it
#                                 passed (it failed or did not finish), or the hook cannot see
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

usage() { echo "usage: fn-trace.sh --junit <junit dir> <trace dir>..." >&2; exit 2; }
[ $# -ge 3 ] && [ "$1" = --junit ] || usage
junit=$2
shift 2
[ -d "$junit" ] || { echo "fn-trace: no JUnit dir $junit" >&2; exit 2; }
for d in "$@"; do [ -d "$d" ] || { echo "fn-trace: no trace dir $d" >&2; exit 2; }; done
tmp=$(mktemp -d "${TMPDIR:-/tmp}/fn-trace.XXXXXX")
trap 'rm -rf "$tmp"' EXIT

# Every trace line as `<test>\t<path>\t<function>`, and every traced test.
# A test that ran has a file, empty when it called no repo function.
find "$@" -maxdepth 1 -type f -name '*.trace' -printf '%f\n' | sed 's/\.trace$//' | tr % / | sort -u >"$tmp/ran"
# No trace is a lost upload (a download that matches no artifact succeeds): its map would speak for no test.
[ -s "$tmp/ran" ] || { echo "fn-trace: no trace file in $*" >&2; exit 1; }
find "$@" -maxdepth 1 -type f -name '*.trace' -size +0 -print0 | xargs -0 -r awk -F'\t' '
  FNR == 1 { t = FILENAME; sub(/.*\//, "", t); sub(/\.trace$/, "", t); gsub(/%/, "/", t) }
  NF == 2 { print t "\t" $0 }' | sort -u >"$tmp/raw"
# Each path as the file it is: a link (.local/bin) or a `..` inside the repo resolved.
cut -f2 "$tmp/raw" | sort -u >"$tmp/paths"
(cd "$ROOT" && xargs -r -d '\n' realpath -m --relative-to="$ROOT" -- <"$tmp/paths") >"$tmp/real"
[ "$(wc -l <"$tmp/paths")" = "$(wc -l <"$tmp/real")" ] || { echo "fn-trace: realpath dropped a path" >&2; exit 1; }
paste "$tmp/paths" "$tmp/real" >"$tmp/resolve"

# The test files the run finished green, named as the traces name them. A suite is named by the path
# bats was given (absolute in CI, /work/tests/unit/x.bats) less the directory of the report's first file,
# which bats strips from every name that starts with it: a shard led by a tool folder's file names that
# whole folder bare, and one led by a file of tests/unit names a folder's as fleet_dispatch/x.bats. So a
# name is cut to its part under tests/, and one with none is the tracked test it ends, in the tier its
# artifact names (junit-<tier>-<index>); the ui tier's are not traced. Why: 416 of a sweep's 873 suites
# were bare, so the map left half the tests to the read (ar-11226).
# A file any suite names with a failure or an error is out, a cut one too (--unfinished writes it failed).
_test_pick_trace_tests >"$tmp/tests"
find "$junit" -name report.xml -type f -print0 | xargs -0 -r awk '
  function add(tier,   key) { key = tier SUBSEP n; ends[key] = key in ends ? "" : $0 }
  FILENAME == ARGV[1] { sub(/\t.*/, ""); top = $0; sub(/\/.*/, "", top); n = $0
    while (sub(/^[^\/]*\//, "", n)) { add(""); add(top) }
    next }
  FNR == 1 { tier = match(FILENAME, /\/junit-(unit|integ|ui)-/) ? substr(FILENAME, RSTART + 7, RLENGTH - 8) : "" }
  tier == "ui" || !/^<testsuite name="[^"]*".* failures="[0-9]+" errors="[0-9]+"/ { next }
  { n = $0; sub(/^<testsuite name="/, "", n); sub(/".*/, "", n)
    red = $0 !~ / failures="0+" errors="0+"/
    if (match(n, /(^|\/)tests\/(unit|integ)\//)) n = substr(n, RSTART + (substr(n, RSTART, 1) == "/") + 6)
    if (n !~ /^(unit|integ)\//) { n = ends[tier, n]; if (n == "") { odd++; next } }
    if (red) bad[n]; else ok[n]
  }
  END {
    if (odd) print "fn-trace: " odd " JUnit suites name no one file under tests/unit or tests/integ, so their traces read as not passed" > "/dev/stderr"
    for (n in ok) if (!(n in bad)) print n
  }' "$tmp/tests" | sort -u >"$tmp/passed"
# None passed is a lost JUnit upload, not a run: its map would speak for no test, yet as the newest it
# would replace a map that does.
[ -s "$tmp/passed" ] || { echo "fn-trace: no test file passed in the JUnit under $junit" >&2; exit 1; }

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
awk -F'\t' 'FILENAME == ARGV[1] { ran[$0]; next } FILENAME == ARGV[2] { blind[$0]; next } FILENAME == ARGV[3] { ok[$0]; next }
  { d = $1; sub(/[^\/]*$/, "", d); print "T\t" $1 "\t" (($1 in ran) && ($1 in ok) && !($1 in blind) && !(d in blind) ? $2 : "-") }' "$tmp/ran" "$tmp/blind" "$tmp/passed" "$tmp/tests"
awk -F'\t' '$1 != "-" { print "F\t" $1 "\t" $2 "\t" $3 }' "$tmp/funcs"
PICK_RE=$_TEST_PICK_TRACE_RE awk -F'\t' 'FILENAME == ARGV[1] { ok[$0]; next } FILENAME == ARGV[2] { real[$1] = $2; next }
  ($1 in ok) { p = real[$2]; if (p ~ ENVIRON["PICK_RE"]) print "C\t" $1 "\t" p "\t" $3 }' "$tmp/passed" "$tmp/resolve" "$tmp/raw" | sort -u
