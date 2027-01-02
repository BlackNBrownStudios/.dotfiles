#!/usr/bin/env bats
# agent-ask live answers: a type the judge answers at post, its ceiling, the overrides, precedents and answered_by.
# One file per ask at ~/.agent/asks/{project}/{id}.md, flat `key: value`; HOME is sandboxed, so ASKS_ROOT lands inside the test tmpdir.
# The setup and helpers are in common.bash beside it.

load 'common'

@test "a live rule's take-recommend is answered by the judge at post, and the asker is told to proceed" {
  fake_judge "$(score ship_deploy "" "rules say fix failing CI yourself.")"
  sandbox_runner_on ask-judge
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  run --separate-stderr live_post sid-1 'fix the flaky test here?'
  assert_success
  local id="$output"
  assert_regex "$id" '^[A-Za-z0-9]{6}$'
  assert_equal "$stderr" "Answered by the judge (ship_deploy): fix - rules say fix failing CI yourself. Proceed; the human can override in this session."
  run "$AGENT_ASK" show "$id"
  assert_line 'status: answered'
  assert_line 'answer: fix'
  assert_line 'answered_by: judge'
  assert_line "judge_call: $(cat "$BATS_TEST_TMPDIR/judge.id")"
  assert_equal "$("$AGENT_ASK" count demo)" 0
}

@test "an answer at post to an ask posted with --file-answer files its row through delivery; a headless ask without it does not (ar-10761)" {
  fake_judge "$(score ship_deploy "" "rules say fix failing CI yourself.")"
  sandbox_runner_on ask-judge
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  local opts='fix=fix the test in its own PR|wait=park until the row is fixed' id other
  # 2026-12-19: fleet-triage's spent-cause ask zSyZIq was answered here, nothing read its stderr, and no row was filed
  id=$(env -u CLAUDE_CODE_SESSION_ID "$AGENT_ASK" post --file-answer --project demo --options "$opts" --recommend fix \
    --context 'a triage ask is the case under test' 'fix the flaky gate?' 2>/dev/null)
  run "$AGENT_ASK" show "$id"
  assert_line 'answered_by: judge'
  assert_line 'delivery: queued'
  # negative control: a dispatch ask names no session either, but its item reads the answer (ask_answered_requeue)
  other=$(env -u CLAUDE_CODE_SESSION_ID "$AGENT_ASK" post --task ar-1 --project demo --options "$opts" --recommend fix \
    --context 'a dispatch ask is the case under test' 'fix the flaky test?' 2>/dev/null)
  run "$AGENT_ASK" show "$other"
  assert_line 'answered_by: judge'
  refute_line --partial 'delivery:'
  "$AGENT_ASK" deliver --all 2>/dev/null
  assert_called "(ask $id)"
  assert_not_called "(ask $other)"
}

@test "an ask posted with --check is left to its check: the judge answers it neither at post nor on a sweep (ar-9091)" {
  # 2026-12-11 AZxnPM: its check exited 1, the judge answered it at post, and the gate it held read clear.
  fake_judge "$(score ship_deploy "" "rules say fix failing CI yourself.")"
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  local done="$BATS_TEST_TMPDIR/done" id
  run --separate-stderr env CLAUDE_CODE_SESSION_ID=sid-c "$AGENT_ASK" post --project demo \
    --options 'fix=fix the test in its own PR|wait=park until the row is fixed' --recommend fix \
    --context 'a gated ask is the case under test' --check "test -e $done" 'fix it once the row lands?'
  assert_success
  id="$output"
  refute_regex "$stderr" 'Answered by the judge'
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'; assert_line 'judge: take-recommend'
  run "$AGENT_ASK" sweep demo
  assert_success
  "$AGENT_ASK" assume-due 2>/dev/null
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  # positive control: the check passing answers it, as the check
  touch "$done"
  "$AGENT_ASK" assume-due 2>/dev/null
  run "$AGENT_ASK" show "$id"
  assert_line 'status: answered'; assert_line 'answer: fix'; assert_line 'judge_rule: check'
}

@test "an ask armed before it took a check is not fired from the arm: assume-due drops the arm at its deadline (ar-9091)" {
  # `agent-ask check` leaves assume_at; at the deadline live_answer is None for an ask with a check, so assume-due drops it.
  fake_judge "$(score ship_deploy "" "rules say fix failing CI yourself.")"
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=60
  local id
  id="$(live_post sid-d 'armed, then gated?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"; assert_line --regexp '^assume_at: '
  run "$AGENT_ASK" check "$id" false
  due "$id"
  run --separate-stderr "$AGENT_ASK" assume-due
  assert_regex "$stderr" "$id not assumed: its verdict moved or it took a check"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'; refute_line --regexp '^assume_at: '
}

