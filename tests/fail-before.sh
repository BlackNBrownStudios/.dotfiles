#!/usr/bin/env bash
# fail-before.sh - a fix's new or changed bats tests must fail on the merge base, for the bug's reason.
#
#   fail-before.sh <base>           run them on the merge base of <base> and HEAD; exit 0 when one fails there
#   fail-before.sh --files <base>   the test files the check reads, one a line relative to the repo; none: nothing to check
#
# The files are tests/unit/*.bats and tests/integ/*.bats that HEAD adds or changes against the merge
# base. The cases are the @test blocks whose lines the diff touches; a file whose diff touches no case
# but adds or changes a line other than a comment outside them (a setup or helper change) counts every case in it. Each file, as HEAD has it and until one settles the check, runs in a worktree of
# the merge base, so the test meets the code before the fix. A file runs there with the bats helpers (tests/**/*.bash) HEAD adds or
# changes. When the diff changes a helper the base has and otherwise only tests, tests/fixtures and docs, the fix is
# in the helper, so the file runs first with the base's own copy of it: with HEAD's the case meets the fixed helper and
# passes (PR #6609, ar-10906). A diff that changes any other file gets no such run, since a case that only wants a
# fixture HEAD's helper sets up would fail there and prove nothing about that file. Nor does a run outside the test
# image, where the base's helper may lack the isolation the new case counts on. At least one case must fail there, and
# not from a structural cause: a failure whose output matches a line of fail-before.patterns (a
# missing command, file or helper, a syntax error) shows that the base lacks what the test calls,
# not that it has the bug. A case that passes, skips, or never runs on the base does not count. The
# limit: a bug whose own symptom is one of those shell errors reads as structural; drive it through a
# check of the output the fix changes. The check stops after the first file with a case that fails there for the
# bug's reason, since that settles it: a fix that
# changed 13 fleet-dispatch test files ran every case past the job's 10-minute guard (PR #5273).
# It reads commits only (HEAD against the base), never the working
# tree, and runs on the host as well as in the test image.
# A file whose cases need the real notes binary skips without NOTES_BIN ("NOTES_BIN names no built
# notes"), which counts as skipped. bats inherits the variable, so with NOTES_BIN set to a built notes
# those cases run on the base against it. tests.yml's fail-before job builds one and sets it for a
# fix whose changed file reads NOTES_BIN (ar-7956). That notes is built from HEAD, not the base: a bug
# fixed in notes-cli's own source reads as passed on the base, so the proof of such a fix is a Rust
# test (cargo test, the rust job) with no changed bats case, which passes this check (ar-8463). With
# NOTES_BIN set, a run that finds no failing case says so. The base's links into the fleet crate's
# build get the base's own build instead (FAIL_BEFORE_BASE_BUILD, below).
# Exit 0 when one counts or no case changed, 1 when none counts, 2 on a usage or git error.
# tests.yml's fail-before job runs it on a pull request whose title type is fix.
# Why: a fix's regression test that never failed proves nothing about the fix (debug skill step 7,
# ~/.local/src/docs/ci.md); borrowed from the Agentless reproduction-test filter (ar-6674).
set -euo pipefail

