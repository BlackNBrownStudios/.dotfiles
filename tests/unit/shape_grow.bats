#!/usr/bin/env bats
# shape-grow: a function over 150 lines (or its size.conf cap) that a change makes longer is listed,
# in each language it reads, and so is a file over its size.conf cap; with the repo's copy.conf at
# base, a copy the change adds is listed too. The copy fixtures
# model the 11-18b stack-review copies the gate can see (~/.agent/evals/dotfiles/stack-review-2026-11-18b):
# a helper re-added under its name in a second tool, a pasted block, a constant set twice. The
# stack-review skill adds one here for each copy a review finds that this missed.
# stdout is the list; the hint on a failure goes to stderr.

bats_require_minimum_version 1.5.0

load '../vendor/bats-support/load'
load '../vendor/bats-assert/load'

ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
SG="$ROOT/.local/bin/shape-grow"

setup() {
  R="$BATS_TEST_TMPDIR/r"
  git init -q "$R"
  git -C "$R" config user.email t@t
  git -C "$R" config user.name t
}

# commit -> a commit of whatever is in the work tree
commit() { git -C "$R" add -A && git -C "$R" commit -qm c --allow-empty; git -C "$R" rev-parse HEAD; }

# py <file> <name> <body lines> -> a Python function of 1 + n lines
py() { { printf 'def %s():\n' "$2"; for i in $(seq "$3"); do printf '    x = %s\n' "$i"; done; } >"$R/$1"; }
# shf <file> <name> <body lines> -> a shell function of 2 + n lines
shf() { { printf '#!/usr/bin/env bash\n%s() {\n' "$2"; for i in $(seq "$3"); do printf '  echo %s\n' "$i"; done; printf '}\n'; } >"$R/$1"; }
# rs <file> <name> <body lines> -> a Rust fn of 2 + n lines, behind a trait declaration that has no body
rs() { { printf 'trait T {\n    fn %s(&self);\n}\nfn %s() {\n' "$2" "$2"; for i in $(seq "$3"); do printf '    let _ = %s;\n' "$i"; done; printf '}\n'; } >"$R/$1"; }

@test "a Python function that crosses 150 lines, or grows past it, is listed" {
  py a.py decide 139; a=$(commit)
  py a.py decide 159; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_failure 1
  assert_output 'a.py:1 decide 140->160'
  py a.py decide 169; c=$(commit)
  run --separate-stderr "$SG" -C "$R" "$b" "$c"
  assert_output 'a.py:1 decide 160->170'
}

@test "a shell function's # bounded: marker line adds no length; any other added line does (negative control)" {
  shf a.sh decide 199; a=$(commit)
  { printf '#!/usr/bin/env bash\ndecide() {\n  # bounded: a count\n'; for i in $(seq 199); do printf '  echo %s\n' "$i"; done; printf '}\n'; } >"$R/a.sh"; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_success
  { printf '#!/usr/bin/env bash\ndecide() {\n  # why not\n'; for i in $(seq 199); do printf '  echo %s\n' "$i"; done; printf '}\n'; } >"$R/a.sh"; c=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$c"
  assert_failure 1
  assert_output 'a.sh:2 decide 201->202'
}

@test "a long function that shrinks or stays the same is clean (negative control)" {
  py a.py decide 199; a=$(commit)
  py a.py decide 189; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_success
  assert_output ''
  printf 'y = 1\n' >>"$R/a.py"; c=$(commit)
  run --separate-stderr "$SG" -C "$R" "$b" "$c"
  assert_success
  assert_output ''
}

@test "a new long function counts from 0" {
  : >"$R/README"; a=$(commit)
  py new.py fresh 151; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_failure 1
  assert_output 'new.py:1 fresh 0->152'
}

@test "a shell script, by extension or by shebang, is measured" {
  shf run.sh go 150; shf tool go 150; a=$(commit)
  shf run.sh go 160; shf tool go 160; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_failure 1
  assert_line 'run.sh:2 go 152->162'
  assert_line 'tool:2 go 152->162'
}

@test "a Rust fn is measured, and a trait declaration with no body is not a function" {
  rs lib.rs handle 150; a=$(commit)
  rs lib.rs handle 160; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_failure 1
  assert_output 'lib.rs:4 handle 152->162'
}

@test "a .bats file is not measured" {
  shf t.bats go 150; a=$(commit)
  shf t.bats go 200; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_success
  assert_output ''
}

@test "a bad ref or missing argument exits 2" {
  run "$SG" -C "$R" nope HEAD
  assert_failure 2
  assert_output --partial 'shape-grow: git diff nope HEAD'
  run "$SG" HEAD
  assert_failure 2
}

@test "a renamed file is measured against its old path, so a git mv is clean" {
  shf old.sh go 160; a=$(commit)
  git -C "$R" mv old.sh new.sh; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_success
  assert_output ''
}

@test "a submodule pin bump, or a pin turned into a file, is no read error: the change beside it is still measured" {
  py a.py decide 139; mkdir "$R/sub"
  git -C "$R" update-index --add --cacheinfo "160000,$(printf '1%.0s' $(seq 40)),sub"; a=$(commit)
  py a.py decide 159
  git -C "$R" update-index --cacheinfo "160000,$(printf '2%.0s' $(seq 40)),sub"; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_failure 1
  assert_output 'a.py:1 decide 140->160'
  git -C "$R" rm -q --cached sub; rmdir "$R/sub"; printf 'x\n' >"$R/sub"; c=$(commit)
  run --separate-stderr "$SG" -C "$R" "$b" "$c"
  assert_success
}

@test "a one-line Rust fn ends on its own line, not at a later item's brace" {
  { printf 'fn tiny() -> i32 { 1 }\nstruct S {\n'; for i in $(seq 160); do printf '    f%s: u8,\n' "$i"; done; printf '}\n'; } >"$R/l.rs"
  : >"$R/README"; a=$(git -C "$R" add README && git -C "$R" commit -qm c && git -C "$R" rev-parse HEAD)
  b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_success
  assert_output ''
}

@test "a shell function written as function name { is measured" {
  { printf '#!/bin/bash\nfunction decide {\n'; for i in $(seq 150); do printf '  echo %s\n' "$i"; done; printf '}\n'; } >"$R/d.sh"; a=$(commit)
  { printf '#!/bin/bash\nfunction decide {\n'; for i in $(seq 170); do printf '  echo %s\n' "$i"; done; printf '}\n'; } >"$R/d.sh"; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_failure 1
  assert_output 'd.sh:2 decide 152->172'
}

# size <line>... -> the repo's size.conf; flat <file> <n> -> a shell script of n lines and no function
size() { mkdir -p "$R/.config/shape-grow"; printf '%s\n' "$@" >"$R/.config/shape-grow/size.conf"; }
flat() { { printf '#!/usr/bin/env bash\n'; for i in $(seq $(($2 - 1))); do printf 'echo %s\n' "$i"; done; } >"$R/$1"; }

@test "size: a file over its cap that grows is listed; one that shrinks, or a new file under the cap, is clean" {
  size 'files 20 bin/*'; mkdir -p "$R/bin"; flat bin/tool 25; a=$(commit)
  flat bin/tool 30; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_failure 1
  assert_output 'bin/tool file 25->30 lines, over 20'
  # negative control: the same five lines moved to a new file under the cap
  flat bin/tool 25; flat bin/part 6; c=$(commit)
  run --separate-stderr "$SG" -C "$R" "$b" "$c"
  assert_success
  assert_output ''
  flat bin/fresh 21; d=$(commit)
  run --separate-stderr "$SG" -C "$R" "$c" "$d"
  assert_failure 1
  assert_output 'bin/fresh file 0->21 lines, over 20'
}

@test "size: a path no glob matches, or a file that is not code, has no file cap" {
  size 'files 20 bin/*'; mkdir -p "$R/bin"; flat other 25; seq 25 >"$R/bin/notes.txt"; a=$(commit)
  flat other 30; seq 30 >"$R/bin/notes.txt"; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_success
  assert_output ''
}

@test "size: a bats file over its cap that grows is listed; a new sibling bats file under the cap is clean" {
  size 'files 20 tests/*.bats'; mkdir -p "$R/tests/unit"; seq 25 | sed 's/^/# /' >"$R/tests/unit/big.bats"; a=$(commit)
  seq 30 | sed 's/^/# /' >"$R/tests/unit/big.bats"; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_failure 1
  assert_output 'tests/unit/big.bats file 25->30 lines, over 20'
  # negative control: the five new lines in a sibling file instead
  seq 25 | sed 's/^/# /' >"$R/tests/unit/big.bats"; seq 5 | sed 's/^/# /' >"$R/tests/unit/big_more.bats"; c=$(commit)
  run --separate-stderr "$SG" -C "$R" "$b" "$c"
  assert_success
  assert_output ''
}

