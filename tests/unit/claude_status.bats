#!/usr/bin/env bats
# claude-status (the fleet crate's front, .local/src/fleet/src/claude_status.rs) generates the tmux
# status-left string: the !n / ~n / checkmark-n / dot-n counts that tell you at a glance which agent
# windows need you. It classifies nothing from pane text: `!n` is Home's Needs you count
# (`$QUESTIONS_NEEDS needs_headline`, hub-figure, stubbed here by a number in a file), `~n` and the
# check count `agent-panel list`'s live glyphs, so every branch is drivable from a canned list.
#
# This is the surface where a wrong answer is worst: a missed `!` means an agent sat blocked
# on a question while the status bar said everything was fine.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  printf '#!/bin/sh\n[ "$1" = needs_headline ] && cat "$NOTES_FIXTURE/questions.count" 2>/dev/null || echo 0\n' > "$NOTES_FIXTURE/needs"
  chmod +x "$NOTES_FIXTURE/needs"
  export QUESTIONS_NEEDS="$NOTES_FIXTURE/needs"
}

# get_session_status <session>: the --session verb, the status of one session
get_session_status() { "$STATUS_BIN" --session "$1"; }
# get_short_name <session>: --format with no agents and no questions prints the short name alone
get_short_name() { "$STATUS_BIN" --format "$1"; }
# project_glyphs: the status-left run, which projects each window's glyph first
project_glyphs() { "$STATUS_BIN" >/dev/null; }

# agent <server> <session> <idx> <glyph> -- one live agent in the fake list
agent() {
  printf '%s/%s:%s\t%s\tproj\tsummary\n' "$1" "$2" "$3" "$4" >> "$NOTES_FIXTURE/agent-panel.list"
}
# questions <n> -- what hub-figure needs_headline prints: Home's Needs you count, or ? when unread
questions() { echo "$1" > "$NOTES_FIXTURE/questions.count"; }

# ── no agents ────────────────────────────────────────────────────────────────

@test "an empty agent list yields an empty status, not a stray glyph" {
  run get_session_status ""
  assert_success
  assert_output ''
}

@test "agent-panel failing yields an empty status" {
  printf '#!/bin/sh\nexit 1\n' > "$SANDBOX/bin/agent-panel"
  run get_session_status work
  assert_success
  assert_output ''
}

# ── attention: the branch that matters most ──────────────────────────────────

@test "the questions the panel counts show as !n, with no agent in the session at all" {
  questions 3
  run get_session_status work
  assert_output '!3'
  grep -qx 'agent-panel list' "$NOTES_FIXTURE/calls.log"
}

@test "attention wins over working and idle: a pending ask on a busy or idle pane still counts" {
  agent hub work 0 '~'
  agent hub work 1 '✓'
  questions 1
  run get_session_status work
  assert_output '!1'
}

@test "a count that could not be read is !?, never none (dashboards rule 6)" {
  agent hub work 0 '~'
  questions '?'
  run get_session_status work
  assert_output '!?'
}

@test "the number is Home's Needs you count, not the agents': held asks with no live session count" {
  agent hub work 0 '✓'
  questions 30
  run get_session_status work
  assert_output '!30'
  run get_session_status ""
  assert_output '!30'
}

@test "no questions: a prompt glyph alone does not make a !, the panel count is the only source" {
  agent hub work 0 '!'
  questions 0
  run get_session_status work
  assert_output '·1'
}

@test "a Needs you reader that prints nothing is !?, one that prints junk counts as none" {
  agent hub work 0 '~'
  printf '#!/bin/sh\nexit 1\n' > "$QUESTIONS_NEEDS"
  run get_session_status work
  assert_output '!?'
  printf '#!/bin/sh\necho oops\n' > "$QUESTIONS_NEEDS"
  run get_session_status work
  assert_output '~1'
}

# ── working / idle ───────────────────────────────────────────────────────────

@test "a busy glyph counts as working" {
  agent hub work 0 '~'
  run get_session_status work
  assert_output '~1'
}

@test "an idle agent counts as idle" {
  agent hub work 0 '✓'
  run get_session_status work
  assert_output '✓1'
}

@test "working outranks idle when both are present" {
  agent hub work 0 '~'
  agent hub work 1 '✓'
  run get_session_status work
  assert_output '~1'
}

@test "a state document a pass behind cannot keep an answered session in the count" {
  export FLEET_STATE_FILE="$NOTES_FIXTURE/state.json" XDG_STATE_HOME="$NOTES_FIXTURE/xdg"
  mkdir -p "$XDG_STATE_HOME/fleet"
  printf '{"generated_epoch":%s,"unreadable":[],"sessions":[{"target":"hub/work:0","bucket":"NEEDS"}]}\n' "$(date +%s)" |
    tee "$FLEET_STATE_FILE" > "$XDG_STATE_HOME/fleet/state.json"
  agent hub work 0 '✓'
  run get_session_status work
  assert_output '✓1'
}

@test "an unknown glyph shows the bare count, not a check" {
  agent hub work 0 '?'
  run get_session_status work
  assert_output '·1'
}

# ── session and server scoping ───────────────────────────────────────────────

@test "status is scoped to the requested session" {
  agent hub alpha 0 '✓'
  agent hub beta  0 '~'
  run get_session_status alpha
  assert_output '✓1'
  run get_session_status beta
  assert_output '~1'
}