@test "live answers: a shadow rule, an empty DELAY_RULES, an approval and a human call all stay with the human" {
  sandbox_runner_on ask-judge
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  fake_judge "$(score engineering_design)"
  local id; id="$(live_post sid-a 'shadow rule?')"
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'; assert_line 'judge: take-recommend'
  export AGENT_ASK_DELAY_RULES=
  fake_judge "$(score ship_deploy)"
  id="$(live_post sid-b 'nothing live?')"
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  id="$("$AGENT_ASK" post --project demo --kind approval 'merge #4?')"
  # The judge scores its level, and an answerable verdict at a live cell still leaves it the human's.
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'; assert_line 'judge: human'; assert_line 'judge_level: self'
  fake_judge "$(score knowledge)"
  id="$(live_post sid-c 'human call?')"
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'
  # A demoted rule is out of the live set even while the conf lists it.
  fake_judge "$(score ship_deploy)"
  mkdir -p "$(dirname "$HOME/.local/state/agent-ask/demoted")"
  printf 'ship_deploy@self\t2026-11-05T00:00:00+0000\tx\n' > "$HOME/.local/state/agent-ask/demoted"
  id="$(live_post sid-d 'demoted?')"
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'
  # negative control: the same verdict with the demote gone is answered
  rm "$HOME/.local/state/agent-ask/demoted"
  id="$(live_post sid-e 'live again?')"
  run "$AGENT_ASK" show "$id"; assert_line 'answered_by: judge'
  # A type in AGENT_ASK_NEVER_DEMOTE is live with its demote line still there (ar-12409).
  printf 'ship_deploy@self\t2026-11-05T00:00:00+0000\tx\n' > "$HOME/.local/state/agent-ask/demoted"
  id="$(AGENT_ASK_NEVER_DEMOTE=ship_deploy live_post sid-f 'never demoted?')"
  run "$AGENT_ASK" show "$id"; assert_line 'answered_by: judge'
}

@test "live answers: a row answers its type at every level up to its own, never above it" {
  sandbox_runner_on ask-judge
  export AGENT_ASK_DELAY_RULES=engineering_design@repo=0
  local id l
  for l in self repo; do
    fake_judge "$(SCORE_LEVEL=$l score engineering_design)"
    id="$(live_post "sid-$l" "at $l?" 2>/dev/null)"
    run "$AGENT_ASK" show "$id"; assert_line 'answered_by: judge'; assert_line "judge_level: $l"
  done
  fake_judge "$(SCORE_LEVEL=fleet score engineering_design)"
  id="$(live_post sid-f 'at fleet?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'; assert_line 'judge: take-recommend'; assert_line 'judge_level: fleet'
  run "$AGENT_ASK" sweep demo
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'
  # positive control: the same fleet verdict under a fleet row is answered
  export AGENT_ASK_DELAY_RULES=engineering_design@fleet=0
  id="$(live_post sid-f2 'at fleet again?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"; assert_line 'answered_by: judge'
}

# ar-4074 P1: one type, one row per level band: the grace window waits only where the reach is wider.
@test "live answers: a type's second row waits at the wider level, the first answers at post, and human-only is never armed" {
  sandbox_runner_on ask-judge
  export AGENT_ASK_DELAY_RULES='engineering_design@repo=0 engineering_design@fleet=240'
  local id l
  for l in self repo; do
    fake_judge "$(SCORE_LEVEL=$l score engineering_design)"
    id="$(live_post "sid-$l" "at $l?" 2>/dev/null)"
    run "$AGENT_ASK" show "$id"; assert_line 'answered_by: judge'; refute_line --partial 'assume_at:'
  done
  fake_judge "$(SCORE_LEVEL=fleet score engineering_design)"
  id="$(live_post sid-f 'at fleet?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'; assert_line 'assume_answer: fix'; assert_line --regexp '^assume_at: 20[0-9-]+T[0-9:]+[-+][0-9]{4}$'
  # the 240 minutes are the row's: the deadline is about 4 hours out
  local at; at="$(date -d "$(sed -n 's/^assume_at: //p' "$(ask_file "$id")")" +%s)"
  local left=$((at - $(date +%s))); [ "$left" -gt 14000 ]; [ "$left" -le 14400 ]
  # negative control: an external ask in the same cell is human-only, so it is never armed or answered
  fake_judge "$(SCORE_TYPE=engineering_design SCORE_LEVEL=fleet score external)"
  id="$(live_post sid-c 'external at fleet?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'; assert_line 'judge_level: fleet'; assert_line 'judge_human_only: true'; refute_line --partial 'assume_at:'
  run "$AGENT_ASK" sweep demo
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'; refute_line --partial 'assume_at:'
}

@test "delay: a second row for a type must reach a higher level than its first, or it is refused and the first stands" {
  sandbox_runner_on ask-judge
  local rows n=0
  for rows in 'engineering_design@fleet=0 engineering_design@repo=240' 'engineering_design@repo=0 engineering_design@repo=240' 'engineering_design@repo=0 engineering_design@self=240'; do n=$((n + 1))
    fake_judge "$(SCORE_LEVEL=repo score engineering_design)"
    run --separate-stderr env AGENT_ASK_DELAY_RULES="$rows" CLAUDE_CODE_SESSION_ID="sid-row$n" "$AGENT_ASK" post \
      --project demo --options 'fix=do it|wait=leave it' --recommend fix --context "$rows is the row under test" "row $rows?"
    assert_success
    assert_regex "$stderr" "refuses 'engineering_design@(repo|self)=240'"
    run "$AGENT_ASK" show "${output##*$'\n'}"
    # the first row stands: a repo verdict is answered at post, never armed
    assert_line 'answered_by: judge'; refute_line --partial 'assume_at:'
  done
}

# approve_post <question> [post flag...]: a script's approval that recommends its first option.
approve_post() {
  local q="$1"
  shift
  env -u CLAUDE_CODE_SESSION_ID "$AGENT_ASK" post --project demo --kind approval \
    --options 'approve=merge the PR|hold=leave it open' --recommend approve \
    --context 'the PR is the change under test' "$@" "$q" 2>/dev/null
}