TESTS=$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")
usage() { echo "usage: fail-before.sh [--files] <base rev>" >&2; exit 2; }
list=
[ "${1-}" != --files ] || { list=1; shift; }
[ $# -eq 1 ] && [ -n "$1" ] || usage
ROOT=$(git -C "$TESTS" rev-parse --show-toplevel) || exit 2
# Either path may be named from the checkout's root, which is /work in a docker run and the workspace
# in a job container. bats runs in the base's worktree, so both are made absolute here.
for v in NOTES_BIN FAIL_BEFORE_BASE_BUILD; do
  case ${!v:-} in '' | /*) ;; *) export "$v=$ROOT/${!v}" ;; esac
done
mb=$(git -C "$ROOT" merge-base "$1" HEAD) || { echo "fail-before: no merge base of $1 and HEAD" >&2; exit 2; }
short=$(git -C "$ROOT" rev-parse --short "$mb")
files=$(git -C "$ROOT" diff --no-renames --name-only --diff-filter=AM "$mb" HEAD -- 'tests/unit/*.bats' 'tests/integ/*.bats') || exit 2
if [ -n "$list" ]; then
  [ -z "$files" ] || printf '%s\n' "$files"
  exit 0
fi
[ -n "$files" ] || { echo "fail-before: no new or changed test file under tests/unit or tests/integ"; exit 0; }
PATTERNS="$TESTS/fail-before.patterns"
grep -qvE '^(#|$)' "$PATTERNS" || { echo "fail-before: no pattern read from $PATTERNS" >&2; exit 2; }
BATS="$TESTS/vendor/bats-core/bin/bats"
[ -x "$BATS" ] || "$TESTS/bootstrap.sh" >&2

# cases <file>: "<raw><TAB><name>" for each @test block of HEAD's <file> that its diff touches. A hunk that
# only deletes lines touches the block it deleted from. When no block is touched but an added or changed
# line sits outside every block (a setup or helper change), every block counts; a diff that only deletes
# outside blocks, changes only comments there (a note), or changes only the
# mode, counts none. A `# bats ...` directive is not a comment: it changes which cases run. Why: a
# declaration edit counted every case of four heavy files, about 3,100 s on one pool pod, cut at the
# job's 10-minute guard (PR #4896, ar-7879). raw is the description as written, what bats
# --filter matches; name is it unescaped, as TAP prints it. A one-line block (@test "x" { true; }) counts.
cases() {
  awk 'FILENAME == ARGV[1] { if ($2 > 0) for (i = $1; i < $1 + $2; i++) ch[i]; else del[$1]; next }
    /^@test[ \t]/ { rest = $0; sub(/^@test[ \t]+/, "", rest); q = substr(rest, 1, 1)
      if (q == "\"" && match(rest, /^"([^"\\]|\\.)*"/)) name = substr(rest, 2, RLENGTH - 2)
      else if (q == "\047" && match(rest, /^\047[^\047]*\047/)) name = substr(rest, 2, RLENGTH - 2)
      else { name = rest; sub(/[ \t]*\{.*$/, "", name) }
      raw = name
      if (q == "\"") gsub(/\\"/, "\"", name)
      start = FNR; hit = 0; open = 1; one = /\}[ \t]*$/; all[++n] = raw "\t" name }
    !open && (FNR in ch) && (!/^[ \t]*#/ || /^[ \t]*#[ \t]*bats[ \t]/) { outside = 1 }
    open && ((FNR in ch) || ((FNR - 1) in del && FNR > start)) { hit = 1 }
    open && (/^\}/ || (one && FNR == start)) { open = 0; if (hit) { print all[n]; any = 1 } }
    END { if (!any && outside) for (i = 1; i <= n; i++) print all[i] }' \
    <(git -C "$ROOT" diff -U0 "$mb" HEAD -- "$1" | sed -nE 's/^@@ -[0-9,]+ \+([0-9]+)(,([0-9]+))? @@.*/\1 \3/p' | awk '{ print $1, ($2 == "" ? 1 : $2) }') \
    <(git -C "$ROOT" show "HEAD:$1")
}

