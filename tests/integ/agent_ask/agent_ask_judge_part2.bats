#!/usr/bin/env bats
# A part of agent_ask_judge.bats (see its header), split off so no part of it nears the 175 s per-file ceiling (ar-10231).
# shard-seconds: 48 (the mean per-test JUnit seconds of the moved tests over main runs 50063425057 to 50224418853; tests/shard.sh reads it until main's table lists this file)

load 'common'

@test "a verdict naming an older ask on the same question joins it and cancels the new one" {
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  sandbox_runner_on ask-judge
  local first second third opts='done=I logged it in|later=not now'
  first="$(SETTINGS_OVERRIDES="$(judge_off)" CLAUDE_CODE_SESSION_ID=sid-a "$AGENT_ASK" post --project demo --options "$opts" 'log Codex in on razer?')"
  aged "$first" '-1 hour'
  fake_judge "$(score knowledge "" | jq -c --arg t "ask:$first" '.settled_by = $t')"
  run --separate-stderr env CLAUDE_CODE_SESSION_ID=sid-b "$AGENT_ASK" post --project other --options "$opts" 'sign Codex in on razer?'
  assert_success
  assert_output "$first"
  [[ "$stderr" == *"the same question is already ask $first"* ]]
  grep -q -- "- $first (demo): log Codex in on razer?" "$BATS_TEST_TMPDIR/judge.calls"
  run "$AGENT_ASK" show "$first"
  assert_line 'status: pending'; assert_line 'claude_session: sid-a'; assert_line 'claude_session: sid-b'
  second="$(grep -l 'sign Codex in' "$HOME"/.agent/asks/other/*.md)"
  grep -qx 'status: cancelled' "$second"
  grep -qx "closed_reason: joined $first: the same question" "$second"
  # sweep: a session that closed over its ask (reopen-on-answer) is reopened by the one it joined.
  third="$(SETTINGS_OVERRIDES="$(judge_off)" CLAUDE_CODE_SESSION_ID=sid-c "$AGENT_ASK" post --project third --options "$opts" 'codex login on razer?')"
  CLAUDE_CODE_SESSION_ID=sid-c "$AGENT_ASK" reopen-on-answer "$third" 2>/dev/null
  run "$AGENT_ASK" sweep third
  assert_line --regexp "^third	$third	joined $first	"
  run "$AGENT_ASK" show "$first"
  assert_line 'claude_session: sid-c'; assert_line 'reopen: sid-c'; assert_line 'resume: run: agent-ask reopen'
  # An ask with no session to move is not joined: nothing would get the answer.
  run --separate-stderr "$AGENT_ASK" post --project fifth --options "$opts" 'codex on razer, headless?'
  refute_output "$first"
  grep -qx 'status: pending' "$(ask_file "$output")"
  # Negative control: an ask that is no longer pending takes no one.
  "$AGENT_ASK" answer "$first" done 2>/dev/null
  run env CLAUDE_CODE_SESSION_ID=sid-d "$AGENT_ASK" post --project fourth --options "$opts" 'codex on razer again?'
  refute_output "$first"
  grep -qx 'status: pending' "$(ask_file "$output")"
}

# validate-settings-page-p10-94b9ecf7: a refused call (agentctl-run's EX_OFF) dropped the verdict the ask had.
@test "a switched-off judge keeps the verdict the ask had, and a sweep acts on no verdict" {
  fake_judge "$(score ship_deploy "" "landing is standing authorization")"
  local id; id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'open the PR?')"
  run "$AGENT_ASK" judge "$id"
  assert_success
  sandbox_runner_off ask-judge
  run --separate-stderr "$AGENT_ASK" judge "$id"
  assert_failure 75
  assert_equal "$stderr" "agent-ask: judge is off for $id (runner.ask-judge.ENABLED is not yes); its verdict stands (agentctl enable ask-judge)"
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: take-recommend'; assert_line 'status: pending'
  run "$AGENT_ASK" sweep demo
  assert_line --regexp "^demo	$id	yours	"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'; assert_line 'judge: take-recommend'
}

@test "judge records a free answer, and a reply with no verdict is an error verdict" {
  fake_judge "$(score engineering_design "the simpler one" "no product effect")"
  local id; id="$(post demo 'which way?')"
  "$AGENT_ASK" judge "$id"
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: answer:the simpler one'
  fake_judge 'not json'
  id="$(post demo 'again?')"
  run "$AGENT_ASK" judge "$id"
  assert_failure
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: error'
  assert_line 'judge_reason: the reply had no verdict: not json'
  assert_line --regexp '^judge_call: [0-9a-f]{12}$'
}

