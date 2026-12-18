#!/usr/bin/env bash
# fail-before.sh - a fix's new or changed bats tests must fail on the merge base, for the bug's reason;
# with --still-pass, an earlier fix's tagged tests that a change touches must still pass on it.
#
#   fail-before.sh <base>                      run them on the merge base of <base> and HEAD; exit 0 when one fails there
#   fail-before.sh --still-pass <base>         run the merge base's tagged cases the change touches on HEAD; exit 0 when each holds
#   fail-before.sh [--still-pass] --files <base>  the test files the check reads, one a line relative to the repo; none: nothing to check
#
# The files are tests/unit/*.bats and tests/integ/*.bats that HEAD adds or changes against the merge
# base. The cases are the @test blocks whose lines the diff touches; a file whose diff touches no case
# but adds or changes a line other than a comment outside them (a setup or helper change) counts every case in it. Each file, as HEAD has it and until one settles the check, runs in a worktree of
# the merge base, so the test meets the code before the fix. At least one case must fail there, and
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
# test (cargo test, the notes job) with no changed bats case, which passes this check (ar-8463). With
# NOTES_BIN set, a run that finds no failing case says so. The base's links into the fleet crate's
# build get the base's own build instead (FAIL_BEFORE_BASE_BUILD, below).
# Exit 0 when one counts or no case changed, 1 when none counts, 2 on a usage or git error.
# tests.yml's fail-before job runs it on a pull request whose title type is fix.
# Why: a fix's regression test that never failed proves nothing about the fix (debug skill step 7,
# ~/.local/src/docs/ci.md); borrowed from the Agentless reproduction-test filter (ar-6674).
#
# --still-pass is the mirror, run on every pull request. A guard is a @test whose name carries a row
# or PR tag in parentheses, "(ar-7176)", "(ar-1, #42)". The files are tests/unit and tests/integ bats
# files HEAD changes or deletes; the cases are the merge base's guards whose lines the diff touches,
# found as above with the diff read from HEAD to the base (a helper change counts every guard). The
# merge base's copy of each file runs in a worktree of HEAD, so a change that edits a guard along with
# the code it checks is judged by the guard as it was, as gate-guard judges by the base's copy. A guard
# fails the check when that run fails it or never runs it, and also when no @test at HEAD carries one
# of its tags any more (a deleted guard; one moved or renamed with its tag kept holds). A failing guard
# passes when the PR body, which FAIL_BEFORE_BODY holds, has a line `Retires guard: (<tag>): <why>`
# for one of its tags; day-log lists those lines. A skip counts as held. The worktree of HEAD gets this
# checkout's crate builds (crate_borrow from it). The limit: a helper file the guard loads is HEAD's.
# Exit 0 when every guard holds or is retired, or none is touched, 1 when one does not, 2 on a usage
# or git error. Why: CI proved the code passed its own tests, never that it still did what an earlier
# fix decided; #3800 edited the queue cleanup's test along with its behavior, green (ar-10452).
set -euo pipefail

TESTS=$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")
usage() { echo "usage: fail-before.sh [--still-pass] [--files] <base rev>" >&2; exit 2; }
list='' still=''
while [ $# -gt 1 ]; do
  case $1 in --files) list=1 ;; --still-pass) still=1 ;; *) usage ;; esac
  shift