# ar-1766: a stop a session chose for itself goes to the judge like a question. So does an approval that is not the human's own (ar-13565).
@test "live answers: a session's gate is answered under its cell's ceiling, an approval only with its recommendation, a grace of 0 at post" {
  sandbox_runner_on ask-judge
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  local gate=(--project demo --kind gate --options 'approve=merge the PR|hold=leave it open' --recommend approve
    --context 'the PR is the change under test')
  fake_judge "$(SCORE_LEVEL=repo score ship_deploy "" "landing is standing authorization")"
  local id; id="$(CLAUDE_CODE_SESSION_ID=sid-g1 "$AGENT_ASK" post "${gate[@]}" 'merge #5?' 2>/dev/null)"
  assert [ "$(grep -c 'merge #5' "$BATS_TEST_TMPDIR/judge.calls")" = 1 ]
  run "$AGENT_ASK" show "$id"
  assert_line 'kind: gate'; assert_line 'answered_by: judge'; assert_line 'answer: approve'
  assert_line 'judge_rule: ship_deploy'; assert_line 'judge_level: repo'
  # Rated fleet, the same gate under an @repo row stays with the human, and a sweep keeps it there.
  fake_judge "$(SCORE_LEVEL=fleet score ship_deploy)"
  id="$(CLAUDE_CODE_SESSION_ID=sid-g2 "$AGENT_ASK" post "${gate[@]}" 'merge #6?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'; assert_line 'judge: take-recommend'; assert_line 'judge_level: fleet'
  "$AGENT_ASK" sweep demo >/dev/null
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'
  # A human criterion on a gate is the human's, as on a question.
  fake_judge "$(SCORE_LEVEL=repo score knowledge)"
  id="$(CLAUDE_CODE_SESSION_ID=sid-g3 "$AGENT_ASK" post "${gate[@]}" 'merge #7?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'; assert_line 'judge_rule: knowledge'
  # An approval with a recommendation is answered with it (the human, 2027-01-02: "go off your recs").
  export AGENT_ASK_DELAY_RULES=ship_deploy@fleet=0
  fake_judge "$(SCORE_LEVEL=fleet score ship_deploy)"
  id="$(approve_post 'merge #8?')"
  run "$AGENT_ASK" show "$id"
  assert_line 'kind: approval'; assert_line 'status: answered'; assert_line 'answer: approve'; assert_line 'answered_by: judge'
  # The reader of this one acts on the human's yes alone: levelled, never answered.
  id="$(approve_post 'merge #9?' --human-yes)"
  run "$AGENT_ASK" show "$id"
  assert_line 'human_yes: yes'; assert_line 'status: pending'; assert_line 'judge: human'; assert_line 'judge_rule: gate'; assert_line 'judge_level: fleet'
  # So is one that names an act only the human does (every session's approval names one).
  id="$(approve_post 'pay the invoice?' --context 'the week 51 bill. capability: money')"
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'; assert_line 'judge: human'; assert_line 'judge_rule: gate'
  id="$("$AGENT_ASK" post --project demo --kind approval 'merge #10?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'; assert_line 'judge: human'
  # The judge may take the recommendation, never put its own pick in its place.
  fake_judge "$(SCORE_LEVEL=fleet score ship_deploy hold)"
  id="$(approve_post 'merge #11?')"
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'; assert_line 'judge: human'
  # Public, legal and paid acts are external.
  fake_judge "$(SCORE_LEVEL=fleet score external)"
  id="$(approve_post 'publish the post?')"
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'; assert_line 'judge_human_only: true'
  # A grace wait of 0 takes the recommendation at post; a criterion with no row waits.
  export AGENT_ASK_GRACE_RULES=taste@fleet=0
  fake_judge "$(SCORE_LEVEL=repo score taste)"
  id="$(live_post sid-t1 'which colour?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"; assert_line 'status: answered'; assert_line 'answer: fix'; assert_line 'answered_by: judge'
  id="$(approve_post 'ship this look?')"
  run "$AGENT_ASK" show "$id"; assert_line 'status: answered'; assert_line 'answer: approve'
  fake_judge "$(SCORE_LEVEL=repo score knowledge)"
  id="$(live_post sid-t3 'what did they say?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'; assert_line 'judge_rule: knowledge'
}

# judged_ask <id> <level>: a pending ship_deploy ask the judge would answer `fix`, at <level>.
judged_ask() {
  mkdir -p "$HOME/.agent/asks/demo"
  printf 'id: %s\nproject: demo\nkind: question\nstatus: pending\nquestion: is %s fixed here?\noptions: fix|wait\noption_notes: fix the test in its own PR|park until the row is fixed\ncontext: the flaky test is the case under test\nrecommend: fix\njudge: take-recommend\njudge_rule: ship_deploy\njudge_level: %s\njudge_reason: x\n' \
    "$1" "$1" "$2" > "$HOME/.agent/asks/demo/$1.md"
}

