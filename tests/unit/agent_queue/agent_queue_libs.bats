#!/usr/bin/env bats
# agent-queue stubs its libs (lazy_lib) before it sources project-name.sh, so a function both define runs
# project-name.sh's copy until its lib loads and the lib's after: project_board once returned the board alone where
# the lib's returned board, lab and code (ar-6698). The monolith defined its own after the source, so the clash only
# shows once the file is split.

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  PUB="$(cd "$BATS_TEST_DIRNAME/../../.." && pwd)"
}

# names <file>... -> each function a file defines at column 0, one a line, sorted
names() { grep -ohE '^[a-z_0-9]+\(\)' "$@" | sort -u; }

@test "no agent-queue lib defines a function project-name.sh defines" {
  run comm -12 <(names "$PUB/.config/shared-hooks/project-name.sh") <(names "$PUB"/.local/src/agent-queue/lib/*.sh)
  assert_success
  assert_output ''
}

@test "the check sees a clash: a planted lib that defines project_board is named" {
  d="$BATS_TEST_TMPDIR/lib"; mkdir "$d"
  printf 'project_board() { :; }\n' >"$d/x.sh"
  run comm -12 <(names "$PUB/.config/shared-hooks/project-name.sh") <(names "$d"/*.sh)
  assert_output 'project_board()'
}

# slugify is Rust (fleet src/queue/takes.rs, whose test holds the 40 and 200 cuts); this pins the caller.
@test "an explicit --slug keeps its whole name: add cuts it at AQ_SLUG_MAX, not slugify's 40" {
  grep -qF 'slugify "$slug" "$AQ_SLUG_MAX"' "$PUB/.local/src/agent-queue/lib/add.sh"
}

# slugify through its lib/core.sh wrapper and the built binary: the cut, the first line, and a task text past the
# 128 KiB one argument may hold, which goes on stdin (an argv that size fails the exec with E2BIG).
@test "slugify's wrapper: a title, its first line, an explicit 200 cut and a 200 KB text" {
  AQ_BIN="$PUB/.local/bin" AQ_DIR="$BATS_TEST_TMPDIR/q" LOCK_WAIT=1 AQ_LOCK_MISS_LOG="$BATS_TEST_TMPDIR/miss"
  AQ_PROC_LOCKS="$BATS_TEST_TMPDIR/locks" LOCK_BUSY=75 AQ_TWIN_SIG=USR1
  mkdir -p "$AQ_DIR"
  source "$PUB/.local/src/agent-queue/lib/core.sh"
  run slugify "Fix: the Hub panel, again!"
  assert_output 'fix-the-hub-panel-again'
  run slugify $'Line one\nline two'
  assert_output 'line-one'
  run slugify "$(printf '%0250d' 0 | tr 0 a)" 200
  assert_output "$(printf '%0200d' 0 | tr 0 a)"
  run slugify "$(head -c 200000 /dev/zero | tr '\0' x)"
  assert_success
  assert_output "$(printf '%040d' 0 | tr 0 x)"
}
