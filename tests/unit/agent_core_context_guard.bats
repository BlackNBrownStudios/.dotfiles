#!/usr/bin/env bats
# agent-core context-guard (the fleet crate's core_cli/context_guard.rs, the PostToolUse hook): warns when a write leaves an always-loaded file over its budget.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  CORE="$BATS_TEST_DIRNAME/../../.local/bin/agent-core"
  DIR="$BATS_TEST_TMPDIR/proj/memory"
  mkdir -p "$DIR"
  IDX="$DIR/MEMORY.md"
  export CONTEXT_BUDGET_GLOBAL_FILE="$BATS_TEST_TMPDIR/home/.claude/CLAUDE.md"
  mkdir -p "${CONTEXT_BUDGET_GLOBAL_FILE%/*}"
  # the restated-instruction check reads the live corpus unless a test serves its own
  export SKILL_DRIFT_BIN="$BATS_TEST_TMPDIR/no-skill-drift"
  GLOBAL_MAX="$(sed -n 's/^CONTEXT_BUDGET_GLOBAL=//p' "$BATS_TEST_DIRNAME/../../.config/context-budget/budget.conf")"
}

fill() { head -c "$2" /dev/zero | tr '\0' x > "$1"; }

payload() { printf '{"tool_name":"Edit","tool_input":{"file_path":"%s","new_string":"x"}}' "$1"; }

@test "a MEMORY.md outside a memory dir and other files have no size budget" {
  fill "$BATS_TEST_TMPDIR/MEMORY.md" 30000
  run "$CORE" context-guard <<< "$(payload "$BATS_TEST_TMPDIR/MEMORY.md")"
  assert_success
  fill "$BATS_TEST_TMPDIR/other.md" 30000
  run "$CORE" context-guard <<< "$(payload "$BATS_TEST_TMPDIR/other.md")"
  assert_success
}

@test "a memory index over 8 KB warns; at 8 KB it passes" {
  fill "$IDX" 8193
  run "$CORE" context-guard <<< "$(payload "$IDX")"
  assert_failure 2
  assert_output --partial "memory index MEMORY.md"
  assert_output --partial "> 8192"
  fill "$IDX" 8192
  run "$CORE" context-guard <<< "$(payload "$IDX")"
  assert_success
  assert_output ""
}

@test "the global CLAUDE.md over its budget warns" {
  fill "$CONTEXT_BUDGET_GLOBAL_FILE" "$((GLOBAL_MAX + 1))"
  run "$CORE" context-guard <<< "$(payload "$CONTEXT_BUDGET_GLOBAL_FILE")"
  assert_failure 2
  assert_output --partial "global CLAUDE.md"
  assert_output --partial "> $GLOBAL_MAX"
}

@test "the global CLAUDE.md at its budget passes, line length is not checked there" {
  fill "$CONTEXT_BUDGET_GLOBAL_FILE" "$GLOBAL_MAX"
  run "$CORE" context-guard <<< "$(payload "$CONTEXT_BUDGET_GLOBAL_FILE")"
  assert_success
  assert_output ""
}

@test "a repo root CLAUDE.md or AGENTS.md over 12 KB warns" {
  repo="$BATS_TEST_TMPDIR/repo"
  git init -q "$repo"
  fill "$repo/CLAUDE.md" 12289
  run "$CORE" context-guard <<< "$(payload "$repo/CLAUDE.md")"
  assert_failure 2
  assert_output --partial "repo root CLAUDE.md"
  fill "$repo/AGENTS.md" 12289
  run "$CORE" context-guard <<< "$(payload "$repo/AGENTS.md")"
  assert_failure 2
}

@test "a CLAUDE.md below a repo root is not a root file and passes" {
  repo="$BATS_TEST_TMPDIR/repo"
  git init -q "$repo"
  mkdir -p "$repo/sub"
  fill "$repo/sub/CLAUDE.md" 30000
  run "$CORE" context-guard <<< "$(payload "$repo/sub/CLAUDE.md")"
  assert_success
}

# --- restated instructions: a line the edit wrote that another home already holds --------------------

dups_fixture() {
  RULE='Never push to a branch that another session has open, because the second push silently reverts the first and nobody sees it.'
  export SKILL_DRIFT_BIN="$BATS_TEST_DIRNAME/../../.local/bin/skill-drift"
  export HOME="$BATS_TEST_TMPDIR/home" CLAUDE_MD="$BATS_TEST_TMPDIR/home/global.md" CLAUDE_SKILLS="$BATS_TEST_TMPDIR/home/skills"
  export AGENTCTL_CONF="$BATS_TEST_TMPDIR/home/conf"
  mkdir -p "$HOME/.agent/lessons" "$AGENTCTL_CONF" "$CLAUDE_SKILLS"
  printf '{"kinds": [{"kind": "global", "rank": 6, "globs": []}, {"kind": "lessons", "rank": 2, "globs": ["*/.agent/lessons/*"]}, {"kind": "memory", "rank": 1, "globs": ["*/memory/*"]}]}\n' > "$AGENTCTL_CONF/instruction-homes.json"
  printf '# global\n%s\n' "$RULE" > "$CLAUDE_MD"
  LESSON="$HOME/.agent/lessons/p.md"
  MEM="$HOME/proj/memory/m.md"
  mkdir -p "${MEM%/*}"
  export DRIFT_DOCS="$CLAUDE_MD
$LESSON
$MEM"
}