@test "a live judge answer posts no audit back to the human (ar-4765)" {
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  local d="$HOME/.agent/asks/demo" i
  for i in $(seq 1 12); do judged_ask "S$i" self; "$AGENT_ASK" answer --by judge "S$i" fix 2>/dev/null; done
  for i in $(seq 1 6); do judged_ask "R$i" repo; "$AGENT_ASK" answer --by judge "R$i" fix 2>/dev/null; done
  run "$AGENT_ASK" show S10; assert_line 'answered_by: judge'; refute_line --partial 'judge_audit'
  assert_equal "$(grep -lx 'kind: approval' "$d"/*.md 2>/dev/null | wc -l)" 0
  # an answer the judge gives at post posts none either
  sandbox_runner_on ask-judge
  fake_judge "$(SCORE_LEVEL=repo score ship_deploy)"
  local id; id="$(live_post sid-p 'posted live?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"; assert_line 'answered_by: judge'; refute_line --partial 'judge_audit'
}

# audit_of <id of the live answer>: an audit as audit_sample posted them before ar-4765.
audit_of() {
  "$AGENT_ASK" post --project demo --kind approval --audit-of "$1" --options 'fix=fix the test in its own PR|wait=park until the row is fixed' \
    "The judge answered \"is $1 fixed here?\" with \"fix\"; your pick?" 2>/dev/null
}

@test "audit: an audit posted before ar-4765 is the review: the judge's option keeps it, another overrides it and reaches the asker" {
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  local audit
  judged_ask K1 repo; "$AGENT_ASK" answer --by judge K1 fix 2>/dev/null
  audit="$(audit_of K1)"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AGENT_ASK" answer "$audit" fix
  assert_success
  run "$AGENT_ASK" show K1; assert_line 'judge_override: kept'; assert_line 'judge_override_note: audit: fix'
  run "$AGENT_ASK" show "$audit"; assert_line 'status: answered'; assert_line 'answer: fix'
  # a kept answer files nothing: the asker already has it
  assert_not_called 'notes ptask'
  judged_ask W1 repo; "$AGENT_ASK" answer --by judge W1 fix 2>/dev/null
  audit="$(audit_of W1)"
  run "$AGENT_ASK" answer "$audit" wait
  assert_success
  run "$AGENT_ASK" show W1
  assert_line 'judge_override: wait'; assert_line 'answer: fix'; assert_line 'answered_by: judge'
  "$AGENT_ASK" deliver --all 2>/dev/null
  assert_called 'is W1 fixed here? -> answered: wait'
  # an answer naming no option reviews nothing (negative control)
  judged_ask N1 repo; "$AGENT_ASK" answer --by judge N1 fix 2>/dev/null
  audit="$(audit_of N1)"
  run --separate-stderr "$AGENT_ASK" answer "$audit" "not sure"
  assert_success; [[ "$stderr" == *"names no option of ask N1"* ]]
  run "$AGENT_ASK" show N1; refute_line --partial 'judge_override'
}

@test "decision --brief: the human's latest answer beside the judge's or a hold's stands, after its delivery too (ar-10766)" {
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  judged_ask B1 repo; "$AGENT_ASK" answer --by judge B1 fix 2>/dev/null
  "$AGENT_ASK" deliver --all 2>/dev/null
  run "$AGENT_ASK" decision B1 --brief
  assert_output --partial 'The judge, not the human, answered this in ask B1, so follow it:'
  assert_output --partial 'Answer: fix'
  # Free text names no option, so no override is recorded; a second answer comes after a recorded one.
  local said
  for said in 'use the staging room' wait 'neither, drop it'; do
    "$AGENT_ASK" answer B1 "$said" 2>/dev/null
    "$AGENT_ASK" deliver --all 2>/dev/null
    ! grep -q '^delivery_answer: .' "$(ask_file B1)" || fail "the delivery of '$said' did not run"
    run "$AGENT_ASK" decision B1 --brief
    assert_output --partial 'The human already decided this in ask B1, so follow it:'
    assert_output --partial "Answer: $said"
  done
  # A pick in the asker's session is newer than the free text a board sent before it.
  judged_ask B2 repo; echo 'claude_session: sid-b2' >> "$(ask_file B2)"
  "$AGENT_ASK" answer --by judge B2 fix 2>/dev/null
  "$AGENT_ASK" deliver --all 2>/dev/null
  "$AGENT_ASK" answer B2 'use the staging room' 2>/dev/null
  "$AGENT_ASK" deliver --all 2>/dev/null
  "$AGENT_ASK" settle-session sid-b2 answered 'wait'
  run "$AGENT_ASK" decision B2 --brief
  assert_output --partial 'The human already decided this in ask B2, so follow it:'
  assert_output --partial 'Answer: wait'
  # An option named none is a pick, not the silence judge_override writes as none.
  judged_ask B3 repo; echo 'claude_session: sid-b3' >> "$(ask_file B3)"
  sed -i 's/^options: .*/options: fix|none/' "$(ask_file B3)"
  "$AGENT_ASK" answer --by judge B3 fix 2>/dev/null
  "$AGENT_ASK" settle-session sid-b3 answered 'none'
  run "$AGENT_ASK" decision B3 --brief
  assert_output --partial 'The human already decided this in ask B3, so follow it:'
  assert_output --partial 'Answer: none'
  # The judge's answer stays the ask's own, so plain decision, which a merge approval rests on, prints nothing.
  run "$AGENT_ASK" show B1; assert_line 'answer: fix'
  run "$AGENT_ASK" decision B1
  assert_output ''
}