done
[ $# -eq 1 ] && [ -n "$1" ] || usage
ROOT=$(git -C "$TESTS" rev-parse --show-toplevel) || exit 2
mb=$(git -C "$ROOT" merge-base "$1" HEAD) || { echo "fail-before: no merge base of $1 and HEAD" >&2; exit 2; }
short=$(git -C "$ROOT" rev-parse --short "$mb")
# A guard's tags: each ar-N or #N in a parenthesized list of them in its name (TAG_LIST, one ERE for awk and grep).
TAG_LIST='\((ar-[0-9]+|#[0-9]+)([,;]? +(ar-[0-9]+|#[0-9]+))*\)'
guard_tags() { grep -oE "$TAG_LIST" | grep -oE 'ar-[0-9]+|#[0-9]+' || true; }

# cases <file> <from> <to>: "<raw><TAB><name>" for each @test block of <to>'s <file> that the diff from <from> touches. A hunk that
# only deletes lines touches the block it deleted from. When no block is touched but an added or changed
# line other than a blank one sits outside every block (a setup or helper change), every block counts; a diff that only deletes
# outside blocks, changes only comments there (a `# shard-seconds:` declaration), or changes only the
# mode, counts none. A `# bats ...` directive is not a comment: it changes which cases run. Why: a
# declaration edit counted every case of four heavy files, about 3,100 s on one pool pod, cut at the
# job's 10-minute guard (PR #4896, ar-7879). raw is the description as written, what bats
# --filter matches; name is it unescaped, as TAP prints it. A one-line block (@test "x" { true; }) counts.
# [how] every prints every block of <to>'s <file>; probe prints nothing and succeeds when the diff adds
# or changes a line outside every block as above, whatever it does inside them.
cases() {
  awk -v how="${4-}" 'FILENAME == ARGV[1] { if ($2 > 0) for (i = $1; i < $1 + $2; i++) ch[i]; else del[$1]; next }
    /^@test[ \t]/ { rest = $0; sub(/^@test[ \t]+/, "", rest); q = substr(rest, 1, 1)
      if (q == "\"" && match(rest, /^"([^"\\]|\\.)*"/)) name = substr(rest, 2, RLENGTH - 2)
      else if (q == "\047" && match(rest, /^\047[^\047]*\047/)) name = substr(rest, 2, RLENGTH - 2)
      else { name = rest; sub(/[ \t]*\{.*$/, "", name) }
      raw = name
      if (q == "\"") gsub(/\\"/, "\"", name)
      start = FNR; hit = 0; open = 1; one = /\}[ \t]*$/; all[++n] = raw "\t" name }
    !open && (FNR in ch) && !/^[ \t]*$/ && (!/^[ \t]*#/ || /^[ \t]*#[ \t]*bats[ \t]/) { outside = 1 }
    open && (how == "every" || (FNR in ch) || ((FNR - 1) in del && FNR > start)) { hit = 1 }
    open && (/^\}/ || (one && FNR == start)) { open = 0; if (hit && how != "probe") { print all[n]; any = 1 } }
    END { if (how == "probe") exit !outside; if (!any && outside) for (i = 1; i <= n; i++) print all[i] }' \
    <(git -C "$ROOT" diff -U0 "$2" "$3" -- "$1" | sed -nE 's/^@@ -[0-9,]+ \+([0-9]+)(,([0-9]+))? @@.*/\1 \3/p' | awk '{ print $1, ($2 == "" ? 1 : $2) }') \
    <(git -C "$ROOT" show "$3:$1")
}

# guards <file>: the merge base's guards in <file> that the change touches, as cases prints them; all of
# them when the change adds, changes or deletes a line outside every block on either side (a setup or
# helper the guards share), since HEAD's copy of the file runs every guard with it in the other tiers
guards() {
  local how=
  if cases "$1" HEAD "$mb" probe || { git -C "$ROOT" cat-file -e "HEAD:$1" 2>/dev/null && cases "$1" "$mb" HEAD probe; }; then how=every; fi
  cases "$1" HEAD "$mb" $how | TAG_LIST=$TAG_LIST awk -F'\t' '$1 ~ ENVIRON["TAG_LIST"]'
}

files=$(git -C "$ROOT" diff --no-renames --name-only --diff-filter="$([ -n "$still" ] && echo MD || echo AM)" "$mb" HEAD -- 'tests/unit/*.bats' 'tests/integ/*.bats') || exit 2
if [ -n "$list" ]; then
  [ -n "$files" ] || exit 0
  while read -r f; do
    [ -z "$still" ] || [ -n "$(guards "$f")" ] || continue
    printf '%s\n' "$f"
  done <<<"$files"
  exit 0
fi
if [ -z "$files" ]; then
  [ -n "$still" ] && echo "still-pass: no changed or deleted test file under tests/unit or tests/integ" ||
    echo "fail-before: no new or changed test file under tests/unit or tests/integ"
  exit 0
fi
PATTERNS="$TESTS/fail-before.patterns"
grep -qvE '^(#|$)' "$PATTERNS" || { echo "fail-before: no pattern read from $PATTERNS" >&2; exit 2; }
BATS="$TESTS/vendor/bats-core/bin/bats"
[ -x "$BATS" ] || "$TESTS/bootstrap.sh" >&2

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

# run_file <tree> <rev> <file> <cases file>: <rev>'s copy of <file> into <tree>, then one bats run over
# its cases, matched by exact name, its TAP in $tmp/tap and on stderr. The run gets none of this
# script's own FAIL_BEFORE_* inputs: fail_before.bats reads them, so a case would see the job's values
# (the CI run of #6287 failed an ar-8489 guard on FAIL_BEFORE_BASE_BUILD).
run_file() {
  mkdir -p "$1/${3%/*}"
  git -C "$ROOT" show "$2:$3" >"$1/$3"
  local re
  re=$(cut -f1 "$4" | sed 's/[][\.*^$+?(){}|]/\\&/g' | paste -sd'|')
  (cd "$1/tests" && exec env -u FAIL_BEFORE_BASE_BUILD -u FAIL_BEFORE_BODY "$BATS" --tap --print-output-on-failure --filter "^($re)\$" "${3#tests/}") >"$tmp/tap" 2>&1 || true
  echo "--- $3 on $(basename "$1")" >&2
  cat "$tmp/tap" >&2
}

# worktree <name> <rev>: a detached worktree of <rev> at $tmp/<name>, with this checkout's vendored bats
# helpers, which are git-ignored, so a fresh tree has none
worktree() {
  git -C "$ROOT" worktree add -q --detach "$tmp/$1" "$2" || exit 2
  [ -e "$tmp/$1/tests/vendor" ] || [ ! -d "$TESTS/vendor" ] || ln -s "$TESTS/vendor" "$tmp/$1/tests/vendor"
}

tmp=$(mktemp -d)
trap 'for t in base head; do [ ! -d "$tmp/$t" ] || git -C "$ROOT" worktree remove --force "$tmp/$t" >/dev/null 2>&1 || true; done; rm -rf "$tmp"; git -C "$ROOT" worktree prune' EXIT
# shellcheck source=../.local/lib/crate-links.sh
. "$ROOT/.local/lib/crate-links.sh"

if [ -n "$still" ]; then
  worktree head HEAD
  crate_borrow "$ROOT" "$tmp/head" || echo "still-pass: HEAD's tree has no working build of the crate fronts named above" >&2
  # The retired tags, "<tag><TAB><why>", and every tag a @test at HEAD carries.
  retired=$(printf '%s\n' "${FAIL_BEFORE_BODY-}" | tr -d '\r' | sed -nE 's/^Retires guard: *\(?(ar-[0-9]+|#[0-9]+)\)? *: *([^ ].*)$/\1\t\2/p')
  git -C "$ROOT" grep -h -E '^@test[ \t]' HEAD -- 'tests/unit/*.bats' 'tests/integ/*.bats' | guard_tags | sort -u >"$tmp/head-tags"
  total=0 held=0 retires=0 broken=0
  while read -r f; do
    guards "$f" >"$tmp/names"
    [ -s "$tmp/names" ] || continue
    run_file "$tmp/head" "$mb" "$f" "$tmp/names"
    while IFS=$'\t' read -r verdict name why; do
      total=$((total + 1)) bad=1
      case $verdict in
        passed) bad='' say="passes on HEAD" ;;
        skipped) bad='' say="skipped on HEAD" ;;
        real) say="fails on HEAD" ;;
        structural) say="fails on HEAD: $why" ;;
        *) say="did not run on HEAD" ;;
      esac
      gone=$(guard_tags <<<"$name" | grep -vxF -f "$tmp/head-tags" | paste -sd' ' || true)
      [ -z "$gone" ] || { bad=1 say="$say, and no test at HEAD carries $gone"; }
      if [ -z "$bad" ]; then
        held=$((held + 1))
      elif r=$(guard_tags <<<"$name" | awk -F'\t' 'NR == FNR { why[$1] = $2; next } $0 in why { print "(" $0 "): " why[$0]; exit }' <(printf '%s\n' "$retired") -) && [ -n "$r" ]; then
        retires=$((retires + 1)) say="$say; the PR body retires it: $r"
      else
        broken=$((broken + 1))
      fi
      echo "still-pass: $f: \"$name\": $say"
    done < <(case_verdicts "$tmp/names" "$tmp/tap")
  done <<<"$files"
  if [ "$total" -eq 0 ]; then
    echo "still-pass: no tagged test on base $short that the change touches: nothing to check"
    exit 0
  fi
  if [ "$broken" -eq 0 ]; then
    echo "still-pass: ok, $held of $total tagged tests base $short has that the change touches hold on HEAD, $retires retired"
    exit 0
  fi
  echo "still-pass: $broken of $total tagged tests base $short has that the change touches fail on HEAD or are gone: base's copy of an earlier fix's test is the one a change is judged by; keep its behavior, or retire it on purpose with a line in the PR body: Retires guard: (<tag>): <why> (tests/fail-before.sh --still-pass)"
  exit 1
