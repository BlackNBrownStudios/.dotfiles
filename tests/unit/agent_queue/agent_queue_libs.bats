#!/usr/bin/env bats
# agent-queue sources its libs before project-name.sh, so a lib function that project-name.sh also defines is
# replaced by that one: project_board once returned the board alone where the lib's returned board, lab and code
# (ar-6698). The monolith defined its own after the source, so the clash only shows once the file is split.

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