@test "live answers: malformed output is an error verdict, and a stuck call times out to one; both stay pending" {
  sandbox_runner_on ask-judge
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  fake_judge 'not json'
  run --separate-stderr live_post sid-1 'garbled?'
  assert_success
  run "$AGENT_ASK" show "$output"
  assert_line 'judge: error'; assert_line 'status: pending'
  # A judge that never returns: it blocks opening a fifo nobody writes, and the guard kills it.
  mkfifo "$BATS_TEST_TMPDIR/never"
  printf '#!/usr/bin/env bash\nread -r _ < "%s"\n' "$BATS_TEST_TMPDIR/never" > "$BATS_TEST_TMPDIR/judge"
  export AGENT_ASK_JUDGE_TIMEOUT=1
  run --separate-stderr env CLAUDE_CODE_SESSION_ID=sid-2 "$AGENT_ASK" post --project demo \
    --options 'fix=fix it|wait=wait' --recommend fix 'stuck?'
  assert_success
  run "$AGENT_ASK" show "$output"
  assert_line 'judge: error'
  assert_line 'judge_reason: the judge call timed out after 1s'
  assert_line 'status: pending'
}

@test "assume-due judges a post-timeout ask once more and answers it live; a second timeout is not tried again" {
  # 2026-11-23 oXQO9i: post's guard ended the call, and nothing judged the ask again, so it
  # stayed the human's and held the runner-score watch red (ar-2553).
  sandbox_runner_on ask-judge
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0 AGENT_ASK_JUDGE_TIMEOUT=1
  mkfifo "$BATS_TEST_TMPDIR/never"
  stuck_judge() {
    # A 1s guard on a loaded runner can end the stub before its first line logs: the file exists
    # for the count either way (run 48376257955).
    : >> "$BATS_TEST_TMPDIR/stuck.calls"
    printf '#!/usr/bin/env bash\necho call >> "%s"\nread -r _ < "%s"\n' \
      "$BATS_TEST_TMPDIR/stuck.calls" "$BATS_TEST_TMPDIR/never" > "$BATS_TEST_TMPDIR/judge"
    chmod +x "$BATS_TEST_TMPDIR/judge"; export AGENT_ASK_JUDGE_CMD="$BATS_TEST_TMPDIR/judge"
  }
  stuck_judge
  local a b
  a="$(live_post sid-1 'stuck once?' 2>/dev/null)"
  run "$AGENT_ASK" show "$a"; assert_line 'judge_reason: the judge call timed out after 1s'
  # The pass that judges it again gets a guard the judge's own writes fit in on a loaded runner:
  # at 1s the guard ended one after `judge` and before `judge_rule` (run 45675382228).
  fake_judge "$(score ship_deploy "" "rules say fix it yourself.")"
  AGENT_ASK_JUDGE_TIMEOUT=30 "$AGENT_ASK" assume-due 2>/dev/null
  run "$AGENT_ASK" show "$a"
  assert_line 'judge: take-recommend'; assert_line 'answered_by: judge'; assert_line 'status: answered'
  # A call that stalls again keeps the error, says so, and is not tried a third time.
  stuck_judge
  b="$(live_post sid-2 'stuck twice?' 2>/dev/null)"
  "$AGENT_ASK" assume-due 2>/dev/null
  run "$AGENT_ASK" show "$b"
  assert_line 'judge_reason: the judge call timed out after 1s, at post and again on the next pass'
  assert_line 'status: pending'
  # The third pass calls nothing: no new call line and the same judged_at. Not a total of 3, since a
  # 1s guard on a loaded runner can end a stub before its first line logs the call (run 46159532473).
  local calls judged; calls=$(wc -l < "$BATS_TEST_TMPDIR/stuck.calls"); judged=$(grep '^judged_at:' <<<"$output")
  "$AGENT_ASK" assume-due 2>/dev/null
  assert_equal "$(wc -l < "$BATS_TEST_TMPDIR/stuck.calls")" "$calls"
  run "$AGENT_ASK" show "$b"
  assert_line "$judged"
}

@test "override: the human's next message naming another option labels the live answer; one miss does not demote" {
  sandbox_runner_on ask-judge
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  fake_judge "$(score ship_deploy)"
  local id; id="$(live_post sid-1 'fix it here?' 2>/dev/null)"
  "$AGENT_ASK" settle-session sid-1 answered "no, wait for the row to be fixed"
  run "$AGENT_ASK" show "$id"
  assert_line 'judge_override: wait'
  assert_line 'judge_override_note: in session: no, wait for the row to be fixed'
  assert_line 'answer: fix'
  # 1 live answer is under AGENT_ASK_DEMOTE_MIN: the type stays live and the next one is answered
  assert [ ! -e "$HOME/.local/state/agent-ask/demoted" ]
  assert_not_called 'agent-notify'
  id="$(live_post sid-2 'and this one?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"; assert_line 'answered_by: judge'
}