@test "size: a functions line caps functions on its paths; other paths keep 150" {
  size 'functions 60 bin/*'; mkdir -p "$R/bin"; py bin/a.py decide 59; py b.py decide 59; a=$(commit)
  py bin/a.py decide 61; py b.py decide 61; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_failure 1
  assert_output 'bin/a.py:1 decide 60->62'
}

@test "size: a function moved to another file keeps its old length as its base; lengthened, it is listed" {
  size 'functions 60 bin/*'; mkdir -p "$R/bin"; shf bin/a.sh decide 98; shf bin/b.sh other 1; a=$(commit)
  shf bin/a.sh keep 1; shf bin/b.sh decide 98; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_success
  assert_output ''
  shf bin/a.sh decide 98; shf bin/b.sh other 1; c=$(commit)
  shf bin/a.sh keep 1; shf bin/b.sh decide 108; d=$(commit)
  run --separate-stderr "$SG" -C "$R" "$c" "$d"
  assert_failure 1
  assert_output 'bin/b.sh:2 decide 100->110'
}

@test "size: no body line covers a grown file: the old Split: escape ended with the epic (ar-6688 P11)" {
  size 'files 20 bin/*'; mkdir -p "$R/bin"; flat bin/tool 25; a=$(commit)
  flat bin/tool 30; b=$(commit)
  run --separate-stderr "$SG" -C "$R" --body - "$a" "$b" <<<$'Split: ar-6694 tool\nDup: ar-6694 tool'
  assert_failure 1
  assert_output 'bin/tool file 25->30 lines, over 20'
}

@test "size: the caps are read at the base, so a change cannot set or loosen its own; a bad line exits 2" {
  mkdir -p "$R/bin"; flat bin/tool 25; a=$(commit)
  size 'files 20 bin/*'; flat bin/tool 30; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_success
  size 'files 100 bin/*'; flat bin/tool 35; c=$(commit)
  run --separate-stderr "$SG" -C "$R" "$b" "$c"
  assert_failure 1
  assert_output 'bin/tool file 30->35 lines, over 20'
  size 'files many bin/*'; d=$(commit)
  size 'files 20 bin/*'; e=$(commit)
  run --separate-stderr "$SG" -C "$R" "$d" "$e"
  assert_failure 2
  [[ "$stderr" == *'size.conf:1: not "files <n> <glob>..."'* ]]
}