fi

worktree base "$mb"
# A tracked link into a crate's build (.local/bin/agent-queue -> ../src/fleet/target/release/) dangles in
# a fresh worktree. The base runs its own build of each, never this checkout's, which would run a fix
# to the crate on the base: FAIL_BEFORE_BASE_BUILD names a directory laid out as a checkout that holds
# the base's builds (tests.yml's fail-before job downloads them there, ar-8489), and crate_borrow copies
# each in. A copy whose --version refuses still runs its exec'd verbs, so that only warns. Without a
# base build the links dangle, the verdict says so, and a case that runs one fails from a missing piece.
if [ -d "${FAIL_BEFORE_BASE_BUILD:-}" ]; then
  crate_borrow "$FAIL_BEFORE_BASE_BUILD" "$tmp/base" || echo "fail-before: the base tree's crate builds named above may not run there" >&2
elif [ -n "$(crate_links "$tmp/base")" ]; then
  echo "fail-before: no base build at FAIL_BEFORE_BASE_BUILD (${FAIL_BEFORE_BASE_BUILD:-unset}), so the base's links into a crate's build dangle"
fi

total=0 real=0 ran=0
while read -r f; do
  ran=$((ran + 1))
  cases "$f" "$mb" HEAD >"$tmp/names"
  [ -s "$tmp/names" ] || { echo "fail-before: $f: no new or changed case"; continue; }
  run_file "$tmp/base" HEAD "$f" "$tmp/names"
  while IFS=$'\t' read -r verdict name why; do
    total=$((total + 1))
    case $verdict in
      real) real=$((real + 1)); say="fails on base for the bug's reason" ;;
      structural) say="fails on base from a missing piece, which does not count: $why" ;;
      passed) say="passed on base" ;;
      skipped) say="skipped on base" ;;
      *) say="did not run on base" ;;
    esac
    echo "fail-before: $f: \"$name\": $say"
  done < <(case_verdicts "$tmp/names" "$tmp/tap")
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