@test "a session name that prefixes another is not matched" {
  agent hub work-2 0 '~'
  run get_session_status work
  assert_output ''
}

@test "an empty target session counts every agent" {
  agent hub alpha 0 '~'
  agent hub beta  1 '~'
  run get_session_status ""
  assert_output '~2'
}

@test "only agents on this tmux server count" {
  export STUB_SOCKET=/tmp/tmux-1000/hub
  agent hub  work 0 '~'
  agent lab  work 0 '~'
  agent lab  work 1 '~'
  run get_session_status work
  assert_output '~1'
}

@test "another server's same-named session does not leak" {
  export STUB_SOCKET=/tmp/tmux-1000/hub
  agent hub work 0 '✓'
  agent lab work 0 '~'
  run get_session_status work
  assert_output '✓1'
}

# -- project_glyphs: each window's own glyph, for the window list --

# windows <session:index...>: windows tmux lists, none carrying a glyph yet.
windows() { printf '%s\t\n' "$@" >> "$NOTES_FIXTURE/tmux.agent_glyphs"; }
# glyph_calls: the set-option calls project_glyphs made, one per line.
glyph_calls() { grep -o 'set-option -wq[u]* -t =[^ ]* @agent_glyph[^;]*' "$NOTES_FIXTURE/calls.log" | sed 's/ *$//'; }

@test "each agent's glyph lands on its own window, other servers' rows are skipped" {
  export STUB_SOCKET=/tmp/tmux-1000/hub
  agent hub work 0 '~'
  agent hub work 1 '✓'
  agent hub play 2 '!'
  agent lab work 3 '~'
  windows work:0 work:1 play:2 work:3
  project_glyphs
  run glyph_calls
  assert_line 'set-option -wq -t =work:0 @agent_glyph ~'
  assert_line 'set-option -wq -t =work:1 @agent_glyph ✓'
  assert_line 'set-option -wq -t =play:2 @agent_glyph !'
  refute_line --partial 'work:3'
}

@test "a row for a window tmux does not list writes nothing, so it cannot cut the others' list short" {
  agent hub work 0 '~'
  agent hub work 9 '!'
  agent hub gone 0 '~'
  windows work:0
  project_glyphs
  run glyph_calls
  assert_output 'set-option -wq -t =work:0 @agent_glyph ~'
}

@test "no tmux write when every window already shows its glyph" {
  agent hub work 0 '~'
  printf 'work:0\t~\nwork:1\t\n' > "$NOTES_FIXTURE/tmux.agent_glyphs"
  project_glyphs
  run glyph_calls
  assert_output ''
}

@test "a window whose agent left loses its glyph, a changed one is rewritten" {
  agent hub work 0 '✓'
  printf 'work:0\t~\nwork:1\t✓\nwork:2\t\n' > "$NOTES_FIXTURE/tmux.agent_glyphs"
  project_glyphs
  run glyph_calls
  assert_line 'set-option -wq -t =work:0 @agent_glyph ✓'
  assert_line 'set-option -wqu -t =work:1 @agent_glyph'
  refute_line --partial 'work:2'
}

@test "two agents in one window show the one that matters most: ! over ~ over the check" {
  agent hub work 0 '✓'
  agent hub work 0 '!'
  agent hub work 0 '~'
  agent hub work 1 '✓'
  agent hub work 1 '~'
  windows work:0 work:1
  project_glyphs
  run glyph_calls
  assert_line 'set-option -wq -t =work:0 @agent_glyph !'
  assert_line 'set-option -wq -t =work:1 @agent_glyph ~'
}

@test "the status-left run projects the glyphs, and a failed agent-panel clears nothing" {
  agent hub work 0 '~'
  printf 'work:0\t\nwork:1\t✓\n' > "$NOTES_FIXTURE/tmux.agent_glyphs"
  run "$STATUS_BIN"
  run glyph_calls
  assert_line 'set-option -wq -t =work:0 @agent_glyph ~'
  assert_line 'set-option -wqu -t =work:1 @agent_glyph'
  : > "$NOTES_FIXTURE/calls.log"
  printf '#!/bin/sh\nexit 1\n' > "$SANDBOX/bin/agent-panel"
  run "$STATUS_BIN"
  run glyph_calls
  assert_output ''
}

# ── get_short_name ───────────────────────────────────────────────────────────

@test "get_short_name maps the known sessions" {
  run get_short_name dotfiles;  assert_output 'dot'
  run get_short_name platform;  assert_output 'plt'
  run get_short_name hub;       assert_output 'hub'
  run get_short_name network;   assert_output 'net'
}

@test "get_short_name truncates an unknown session to three characters" {
  run get_short_name somethinglong
  assert_output 'som'
}

@test "get_short_name tolerates a short session name" {
  run get_short_name ab
  assert_output 'ab'
}

@test "get_short_name tolerates an empty session name" {
  run get_short_name ""
  assert_success
  assert_output ''
}

@test "--current labels the session tmux is in" {
  agent hub dotfiles 0 '~'
  echo dotfiles > "$NOTES_FIXTURE/tmux.session"
  run "$STATUS_BIN" --current
  assert_success
  assert_output 'dot~1'
}

@test "--help prints the usage" {
  run "$STATUS_BIN" --help
  assert_success
  assert_output --partial 'claude-status'
}
