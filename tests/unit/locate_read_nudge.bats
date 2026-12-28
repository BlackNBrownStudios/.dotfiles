#!/usr/bin/env bats
# locate-read-nudge.py: a ranged read near a hit an earlier numbered grep printed gets one line of
# context naming rgs; a read of lines an earlier read printed, with no write between, gets one naming
# that call; any other read gets nothing. The tests are tool_calls.locate_pair and reread_pair.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  HOOK="$BATS_TEST_DIRNAME/../../.claude/hooks/locate-read-nudge.py"
  D="$BATS_TEST_TMPDIR"
  T="$D/t.jsonl"
  F="$D/src.py"
  export SETTINGS_REGISTRY="$BATS_TEST_DIRNAME/../fixtures/settings/settings.json" SETTINGS_OVERRIDES="$D/overrides"
  : > "$T"
  R30="{\"file_path\":\"$F\",\"offset\":30,\"limit\":30}"
  P=/srv/proj/src.py  # a re-read never counts under /tmp, where BATS_TEST_TMPDIR can be
  P30="{\"file_path\":\"$P\",\"offset\":30,\"limit\":30}"
}

# sed ID A,B [FILE]: a Bash sed -n of lines A..B of FILE (default $P), in response ID's own MID
sed_n() { jq -nc --arg c "sed -n ${2}p ${3:-$P}" '{command:$c}'; }

# call MID ID NAME INPUT: an assistant line carrying one tool_use (calls with one MID are one response)
call() {
  jq -nc --arg m "$1" --arg id "$2" --arg n "$3" --argjson i "$4" --arg d "$D" \
    '{type:"assistant", cwd:$d, message:{id:$m, content:[{type:"tool_use", id:$id, name:$n, input:$i}]}}' >> "$T"
}

# result ID TEXT: the user line carrying that call's tool_result
result() {
  jq -nc --arg id "$1" --arg t "$2" '{type:"user", message:{content:[{type:"tool_result", tool_use_id:$id, content:$t}]}}' >> "$T"
}

# grep_hit MID: a numbered rg in response MID that printed line 42 of $F
grep_hit() {
  call "$1" g1 Bash "$(jq -nc --arg c "rg -n foo $F" '{command:$c}')"
  result g1 "42:foo = 1"
}

# nudge ID NAME INPUT: what the hook adds for call ID, which the transcript already holds
nudge() {
  jq -nc --arg t "$T" --arg id "$1" --arg n "$2" --argjson i "$3" --arg d "$D" \
    '{hook_event_name:"PostToolUse", transcript_path:$t, tool_use_id:$id, tool_name:$n, tool_input:$i, cwd:$d}' \
    | python3 "$HOOK" | jq -r '.hookSpecificOutput.additionalContext // empty'
}

@test "a Read or a sed -n range within 40 lines of an earlier numbered hit gets the rgs nudge" {
  grep_hit m1
  call m2 r1 Read "$R30"
  call m3 r2 Bash "$(jq -nc --arg c "sed -n 20,70p $F" '{command:$c}')"
  run nudge r1 Read "$R30"
  assert_output --partial 'locate-read-nudge: '
  assert_output --partial 'rgs <pattern> <dir or file>'
  run nudge r2 Bash "$(jq -nc --arg c "sed -n 20,70p $F" '{command:$c}')"
  assert_output --partial 'locate-read-nudge: '
}

@test "a Grep tool hit in content mode pairs too, and a raw U+2028 in a result does not hide it" {
  call m1 g1 Grep "{\"pattern\":\"foo\",\"path\":\"$F\",\"output_mode\":\"content\"}"
  result g1 "$(printf '42:foo = 1 \u2028 tail')"
  call m2 r1 Read "$R30"
  run nudge r1 Read "$R30"
  assert_output --partial 'locate-read-nudge: '
}

@test "negative control: a range far from the hit and a whole-file read get nothing" {
  grep_hit m1
  call m2 r1 Read "{\"file_path\":\"$F\",\"offset\":200,\"limit\":20}"
  run nudge r1 Read "{\"file_path\":\"$F\",\"offset\":200,\"limit\":20}"
  assert_output ''
  : > "$T"
  grep_hit m1
  call m2 r2 Read "{\"file_path\":\"$F\"}"
  run nudge r2 Read "{\"file_path\":\"$F\"}"
  assert_output ''
}

@test "a sed -n of lines an earlier Read printed gets the re-read nudge naming that Read and its lines" {
  call m1 r1 Read "$P30"
  result r1 code
  call m2 s1 Bash "$(sed_n s1 40,70)"
  run nudge s1 Bash "$(sed_n s1 40,70)"
  assert_output --partial 'locate-read-nudge: an earlier Read of lines 30-59 of /srv/proj/src.py'
  refute_output --partial 'rgs'
}

