#!/usr/bin/env bats
# .config/agent-panel/edit-tools.conf is the one list of the Claude tools that write a file. Its
# shell reader (.local/lib/edit-tools.sh) and claude-recall
# must read the same names; agent-core's cargo test reads it through include_str!.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  . "$REPO_ROOT/.local/lib/edit-tools.sh"
}

@test "the shell and claude-recall read one edit-tool list" {
  run edit_tools_re
  assert_output 'Edit|Write|MultiEdit|NotebookEdit'
  run edit_tools_json
  assert_output '["Edit","Write","MultiEdit","NotebookEdit"]'
  run python3 -I - "$REPO_ROOT/.local/src/claude-recall" <<'PY'
import sys
sys.path.insert(0, sys.argv[1])
from claude_recall.classify import edit_tools
print("claude_recall", " ".join(sorted(edit_tools())))
PY
  assert_success
  assert_line 'claude_recall Edit MultiEdit NotebookEdit Write'
}

@test "edit_tools says so and fails on a list with no names" {
  printf '# only a comment\n\n' > "$SANDBOX/empty.conf"
  EDIT_TOOLS_CONF="$SANDBOX/empty.conf" run --separate-stderr edit_tools_re
  assert_failure
  assert_output ''
  [[ "$stderr" == *"no tool names in $SANDBOX/empty.conf"* ]]
}