@test "override: a message naming no option closes the review with none, one naming the judge's option with kept" {
  sandbox_runner_on ask-judge
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  fake_judge "$(score ship_deploy)"
  local a b
  a="$(live_post sid-1 'fix it here?' 2>/dev/null)"
  "$AGENT_ASK" settle-session sid-1 answered "ok how many phases left?"
  run "$AGENT_ASK" show "$a"; assert_line 'judge_override: none'
  # a later message naming the other option is about something else now
  "$AGENT_ASK" settle-session sid-1 answered "wait"
  run "$AGENT_ASK" show "$a"; assert_line 'judge_override: none'
  # A mention of the other option inside a sentence is no pick, so no override (ar-7791).
  local c; c="$(live_post sid-4 'fix it there?' 2>/dev/null)"
  "$AGENT_ASK" settle-session sid-4 answered "still no reason to wait on it"
  run "$AGENT_ASK" show "$c"; assert_line 'judge_override: none'; assert_line 'answer: fix'
  b="$(live_post sid-3 'fix that one too?' 2>/dev/null)"
  "$AGENT_ASK" settle-session sid-3 answered "yes, fix it"
  run "$AGENT_ASK" show "$b"; assert_line 'judge_override: kept'
  assert_line 'judge_override_note: in session: yes, fix it'
  # kept closes the review: a later pick of the other option is about something else
  "$AGENT_ASK" settle-session sid-3 answered "wait"
  run "$AGENT_ASK" show "$b"; assert_line 'judge_override: kept'
  assert [ ! -e "$HOME/.local/state/agent-ask/demoted" ]
  assert_not_called 'agent-notify'
}

# live_answer_file <n> <minute> <override> [level]: a reviewed live ship_deploy answer on disk, at
# level repo unless named.
live_answer_file() {
  mkdir -p "$HOME/.agent/asks/demo"
  printf 'id: L%05d\nproject: demo\nstatus: answered\noptions: fix|wait\nanswer: fix\nanswered_by: judge\nanswered_at: 2026-11-05T09:%02d:00+0000\njudge_rule: ship_deploy\njudge_level: %s\njudge_override: %s\n' \
    "$1" "$2" "${4:-repo}" "$3" > "$HOME/.agent/asks/demo/L$(printf %05d "$1").md"
}

@test "override: a cell demotes when precision over its last live answers falls under the bar, once it has the minimum" {
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0 AGENT_ASK_LIVE_BAR=5 AGENT_ASK_DEMOTE_MIN=3 AGENT_ASK_DEMOTE_PRECISION=85
  local d="$HOME/.agent/asks/demo" i
  # An old override outside the window of 5, then four kept answers.
  live_answer_file 1 1 wait
  for i in 2 3 4 5; do live_answer_file "$i" "$i" kept; done
  # The sixth is overridden: the window is answers 2-6, 4 of 5 is 80%, under 85.
  printf 'id: L00006\nproject: demo\nclaude_session: sid-9\nstatus: answered\noptions: fix|wait\nanswer: fix\nanswered_by: judge\nanswered_at: 2026-11-05T09:06:00+0000\njudge_rule: ship_deploy\njudge_level: repo\n' > "$d/L00006.md"
  "$AGENT_ASK" settle-session sid-9 answered "wait"
  run cat "$HOME/.local/state/agent-ask/demoted"
  assert_output --regexp "^ship_deploy@repo	.+	override on ask L00006: 1 of its last 5 live answers overridden, under 85%$"
  assert_called 'agent-notify -p high -t Judge demoted'
  assert_called 'notes ptask agent-runtime --owner agent add check(judge): ask-judge ship_deploy@repo went back to shadow'
  # negative control: at a 75% bar the same override keeps the cell live, and an override at
  # another level is not in its window (counted, answers 3-7 would be 3 of 5, under 75)
  rm "$HOME/.local/state/agent-ask/demoted"
  sed -i '/^judge_override/d' "$d/L00006.md"
  live_answer_file 7 7 wait self
  export AGENT_ASK_DEMOTE_PRECISION=75
  "$AGENT_ASK" settle-session sid-9 answered "wait"
  run "$AGENT_ASK" show L00006; assert_line 'judge_override: wait'
  assert [ ! -e "$HOME/.local/state/agent-ask/demoted" ]
  # silence is not a review: with 2-5 unreviewed the window is answers 1 and 6, under the minimum
  rm "$HOME/.local/state/agent-ask/demoted" 2>/dev/null || true
  for i in 2 3 4 5; do live_answer_file "$i" "$i" none; done
  sed -i '/^judge_override/d' "$d/L00006.md"
  "$AGENT_ASK" settle-session sid-9 answered "wait"
  assert [ ! -e "$HOME/.local/state/agent-ask/demoted" ]
  # at the 85% bar the window 2-6 (80%) demotes, but not a type in AGENT_ASK_NEVER_DEMOTE (ar-12409)
  rm "$HOME/.local/state/agent-ask/demoted" 2>/dev/null || true
  for i in 2 3 4 5; do live_answer_file "$i" "$i" kept; done
  sed -i '/^judge_override/d' "$d/L00006.md"
  AGENT_ASK_NEVER_DEMOTE=ship_deploy AGENT_ASK_DEMOTE_PRECISION=85 "$AGENT_ASK" settle-session sid-9 answered "wait"
  run "$AGENT_ASK" show L00006; assert_line 'judge_override: wait'
  assert [ ! -e "$HOME/.local/state/agent-ask/demoted" ]
  # under the minimum nothing demotes, even at 0%: the window counts only these two
  rm "$d"/L0000[1-4].md "$d/L00007.md"
  sed -i '/^judge_override/d' "$d/L00006.md"
  export AGENT_ASK_DEMOTE_PRECISION=85
  "$AGENT_ASK" settle-session sid-9 answered "wait"
  assert [ ! -e "$HOME/.local/state/agent-ask/demoted" ]
}