# case_verdicts <cases file> <tap file>: "<verdict><TAB><name>[<TAB><line>]" for each case, verdict real,
# structural (with the line that matched), passed, skipped or absent (no result in the run)
case_verdicts() {
  awk -F'\t' -v pats="$PATTERNS" '
    BEGIN { while ((getline p <pats) > 0) if (p !~ /^(#|$)/) pat[++np] = p }
    FILENAME == ARGV[1] { want[$2]; order[++nw] = $2; next }
    /^(not )?ok [0-9]+ / { cur = ""; bad = /^not /; name = $0; sub(/^(not )?ok [0-9]+ /, "", name)
      skip = !bad && sub(/ # skip( .*)?$/, "", name)
      if (name in want && !(name in v)) { cur = name; v[name] = bad ? "real" : (skip ? "skipped" : "passed") }
      next }
    cur != "" && /^# / && v[cur] == "real" { line = substr($0, 3)
      for (i = 1; i <= np; i++) if (line ~ pat[i]) { v[cur] = "structural"; why[cur] = line; break } }
    END { for (i = 1; i <= nw; i++) { n = order[i]; printf "%s\t%s%s\n", (n in v ? v[n] : "absent"), n, (n in why ? "\t" why[n] : "") } }
  ' "$1" "$2"
}

tree=$(mktemp -d)
trap 'git -C "$ROOT" worktree remove --force "$tree/base" >/dev/null 2>&1; rm -rf "$tree"; git -C "$ROOT" worktree prune' EXIT
git -C "$ROOT" worktree add -q --detach "$tree/base" "$mb" || exit 2
# The vendored bats helpers are git-ignored, so the base tree has none: it borrows this one's.
[ -e "$tree/base/tests/vendor" ] || [ ! -d "$TESTS/vendor" ] || ln -s "$TESTS/vendor" "$tree/base/tests/vendor"
# A tracked link into a crate's build (.local/bin/agent-queue -> ../src/target/release/) dangles in
# a fresh worktree. The base runs its own build of each, never this checkout's, which would run a fix
# to the crate on the base: FAIL_BEFORE_BASE_BUILD names a directory laid out as a checkout that holds
# the base's builds (tests.yml's fail-before job puts them there, ar-8489), and each is copied in. A
# build whose --version exits 0 is kept; a copy whose --version refuses still runs its exec'd verbs, so
# that only warns. Without a base build the links dangle, the verdict says so, and a case that runs one
# fails from a missing piece. The base's own build has no `bins` verb, so this is the one bash copy of
# `agent-core bins borrow`, which wt new runs (deploy::stow::crate_borrow).
base_links=$(for l in "$tree"/base/.local/bin/*; do
  [ -L "$l" ] || continue
  case $(readlink "$l") in ../../*) ;; ../*/target/release/*) printf '%s\t%s\n' "${l##*/}" "$(readlink "$l")" ;; esac
done)
if [ -d "${FAIL_BEFORE_BASE_BUILD:-}" ]; then
  borrow_rc=0
  while IFS=$'\t' read -r name text; do
    [ -n "$name" ] || continue
    t=.local/${text#../}
    if own=$("$tree/base/$t" --version 2>/dev/null </dev/null); then
      # keep it, unless it checks no bash ("bash none") and the base build runs with another line (ar-11282)
      case $own in
        *" bash none") src=$("$FAIL_BEFORE_BASE_BUILD/$t" --version 2>/dev/null </dev/null) || src=$own
          [ "$src" = "$own" ] || own= ;;
      esac
      [ -z "$own" ] || continue
    fi
    if [ ! -f "$FAIL_BEFORE_BASE_BUILD/$t" ]; then
      echo "fail-before: $name: $FAIL_BEFORE_BASE_BUILD has no build to copy" >&2
      borrow_rc=1
      continue
    fi
    # Through a temp name and a rename, so a binary a process still runs is replaced, never written into.
    if ! { mkdir -p "$tree/base/${t%/*}" && cp -p "$FAIL_BEFORE_BASE_BUILD/$t" "$tree/base/$t.borrow.$$" && mv -f "$tree/base/$t.borrow.$$" "$tree/base/$t"; }; then
      rm -f "$tree/base/$t.borrow.$$"
      echo "fail-before: $name: could not copy $FAIL_BEFORE_BASE_BUILD/$t" >&2
      borrow_rc=1
      continue
    fi
    "$tree/base/$t" --version >/dev/null 2>&1 </dev/null || { echo "fail-before: $name: the copy's --version refused" >&2; borrow_rc=1; }
  done <<<"$base_links"
  [ "$borrow_rc" -eq 0 ] || echo "fail-before: the base tree's crate builds named above may not run there" >&2
elif [ -n "$base_links" ]; then
  echo "fail-before: no base build at FAIL_BEFORE_BASE_BUILD (${FAIL_BEFORE_BASE_BUILD:-unset}), so the base's links into a crate's build dangle"
fi

# A bats helper (tests/**/*.bash) is part of the tests that load it: one HEAD adds or changes runs with
# them, or a case that loads a helper the fix split out never runs on the base (PR #6419, ar-10550).
while read -r h; do
  mkdir -p "$tree/base/${h%/*}"
  git -C "$ROOT" show "HEAD:$h" >"$tree/base/$h"
done < <(git -C "$ROOT" diff --no-renames --name-only --diff-filter=A "$mb" HEAD -- 'tests/*.bash')
changed=$(git -C "$ROOT" diff --no-renames --name-only --diff-filter=M "$mb" HEAD -- 'tests/*.bash')

# lay_changed <rev>: the base tree holds each helper HEAD changes as <rev> has it
lay_changed() {
  local h
  while read -r h; do
    [ -z "$h" ] || git -C "$ROOT" show "$1:$h" >"$tree/base/$h"
  done <<<"$changed"
}

# The run with the base's own copies (the header says when). COCKPIT_TEST_DISPOSABLE is the test image's marker.
runs=head
if [ -n "$changed" ] && git -C "$ROOT" diff --quiet "$mb" HEAD -- . ':!tests/*.bats' ':!tests/*.bash' ':!tests/fixtures/*' ':!*.md'; then
  if [ -n "${COCKPIT_TEST_DISPOSABLE:-}" ]; then
    runs="own head"
  else
    echo "fail-before: the fix is in a bats helper, and a run with the base's own needs the test image: tests/docker.sh --run tests/fail-before.sh $1"
  fi
fi

total=0 real=0 ran=0
while read -r f; do
  ran=$((ran + 1))
  cases "$f" >"$tree/names"
  [ -s "$tree/names" ] || { echo "fail-before: $f: no new or changed case"; continue; }
  total=$((total + $(wc -l <"$tree/names")))
  mkdir -p "$tree/base/${f%/*}"
  git -C "$ROOT" show "HEAD:$f" >"$tree/base/$f"
  # One bats run per file and helper set over its cases, matched by exact name.
  re=$(cut -f1 "$tree/names" | sed 's/[][\.*^$+?(){}|]/\\&/g' | paste -sd'|')
  for run in $runs; do
    if [ "$run" = own ]; then lay_changed "$mb"; with=" with the base's own helpers"; else lay_changed HEAD; with=; fi
    (cd "$tree/base/tests" && "$BATS" --tap --print-output-on-failure --filter "^($re)\$" "${f#tests/}") >"$tree/tap" 2>&1 || true
    echo "--- $f on $short$with" >&2
    cat "$tree/tap" >&2
    while IFS=$'\t' read -r verdict name why; do
      case $verdict in
        real) real=$((real + 1)); say="fails on base for the bug's reason$with" ;;
        structural) say="fails on base from a missing piece$with, which does not count: $why" ;;
        passed) say="passed on base$with" ;;
        skipped) say="skipped on base$with" ;;
        *) say="did not run on base$with" ;;
      esac
      echo "fail-before: $f: \"$name\": $say"
    done < <(case_verdicts "$tree/names" "$tree/tap")
    [ "$real" -eq 0 ] || break
  done
  [ "$real" -eq 0 ] || { echo "fail-before: $f settles the check, so the files after it are not run"; break; }
done <<<"$files"

if [ "$total" -eq 0 ]; then
  echo "fail-before: no new or changed case: nothing to check"
  exit 0
fi
if [ "$real" -gt 0 ]; then
  echo "fail-before: ok, $real of $total new or changed tests fail on base $short for the bug's reason ($ran of $(grep -c . <<<"$files") changed file(s) run)"
  exit 0
fi
echo "fail-before: none of the $total new or changed tests fails on base $short for the bug's reason: a fix's test must fail without the fix, from the bug, not from a missing command, file or helper (tests/fail-before.sh)"
[ -z "${NOTES_BIN:-}" ] || echo "fail-before: NOTES_BIN is a notes built from HEAD: if the bug is in notes-cli's own source, a case reading NOTES_BIN passes here, so prove that fix with a Rust test and change no bats case (a fix PR with none changed passes this check); a bug in a script that calls notes keeps its NOTES_BIN case (ar-8463)"
exit 1