@test "judge derives the call from the score" {
  check() {
    fake_judge "$(score "$1")"
    local id; id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes --context "$1 is the case under test" "case $1?")"
    "$AGENT_ASK" judge "$id"
    run "$AGENT_ASK" show "$id"
    assert_line "judge: $2"
    assert_line "judge_rule: $3"
  }
  check knowledge human knowledge
  check external human external
  check taste human taste
  check unclear-ask human unclear-ask
  check not-reversible human reversible
  check not-grounded take-recommend ship_deploy
  check against-precedent human against-precedent
  check fleet-scope human fleet-scope
  check ci-capacity human ci-capacity
  check takes-away human takes-away
  check ship_deploy take-recommend ship_deploy
  check other take-recommend other
}

@test "judge: every human criterion beats the type, however safe the type looks" {
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  sandbox_runner_on ask-judge
  fake_judge "$(SCORE_TYPE=ship_deploy score external)"
  local id; id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'ship it?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  assert_line 'judge_rule: external'
  assert_line 'judge_type: ship_deploy'
  assert_line 'judge_evidence: q external'
  # negative control: the same score with external clear is answered
  fake_judge "$(score ship_deploy)"
  id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'land it?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: answered'
  assert_line 'judge_evidence: q grounded'
}

@test "judge: an ask that adds a host to the fleet stays open for the human, however sound the type (ar-10173)" {
  export AGENT_ASK_DELAY_RULES=proceed_or_hold@fleet=0
  sandbox_runner_on ask-judge
  fake_judge "$(SCORE_TYPE=proceed_or_hold SCORE_LEVEL=fleet score fleet-scope)"
  local id; id="$("$AGENT_ASK" post --project demo --options 'a=add tuf-b550 as a fleet worker|b=hold tuf-b550 out of the fleet' --recommend a \
    --context 'tuf-b550 is a Unity CI machine idle 21 cores' 'Add tuf-b550 as a fleet worker for more sessions?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  assert_line 'judge: human'
  assert_line 'judge_rule: fleet-scope'
  assert_line 'judge_type: proceed_or_hold'
  assert_line 'judge_evidence: q fleet-scope'
  # negative control: the same type and level with the criterion clear is answered
  fake_judge "$(SCORE_TYPE=proceed_or_hold SCORE_LEVEL=fleet score proceed_or_hold)"
  id="$("$AGENT_ASK" post --project demo --options 'a=go on with the phase|b=hold the phase' --recommend a --context 'the phase is scoped' 'Continue the phase?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: answered'
  assert_line 'answered_by: judge'
}

@test "judge: an ask that sizes CI stays open for the human, whatever type the judge gives it (ar-11485)" {
  export AGENT_ASK_DELAY_RULES=engineering_design@repo=0
  sandbox_runner_on ask-judge
  fake_judge "$(SCORE_TYPE=engineering_design SCORE_LEVEL=repo score ci-capacity)"
  local id; id="$("$AGENT_ASK" post --project demo --options 'a=leave the runner pool at 88|b=cut the pool to 60' --recommend a \
    --context 'the capped shards were not CPU-starved' 'Leave the runner pool at 88?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  assert_line 'judge: human'
  assert_line 'judge_rule: ci-capacity'
  assert_line 'judge_type: engineering_design'
  assert_line 'judge_evidence: q ci-capacity'
  # negative control: the same type and level with the criterion clear is answered
  fake_judge "$(SCORE_TYPE=engineering_design SCORE_LEVEL=repo score engineering_design)"
  id="$("$AGENT_ASK" post --project demo --options 'a=split the slow test file|b=leave it whole' --recommend a --context 'one file is heavier than its weight' 'Split the slow test file?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: answered'
  assert_line 'answered_by: judge'
}

@test "judge: an ask that takes room from other work stays open for the human, never armed, under any row (p11Rae)" {
  sandbox_runner_on ask-judge
  local rows id
  for rows in engineering_design@fleet=0 engineering_design@fleet=240; do
    export AGENT_ASK_DELAY_RULES="$rows"
    fake_judge "$(SCORE_TYPE=engineering_design SCORE_LEVEL=fleet score takes-away)"
    id="$("$AGENT_ASK" post --project demo --options 'a=repo units 46->19|b=no cut' --recommend a \
      --context 'rust pods wait 12 to 22 min' "Which capacity pays for 5 rust pods under $rows?" 2>/dev/null)"
    run "$AGENT_ASK" show "$id"
    assert_line 'status: pending'
    assert_line 'judge: human'
    assert_line 'judge_rule: takes-away'
    assert_line 'judge_human_only: true'
    assert_line 'judge_human_only_evidence: q takes-away'
    refute_line --partial 'assume_at:'
  done
  # negative control: the same type and level with nothing taken away is answered at post
  export AGENT_ASK_DELAY_RULES=engineering_design@fleet=0
  fake_judge "$(SCORE_TYPE=engineering_design SCORE_LEVEL=fleet score engineering_design)"
  id="$("$AGENT_ASK" post --project demo --options 'a=rerun it once|b=hold' --recommend a --context 'an unrelated spec failed' 'Rerun the shard?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: answered'
  assert_line 'answered_by: judge'
}