@test "override: standing-order answers overridden by the human are not in a judge cell's window" {
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0 AGENT_ASK_LIVE_BAR=5 AGENT_ASK_DEMOTE_MIN=3 AGENT_ASK_DEMOTE_PRECISION=75
  local d="$HOME/.agent/asks/demo" i
  for i in 1 2 3 4 5; do live_answer_file "$i" "$i" kept; done
  # two newer answers of a standing order, both overridden: counted, the window 4-8 would be 3 of 5 over
  for i in 7 8; do live_answer_file "$i" "$i" wait; echo 'standing_order: demo/question/x' >> "$d/L0000$i.md"; done
  printf 'id: L00006\nproject: demo\nclaude_session: sid-9\nstatus: answered\noptions: fix|wait\nanswer: fix\nanswered_by: judge\nanswered_at: 2026-11-05T09:06:00+0000\njudge_rule: ship_deploy\njudge_level: repo\n' > "$d/L00006.md"
  "$AGENT_ASK" settle-session sid-9 answered "wait"
  assert [ ! -e "$HOME/.local/state/agent-ask/demoted" ]
  # negative control: without the standing_order lines the same files demote the cell
  sed -i '/^standing_order/d' "$d"/L0000[78].md
  sed -i '/^judge_override/d' "$d/L00006.md"
  "$AGENT_ASK" settle-session sid-9 answered "wait"
  assert [ -s "$HOME/.local/state/agent-ask/demoted" ]
}

@test "precedents: an approval the judge would answer counts when the human answered against it, one only the human answers does not" {
  local d="$HOME/.agent/asks/demo"
  mkdir -p "$d"
  appr() { printf 'id: %s\nproject: demo\nkind: approval\nstatus: answered\nquestion: %s\noptions: yes|no\noption_notes: go|hold\nrecommend: yes\nanswer: no\nanswered_at: 2026-11-01T10:00:00-0800\nanswered_by: human\n%s' "$1" "$2" "${3:-}" > "$d/$1.md"; }
  appr A1 'plain approval?'
  appr A2 'human only approval?' $'human_yes: yes\n'
  agent_conf_set ask-judge PRECEDENTS 30
  run "$AGENT_ASK" precedents 2026-11-02T18:00:00+0000
  assert_success
  assert_output --partial 'A1 (demo): plain approval?'
  refute_output --partial 'A2'
}

@test "precedents: a disagreement older than the ask reaches the judge, a newer one and an agreement do not" {
  local d="$HOME/.agent/asks/demo"
  mkdir -p "$d"
  old() { printf 'id: %s\nproject: demo\nkind: question\nstatus: answered\nquestion: %s\noptions: fix|wait\noption_notes: fix it now|leave it\nrecommend: fix\nanswer: %s\nanswered_at: %s\nanswered_by: %s\n%s' "$1" "$2" "$3" "$4" "${5:-human}" "${6:-}" > "$d/$1.md"; }
  old P1 'quarantine the flake?' wait 2026-11-01T10:00:00-0800
  old P2 'same but agreed?' fix 2026-11-01T11:00:00-0800
  old P3 'same but with a note?' 'wait, and tell me why' 2026-11-01T12:00:00-0800
  old P7 'free text naming none?' 'tell me more first' 2026-11-01T12:30:00-0800
  old P4 'overridden live?' fix 2026-11-01T13:00:00-0800 judge $'judge_override: wait\njudge_override_at: 2026-11-02T09:00:00-0800\n'
  old P5 'reviewed live?' fix 2026-11-01T14:00:00-0800 judge $'judge_override: none\n'
  old P6 'typed in the session?' 'in session: no, wait for it' 2026-11-01T15:00:00-0800
  old N1 'decided later?' wait 2026-11-03T10:00:00-0800
  agent_conf_set ask-judge PRECEDENTS 30
  run "$AGENT_ASK" precedents 2026-11-02T18:00:00+0000
  assert_success
  assert_equal "${lines[0]}" 'P4 (demo): overridden live? | recommended: fix (fix it now) | the human chose: wait (leave it)'
  assert_equal "${lines[1]}" 'P6 (demo): typed in the session? | recommended: fix (fix it now) | the human chose: wait (leave it)'
  assert_equal "${lines[2]}" 'P3 (demo): same but with a note? | recommended: fix (fix it now) | the human chose: wait (leave it)'
  assert_equal "${lines[3]}" 'P1 (demo): quarantine the flake? | recommended: fix (fix it now) | the human chose: wait (leave it)'
  assert_equal "${#lines[@]}" 4
  # an offset is read, not compared as text: 16:59 UTC is before P4's override at 17:00 UTC
  run "$AGENT_ASK" precedents 2026-11-02T16:59:00+0000
  refute_output --partial 'P4'
  # the cap keeps the newest; it is the conf's PRECEDENTS line, which no settings override moves, and
  # an unreadable value stops the read instead of becoming a default
  agent_conf_set ask-judge PRECEDENTS 1
  run "$AGENT_ASK" precedents 2026-11-02T18:00:00+0000
  assert_output --partial 'P4'
  assert_equal "${#lines[@]}" 1
  agent_conf_set ask-judge PRECEDENTS 30
  mkdir -p "$HOME/.agent/settings"
  # negative control: an override left from when the cap had a row is not read
  echo "runner.ask-judge.PRECEDENTS|2|$(date +%s)||test" >> "$SETTINGS_OVERRIDES"
  run "$AGENT_ASK" precedents 2026-11-02T18:00:00+0000
  assert_equal "${#lines[@]}" 4
  sed -i "/^runner\.ask-judge\.PRECEDENTS|/d" "$SETTINGS_OVERRIDES"
  agent_conf_set ask-judge PRECEDENTS lots
  run "$AGENT_ASK" precedents 2026-11-02T18:00:00+0000
  assert_failure
  assert_output --partial 'PRECEDENTS in ask-judge.conf'
  agent_conf_set ask-judge PRECEDENTS 30
  # in the judge's input, by the ask's own created time
  fake_judge "$(score knowledge)"
  sandbox_runner_off ask-judge   # post must not judge at once; judge_now switches it on for one call
  judge_now() { sandbox_runner_on ask-judge; "$AGENT_ASK" judge "$@"; local rc=$?; sandbox_runner_off ask-judge; return $rc; }
  local id; id="$(post demo 'quarantine this flake?')"
  sed -i 's/^created: .*/created: 2026-11-02T10:00:00-0800/' "$d/$id.md"
  judge_now "$id"
  run cat "$BATS_TEST_TMPDIR/judge.calls"
  assert_output --partial '## Past disagreements'
  assert_output --partial 'P1 (demo): quarantine the flake?'
  refute_output --partial 'decided later?'
  # negative control: no earlier disagreement, no section
  rm "$BATS_TEST_TMPDIR/judge.calls"
  id="$(post demo 'first of its kind?')"
  sed -i 's/^created: .*/created: 2026-10-01T10:00:00-0800/' "$d/$id.md"
  judge_now "$id"
  run cat "$BATS_TEST_TMPDIR/judge.calls"
  refute_output --partial '## Past disagreements'
  # an unreadable cap is an error verdict and no call, never a judge run without the precedents
  rm "$BATS_TEST_TMPDIR/judge.calls"
  agent_conf_set ask-judge PRECEDENTS lots
  id="$(post demo 'judged blind?')"
  run --separate-stderr judge_now "$id"
  assert_failure
  [[ "$stderr" == *'PRECEDENTS in ask-judge.conf'* ]]
  [ ! -e "$BATS_TEST_TMPDIR/judge.calls" ]
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: error'
  assert_line 'judge_reason: the precedents could not be read (PRECEDENTS in ask-judge.conf)'
}

