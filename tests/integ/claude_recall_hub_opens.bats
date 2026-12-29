#!/usr/bin/env bats
# claude-recall tool-calls hub opens: a work session (hand or dispatched) that read a compiled
# knowledge page or ran its show verb counts once in hub_open_sessions, out of work_sessions (the
# fleet-bench KPI hub_open_share). Negative controls: a search, a grep for the verb's words and a
# failed show are no open, a subagent's read is no work session, and a session with no reply in the window is none.
# Each session has its own message ids: claude-recall counts a reply id once across files.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  RECALL="$BATS_TEST_DIRNAME/../../.local/bin/claude-recall"
  D="$BATS_TEST_TMPDIR"
  mkdir -p "$D/projects/p/s6/subagents"
  export CLAUDE_TRANSCRIPTS="$D/projects"
  cwd='"cwd":"/home/u/proj"'
  P() { echo "{\"type\":\"user\",$cwd,\"timestamp\":\"$1T10:00:00Z\",\"message\":{\"content\":\"$2\"}}"; }
  A() { echo "{\"type\":\"assistant\",$cwd,\"timestamp\":\"$1T10:$3:00Z\",\"message\":{\"id\":\"$2\",\"usage\":{\"input_tokens\":0,\"cache_creation_input_tokens\":0,\"cache_read_input_tokens\":10,\"output_tokens\":1},\"content\":[$4]}}"; }
  R() { echo "{\"type\":\"user\",$cwd,\"timestamp\":\"$1T10:00:00Z\",\"message\":{\"content\":[{\"type\":\"tool_result\",\"tool_use_id\":\"$2\",\"is_error\":$3,\"content\":\"x\"}]}}"; }
  B() { echo "{\"type\":\"tool_use\",\"id\":\"$1\",\"name\":\"Bash\",\"input\":{\"command\":\"$2\"}}"; }
  T() { echo "{\"type\":\"tool_use\",\"id\":\"$1\",\"name\":\"Read\",\"input\":{\"file_path\":\"$2\"}}"; }
  day=2026-10-20
  page="$HOME/.notes/knowledge/core/ops/ci.md"
  # opens by a Read of the page, twice: one session
  { P $day 'fix ci'; A $day a1 01 "$(T t1 "$page")"; R $day t1 false; A $day a2 02 "$(T t2 "$page")"; R $day t2 false; A $day a3 03 ''; } > "$D/projects/p/s1.jsonl"
  # opens by the show verb, chained after a cd
  { P $day 'look up the queue'; A $day b1 01 "$(B t1 'cd /tmp && kblab knowledge show core/agents/queue-and-dispatch')"; R $day t1 false; A $day b2 02 ''; } > "$D/projects/p/s2.jsonl"
  # a search, a failed show, a read of another note and a grep for the verb's words: no open
  { P $day 'search'; A $day c1 01 "$(B t1 'kblab knowledge search queue')"; R $day t1 false
    A $day c2 02 "$(B t2 'kblab knowledge show core/nowhere')"; R $day t2 true
    A $day c3 03 "$(T t3 "$HOME/.notes/lab/x.md")"; R $day t3 false
    A $day c4 04 "$(B t4 "rg -n 'kblab knowledge show' docs")"; R $day t4 false; A $day c5 05 ''; } > "$D/projects/p/s3.jsonl"
  # a subagent that reads a page is not a work session
  { P $day 'brief'; A $day d1 01 "$(T t1 "$page")"; R $day t1 false; A $day d2 02 ''; } > "$D/projects/p/s6/subagents/agent-a.jsonl"
}

out() { "$RECALL" tool-calls --since 2026-10-01 --top 0 --json "$@"; }

@test "a work session that opens a hub page counts once, of every work session" {
  run jq -c '[.buckets.all.work_sessions, .buckets.all.hub_open_sessions, .buckets["kind:subagent"].work_sessions // 0]' <<<"$(out)"
  assert_output '[3,2,0]'
}

@test "negative control: a session whose replies are all before the window is no work session" {
  run jq -c '[.buckets.all.work_sessions // 0, .buckets.all.hub_open_sessions // 0]' <<<"$(out --since 2026-10-21)"
  assert_output '[0,0]'
}