@test "judge: an answerable type that is not live says so on the card" {
  fake_judge "$(score ship_deploy "" "landing is standing")"
  local id; id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'land it?')"
  "$AGENT_ASK" judge "$id"
  run env COLUMNS=200 "$AGENT_ASK" card "$id"
  assert_equal "${lines[-2]}" 'Judge: would take the recommendation, type not proven (ship_deploy) - landing is standing'
}

@test "judge: a bundle scores its worst item" {
  bundle() { jq -cs '{type: .[0].type, decisions: map(.decisions[0]), reason: "x", answer: ""}' <(score engineering_design) <(score "$1"); }
  check() {
    fake_judge "$(bundle "$1")"
    local id; id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes --context "$1 is the item under test" "bundle $1?")"
    "$AGENT_ASK" judge "$id"
    run "$AGENT_ASK" show "$id"
    assert_line "judge: $2"
    assert_line "judge_rule: $3"
  }
  check external human external
  check not-reversible human reversible
  # the type is the whole ask's, so an answerable bundle names it
  check ship_deploy take-recommend engineering_design
}

@test "post runs the judge before it returns, unless runner.ask-judge.ENABLED is no" {
  fake_judge "$(score taste "" taste)"
  sandbox_runner_on ask-judge
  local id; id="$(post demo 'pick a colour?')"
  run grep -c 'pick a colour?' "$BATS_TEST_TMPDIR/judge.calls"
  assert_output '1'
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: human'
  assert_line 'status: pending'
  # negative control: with the guard, no call
  rm -f "$BATS_TEST_TMPDIR/judge.calls"
  sandbox_runner_off ask-judge
  id="$(post demo 'pick a shape?')"
  assert [ ! -e "$BATS_TEST_TMPDIR/judge.calls" ]
  run "$AGENT_ASK" show "$id"
  refute_line --partial 'judge:'
}

@test "judge: a reply without an impact level, or with one the judge may not give, is no verdict" {
  local id; id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'open the PR?')"
  fake_judge "$(score ship_deploy | jq -c 'del(.decisions[0].impact)')"
  run "$AGENT_ASK" judge "$id"
  assert_failure
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: error'; refute_line --partial 'judge_level'
  fake_judge "$(SCORE_LEVEL=critical score ship_deploy)"
  run "$AGENT_ASK" judge "$id"
  assert_failure
  # negative control: the same reply with a level it may give is a verdict
  fake_judge "$(score ship_deploy)"
  "$AGENT_ASK" judge "$id"
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: take-recommend'; assert_line 'judge_level: self'
}

@test "judge: an ask naming a fleet floor name is fleet at least, whatever the judge rated" {
  export AGENT_ASK_PROMPT="$REPO_ROOT/.config/agent-ask/policy.md"
  fake_judge "$(score ship_deploy)"
  local id; id="$("$AGENT_ASK" post --project demo --context 'CLAUDE.md says landing is authorized' --options 'yes=do it|no=leave it' --recommend yes 'open the PR?')"
  "$AGENT_ASK" judge "$id"
  run "$AGENT_ASK" show "$id"
  assert_line 'kind: question'; assert_line 'judge: take-recommend'
  assert_line 'judge_level: fleet'; assert_line 'judge_level_evidence: the ask names CLAUDE.md'; assert_line 'judge_level_raised: true'
  run "$AGENT_ASK" trace "$id" --json
  assert_output --partial 'level fleet (raised by a floor name)'
  # negative control: the same ask naming no floor keeps the judge's rating
  id="$("$AGENT_ASK" post --project demo --context 'the repo rules say landing is authorized' --options 'yes=do it|no=leave it' --recommend yes 'open the PR?')"
  "$AGENT_ASK" judge "$id"
  run "$AGENT_ASK" show "$id"
  assert_line 'judge_level: self'; assert_line 'judge_level_raised: false'
}

# ar-4765: a cancel of work the human asked for is judged like any ask; agent-queue's cancel_guard
# takes any answer naming the item, and the policy's reversible criterion keeps a bulk one human.
@test "post: an ask that would cancel work the human asked for goes to the judge like any ask" {
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue" AGENT_ASK_PROMPT="$REPO_ROOT/.config/agent-ask/policy.md"
  "$AGENT_ASK_QUEUE_CMD" add --project demo --slug theirs --from human "chore(x): the human's" >/dev/null
  sandbox_runner_on ask-judge
  fake_judge "$(score cleanup_restructure)"
  run --separate-stderr "$AGENT_ASK" post --project demo --options 'a=cancel theirs|b=keep it' --recommend a 'cut the queue back?'
  assert_success
  refute_regex "$stderr" 'approval for the human'
  run "$AGENT_ASK" show "$output"
  assert_line 'kind: question'
  assert [ -e "$BATS_TEST_TMPDIR/judge.calls" ]
  # negative control: the bulk rule that keeps a 10+ record cancel with the human is still the policy's
  run grep -c 'closing, moving or deleting 10 or more records' "$AGENT_ASK_PROMPT"
  assert_output 1
}