@test "precedents: the jq count does not grow with the asks, so the judge's 30s guard is not spent on them" {
  # ar-2553: a jq, grep and subshell per answered ask cost about 3.5s of every judge call at
  # 750 asks, more under load, and the guard timed calls out before the model was reached.
  local d="$HOME/.agent/asks/demo" real; real="$(command -v jq)"
  mkdir -p "$d" "$BATS_TEST_TMPDIR/shim"
  printf '#!/usr/bin/env bash\necho x >> "%s"\nexec "%s" "$@"\n' "$BATS_TEST_TMPDIR/jq.calls" "$real" > "$BATS_TEST_TMPDIR/shim/jq"
  chmod +x "$BATS_TEST_TMPDIR/shim/jq"
  many() { local i; for i in $(seq "$1" "$2"); do
    printf 'id: M%s\nproject: demo\nstatus: answered\nquestion: q%s?\noptions: fix|wait-for-it\nrecommend: fix\nanswer: go with wait-for-it\nanswered_at: 2026-11-01T10:00:00-0800\n' "$i" "$i" > "$d/M$i.md"
  done; }
  count() { : > "$BATS_TEST_TMPDIR/jq.calls"   # empty, not gone: the cap read runs no jq since P170
    PATH="$BATS_TEST_TMPDIR/shim:$PATH" run "$AGENT_ASK" precedents 2026-11-02T10:00:00-0800
    assert_success; wc -l < "$BATS_TEST_TMPDIR/jq.calls"; }
  agent_conf_set ask-judge PRECEDENTS 30
  many 1 5; local few; few="$(count)"
  many 6 60; local lots; lots="$(count)"
  assert_equal "$lots" "$few"
  run "$AGENT_ASK" precedents 2026-11-02T10:00:00-0800
  assert_equal "${#lines[@]}" 30
  assert_line --partial 'M60 (demo): q60? | recommended: fix | the human chose: wait-for-it'
}

@test "every answer path records answered_by" {
  local a b c
  a="$(post demo 'one?')"; b="$(post demo 'two?')"
  "$AGENT_ASK" answer "$a" yes 2>/dev/null
  "$AGENT_ASK" answer --by shepherd "$b" no 2>/dev/null
  run "$AGENT_ASK" show "$a"; assert_line 'answered_by: human'
  run "$AGENT_ASK" show "$b"; assert_line 'answered_by: shepherd'
  run "$AGENT_ASK" answer --by robot "$b" no
  assert_failure 2
  c="$("$AGENT_ASK" post --project demo --session s 'three?')"
  sed -i 's/^claude_session: .*/claude_session: sid-1/' "$HOME/.agent/asks/demo/$c.md"
  "$AGENT_ASK" settle-session sid-1 answered ok
  run "$AGENT_ASK" show "$c"; assert_line 'answered_by: human'
}
