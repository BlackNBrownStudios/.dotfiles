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

SG="$BATS_TEST_DIRNAME/../../.local/bin/shape-grow"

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

@test "size: a Split: line naming the file's base name covers a grown file" {
  size 'files 20 bin/*'; mkdir -p "$R/bin"; flat bin/tool 25; a=$(commit)
  flat bin/tool 30; b=$(commit)
  run --separate-stderr "$SG" -C "$R" --body - "$a" "$b" <<<'Split: ar-6694 tool'
  assert_success
  assert_output 'bin/tool file 25->30 lines, over 20 [Split: ar-6694]'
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

@test "copy: a Split: line covers a grown function the same way" {
  py a.py decide 139; a=$(commit)
  py a.py decide 159; b=$(commit)
  run --separate-stderr "$SG" -C "$R" --body - "$a" "$b" <<<'Split: ar-3 decide'
  assert_success
  assert_output 'a.py:1 decide 140->160 [Split: ar-3]'
}

@test "copy: a constant set to the same value in another file is listed; another value is not" {
  cnf 'block-lines 6'; printf 'DEFAULT_REMOTE = "origin/main"\n' >"$R/a.py"; a=$(commit)
  printf 'DEFAULT_REMOTE = "origin/main"\n' >"$R/b.py"
  printf 'DEFAULT_REMOTE = "upstream/main"\n' >"$R/c.py"; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_failure 1
  assert_output 'b.py:1 copy constant DEFAULT_REMOTE, also a.py:1'
}

@test "copy: a pasted block of six significant lines is listed; five are not" {
  cnf 'block-lines 6'; { echo '#!/usr/bin/env bash'; blk; } >"$R/a.sh"; a=$(commit)
  { echo '#!/usr/bin/env bash'; echo 'echo start'; blk; } >"$R/b.sh"
  { echo '#!/usr/bin/env bash'; blk | head -n 5; } >"$R/c.sh"; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_failure 1
  assert_output 'b.sh:3 copy block of 6 lines, also a.sh:2'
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

@test "copy: a conf name, a skipped path, a Rust fn, a Rust test module and a .bats file are not checked" {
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

@test "copy: a block removed from one file does not hide a copy of an untouched file's block pasted into another" {
  cnf 'block-lines 6'
  { echo '#!/usr/bin/env bash'; echo 'one() {'; blk | sed 's/^/  /'; echo '}'; } >"$R/x.sh"
  { echo '#!/usr/bin/env bash'; echo 'two() {'; blk | sed 's/^/  /'; echo '}'; } >"$R/z.sh"; a=$(commit)
  { echo '#!/usr/bin/env bash'; echo 'echo gone'; } >"$R/x.sh"
  { echo '#!/usr/bin/env bash'; echo 'three() {'; blk | sed 's/^/  /'; echo '}'; } >"$R/y.sh"; b=$(commit)
  run --separate-stderr "$SG" -C "$R" "$a" "$b"
  assert_failure 1
  assert_output --partial 'y.sh:3 copy block of 6 lines, also z.sh:3'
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

@test "stock: --check holds the counts to the baseline: over fails, under says lower, no line fails" {
  stock_repo
  printf '# baseline\ndemo_functions=1\ndemo_constants=1\ndemo_blocks=1\ndemo_sites=3\n' >"$BATS_TEST_TMPDIR/base"
  run --separate-stderr "$SG" --stock --name demo --check --baseline "$BATS_TEST_TMPDIR/base" "$R"
  assert_success
  refute_output --partial 'over '
  printf 'demo_functions=1\ndemo_constants=1\ndemo_blocks=1\ndemo_sites=5\n' >"$BATS_TEST_TMPDIR/base"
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