@test "a Read of lines an earlier sed -n printed names the sed, and a whole-file Read after a slice is a re-read" {
  call m1 s1 Bash "$(sed_n s1 1,40)"
  call m2 r1 Read "$P30"
  call m3 r2 Read "{\"file_path\":\"$P\"}"
  run nudge r1 Read "$P30"
  assert_output --partial 'an earlier sed -n of lines 1-40 of /srv/proj/src.py'
  run nudge r2 Read "{\"file_path\":\"$P\"}"
  assert_output --partial 'locate-read-nudge: an earlier '
}

@test "negative control: an Edit or a Write to the file between the two reads is no re-read" {
  call m1 r1 Read "$P30"
  call m2 e1 Edit "{\"file_path\":\"$P\",\"old_string\":\"a\",\"new_string\":\"b\"}"
  call m3 s1 Bash "$(sed_n s1 40,70)"
  call m4 r2 Read "$P30"
  call m5 w1 Write "{\"file_path\":\"$P\",\"content\":\"x\"}"
  call m6 r3 Read "$P30"
  run nudge s1 Bash "$(sed_n s1 40,70)"
  assert_output ''
  run nudge r3 Read "$P30"
  assert_output ''
  run nudge r2 Read "$P30"  # s1 printed 40-70 after the Edit, and r2 reads 30-59 again
  assert_output --partial 'an earlier sed -n of lines 40-70'
}

@test "negative control: another file, lines no call printed, one shared page boundary, a failed read and /tmp are no re-read" {
  call m1 r1 Read "$P30"
  call m2 s1 Bash "$(sed_n s1 30,59 /srv/proj/other.py)"
  call m3 s2 Bash "$(sed_n s2 60,90)"
  call m4 s3 Bash "$(sed_n s3 90,120)"
  call m5 s4 Bash "$(sed_n s4 200,210)"
  jq -nc --arg id s4 '{type:"user", message:{content:[{type:"tool_result", tool_use_id:$id, is_error:true, content:"Exit code 1"}]}}' >> "$T"
  call m6 s5 Bash "$(sed_n s5 200,210)"
  call m7 t1 Bash "$(sed_n t1 1,9 /tmp/x.py)"
  call m8 t2 Bash "$(sed_n t2 1,9 /tmp/x.py)"
  for c in "s1 30,59 /srv/proj/other.py" "s2 60,90" "s3 90,120" "s5 200,210" "t2 1,9 /tmp/x.py"; do
    set -- $c
    run nudge "$1" Bash "$(sed_n "$@")"
    assert_output ''
  done
}

@test "negative control: a grep that prints no line numbers is no pair" {
  call m1 g1 Bash "$(jq -nc --arg c "rg foo $F" '{command:$c}')"
  result g1 "foo = 1"
  call m2 r1 Read "$R30"
  run nudge r1 Read "$R30"
  assert_output ''
}

@test "negative control: a grep in the same response as the read is no pair" {
  grep_hit m1
  call m1 r1 Read "$R30"
  run nudge r1 Read "$R30"
  assert_output ''
}

@test "negative control: a write to the file between the grep and the read is no pair" {
  grep_hit m1
  call m2 e1 Edit "{\"file_path\":\"$F\",\"old_string\":\"a\",\"new_string\":\"b\"}"
  call m3 r1 Read "$R30"
  run nudge r1 Read "$R30"
  assert_output ''
}

@test "off prints nothing; a bad payload fails open" {
  grep_hit m1
  call m2 r1 Read "$R30"
  printf 'hook.locate-read-nudge.MODE|off||\n' > "$SETTINGS_OVERRIDES"
  run nudge r1 Read "$R30"
  assert_output ''
  run bash -c "echo 'not json' | python3 '$HOOK'"
  assert_success
  assert_output ''
}

# sub_nudge ID INPUT AGENT: the hook's output for a subagent's Read: transcript_path names the main
# session's file (empty here), and the calls are in subagents/agent-AGENT.jsonl beside it
sub_nudge() {
  jq -nc --arg t "$D/main.jsonl" --arg id "$1" --argjson i "$2" --arg a "$3" --arg d "$D" \
    '{hook_event_name:"PostToolUse", transcript_path:$t, agent_id:$a, tool_use_id:$id, tool_name:"Read", tool_input:$i, cwd:$d}' \
    | python3 "$HOOK" | jq -r '.hookSpecificOutput.additionalContext // empty'
}

@test "a subagent's pair is read from its own transcript, not the main session's" {
  : > "$D/main.jsonl"
  mkdir -p "$D/main/subagents"
  T="$D/main/subagents/agent-a1.jsonl"
  grep_hit m1
  call m2 r1 Read "$R30"
  run sub_nudge r1 "$R30" a1
  assert_output --partial 'locate-read-nudge: '
}

@test "negative control: a subagent with no transcript of its own gets nothing, not the main session's pair" {
  grep_hit m1
  call m2 r1 Read "$R30"
  cp "$T" "$D/main.jsonl"
  run sub_nudge r1 "$R30" a2
  assert_success
  assert_output ''
}
