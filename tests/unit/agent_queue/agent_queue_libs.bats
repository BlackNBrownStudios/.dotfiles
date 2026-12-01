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

# slugify's function body, so the test runs the real one without core.sh's setup
slugify_fn() { sed -n '/^slugify() {/,/^}/p' "$PUB/.local/src/agent-queue/lib/core.sh"; }

@test "an explicit --slug keeps its whole name: the validate slug agent-land stores on the author item" {
  eval "$(slugify_fn)"
  AQ_SLUG_MAX=200
  v=validate-fix-hub-core-an-ask-read-back-from-the-h-cdd2fc80
  run slugify "$v" 200
  assert_output "$v"
  grep -qF 'slugify "$slug" "$AQ_SLUG_MAX"' "$PUB/.local/src/agent-queue/lib/add.sh"
}

@test "a slug derived from a title is still cut to 40 characters (negative control: no max given)" {
  eval "$(slugify_fn)"
  run slugify "validate-fix-hub-core-an-ask-read-back-from-the-h-cdd2fc80"
  assert_output "validate-fix-hub-core-an-ask-read-back-f"
}
