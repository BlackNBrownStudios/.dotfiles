#!/usr/bin/env bats
# .config/agent-panel/edit-tools.conf is the one list of the Claude tools that write a file.
# claude-recall must read its names; agent-core's cargo test reads it through include_str!.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
}

@test "claude-recall reads the edit-tool list" {
  run python3 -I - "$REPO_ROOT/.local/src/claude-recall" <<'PY'
import sys
sys.path.insert(0, sys.argv[1])
from claude_recall.classify import edit_tools
print("claude_recall", " ".join(sorted(edit_tools())))
PY
  assert_success
  assert_line 'claude_recall Edit MultiEdit NotebookEdit Write'
}