write_payload() { jq -nc --arg p "$1" --arg c "$2" '{tool_name: "Write", tool_input: {file_path: $p, content: $c}}'; }

@test "a lesson that restates the global rule warns with both homes and the winner" {
  dups_fixture
  printf '# lessons\n%s\n' "$RULE" > "$LESSON"
  run "$CORE" context-guard <<< "$(write_payload "$LESSON" "$RULE")"
  assert_failure 2
  assert_output --partial 'restates an instruction another home already holds'
  assert_output --partial 'lessons line 2 restates global'
  assert_output --partial 'winner: global'
}

@test "negative control: with the copy gone, or when the edit did not write the line, it passes silently" {
  dups_fixture
  printf '# lessons\n%s\n' 'A different lesson about dashboards: render every tile from the cached snapshot, since the live query times out on a cold cluster.' > "$LESSON"
  run "$CORE" context-guard <<< "$(write_payload "$LESSON" "$(cat "$LESSON")")"
  assert_success
  assert_output ""
  # the pair exists in the file, but this edit wrote another line: the guard stays out of it
  printf '# lessons\n%s\nSecond line.\n' "$RULE" > "$LESSON"
  run "$CORE" context-guard <<< "$(jq -nc --arg p "$LESSON" '{tool_name: "Edit", tool_input: {file_path: $p, old_string: "Second line.", new_string: "Third line."}}')"
  assert_success
  assert_output ""
}

@test "a memory file and an Edit's new_string are checked too; a size warning and a dup warning ride one message" {
  dups_fixture
  printf '# m\n%s\n' "$RULE" > "$MEM"
  run "$CORE" context-guard <<< "$(jq -nc --arg p "$MEM" --arg n "$RULE" '{tool_name: "Edit", tool_input: {file_path: $p, old_string: "x", new_string: $n}}')"
  assert_failure 2
  assert_output --partial 'memory line 2 restates global'
  mkdir -p "$HOME/.claude"
  mv "$CLAUDE_MD" "$HOME/.claude/CLAUDE.md"
  export CLAUDE_MD="$HOME/.claude/CLAUDE.md" CONTEXT_BUDGET_GLOBAL_FILE="$HOME/.claude/CLAUDE.md"
  export DRIFT_DOCS="$CLAUDE_MD
$LESSON
$MEM"
  head -c "$((GLOBAL_MAX + 1))" /dev/zero | tr '\0' x >> "$CLAUDE_MD"
  run "$CORE" context-guard <<< "$(write_payload "$CLAUDE_MD" "$RULE")"
  assert_failure 2
  assert_output --partial 'is over budget'
  assert_output --partial 'restates an instruction'
}

@test "every dups corpus kind is checked: a dotfiles doc, a rules file, an anchor, an agentctl role (ar-6519)" {
  dups_fixture
  for f in "$HOME/.dotfiles/docs/operations/a.md" "$HOME/.dotfiles/.claude/rules/r.md" \
    "$HOME/.agent/anchors/p.md" "$HOME/.config/agentctl/roles/w.role"; do
    mkdir -p "${f%/*}"
    printf '# a\n%s\n' "$RULE" > "$f"
    export DRIFT_DOCS="$CLAUDE_MD
$f"
    run "$CORE" context-guard <<< "$(write_payload "$f" "$RULE")"
    assert_failure 2
    assert_output --partial 'restates global'
  done
}

@test "negative control: a doc in another repo is no corpus file, so the guard skips it without a scan" {
  dups_fixture
  DOC="$HOME/code/app/docs/a.md"
  mkdir -p "${DOC%/*}"
  printf '# a\n%s\n' "$RULE" > "$DOC"
  export DRIFT_DOCS="$CLAUDE_MD
$DOC"
  run "$CORE" context-guard <<< "$(write_payload "$DOC" "$RULE")"
  assert_success
  assert_output ""
}

@test "no scorer, or a scorer that cannot run, never blocks a write" {
  dups_fixture
  printf '# lessons\n%s\n' "$RULE" > "$LESSON"
  SKILL_DRIFT_BIN="$BATS_TEST_TMPDIR/missing" run "$CORE" context-guard <<< "$(write_payload "$LESSON" "$RULE")"
  assert_success
  rm "$AGENTCTL_CONF/instruction-homes.json"
  run "$CORE" context-guard <<< "$(write_payload "$LESSON" "$RULE")"
  assert_success
}