# cnf <line>... -> the repo's copy.conf
cnf() { mkdir -p "$R/.config/shape-grow"; printf '%s\n' "$@" >"$R/.config/shape-grow/copy.conf"; }
# blk -> six significant shell lines, the default-branch lookup N4 found pasted across tools
blk() {
  cat <<'EOF'
default_branch=$(git symbolic-ref --short refs/remotes/origin/HEAD 2>/dev/null)
default_branch=${default_branch#origin/}
[ -n "$default_branch" ] || default_branch=main
git fetch -q origin "$default_branch"
base=$(git merge-base HEAD "origin/$default_branch")
echo "base: $base"
EOF
}

@test "copy: a function another tool already defines is listed, and only a Dup: line naming it covers it" {
  cnf 'block-lines 6'; shf lib.sh merge_proof_branch 1; a=$(commit)
  shf tool.sh merge_proof_branch 2; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_failure 1
  assert_output 'tool.sh:2 copy function merge_proof_branch, also lib.sh:2'
  [[ "$stderr" == *"use or extend the one it names"* ]]
  run --separate-stderr "$SG" -C "$R" --body - "$a" "$b" <<<'Dup: ar-12 other_name'
  assert_failure 1
  run --separate-stderr "$SG" -C "$R" --body - "$a" "$b" <<<'Dup: ar-12 merge_proof_branch'
  assert_success
  assert_output 'tool.sh:2 copy function merge_proof_branch, also lib.sh:2 [Dup: ar-12]'
  printf 'x\n  Dup: ar-12 a, merge_proof_branch\n' >"$BATS_TEST_TMPDIR/body"
  run --separate-stderr "$SG" -C "$R" --body "$BATS_TEST_TMPDIR/body" "$a" "$b"
  assert_success
}

@test "size: no body line covers a grown function either" {
  py a.py decide 139; a=$(commit)
  py a.py decide 159; b=$(commit)
  run --separate-stderr "$SG" -C "$R" --body - "$a" "$b" <<<$'Split: ar-3 decide\nDup: ar-3 decide'
  assert_failure 1
  assert_output 'a.py:1 decide 140->160'
}

@test "copy: a constant set to the same value in another file is listed; another value is not" {
  cnf 'block-lines 6'; printf 'DEFAULT_REMOTE = "origin/main"\n' >"$R/a.py"; a=$(commit)
  printf 'DEFAULT_REMOTE = "origin/main"\n' >"$R/b.py"
  printf 'DEFAULT_REMOTE = "upstream/main"\n' >"$R/c.py"; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_failure 1
  assert_output 'b.py:1 copy constant DEFAULT_REMOTE, also a.py:1'
}

@test "copy: a triple-quoted constant is its whole text, so two different texts are no copy and two equal ones are" {
  cnf 'block-lines 6'; printf 'UPSERT = """\nINSERT INTO a VALUES (1)\n"""\nQ = text("""\nSELECT 1\n""")\n' >"$R/a.py"; a=$(commit)
  printf 'UPSERT = """\nINSERT INTO b VALUES (2)\n"""\nQ = text("""\nSELECT 2\n""")\n' >"$R/b.py"
  printf 'UPSERT = """\nINSERT INTO a VALUES (1)\n"""\n' >"$R/c.py"; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_failure 1
  assert_output 'c.py:1 copy constant UPSERT, also a.py:1'
}

@test "copy: a pasted block of six significant lines is listed; five are not" {
  cnf 'block-lines 6'; { echo '#!/usr/bin/env bash'; blk; } >"$R/a.sh"; a=$(commit)
  { echo '#!/usr/bin/env bash'; echo 'echo start'; blk; } >"$R/b.sh"
  { echo '#!/usr/bin/env bash'; blk | awk 'NR<=5'; } >"$R/c.sh"; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_failure 1
  assert_output 'b.sh:3 copy block of 6 lines, also a.sh:2'
}

@test "copy: a block an edit completes around an old line is listed against another file, not its own (negative control)" {
  cnf 'block-lines 6'; { echo '#!/usr/bin/env bash'; blk; } >"$R/a.sh"
  { echo '#!/usr/bin/env bash'; blk | awk 'NR<=1'; echo 'echo b'; } >"$R/b.sh"
  { echo '#!/usr/bin/env bash'; blk | sed 's/default_branch/trunk/g'; echo 'echo c'; blk | sed 's/default_branch/trunk/g' | awk 'NR<=1'; } >"$R/c.sh"; a=$(commit)
  { echo '#!/usr/bin/env bash'; blk; echo 'echo b'; } >"$R/b.sh"
  { echo '#!/usr/bin/env bash'; blk | sed 's/default_branch/trunk/g'; echo 'echo c'; blk | sed 's/default_branch/trunk/g'; } >"$R/c.sh"; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_failure 1
  assert_output 'b.sh:2 copy block of 6 lines, also a.sh:2'
}

@test "copy: one edit made alike in two files that shared a block adds no copy (negative control)" {
  cnf 'block-lines 6'
  for f in a b; do { echo '#!/usr/bin/env bash'; blk; } >"$R/$f.sh"; done; a=$(commit)
  for f in a b; do { echo '#!/usr/bin/env bash'; blk | sed 's/fetch -q origin/fetch -q --prune origin/'; } >"$R/$f.sh"; done; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_success
  assert_output ''
}

@test "copy: a function and block moved to another file, or re-indented in place, is no copy (negative control)" {
  cnf 'block-lines 6'
  { echo '#!/usr/bin/env bash'; echo 'lookup() {'; blk | sed 's/^/  /'; echo '}'; } >"$R/a.sh"; a=$(commit)
  { echo '#!/usr/bin/env bash'; echo 'echo other'; } >"$R/a.sh"
  { echo '#!/usr/bin/env bash'; echo 'lookup() {'; blk | sed 's/^/  /'; echo '}'; } >"$R/b.sh"; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_success
  assert_output ''
  { echo '#!/usr/bin/env bash'; echo 'lookup() {'; echo '  if true; then'; blk | sed 's/^/    /'; echo '  fi'; echo '}'; } >"$R/b.sh"; c=$(commit)
  run --separate-stderr "$SG" -C "$R" "$b" "$c"
  assert_success
  assert_output ''
}

@test "copy: a function moved out of a file that becomes a link is no copy, nor a grown function; a new one beside it still is" {
  cnf 'block-lines 6'; shf other.sh moved_helper 1; shf tool 'moved_helper' 160; a=$(commit)
  rm "$R/tool"; mkdir -p "$R/src"; shf src/tool moved_helper 160; ln -s src/tool "$R/tool"; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_success
  assert_output ''
  shf src/more merge_proof_branch 2; shf lib.sh merge_proof_branch 1; c=$(commit)
  run --separate-stderr "$SG" -C "$R" "$b" "$c"
  assert_failure 1
}

@test "copy: a function moved out of a file the change deletes is no copy; the same name added beside it still is (negative control)" {
  cnf 'block-lines 6'; shf other.sh moved_helper 1; shf item.sh moved_helper 3; shf list.sh list_rows 1; a=$(commit)
  rm "$R/item.sh"; { cat "$R/list.sh"; sed 1d "$R/other.sh"; } >"$R/l"; mv "$R/l" "$R/list.sh"; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_success
  assert_output ''
  shf third.sh moved_helper 2; c=$(commit)
  run --separate-stderr "$SG" -C "$R" "$b" "$c"
  assert_failure 1
}

@test "copy: a constant a monolith moved into its tool folder is no copy; the same constant in a third file is (negative control)" {
  cnf 'block-lines 6'
  { echo '#!/usr/bin/env bash'; echo 'LEDGER="${HOME}/.agent/shepherd"'; } >"$R/tool"
  { echo '#!/usr/bin/env bash'; echo 'LEDGER="${HOME}/.agent/shepherd"'; } >"$R/other"; a=$(commit)
  rm "$R/tool"; mkdir -p "$R/src/tool"; ln -s src/tool/tool "$R/tool"
  { echo '#!/usr/bin/env bash'; echo 'LEDGER="${HOME}/.agent/shepherd"'; } >"$R/src/tool/tool"; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_success
  assert_output ''
  { echo '#!/usr/bin/env bash'; echo 'LEDGER="${HOME}/.agent/shepherd"'; } >"$R/third.sh"; c=$(commit)
  run --separate-stderr "$SG" -C "$R" "$b" "$c"
  assert_failure 1
  assert_output --partial 'third.sh:2 copy constant LEDGER'
}

@test "copy: the tool libs block in each entry is no constant copy (negative control: the same lines outside it are)" {
  cnf 'block-lines 6'
  : >"$R/README"; a=$(commit)
  for t in one two; do
    { echo '#!/usr/bin/env bash'; echo '# >>> tool libs: sources this tool'"'"'s libs'; echo 'SPLIT_DIR=$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")'; echo '# <<< tool libs'; } >"$R/$t"
  done; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_success
  assert_output ''
  for t in three four; do printf '#!/usr/bin/env bash\nSPLIT_DIR=$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")\n' >"$R/$t"; done; c=$(commit)
  run --separate-stderr "$SG" -C "$R" "$b" "$c"
  assert_failure 1
  assert_output --partial 'copy constant SPLIT_DIR'
}

@test "copy: a file split in two that already repeated a block adds no copy; a third repeat does (negative control)" {
  cnf 'block-lines 6'
  { echo '#!/usr/bin/env bash'; echo 'one() {'; blk | sed 's/^/  /'; echo '}'; echo 'two() {'; blk | sed 's/^/  /'; echo '}'; echo 'echo tail'; } >"$R/a.sh"; a=$(commit)
  { echo '#!/usr/bin/env bash'; echo 'echo tail'; } >"$R/a.sh"
  { echo '#!/usr/bin/env bash'; echo 'one() {'; blk | sed 's/^/  /'; echo '}'; echo 'two() {'; blk | sed 's/^/  /'; echo '}'; } >"$R/b.sh"; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_success
  assert_output ''
  { echo '#!/usr/bin/env bash'; echo 'echo tail'; } >"$R/a.sh"
  { echo '#!/usr/bin/env bash'; echo 'one() {'; blk | sed 's/^/  /'; echo '}'; echo 'two() {'; blk | sed 's/^/  /'; echo '}'; echo 'three() {'; blk | sed 's/^/  /'; echo '}'; } >"$R/c.sh"; rm "$R/b.sh"; c=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$c"
  assert_failure 1
  assert_output --partial 'copy block of 6 lines'
}

@test "copy: the checks run only when the base has copy.conf, so a change cannot turn its own off or on" {
  shf lib.sh helper 1; a=$(commit)
  cnf 'block-lines 6'; shf b.sh helper 1; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_success
  assert_output ''
  shf c.sh helper 1; c=$(commit)
  run --separate-stderr "$SG" -C "$R" "$b" "$c"
  assert_failure 1
  assert_output 'c.sh:2 copy function helper, also b.sh:2'
  rm "$R/.config/shape-grow/copy.conf"; shf d.sh helper 1; d=$(commit)
  run --separate-stderr "$SG" -C "$R" "$c" "$d"
  assert_failure 1
  assert_output 'd.sh:2 copy function helper, also b.sh:2'
}

@test "copy: a conf name, a skipped path, a Rust namesake with another body, a Rust test module and a .bats file are not checked" {
  cnf 'name main cmd_*' 'skip vendor/*'
  shf a.sh main 1; shf b.sh cmd_go 1; shf lib.sh helper 1
  { printf 'fn parse() -> u8 {\n    1\n}\n#[cfg(test)]\nmod tests {\n'; blk | sed 's/^/    let _ = r#"/; s/$/"#;/'; printf '}\n'; } >"$R/a.rs"
  { echo '#!/usr/bin/env bash'; blk; } >"$R/t.bats"; a=$(commit)
  shf c.sh main 2; shf d.sh cmd_go 2; mkdir -p "$R/vendor"; shf vendor/x.sh helper 2
  { printf 'fn parse() -> u8 {\n    2\n}\n#[cfg(test)]\nmod tests {\n'; blk | sed 's/^/    let _ = r#"/; s/$/"#;/'; printf '}\n'; } >"$R/b.rs"
  { echo '#!/usr/bin/env bash'; blk; } >"$R/u.bats"; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_success
  assert_output ''
}

# rsf <file> <name> <word>... -> a Rust fn with one `let _ = <word>;` line per word, then `0`
rsf() { { printf 'fn %s() -> u32 {\n' "$2"; for w in "${@:3}"; do printf '    let _ = %s;\n' "$w"; done; printf '    0\n}\n'; } >"$R/$1"; }

@test "copy: a Rust fn alike to a namesake in another file is listed, unless it was that alike at the base (negative control)" {
  cnf 'block-lines 12'; rsf a.rs read_rows alpha beta gamma delta; rsf c.rs read_rows one two three four; a=$(commit)
  rsf b.rs read_rows alpha beta gamma delta; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_failure 1
  assert_output 'b.rs:1 copy function read_rows, also a.rs:1'
  rsf b.rs read_rows alpha beta gamma delta epsilon; c=$(commit)
  run --separate-stderr "$SG" -C "$R" "$b" "$c"
  assert_success
  rsf c.rs read_rows alpha beta gamma delta; d=$(commit)
  run --separate-stderr "$SG" -C "$R" "$c" "$d"
  assert_failure 1
  assert_output 'c.rs:1 copy function read_rows, also a.rs:1'
}

# keep <file> -> the Rust file with only its own filler fn (lines 1-7), named for the file so no two files' fillers are namesakes
keep() { rsf "$1" "keep_${1%.rs}" k l m n; }
# two <file> <name> <word>... -> the Rust file with its keep fn before the rsf one, so taking that one out is an edit, no rename
two() { rsf "$1" "$2" "${@:3}"; mv "$R/$1" "$R/t"; keep "$1"; cat "$R/t" >>"$R/$1"; rm "$R/t"; }

@test "copy: a Rust fn a move rewrites into a third file's namesake is listed; a plain move, or one that alike before it, is not (ar-11152)" {
  cnf 'block-lines 12'; two settings.rs stdin one two three four; rsf setops.rs stdin alpha beta gamma delta; a=$(commit)
  keep settings.rs; two mod.rs stdin one two three four; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_success
  assert_output ''
  keep mod.rs; two core.rs stdin alpha beta gamma delta; c=$(commit)
  run --separate-stderr "$SG" -C "$R" "$b" "$c"
  assert_failure 1
  assert_output 'core.rs:8 copy function stdin, also setops.rs:1'
  keep core.rs; two call.rs stdin alpha beta gamma delta epsilon; d=$(commit)
  run --separate-stderr "$SG" -C "$R" "$c" "$d"
  assert_success
  assert_output ''
}

# fleetfn <file> <who> -> the three pub Rust fns #6114 (ar-10527) added copies of in a second module, `<who>` the
# parameter each one names its context by (env in acct/park, ctx in shepherd), as the crates spell them
fleetfn() {
  mkdir -p "$(dirname "$R/$1")"
  cat >"$R/$1" <<EOF
/// Take the pane out of any tmux mode (tmux-pane.sh).
pub fn leave_mode($2: &Ctx, server: &str, pane: &str) -> bool {
    bridge_run(&$2.lib("tmux-pane.sh"), "leave_mode", &[server, pane])
}

/// Each value of a JSON-lines text.
pub(super) fn values(text: &str) -> Vec<Value> {
    json::stream(text)
        .map_while(Result::ok)
        .map(|(v, _)| v)
        .collect()
}

pub fn append(p: &Path, line: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(p)?;
    f.write_all(line.as_bytes())
}
EOF
}

@test "copy: pub and pub(super) Rust fns pasted into a second module under another context name are each listed (ar-10527)" {
  cnf 'block-lines 6'; fleetfn src/acct/park/sys.rs env; a=$(commit)
  fleetfn src/shepherd/sys.rs ctx; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_failure 1
  assert_line 'src/shepherd/sys.rs:2 copy function leave_mode, also src/acct/park/sys.rs:2'
  assert_line 'src/shepherd/sys.rs:7 copy function values, also src/acct/park/sys.rs:7'
  assert_line 'src/shepherd/sys.rs:14 copy function append, also src/acct/park/sys.rs:14'
  # the fix: a re-export, and a namesake that does another job
  printf 'pub use crate::acct::park::sys::leave_mode;\npub fn values(n: u32) -> u32 {\n    let x = n + 1;\n    x * 2\n}\n' >"$R/src/shepherd/sys.rs"; c=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$c"
  assert_success
}

@test "copy: a Rust test module split out of a src file adds no copy; a crate's tests/ file and a code file still do" {
  cnf 'block-lines 6'
  mkdir -p "$R/c/src/a/tests" "$R/c/src/a/inbox_tests" "$R/c/tests"
  t() { sed 's/^/    let _ = r#"/; s/$/"#;/'; }
  { printf 'fn parse() -> u8 {\n    1\n}\n#[cfg(test)]\nmod tests {\n'; blk | t; blk | t; printf '}\n'; } >"$R/c/src/a.rs"; a=$(commit)
  printf 'fn parse() -> u8 {\n    1\n}\n#[cfg(test)]\nmod tests;\n' >"$R/c/src/a.rs"
  { printf 'const LIMIT: &str = "abcdef";\n'; blk | t; blk | t; } >"$R/c/src/a/tests.rs"
  { blk | t; } >"$R/c/src/a/tests/part.rs"; { blk | t; } >"$R/c/src/a/inbox_tests/part.rs"; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_success
  assert_output ''
  printf 'const LIMIT: &str = "abcdef";\n' >"$R/c/tests/x.rs"; printf 'const LIMIT: &str = "abcdef";\n' >"$R/c/src/lib.rs"; c=$(commit)
  run --separate-stderr "$SG" -C "$R" "$b" "$c"
  assert_failure 1
  assert_output --partial 'c/tests/x.rs:1 copy constant LIMIT, also c/src/lib.rs:1'
}

@test "copy: a Rust block that differs only by pub(super) is the same block, so a struct moved to a child module adds none" {
  cnf 'block-lines 6'
  f() { printf 'struct %s {\n' "$1"; for n in open done urgent high normal low planned; do printf '    %s%s: usize,\n' "$2" "$n"; done; printf '}\n'; }
  { f A ''; f B ''; } >"$R/a.rs"; a=$(commit)
  { printf 'mod b;\n'; } >"$R/a.rs"; mkdir -p "$R/a"; { f A 'pub(super) '; f B 'pub(super) '; } >"$R/a/b.rs"; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_success
  assert_output ''
}

@test "copy: pub, pub(crate) and pub(in path) read as the same block, and a file named x_tests.rs or tests_x.rs is a test file" {
  cnf 'block-lines 6'
  f() { printf 'struct %s {\n' "$1"; for n in open done urgent high normal low planned; do printf '    %s%s: usize,\n' "$2" "$n"; done; printf '}\n'; }
  mkdir -p "$R/c/src"
  f A '' >"$R/c/src/a.rs"; a=$(commit)
  f B 'pub ' >"$R/c/src/b.rs"; f C 'pub(crate) ' >"$R/c/src/c.rs"; f D 'pub(in crate::x) ' >"$R/c/src/d.rs"
  f E '' >"$R/c/src/x_tests.rs"; f F '' >"$R/c/src/tests_x.rs"; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_failure 1
  assert_output --partial 'c/src/b.rs:2 copy block of 7 lines, also c/src/a.rs:2'
  assert_output --partial 'c/src/c.rs:2'
  assert_output --partial 'c/src/d.rs:2'
  refute_output --partial 'x_tests.rs'
  refute_output --partial 'tests_x.rs'
}

@test "copy: a #[cfg(test)] helper fn among the code does not end it, so a split file adds no copy and a pasted block still does" {
  cnf 'block-lines 6'
  t() { sed 's/^/    let _ = r#"/; s/$/"#;/'; }
  { printf '#[cfg(test)]\nfn helper() -> u8 {\n    1\n}\nfn one() {\n'; blk | t; printf '}\nfn two() {\n'; blk | t; printf '}\n'; } >"$R/a.rs"; a=$(commit)
  { printf 'mod b;\n'; } >"$R/a.rs"; { printf 'fn one() {\n'; blk | t; printf '}\nfn two() {\n'; blk | t; printf '}\n'; } >"$R/b.rs"; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_success
  assert_output ''
  { printf '#[cfg(test)]\nfn helper() -> u8 {\n    1\n}\nfn one() {\n'; blk | t; printf '}\n'; } >"$R/a.rs"; c=$(commit)
  { printf 'fn two() {\n'; blk | t; printf '}\n'; } >"$R/c.rs"; d=$(commit)
  run --separate-stderr "$SG" -C "$R" "$c" "$d"
  assert_failure 1
  assert_output --partial 'c.rs:1 copy block of 7 lines'
}

@test "copy: a comment between #[cfg(test)] and mod does not hide the test module, so its blocks add no copy" {
  cnf 'block-lines 6'
  t() { sed 's/^/    let _ = r#"/; s/$/"#;/'; }
  { printf 'fn one() {\n'; blk | t; printf '}\n'; } >"$R/a.rs"; a=$(commit)
  { printf 'fn two() {}\n#[cfg(test)]\n// the tests\n\nmod tests {\n    fn three() {\n'; blk | t; printf '    }\n}\n'; } >"$R/b.rs"; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_success
  assert_output ''
}

@test "copy: the #[cfg(test)] over each out-of-line test module goes with its mod line, so a run of them is no copy" {
  cnf 'block-lines 6'
  mods() { for m in "$@"; do printf '#[cfg(test)]\nmod %s;\n' "$m"; done; }
  mods a b c d e f >"$R/a.rs"; a=$(commit)
  mods g h i j k l >"$R/b.rs"; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_success
  assert_output ''
}

@test "copy: a block moved from one file to another adds no copy, though an untouched file holds it too" {
  cnf 'block-lines 6'
  { echo '#!/usr/bin/env bash'; echo 'one() {'; blk | sed 's/^/  /'; echo '}'; } >"$R/x.sh"
  { echo '#!/usr/bin/env bash'; echo 'two() {'; blk | sed 's/^/  /'; echo '}'; } >"$R/z.sh"; a=$(commit)
  { echo '#!/usr/bin/env bash'; echo 'echo gone'; } >"$R/x.sh"
  { echo '#!/usr/bin/env bash'; echo 'three() {'; blk | sed 's/^/  /'; echo '}'; } >"$R/y.sh"; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_success
  assert_output ''
}

@test "copy: --conf reads the conf from a file; a bad conf line exits 2" {
  shf lib.sh helper 1; a=$(commit)
  shf b.sh helper 1; b=$(commit)
  printf 'block-lines 6\n' >"$BATS_TEST_TMPDIR/c.conf"
  run --separate-stderr "$SG" -C "$R" --conf "$BATS_TEST_TMPDIR/c.conf" "$a" "$b"
  assert_failure 1
  assert_output 'b.sh:2 copy function helper, also lib.sh:2'
  printf 'block-lines one\n' >"$BATS_TEST_TMPDIR/c.conf"
  run --separate-stderr "$SG" -C "$R" --conf "$BATS_TEST_TMPDIR/c.conf" "$a" "$b"
  assert_failure 2
  [[ "$stderr" == *"copy.conf:1: not"* ]]
}

@test "copy: a pasted block in a file whose name has a space is listed" {
  cnf 'block-lines 6'; { echo '#!/usr/bin/env bash'; blk; } >"$R/a.sh"; a=$(commit)
  { echo '#!/usr/bin/env bash'; blk; } >"$R/b c.sh"; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_failure 1
  assert_output 'b c.sh:2 copy block of 6 lines, also a.sh:2'
}

@test "copy: a namesake in another language is no copy" {
  cnf 'block-lines 6'; printf 'def helper():\n    return 1\n' >"$R/p.py"; a=$(commit)
  shf q.sh helper 1; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_success
  assert_output ''
}

@test "copy: an escape whose row id runs on (ar-5-x) covers nothing, as agent-land skips it too" {
  cnf 'block-lines 6'; shf lib.sh helper 1; a=$(commit)
  shf b.sh helper 1; b=$(commit)
  run --separate-stderr "$SG" -C "$R" --body - "$a" "$b" <<<'Dup: ar-5-x helper'
  assert_failure 1
  assert_output 'b.sh:2 copy function helper, also lib.sh:2'
}

# --- --stock: the copies already in a tree, counted with the same indexes ---------------------------

# stock_repo -> one repo: a function and a constant copied across two shell files, a pasted block, and a
# namesake function with another body (never a copy); the two files also share a 6-line block
stock_repo() {
  { echo '#!/usr/bin/env bash'; echo 'BASE_URL=https://example.test/api'; printf 'helper() {\n  echo one\n  echo two\n  echo three\n}\n'
    printf 'other() {\n  echo alpha\n  echo beta\n  echo gamma\n}\n'; } >"$R/a.sh"
  { echo '#!/usr/bin/env bash'; echo 'BASE_URL=https://example.test/api'; printf 'helper() {\n  echo one\n  echo two\n  echo three\n}\n'
    printf 'other() {\n  grep -q zzz /dev/null\n  sed -n 1p /dev/null\n  wc -l /dev/null\n}\n'; } >"$R/b.sh"
  commit >/dev/null
}

@test "stock: counts the function, constant and block copies already at HEAD as key=N lines" {
  stock_repo
  run --separate-stderr "$SG" --stock --name demo "$R"
  assert_success
  assert_line 'demo_functions=1'
  assert_line 'demo_constants=1'
  assert_line 'demo_blocks=1'
  assert_line 'demo_sites=3'
}

@test "stock: a namesake with another body is no copy (negative control)" {
  { echo '#!/usr/bin/env bash'; printf 'other() {\n  echo alpha\n  echo beta\n  echo gamma\n}\n'; } >"$R/a.sh"
  { echo '#!/usr/bin/env bash'; printf 'other() {\n  grep -q zzz /dev/null\n  sed -n 1p /dev/null\n  wc -l /dev/null\n}\n'; } >"$R/b.sh"
  commit >/dev/null
  run --separate-stderr "$SG" --stock --name demo "$R"
  assert_success
  assert_line 'demo_functions=0'
  assert_line 'demo_sites=0'
}

@test "stock: a pasted block that stands in two files is one cluster, one site to remove" {
  { echo '#!/usr/bin/env bash'; for i in 1 2 3 4 5 6 7 8; do echo "  run_step_$i --flag"; done; } >"$R/a.sh"
  { echo '#!/usr/bin/env bash'; echo 'x=1'; for i in 1 2 3 4 5 6 7 8; do echo "  run_step_$i --flag"; done; } >"$R/b.sh"
  commit >/dev/null
  run --separate-stderr "$SG" --stock --name demo "$R"
  assert_line 'demo_blocks=1'
  assert_line 'demo_sites=1'
}

# tsx <file> <line>... -> a TypeScript file of a line of its own, then the given lines
tsx() { { printf 'const own = "%s";\n' "$1"; printf '%s\n' "${@:2}"; } >"$R/$1"; }

@test "stock: the names of a multi-line import or export list are no copy; six lines of code beside them are (negative control)" {
  local list=('import Base, {' '  Alpha,' '  Bravo,' '  type Charlie,' '  Delta as D,' '  Echo,' '  Foxtrot,' "} from './names';"
    'export {' '  golf,' '  hotel,' '  india,' '  juliet,' '  kilo,' '  lima,' '};')
  local code=('run(one);' 'run(two);' 'run(three);' 'run(four);' 'run(five);' 'run(six);')
  tsx a.ts "${list[@]}" "${code[@]:0:5}"; tsx b.ts "${list[@]}" "${code[@]:0:5}"; commit >/dev/null
  run --separate-stderr "$SG" --stock --name demo "$R"
  assert_success
  assert_line 'demo_blocks=0'
  tsx a.ts "${list[@]}" "${code[@]}"; tsx b.ts "${list[@]}" "${code[@]}"; commit >/dev/null
  run --separate-stderr "$SG" --stock --name demo "$R"
  assert_line 'demo_blocks=1'
  assert_line 'demo_sites=1'
}

@test "stock: lines that only close JSX tags are no copy; they stay in the text of a block they stand in (negative control)" {
  local close=('</Text>' '</View>' '</Card.Body>' '</Card>)}' '</ScrollView>' '</SafeAreaView>' '</>')
  tsx a.tsx "${close[@]}"; tsx b.tsx "${close[@]}"; commit >/dev/null
  run --separate-stderr "$SG" --stock --name demo "$R"
  assert_success
  assert_line 'demo_blocks=0'
  local top=('<Text>one' '<Text>two' '<Text>three') end=('<Text>four' '<Text>five' '<Text>six')
  tsx a.tsx "${top[@]}" '</View>' "${end[@]}"; tsx b.tsx "${top[@]}" '</View>' "${end[@]}"; commit >/dev/null
  run --separate-stderr "$SG" --stock --name demo "$R"
  assert_line 'demo_blocks=1'
  tsx b.tsx "${top[@]}" '</Card>' "${end[@]}"; commit >/dev/null
  run --separate-stderr "$SG" --stock --name demo "$R"
  assert_line 'demo_blocks=0'
}

# same <file> <name> <param> <literal> -> a Rust fn whose body is the same whatever its name and its parameter's are
same() { printf 'pub fn %s(%s: &str) -> String {\n    %s.trim().trim_end_matches("%s").to_lowercase()\n}\n' "$2" "$3" "$3" "$4" >"$R/$1"; }

@test "stock: one body under two names is a bodies group, listed by --bodies; another literal or a one-word body is not (ar-12028)" {
  same a.rs clean s /; same b.rs tidy path /; same c.rs strip s :
  printf 'fn one(v: u8) -> u8 {\n    v + 1\n}\n' >"$R/d.rs"; printf 'fn next(n: u8) -> u8 {\n    n + 1\n}\n' >"$R/e.rs"
  commit
  run "$SG" --stock --name r "$R"
  assert_success
  assert_line 'r_bodies=1'
  assert_line 'r_functions=0'
  assert_line 'r_sites=0'
  run "$SG" --bodies "$R"
  assert_output 'a.rs:1 clean = b.rs:1 tidy'
}

@test "stock: a bodies count over its baseline line, or with none, fails --check (ar-12028)" {
  same a.rs clean s /; same b.rs tidy path /; commit
  printf 'r_functions=0\nr_constants=0\nr_blocks=0\nr_sites=0\n' >"$BATS_TEST_TMPDIR/base"
  run "$SG" --stock --name r --check --baseline "$BATS_TEST_TMPDIR/base" "$R"
  assert_failure 1
  assert_line 'over r_bodies 1 (no baseline line)'
  echo 'r_bodies=1' >>"$BATS_TEST_TMPDIR/base"
  run "$SG" --stock --name r --check --baseline "$BATS_TEST_TMPDIR/base" "$R"
  assert_success
}

@test "stock: a TypeScript function whose signature holds a multi-line type is read to its own end, so two bodies stay two (ar-12028)" {
  printf 'export function put({\n  url,\n}: {\n  url: string;\n}) {\n  return send("PUT", url, headers(), timeout);\n}\n' >"$R/a.ts"
  printf 'export function post({\n  url,\n}: {\n  url: string;\n}) {\n  return send("POST", url, headers(), timeout);\n}\n' >"$R/b.ts"
  commit
  run "$SG" --bodies "$R"
  assert_success
  assert_output ''
  printf 'export function push({\n  url,\n}: {\n  url: string;\n}) {\n  return send("PUT", url, headers(), timeout);\n}\n' >"$R/c.ts"
  commit
  run "$SG" --bodies "$R"
  assert_output 'a.ts:1 put = c.ts:1 push'
}

@test "copy: a function with the body of one under another name is listed, in its own file too; a move or a rename is not (ar-12028)" {
  cnf 'block-lines 6'; same a.rs clean s /; a=$(commit)
  same b.rs tidy path /; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_failure 1
  assert_output 'b.rs:1 copy function tidy, the same body as clean at a.rs:1'
  git -C "$R" rm -q a.rs; c=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$c"
  assert_success
  same t tidy2 path /; { cat "$R/b.rs"; cat "$R/t"; } >"$R/n"; mv "$R/n" "$R/b.rs"; rm "$R/t"; d=$(commit)
  run --separate-stderr "$SG" -C "$R" "$c" "$d"
  assert_failure 1
  assert_output 'b.rs:4 copy function tidy2, the same body as tidy at b.rs:1'
}

@test "stock: a word that is a parameter's name elsewhere (a string, a keyword, a field, a path) tells two bodies apart; a formatted one does not (ar-12028)" {
  printf 'def find_user(user):\n    log.warning("no user found for the request")\n    return None\n' >"$R/a.py"
  printf 'def find_group(group):\n    log.warning("no group found for the request")\n    return None\n' >"$R/b.py"
  printf 'def by_owner(rows, owner):\n    return search(rows, owner=owner, limit=100)\n' >"$R/c.py"
  printf 'def by_project(rows, project):\n    return search(rows, project=project, limit=100)\n' >"$R/d.py"
  printf 'fn named(name: String) -> Filter {\n    Filter { name, ..Filter::default_with_limit(100) }\n}\n' >"$R/a.rs"
  printf 'fn titled(title: String) -> Filter {\n    Filter { title, ..Filter::default_with_limit(100) }\n}\n' >"$R/b.rs"
  printf 'fn as_json(json: &str) -> Doc {\n    json::parse(json).unwrap_or_default().into_document()\n}\n' >"$R/c.rs"
  printf 'fn as_toml(toml: &str) -> Doc {\n    toml::parse(toml).unwrap_or_default().into_document()\n}\n' >"$R/d.rs"
  commit
  run "$SG" --bodies "$R"
  assert_success
  assert_output ''
  printf 'def greet(user):\n    return send(f"hello {user.name}, welcome back", retries=3)\n' >"$R/e.py"
  printf 'def hail(guest):\n    return send(f"hello {guest.name}, welcome back", retries=3)\n' >"$R/f.py"
  commit
  run "$SG" --bodies "$R"
  assert_output 'e.py:1 greet = f.py:1 hail'
}

@test "stock: a shell body is read to its closing brace past its # bounded: lines (ar-12028)" {
  local m='  # bounded: a count\n' top='  first_step "$1" --with-a-flag\n  second_step "$1" --with-a-flag\n'
  printf "one() {\n$m$m$top  echo last\n}\n" >"$R/a.sh"; printf "two() {\n$m$m$top  echo other\n}\n" >"$R/b.sh"; commit
  run "$SG" --bodies "$R"
  assert_output ''
  printf "three() {\n$top  echo last\n}\n" >"$R/c.sh"; commit
  run "$SG" --bodies "$R"
  assert_output 'a.sh:1 one = c.sh:1 three'
}

@test "copy: two functions with one body edited alike are no new copy; a third is (ar-12028)" {
  cnf 'block-lines 6'; same a.rs clean s /; same b.rs tidy path /; a=$(commit)
  same a.rs clean s :; same b.rs tidy path :; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_success
  same c.rs trim3 t :; c=$(commit)
  run --separate-stderr "$SG" -C "$R" "$b" "$c"
  assert_failure 1
  assert_output 'c.rs:1 copy function trim3, the same body as clean at a.rs:1'
}

@test "stock: --check holds the counts to the baseline: over fails, under says lower, no line fails" {
  stock_repo
  printf '# baseline\ndemo_functions=1\ndemo_constants=1\ndemo_blocks=1\ndemo_sites=3\ndemo_bodies=0\n' >"$BATS_TEST_TMPDIR/base"
  run --separate-stderr "$SG" --stock --name demo --check --baseline "$BATS_TEST_TMPDIR/base" "$R"
  assert_success
  refute_output --partial 'over '
  printf 'demo_functions=1\ndemo_constants=1\ndemo_blocks=1\ndemo_sites=5\ndemo_bodies=0\n' >"$BATS_TEST_TMPDIR/base"
  run --separate-stderr "$SG" --stock --name demo --check --baseline "$BATS_TEST_TMPDIR/base" "$R"
  assert_success
  assert_line 'lower demo_sites to 3'
  printf 'demo_functions=0\ndemo_constants=1\ndemo_blocks=1\n' >"$BATS_TEST_TMPDIR/base"
  run --separate-stderr "$SG" --stock --name demo --check --baseline "$BATS_TEST_TMPDIR/base" "$R"
  assert_failure 1
  assert_line 'over demo_functions 1 (baseline 0)'
  assert_line 'over demo_sites 3 (no baseline line)'
}

@test "stock: the repo's copy.conf names and skips apply" {
  stock_repo
  mkdir -p "$R/.config/shape-grow"
  printf 'block-lines 6\nname helper BASE_URL\n' >"$R/.config/shape-grow/copy.conf"; commit >/dev/null
  run --separate-stderr "$SG" --stock --name demo "$R"
  assert_line 'demo_functions=0'
  assert_line 'demo_constants=0'
}

@test "stock: <repo>_fn_over_cap counts the functions over their cap, which --check leaves to the KPI; --long lists them longest first" {
  size 'functions 5 bin/*'; mkdir -p "$R/bin"
  shf bin/a.sh long_a 8; shf bin/b.sh short_b 2; py c.py long_c 151; py d.py short_d 6; commit >/dev/null
  run --separate-stderr "$SG" --stock --name demo "$R"
  assert_success
  assert_line 'demo_fn_over_cap=2'
  # no baseline line for it is no `over`: its bar is kpi.rs FN_OVER_CAP
  printf 'demo_functions=0\ndemo_constants=0\ndemo_blocks=0\ndemo_sites=0\ndemo_bodies=0\n' >"$BATS_TEST_TMPDIR/base"
  run --separate-stderr "$SG" --stock --name demo --check --baseline "$BATS_TEST_TMPDIR/base" "$R"
  assert_success
  refute_output --partial 'over demo_fn_over_cap'
  run --separate-stderr "$SG" --long "$R"
  assert_success
  assert_output "$(printf '152 c.py:1 long_c\n10 bin/a.sh:2 long_a')"
  # negative control: split under the cap, nothing is left to list
  shf bin/a.sh long_a 3; py c.py long_c 4; commit >/dev/null
  run --separate-stderr "$SG" --stock --name demo "$R"
  assert_line 'demo_fn_over_cap=0'
  run --separate-stderr "$SG" --long "$R"
  assert_output ''
}

# real -> the repo's coupling.conf in the fixture, so the cases check the table that ships
real() { mkdir -p "$R/.config/shape-grow"; cp "$BATS_TEST_DIRNAME/../../.config/shape-grow/coupling.conf" "$R/.config/shape-grow/"; }
# fn <path> <name> <line>... -> a bash file of one function with those lines
fn() { mkdir -p "$(dirname "$R/$1")"; { printf '#!/usr/bin/env bash\n%s() {\n' "$2"; printf '  %s\n' "${@:3}"; printf '}\n'; } >"$R/$1"; }
EDGE='no allow line in .config/shape-grow/coupling.conf: call down, or leave a wake (agent-core dispatch-wake) for the tool above'
TOOLS='agent-queue fleet-dispatch agent-land agent-ask claude-acct fleet-shepherd fleet-triage fleet-bench fleet-sessions'
# sg <arg>... -> shape-grow with every tool's bash growth covered by a Bash: line and its line left out, so a
# coupling case reads only the edges, writes and placement it is about (the bash cases below read it whole)
sg() {
  local out rc=0
  out=$("$SG" --body - "$@" <<<"Bash: ar-1 $TOOLS") || rc=$?
  grep -v ' fleet_bash_lines grew ' <<<"$out" || true
  return "$rc"
}

@test "coupling: a new fleet-bench -> fleet-dispatch call is listed (the P1 check); a call on an allow line is not" {
  real; fn .local/bin/fleet-bench show 'agent-queue list' 'fleet-dispatch stopped --json'; a=$(commit)
  fn .local/bin/fleet-bench show 'agent-queue list' 'fleet-dispatch stopped --json' 'x=$(fleet-dispatch promote "$r")'; b=$(commit)
  run --separate-stderr sg -C "$R" "$a" "$b"
  assert_failure 1
  assert_output "fleet-bench edge fleet-bench -> fleet-dispatch 1->2 calls, $EDGE"
  fn .local/bin/fleet-bench show 'agent-queue list' 'fleet-dispatch stopped --json' 'agent-queue show "$s"'; c=$(commit)
  run --separate-stderr sg -C "$R" "$a" "$c"
  assert_success
  assert_output ''
}

@test "coupling: an upward call and a call across a layer are listed; removing one is clean (negative control)" {
  real; fn .local/bin/agent-queue add 'fleet-dispatch pull-after "$r"'; fn .local/bin/fleet-dispatch go 'claude-acct pick'; a=$(commit)
  fn .local/bin/agent-queue add 'fleet-dispatch pull-after "$r"' 'fleet-dispatch start --item "$s"'
  fn .local/bin/fleet-dispatch go 'claude-acct pick' 'claude-acct park "$s"'; b=$(commit)
  run --separate-stderr sg -C "$R" "$a" "$b"
  assert_failure 1
  assert_line "agent-queue edge agent-queue -> fleet-dispatch 1->2 calls, $EDGE"
  assert_line "fleet-dispatch edge fleet-dispatch -> claude-acct 1->2 calls, $EDGE"
  fn .local/bin/agent-queue add 'true'; c=$(commit)
  run --separate-stderr sg -C "$R" "$b" "$c"
  assert_success
  assert_output ''
}

@test "coupling: a comment, a quoted literal or a heredoc is no call; a \"\$DIR/tool\" path and a \${VAR:-tool} default are" {
  real; fn .local/bin/fleet-bench show 'fleet-dispatch stopped'; a=$(commit)
  fn .local/bin/fleet-bench show 'fleet-dispatch stopped' '# fleet-dispatch promote' 'echo "fleet-dispatch promote"' \
    "x='fleet-dispatch promote'" 'cat <<EOF' 'fleet-dispatch promote' 'EOF' 'f=.config/fleet-dispatch/x .local/bin/fleet-dispatch'; b=$(commit)
  run --separate-stderr sg -C "$R" "$a" "$b"
  assert_success
  assert_output ''
  fn .local/bin/fleet-bench show 'fleet-dispatch stopped' '"$BIN/fleet-dispatch" promote' ': "${PROMOTE_CMD:=timeout 9 fleet-dispatch promote}"'; c=$(commit)
  run --separate-stderr sg -C "$R" "$b" "$c"
  assert_failure 1
  assert_output "fleet-bench edge fleet-bench -> fleet-dispatch 1->3 calls, $EDGE"
}

@test "coupling: a call through a nested \"\$(dirname \"\$(readlink -f \"\$0\")\")/tool\" path is a call, so a tool moved into a folder keeps its edge count" {
  real; fn .local/bin/agent-land show 'fleet-dispatch stopped' '"$(dirname "$(readlink -f "$0")")/fleet-dispatch" validate'; a=$(commit)
  rm "$R/.local/bin/agent-land"; mkdir -p "$R/.local/src/agent-land"
  fn .local/src/agent-land/agent-land show 'fleet-dispatch stopped' '"$LAND_BIN/fleet-dispatch" validate'; ln -s ../src/agent-land/agent-land "$R/.local/bin/agent-land"; b=$(commit)
  run --separate-stderr sg -C "$R" "$a" "$b"
  assert_success
  assert_output ''
}

@test "coupling: a call after \${#x} or a \$((1<<n)) shift counts, a <<\\EOF body does not, and \$HOME/.local/bin/tool is a call" {
  real; fn .local/bin/fleet-bench show 'true'; a=$(commit)
  fn .local/bin/fleet-bench show 'n=${#ids[@]}; fleet-dispatch kick' 'echo $((1<<n))' 'fleet-dispatch fill' \
    '"$HOME/.local/bin/fleet-dispatch" stopped' '"$HOME"/.local/bin/fleet-dispatch stopped' 'cat <<\EOF' 'fleet-dispatch promote'; b=$(commit)
  run --separate-stderr sg -C "$R" "$a" "$b"
  assert_failure 1
  assert_output "fleet-bench edge fleet-bench -> fleet-dispatch 0->4 calls, $EDGE"
}

@test "coupling: code in the tool's .local/src folder is the tool's; a move there is clean, a call added there is listed" {
  real; fn .local/bin/fleet-bench show 'fleet-dispatch stopped'; a=$(commit)
  fn .local/bin/fleet-bench main 'show'; fn .local/src/fleet-bench/lib/show.sh show 'fleet-dispatch stopped'; b=$(commit)
  run --separate-stderr sg -C "$R" "$a" "$b"
  assert_success
  fn .local/src/fleet-bench/lib/show.sh show 'fleet-dispatch stopped' 'fleet-dispatch fill'; c=$(commit)
  run --separate-stderr sg -C "$R" "$b" "$c"
  assert_failure 1
  assert_output "fleet-bench edge fleet-bench -> fleet-dispatch 1->2 calls, $EDGE"
}

@test "coupling: no body line covers a new edge, whatever key it names" {
  real; fn .local/bin/fleet-bench show 'true'; a=$(commit)
  fn .local/bin/fleet-bench show 'fleet-dispatch promote'; b=$(commit)
  run --separate-stderr "$SG" -C "$R" --body - "$a" "$b" <<<$'Split: ar-7 fleet-bench->fleet-dispatch\nDup: ar-7 fleet-bench->fleet-dispatch'
  assert_failure 1
  assert_output "fleet-bench edge fleet-bench -> fleet-dispatch 0->1 calls, $EDGE"
}

@test "coupling: a # bounded: line hides no write on the function's last line: taking the comment out adds none, a new write is listed" {
  real; fn .local/bin/fleet-dispatch pick '# bounded: a flag' 'true' 'N=1'; a=$(commit)
  fn .local/bin/fleet-dispatch pick 'true' 'N=1'; b=$(commit)
  run --separate-stderr sg -C "$R" "$a" "$b"
  assert_success
  fn .local/bin/fleet-dispatch pick '# bounded: a flag' 'true' 'N=1' 'M=1'; c=$(commit)
  run --separate-stderr sg -C "$R" "$b" "$c"
  assert_failure 1
  assert_output 'fleet-dispatch upper 1->2 un-local UPPER writes: make each local, or return the value'
}

@test "coupling: an UPPER write a function does not declare local is listed; local (after bare names too), env prefix, the line after a read loop and conf load are not" {
  real; fn .local/bin/fleet-dispatch pick 'local N' 'N=1'; a=$(commit)
  fn .local/bin/fleet-dispatch pick 'local N' 'N=1' 'local M=2' 'M=3' 'local P Q=1' 'Q=4' 'DRY=1 agent-queue list' 'export VAR=1' \
    'read -r A B <<<"$x"' 'case $1 in a) ARM=1 ;; esac' 'local n=$1; AFTER=2' \
    'while IFS= read -r l; do' 'IFS=: read -r f <<<"$l"' 'done'; b=$(commit)
  run --separate-stderr sg -C "$R" "$a" "$b"
  assert_failure 1
  assert_output 'fleet-dispatch upper 0->5 un-local UPPER writes: make each local, or return the value'
  fn .local/bin/fleet-dispatch dispatch_conf_load 'LIMIT=4' 'DRY=0'; c=$(commit)
  run --separate-stderr sg -C "$R" "$b" "$c"
  assert_success
  assert_output ''
}

@test "coupling: the conf is read at the base, so a change cannot set or loosen its own; an allow line up a layer exits 2" {
  fn .local/bin/fleet-bench show 'true'; a=$(commit)
  real; fn .local/bin/fleet-bench show 'fleet-dispatch promote'; b=$(commit)
  run --separate-stderr sg -C "$R" "$a" "$b"
  assert_success
  echo 'allow fleet-bench fleet-dispatch' >>"$R/.config/shape-grow/coupling.conf"; fn .local/bin/fleet-bench show 'fleet-dispatch promote' 'fleet-dispatch fill'; c=$(commit)
  run --separate-stderr sg -C "$R" "$b" "$c"
  assert_failure 1
  assert_output "fleet-bench edge fleet-bench -> fleet-dispatch 1->2 calls, $EDGE"
  echo 'allow agent-queue fleet-dispatch' >>"$R/.config/shape-grow/coupling.conf"; d=$(commit)
  fn .local/bin/fleet-bench show 'true'; e=$(commit)
  run --separate-stderr sg -C "$R" "$d" "$e"
  assert_failure 2
  [[ "$stderr" == *'allow agent-queue fleet-dispatch: both must have a layer'* ]]
}

@test "coupling: a new .local/lib/*.sh needs two tools that source it" {
  real; fn .local/bin/a run 'true'; a=$(commit)
  fn .local/lib/share.sh helper 'true'; fn .local/bin/a run '. "$HOME/.local/lib/share.sh"'; b=$(commit)
  run --separate-stderr sg -C "$R" "$a" "$b"
  assert_failure 1
  assert_output ".local/lib/share.sh new lib sourced by 1 tool(s) (.local/bin/a), needs 2: code one tool sources goes in that tool's folder, .local/src/<tool>/lib/"
  fn .local/bin/b run 'source "$HOME/.local/lib/share.sh"'; c=$(commit)
  run --separate-stderr sg -C "$R" "$a" "$c"
  assert_success
  assert_output ''
}

@test "coupling: a new .local/bin file named for a tool that has a folder is listed; in the folder, or for a tool with none, it is not" {
  real; fn .local/src/foo/foo main 'true'; mkdir -p "$R/.local/bin"; ln -s ../src/foo/foo "$R/.local/bin/foo"; a=$(commit)
  fn .local/bin/foo-extra main 'true'; b=$(commit)
  run --separate-stderr sg -C "$R" "$a" "$b"
  assert_failure 1
  assert_output '.local/bin/foo-extra new file of foo, which has a folder: put it in .local/src/foo/'
  rm "$R/.local/bin/foo-extra"; fn .local/src/foo/extra main 'true'; fn .local/bin/bar-extra main 'true'; c=$(commit)
  run --separate-stderr sg -C "$R" "$a" "$c"
  assert_success
  assert_output ''
}

@test "coupling: --coupling prints each ratcheted pair's call sites, each tool's UPPER writes and its bash code lines" {
  real; fn .local/bin/fleet-bench show 'fleet-dispatch stopped' 'fleet-dispatch fill' 'agent-queue list' 'X=1'; commit >/dev/null
  run --separate-stderr "$SG" --coupling -C "$R"
  assert_success
  assert_output $'edge fleet-bench -> fleet-dispatch 2\nupper fleet-bench 1\nbash fleet-bench 6'
}

@test "coupling: a line of shell code added to a fleet tool is listed; a comment, a blank line or a shrink is not" {
  real; fn .local/src/fleet-dispatch/lib/choose.sh pick 'agent-queue list' 'echo ok'; a=$(commit)
  fn .local/src/fleet-dispatch/lib/choose.sh pick 'agent-queue list' 'echo ok' 'echo more'; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_failure 1
  assert_output "fleet-dispatch fleet_bash_lines grew 4->5 code lines: put the new logic in the fleet crate, or delete as many lines of this tool's bash"
  fn .local/src/fleet-dispatch/lib/choose.sh pick 'agent-queue list' 'echo ok' '# why it is so' '' 'cat <<EOF' 'text' 'EOF'; c=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$c"
  assert_failure 1
  assert_output --partial 'fleet-dispatch fleet_bash_lines grew 4->7 code lines'
  fn .local/src/fleet-dispatch/lib/choose.sh pick 'agent-queue list' 'echo ok' '# why it is so' ''; d=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$d"
  assert_success
  assert_output ''
  fn .local/src/fleet-dispatch/lib/choose.sh pick 'echo ok'; e=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$e"
  assert_success
  assert_output ''
}

@test "coupling: a Bash: line naming the tool covers its growth; a Dup: line or another tool does not" {
  real; fn .local/bin/fleet-bench show 'true'; a=$(commit)
  fn .local/bin/fleet-bench show 'true' 'echo more'; b=$(commit)
  run --separate-stderr "$SG" -C "$R" --body - "$a" "$b" <<<'Bash: ar-12 fleet-bench'
  assert_success
  assert_output "fleet-bench fleet_bash_lines grew 3->4 code lines: put the new logic in the fleet crate, or delete as many lines of this tool's bash [Bash: ar-12]"
  run --separate-stderr "$SG" -C "$R" --body - "$a" "$b" <<<$'Dup: ar-12 fleet-bench\nBash: ar-12 fleet-dispatch'
  assert_failure 1
  assert_output "fleet-bench fleet_bash_lines grew 3->4 code lines: put the new logic in the fleet crate, or delete as many lines of this tool's bash"
}

@test "coupling: a Bash: line naming a tool whose .local/bin entry at the base is a Rust front fails, grown or not" {
  real; fn .local/src/agent-land/lib/gates.sh gate 'true'; mkdir -p "$R/.local/bin"
  ln -s ../src/target/release/agent-land "$R/.local/bin/agent-land"; a=$(commit)
  fn .local/src/agent-land/lib/gates.sh gate 'true' 'echo more'; b=$(commit)
  run --separate-stderr "$SG" -C "$R" --body - "$a" "$b" <<<'Bash: ar-8090 agent-land'
  assert_failure 1
  assert_output - <<'EOF'
agent-land fleet_bash_lines grew 3->4 code lines: put the new logic in the fleet crate, or delete as many lines of this tool's bash
Bash: ar-8090 names agent-land, whose .local/bin entry is a Rust front: no Bash: line covers it
EOF
  run --separate-stderr "$SG" -C "$R" --body - "$a" "$a" <<<'Bash: ar-8090 agent-land'
  assert_failure 1
  assert_output 'Bash: ar-8090 names agent-land, whose .local/bin entry is a Rust front: no Bash: line covers it'
  rm "$R/.local/bin/agent-land"; fn .local/bin/agent-land main 'true'; fn .local/src/agent-land/lib/gates.sh gate 'true'; c=$(commit)
  fn .local/src/agent-land/lib/gates.sh gate 'true' 'echo more'; d=$(commit)
  run --separate-stderr "$SG" -C "$R" --body - "$c" "$d" <<<'Bash: ar-8090 agent-land'
  assert_success
  assert_output --partial '[Bash: ar-8090]'
}

# The caps on the real conf (ar-6688 P11), so no change loosens them unseen. No test pins the tree under them: the
# grow gate judges each PR's own diff, and a whole-tree check failed queue entries that were each fine alone.
@test "the repo's size.conf caps code files at 1,500 lines and functions at 60" {
  run grep -E '^(files|functions) ' "$ROOT/.config/shape-grow/size.conf"
  assert_line --index 0 --regexp '^files 1500 .*\.local/src/\*'
  assert_line --index 1 'functions 60 .local/bin/* .local/lib/* .local/src/*'
  assert_equal "${#lines[@]}" 2
}

# ar-8985: every read is local; a blob:none clone is never asked for a blob, and a blob it lacks is an error, not a smaller answer.
partial_clone() {
  git -C "$R" config uploadpack.allowFilter true
  C="$BATS_TEST_TMPDIR/c"
  git clone -q --no-checkout --filter=blob:none "file://$R" "$C"
  OBJS=$(git -C "$C" count-objects -v | tr '\n' ' ')
}

@test "a blob:none partial clone is never fetched from: --long exits 2 naming the missing blobs, and reads them once held" {
  py big.py decide 159; commit >/dev/null
  partial_clone
  run --separate-stderr "$SG" --long "$C"
  assert_failure 2
  [[ "$stderr" == *'1 blobs at HEAD are not in this clone'* ]]
  assert_equal "$(git -C "$C" count-objects -v | tr '\n' ' ')" "$OBJS"
  git -C "$C" checkout -q HEAD
  run --separate-stderr "$SG" --long "$C"
  assert_output '160 big.py:1 decide'
}

@test "a blob:none partial clone: the grow gate fails on a changed file it cannot read, and fetches nothing" {
  py a.py decide 10; a=$(commit)
  py a.py decide 20; b=$(commit)
  partial_clone
  run --separate-stderr "$SG" -C "$C" "$a" "$b"
  assert_failure 2
  assert_equal "$(git -C "$C" count-objects -v | tr '\n' ' ')" "$OBJS"
}

# tst <file> <name> <word>... -> a bats file whose helper <name> echoes each word, and one case that calls it
tst() { mkdir -p "$R/$(dirname "$1")"; { printf '#!/usr/bin/env bats\n\n%s() {\n' "$2"; for w in "${@:3}"; do printf '  echo "%s"\n' "$w"; done; printf '}\n\n@test "x %s" {\n  %s\n}\n' "$1" "$2"; } >"$R/$1"; }

@test "copy: under a test line a helper pasted between .bats files is listed; a differing namesake, a setup and a tool's namesake are not (ar-11785)" {
  cnf 'block-lines 6' 'test tests/unit/*'
  tst tests/unit/a.bats row alpha beta gamma; tst tests/unit/s.bats setup alpha beta gamma; shf lib.sh go 3; a=$(commit)
  tst tests/unit/b.bats row alpha beta gamma; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_failure 1
  assert_output 'tests/unit/b.bats:3 copy function row, also tests/unit/a.bats:3'
  # negative controls: another body under the name, bats' own hook, and a tool's function
  tst tests/unit/c.bats row one two three; tst tests/unit/d.bats setup alpha beta gamma; tst tests/unit/e.bats go 1 2 3; c=$(commit)
  run --separate-stderr "$SG" -C "$R" "$b" "$c"
  assert_success
  assert_output ''
}

@test "copy: the shipped conf lists a shared test helper pasted into a test (ar-11785)" {
  mapfile -t lines <"$BATS_TEST_DIRNAME/../../.config/shape-grow/copy.conf"
  cnf "${lines[@]}"; tst tests/helpers/repo.bash make_repo alpha beta gamma; a=$(commit)
  tst tests/unit/b.bats make_repo alpha beta gamma; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_failure 1
  assert_output 'tests/unit/b.bats:3 copy function make_repo, also tests/helpers/repo.bash:3'
}

@test "copy: a block in test code passes at its second standing and is listed at its third (ar-11785)" {
  cnf 'block-lines 6' 'test tests/unit/*'; mkdir -p "$R/tests/unit"
  { echo '@test "a" {'; blk; echo '}'; } >"$R/tests/unit/a.bats"; a=$(commit)
  { echo '@test "b" {'; blk; echo '}'; } >"$R/tests/unit/b.bats"; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_success
  assert_output ''
  { echo '@test "c" {'; blk; echo '}'; } >"$R/tests/unit/c.bats"; c=$(commit)
  run --separate-stderr "$SG" -C "$R" "$b" "$c"
  assert_failure 1
  assert_output --partial 'tests/unit/c.bats:2 copy block of 6 lines'
}
