#!/usr/bin/env bats
# .config/agent-panel/typed-prefixes.conf is the one table of prompts the fleet types into a session
# as if the human had. A writer whose text the table misses reads as the human typing: the session
# is held open for the human keep (agent-panel) and its asks are settled by the fleet's own prompt
# (agent-ask settle-session, the 2026-11-16 /wind-down incident). agent-core's cargo test (prefixes.rs)
# holds the Rust reader to the same golden; this file holds claude-recall to it and the writers to the table.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/tool_text'
  sandbox_init basic
  TYPED_PREFIXES="$REPO_ROOT/.config/agent-panel/typed-prefixes.conf"
}

# agent-ask typed --fleet|--harness <text>: rc 0 for text that table says is not the human, 1 for the human,
# 2 for a table with no entries. Each reads its own table, so a text in the wrong one fails.
fleet_typed() { agent-ask typed --fleet "$1"; }
harness_text() { agent-ask typed --harness "$1"; }

# The literal text each writer types, up to its first expansion: one line per text.
writer_texts() {
  local b="$REPO_ROOT/.local/bin" l="$REPO_ROOT/.local/lib" shep="$REPO_ROOT/.local/src/fleet/src/shepherd" fd
  fd="$(tool_file fleet-dispatch)"; cat "$REPO_ROOT/.local/src/fleet-dispatch/validate.sh" >> "$fd"   # the entry, its libs and validate.sh: the whole text
  sed -n 's/^: "${RESTORE_PROMPT:=\([^$%]*\).*/\1/p' "$fd"
  sed -n 's/.*\(This is agent-queue item \)\$.*/\1/p' "$fd" | sort -u
  sed -n 's/^const CLOSE_[A-Z]*: &str = "\(\/wind-down[^"]*\)";/\1/p' "$shep/close.rs"   # fleet-shepherd's close, in Rust
  sed -n 's/^const NUDGE: &str = "\(Shepherd nudge:\) ";/\1/p' "$shep/say.rs"   # and its say
  sed -n 's/.*"\(Canary eval\) \\(\.id).*/\1/p' "$(tool_file fleet-triage)" | sort -u   # fleet-triage canary_brief, both forms
  sed -n 's/.*format!("\(Answer to ask \){.*/\1/p' "$REPO_ROOT/.local/src/fleet/src/ask/deliver.rs" "$REPO_ROOT/.local/src/fleet/src/ask/reopen.rs" | sort -u   # agent-ask's deliver and reopen, in Rust
  sed -n 's/.*format!("\(This session was [a-z]*\) .*/\1/p' "$REPO_ROOT/.local/src/fleet/src/acct/park/text.rs"   # claude-acct's park and move text, in Rust
}

every_writer_typed() {
  local t n=0
  while IFS= read -r t; do
    n=$((n + 1))
    fleet_typed "$t" || { echo "no line of $TYPED_PREFIXES starts: $t"; return 1; }
  done < <(writer_texts)
  # restore, brief, wind-down, nudge, canary, answer, parked, moved: a writer that moved its text drops out here
  [ "$n" -ge 8 ] || { echo "found $n writer texts, want 8"; return 1; }
}

@test "claude-recall agrees with the shared golden" {
  local want p
  run python3 -I - "$REPO_ROOT/.local/src/claude-recall" "$REPO_ROOT/tests/fixtures/typed-prompts.tsv" <<'EOF'
import sys
sys.path.insert(0, sys.argv[1])
from claude_recall import classify as mod
for ln in open(sys.argv[2], encoding="utf-8"):
    ln = ln.rstrip("\n")
    if ln and not ln.startswith("#"):
        want, p = ln.split("\t", 1)
        got = "fleet" if mod.fleet_typed(p.replace("\\n", "\n")) else "human"
        if got != want:
            print(f"claude-recall: want {want}, got {got}: {p}")
EOF
  assert_success
  assert_output ''
}

@test "every writer types a text the table calls fleet-typed" {
  run every_writer_typed
  assert_success
  # Negative control: a table missing the answer line misses agent-ask's writer.
  grep -v '^task Answer to ask$' "$TYPED_PREFIXES" > "$SANDBOX/typed.conf"
  TYPED_PREFIXES="$SANDBOX/typed.conf" run every_writer_typed
  assert_failure
  assert_output --partial 'starts: Answer to ask'
}

@test "a missing table says so with its own status, neither fleet-typed nor the human" {
  TYPED_PREFIXES="$SANDBOX/none.conf" run -2 fleet_typed "/wind-down"
  assert_failure
  assert_output --partial 'typed-prefixes: no entries'
}

@test "harness_text knows every notice the harness submits as a prompt, and not the human" {
  # Each opened a prompt that settle-session took as the human (ar-3487: JC28Rf, PaIYoy).
  local p
  for p in '[Cross-session idle notice] "dotfiles-0b", which you asked to be notified about, is idle now' \
    '[Cross-session delivery notice] Your message to another session was held' \
    '<agent-message from="acc2396b552cd67b1"> Heads-up from the fixer' \
    '<task-notification> <task-id>x</task-id>' \
    '  [SYSTEM NOTIFICATION - NOT USER INPUT] This is an automated background-task event'; do
    harness_text "$p" || { echo "not harness text: $p"; return 1; }
  done
  # Negative control: replies the human types, one that names the notice mid-sentence included.
  for p in 'a' 'yes, arm it' 'why did the [Cross-session idle notice] cancel it?' 'Caveat: only if CI is green'; do
    run -1 harness_text "$p"
  done
  # The tables stay apart: a notice is not fleet-typed, and a fleet prompt is not harness text.
  run -1 fleet_typed '<task-notification> <task-id>x</task-id>'
  run -1 harness_text '/wind-down'
}

@test "a missing harness table says so with its own status" {
  HARNESS_PREFIXES="$SANDBOX/none.conf" run -2 harness_text "[Cross-session idle notice] x"
  assert_output --partial 'typed-prefixes: no entries'
}

# Each /wind-down form the shepherd types has its mode in the wind-down skill, or the session reads
# it as the human's own close (2026-11-24: a bare /wind-down closed a window told to keep watching).
shepherd_modes_in_skill() {
  local skill="$1" t n=0
  while IFS= read -r t; do
    n=$((n + 1))
    grep -qF "\`$t\`" "$skill" || { echo "wind-down skill names no mode for: $t"; return 1; }
  done < <(sed -n 's/^const CLOSE_[A-Z]*: &str = "\(\/wind-down[^"]*\)";/\1/p' "$REPO_ROOT/.local/src/fleet/src/shepherd/close.rs" | sort -u)
  [ "$n" -ge 2 ] || { echo "found $n typed wind-down forms, want 2"; return 1; }
}

@test "every wind-down form the shepherd types is a mode the wind-down skill names" {
  local skill="$REPO_ROOT/.claude/skills/memory/wind-down/SKILL.md"
  run shepherd_modes_in_skill "$skill"
  assert_success
  # Negative control: a skill without the quiet mode fails.
  sed 's|`/wind-down quiet`|wind-down|g' "$skill" > "$SANDBOX/skill.md"
  run shepherd_modes_in_skill "$SANDBOX/skill.md"
  assert_failure
  assert_output --partial 'no mode for: /wind-down quiet'
}
