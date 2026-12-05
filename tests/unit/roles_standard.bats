#!/usr/bin/env bats
# roles.md rule 2: every role has a rung. This reads the public repo's agent files only; the private overlay has no CI here. For a subagent the rung is the tools: key of its agent
# file, and a file with no tools: key inherits every tool. The doc's rules each carry their why.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  PUB="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)"
}

# Prints the agent files under $1 whose frontmatter has no tools: key.
untooled() {
  local f
  for f in "$1"/*.md; do
    [ -f "$f" ] || continue
    awk 'NR == 1 && $0 != "---" { exit } NR > 1 && $0 == "---" { exit } /^tools:/ { found = 1 } END { exit !found }' "$f" \
      || echo "${f##*/}"
  done
  return 0
}

@test "roles standard: every shipped agent file names its tools: (its rung)" {
  run untooled "$PUB/.claude/agents"
  assert_success
  assert_output ''
}

@test "roles standard: an agent file with no tools: key is reported" {
  # NEGATIVE CONTROL: the check above must be able to fail, and a tools: line in the body is no rung.
  mkdir -p "$BATS_TEST_TMPDIR/a"
  printf -- '---\nname: a\n---\ntools: Read\n' >"$BATS_TEST_TMPDIR/a/bare.md"
  printf -- '---\nname: b\ntools: Read\n---\n' >"$BATS_TEST_TMPDIR/a/ok.md"
  run untooled "$BATS_TEST_TMPDIR/a"
  assert_output 'bare.md'
}

@test "roles standard: every rule of roles.md says why" {
  run bash -c "grep '^- ' '$PUB/.local/src/docs/roles.md' | grep -vc ' Why: '"
  assert_output '0'
}
