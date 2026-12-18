#!/usr/bin/env bats
# A part of agent_ask_judge.bats (see its header), split off so no part of it nears the 175 s per-file ceiling (ar-10231).
# shard-seconds: 48 (the mean per-test JUnit seconds of the moved tests over main runs 50063425057 to 50224418853; tests/shard.sh reads it until main's table lists this file)

load 'common'

@test "a judge budget stop leaves the ask not judged, with no stale verdict, until assume-due judges it; any other exit is an error" {
  sandbox_runner_on ask-judge
  fake_judge "$(score ship_deploy "" "landing is standing authorization")"
  local id; id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'open the PR?')"
  run "$AGENT_ASK" judge "$id"
  assert_success
  printf '#!/usr/bin/env bash\nexit 75\n' > "$BATS_TEST_TMPDIR/judge"
  run "$AGENT_ASK" judge "$id"
  assert_failure 75
  run "$AGENT_ASK" show "$id"
  refute_line --regexp '^judge(_reason|_rule|_call|d_at)?: '
  assert_line 'status: pending'
  run env COLUMNS=200 "$AGENT_ASK" card "$id"
  assert_equal "${lines[-2]}" 'Judge: not judged'
  # negative control: a call that failed is still an error verdict
  printf '#!/usr/bin/env bash\nexit 7\n' > "$BATS_TEST_TMPDIR/judge"
  run "$AGENT_ASK" judge "$id"
  assert_failure 1
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: error'
  # An ask posted into a budget stop is judged by assume-due's rejudge_missed, one a pass: 2cNU0i and
  # YGMLab read not judged for 18h (2026-12-07). A judged one is not picked again.
  printf '#!/usr/bin/env bash\nexit 75\n' > "$BATS_TEST_TMPDIR/judge"
  local m n; m="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'merge the PR?' 2>/dev/null)"
  n="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'tag the release?' 2>/dev/null)"
  run "$AGENT_ASK" show "$m"; refute_line --regexp '^judge: '
  fake_judge "$(score ship_deploy "" "landing is standing authorization")"
  # Inside the guard plus its kill wait the post's own call may still run: neither is judged yet.
  rm -f "$BATS_TEST_TMPDIR/judge.calls"
  "$AGENT_ASK" assume-due 2>/dev/null
  assert [ ! -e "$BATS_TEST_TMPDIR/judge.calls" ]
  # Past it, one a pass, the least recently written first (validate-fix-agent-ask-t-70589c-eec25cb4).
  touch -d '-2 min' "$HOME/.agent/asks/demo/$m.md"; touch -d '-1 min' "$HOME/.agent/asks/demo/$n.md"
  "$AGENT_ASK" assume-due 2>/dev/null
  run "$AGENT_ASK" show "$m"; assert_line --regexp '^judged_at: '; refute_line 'judge: error'
  run "$AGENT_ASK" show "$n"; refute_line --regexp '^judge: '
  "$AGENT_ASK" assume-due 2>/dev/null
  run "$AGENT_ASK" show "$n"; assert_line --regexp '^judged_at: '
  rm -f "$BATS_TEST_TMPDIR/judge.calls"
  "$AGENT_ASK" assume-due 2>/dev/null
  assert [ ! -e "$BATS_TEST_TMPDIR/judge.calls" ]
}

@test "judge records its call and reason, and leaves the ask pending" {
  fake_judge "$(score ship_deploy "" "landing is standing authorization")"
  local id; id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'open the PR?')"
  run "$AGENT_ASK" judge "$id"
  assert_success
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: take-recommend'
  assert_line 'judge_reason: landing is standing authorization'
  assert_line 'judge_rule: ship_deploy'
  assert_line "judge_call: $(cat "$BATS_TEST_TMPDIR/judge.id")"
  assert_line 'status: pending'
  assert_line --regexp '^judged_at: .+'
  # the input carries the ask; the policy is the agent's PROMPT, added by agentctl-run
  run cat "$BATS_TEST_TMPDIR/judge.calls"
  assert_output --partial 'open the PR?'
  refute_output --partial 'Always `human`'
}

@test "judge: judge-eval's own promotion approval is never levelled, whatever the policy floor says" {
  fake_judge "$(SCORE_LEVEL=self score ship_deploy approve "fine")"
  local id; id="$("$AGENT_ASK" post --project demo --agent judge-eval --kind approval 'let the judge widen?')"
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: human'
  assert_line 'judge_rule: gate'
  refute_line --partial 'judge_level:'
}

@test "judge turns a call the ask cannot carry out into human" {
  fake_judge "$(score engineering_design)"
  local id; id="$(post demo 'no recommendation here?')"
  "$AGENT_ASK" judge "$id"
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: human'
}

@test "judge scores a pending ask again and replaces its old verdict, but leaves an answered one" {
  fake_judge "$(score knowledge "" "only you know")"
  local id; id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'open the PR?')"
  "$AGENT_ASK" judge "$id"
  run "$AGENT_ASK" show "$id"; assert_line 'judge: human'; assert_line 'judge_rule: knowledge'
  fake_judge "$(score ship_deploy "" "landing is standing authorization")"
  "$AGENT_ASK" judge "$id"
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: take-recommend'
  assert_line 'judge_rule: ship_deploy'
  assert_line 'judge_reason: landing is standing authorization'
  assert_equal "$(grep -c '^judge_rule: ' "$HOME/.agent/asks/demo/$id.md")" 1
  # negative control: an answered ask keeps the verdict it is scored on, and no call is made
  "$AGENT_ASK" answer "$id" no 2>/dev/null
  rm -f "$BATS_TEST_TMPDIR/judge.calls"
  run "$AGENT_ASK" judge "$id"
  assert_failure
  assert [ ! -e "$BATS_TEST_TMPDIR/judge.calls" ]
  run "$AGENT_ASK" show "$id"; assert_line 'judge: take-recommend'
}

@test "sweep judges the pending queue again, answers live classes as the judge and leaves the rest" {
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  local live shadow gate done
  live="$("$AGENT_ASK" post --project demo --options 'fix=fix it|wait=wait' --recommend fix 'fix the flake?')"
  shadow="$("$AGENT_ASK" post --project other --options 'a=one|b=two' --recommend a 'which mic?')"
  gate="$("$AGENT_ASK" post --project demo --kind approval 'merge #9?')"
  done="$("$AGENT_ASK" post --project demo --options 'x=x|y=y' --recommend x 'old?')"
  "$AGENT_ASK" answer "$done" y 2>/dev/null
  # the stale verdict an older policy left on the live one
  printf 'judge: human\njudge_reason: options are unlabeled\n' >> "$HOME/.agent/asks/demo/$live.md"
  cat > "$BATS_TEST_TMPDIR/judge" <<SH
#!/usr/bin/env bash
printf '%s\n' "\$*" >> "$BATS_TEST_TMPDIR/judge.calls"
case "\$*" in
  *'fix the flake?'*) printf '%s\n' '$(score ship_deploy "" "rules say fix failing CI yourself.")' ;;
  *) printf '%s\n' '$(score knowledge "" "only you can test the mic")' ;;
esac
SH
  chmod +x "$BATS_TEST_TMPDIR/judge"
  export AGENT_ASK_JUDGE_CMD="$BATS_TEST_TMPDIR/judge"
  sandbox_runner_on ask-judge
  run "$AGENT_ASK" sweep --all
  assert_success
  assert_line "demo	$live	answered fix	ship_deploy	rules say fix failing CI yourself."
  assert_line "other	$shadow	yours	knowledge	only you can test the mic"
  assert_line --regexp "^demo	$gate	yours	gate	"
  refute_output --partial "$done"
  run "$AGENT_ASK" show "$live"
  assert_line 'status: answered'; assert_line 'answer: fix'; assert_line 'answered_by: judge'
  refute_line 'judge_reason: options are unlabeled'
  run "$AGENT_ASK" show "$shadow"; assert_line 'status: pending'
  run "$AGENT_ASK" show "$gate"; assert_line 'status: pending'
  # an ask with no live session and no resume is filed as a row, saying the judge answered
  "$AGENT_ASK" deliver --all 2>/dev/null
  assert_called "notes ptask"
  assert_equal "$("$AGENT_ASK" list --all --pending | awk 'END { print NR }')" 2
}

@test "judge: a partial score and a failed call are error verdicts with their reason" {
  fake_judge "$(score engineering_design | jq -c 'del(.decisions[0].knowledge)')"
  local id; id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'open the PR?')"
  run "$AGENT_ASK" judge "$id"
  assert_failure
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: error'
  assert_line --partial 'judge_reason: the reply had no verdict'
  refute_line --partial 'judge_rule:'
  # no decisions is no score, never clear
  fake_judge '{"decisions":[],"reason":"x","answer":""}'
  id="$(post demo 'empty?')"
  run "$AGENT_ASK" judge "$id"
  assert_failure
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: error'
  # a call that fails says how, from its stderr
  printf '#!/usr/bin/env bash\necho "rate limited" >&2; exit 7\n' > "$BATS_TEST_TMPDIR/judge"
  id="$(post demo 'again?')"
  run "$AGENT_ASK" judge "$id"
  assert_failure
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: error'
  assert_line 'judge_reason: call failed (exit 7): rate limited'
}

@test "judge: the hour-gate rule is in the policy; a repo-level ci_capacity_ops ask is answered, a fleet-level one is not" {
  export AGENT_ASK_DELAY_RULES=ci_capacity_ops@repo=0
  sandbox_runner_on ask-judge
  local policy="$REPO_ROOT/.config/agent-ask/policy.md"
  # the model reads this text, so the test pins only its anchors: the hour, the cause fix, the doc, the young and unstated gate
  run grep -E '^- A merge gate the ask states has queued or run past about an hour' "$policy"
  assert_success
  assert_output --partial 'investigate and fix its cause'
  assert_output --partial '~/.local/src/docs/ci.md'
  assert_output --partial 'only minutes old, or one with no age stated, is not this rule'
  refute_output --regexp '[^ -~]'
  # a gate past an hour, grounded and reversible at repo level: the judge answers the recommendation
  fake_judge "$(SCORE_TYPE=ci_capacity_ops SCORE_LEVEL=repo score ci_capacity_ops)"
  local id; id="$("$AGENT_ASK" post --project demo --options 'wait=leave it open|investigate=find why the gate queued over an hour' --recommend investigate 'PR 12 gate queued over an hour: wait or investigate?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: answered'
  assert_line 'answered_by: judge'
  assert_line 'answer: investigate'
  assert_line 'judge_type: ci_capacity_ops'
  # negative control: the same gate scored fleet-wide is not answered, since only repo is live
  fake_judge "$(SCORE_TYPE=ci_capacity_ops SCORE_LEVEL=fleet score ci_capacity_ops)"
  id="$("$AGENT_ASK" post --project demo --options 'wait=leave it open|investigate=find why the pool queued over an hour' --recommend investigate 'every gate queued over an hour: wait or investigate?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  assert_line 'judge_type: ci_capacity_ops'
}

@test "judge: other is never live, even when DELAY_RULES names it" {
  export AGENT_ASK_DELAY_RULES='other@self=0 ship_deploy@repo=0'
  sandbox_runner_on ask-judge
  fake_judge "$(score other)"
  local id; id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'no type fits?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  assert_line 'judge: take-recommend'
  assert_line 'judge_rule: other'
  # negative control: the type beside it in the same list answers
  fake_judge "$(score ship_deploy)"
  id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'land it?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"; assert_line 'status: answered'
}

@test "judge: a reply scored on the picked act derives a park or a wait answerable and an outside act human-only" {
  # The derive layer only: the model's reading of policy.md (How to score) is checked live, by re-judging asks.
  # act <type> <criterion> <act>: a reply scoring one decision, the act the picked answer commits to (policy, How to score)
  act() { SCORE_TYPE=$1 score "$2" | jq -c --arg a "$3" '.decisions[0].decision = $a'; }
  check() {
    fake_judge "$1"
    local id; id="$("$AGENT_ASK" post --project demo --options "$2" --recommend "${2%%=*}" "$3")"
    "$AGENT_ASK" judge "$id"
    run "$AGENT_ASK" show "$id"
    assert_line "judge: $4"
    if [ "$4" = human ]; then assert_line 'judge_human_only: true'; else refute_line --partial 'judge_human_only'; fi
  }
  # rBINiU: park 611 rows, each kept with its links, is not bulk
  check "$(act cleanup_restructure cleanup_restructure 'park 611 rows, every row kept')" 'park=move them off the board, each kept|keep=leave them' 'what of the 611 old low rows?' take-recommend
  # fPyHyd: wait for the stuck check; the merge past it is the option turned down
  check "$(act proceed_or_hold proceed_or_hold 'wait for the queued DB job')" 'wait=wait for the job|admin=merge past it' 'wait for the stuck check or merge past it?' take-recommend
  # negative controls: the merge past red picked, and a public post, are outside acts
  check "$(act ship_deploy external 'merge PR 1661 past the unrun check')" 'admin=merge past it|wait=wait for the job' 'merge past the stuck check?' human
  check "$(act other external 'post the release note publicly')" 'post=post it publicly|hold=hold it' 'post the release note?' human
}

@test "judge: an approval with the judge off is human under the gate rule, with no call and no level" {
  local id; id="$("$AGENT_ASK" post --project demo --kind approval 'merge #2?')"
  "$AGENT_ASK" judge "$id"
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: human'
  assert_line 'judge_rule: gate'
  refute_line --partial 'judge_call:'
  refute_line --partial 'judge_level:'
}

@test "judge: a human_fact verdict is judged once more with what the human already said; no hits, one call" {
  sandbox_runner_on ask-judge
  printf '#!/usr/bin/env bash\necho "the razer monitor runs at 144 Hz"\n' > "$BATS_TEST_TMPDIR/mem0"
  chmod +x "$BATS_TEST_TMPDIR/mem0"
  export AGENT_ASK_MEM0_CMD="$BATS_TEST_TMPDIR/mem0"
  fake_judge "$(SCORE_TYPE=human_fact score knowledge)"
  "$AGENT_ASK" post --project demo 'what refresh rate is the razer monitor?' >/dev/null
  run grep -c '^## What the human already said' "$BATS_TEST_TMPDIR/judge.calls"
  assert_output '1'
  run grep -c 'what refresh rate is the razer monitor?' "$BATS_TEST_TMPDIR/judge.calls"
  assert_output '2'
  grep -qF -- '- mem0: the razer monitor runs at 144 Hz' "$BATS_TEST_TMPDIR/judge.calls"
  local f; f="$(the_ask)"
  run cat "$f"
  assert_line 'status: pending'
  assert_line 'judge_human_said: 1 lines'
  # a later pass judges it with the section, in one call
  : > "$BATS_TEST_TMPDIR/judge.calls"
  "$AGENT_ASK" judge "$(basename "$f" .md)"
  run grep -c 'what refresh rate is the razer monitor?' "$BATS_TEST_TMPDIR/judge.calls"
  assert_output '1'
  grep -q '^## What the human already said' "$BATS_TEST_TMPDIR/judge.calls"
  rm -rf "$HOME/.agent/asks/demo" "$BATS_TEST_TMPDIR/judge.calls"
  # a second call that fails leaves the first verdict
  cat > "$BATS_TEST_TMPDIR/judge-once" <<SH
#!/usr/bin/env bash
printf '%s\n' "\$*" >> "$BATS_TEST_TMPDIR/judge.calls"
[ "\$(grep -c 'what refresh rate' "$BATS_TEST_TMPDIR/judge.calls")" -le 1 ] || exit 7
printf '%s\n' '$(SCORE_TYPE=human_fact score knowledge "" "first verdict")'
SH
  chmod +x "$BATS_TEST_TMPDIR/judge-once"
  AGENT_ASK_JUDGE_CMD="$BATS_TEST_TMPDIR/judge-once" "$AGENT_ASK" post --project demo 'what refresh rate is the razer monitor?' >/dev/null
  run grep -c 'what refresh rate is the razer monitor?' "$BATS_TEST_TMPDIR/judge.calls"
  assert_output '2'
  run cat "$(the_ask)"
  assert_line 'judge: human'
  assert_line 'judge_reason: first verdict'
  refute_line --partial 'judge_human_said'
  assert [ ! -e "$(the_ask).first" ]
  rm -rf "$HOME/.agent/asks/demo" "$BATS_TEST_TMPDIR/judge.calls"
  # the project's lessons are the other source, with pick's heading left out
  printf '#!/usr/bin/env bash\nexit 0\n' > "$BATS_TEST_TMPDIR/mem0"
  mkdir -p "$BATS_TEST_TMPDIR/lessons"
  printf '%s\n' '# demo' '' '- **2026-11-01** The razer desk monitor is a 1440p panel at 144 Hz.' > "$BATS_TEST_TMPDIR/lessons/demo.md"
  export AGENT_ASK_LESSONS_DIR="$BATS_TEST_TMPDIR/lessons" AGENT_ASK_LESSONS_CMD="$REPO_ROOT/.local/bin/lessons"
  "$AGENT_ASK" post --project demo 'what refresh rate is the razer monitor?' >/dev/null
  grep -qF -- '- lesson: **2026-11-01** The razer desk monitor is a 1440p panel at 144 Hz.' "$BATS_TEST_TMPDIR/judge.calls"
  refute grep -q 'lesson: ## ' "$BATS_TEST_TMPDIR/judge.calls"
  rm -rf "$HOME/.agent/asks/demo" "$BATS_TEST_TMPDIR/judge.calls" "$BATS_TEST_TMPDIR/lessons"
  # negative control: no hits, one call and no section
  "$AGENT_ASK" post --project demo 'what refresh rate is the razer monitor?' >/dev/null
  run grep -c 'what refresh rate is the razer monitor?' "$BATS_TEST_TMPDIR/judge.calls"
  assert_output '1'
  refute grep -q 'What the human already said' "$BATS_TEST_TMPDIR/judge.calls"
  rm -rf "$HOME/.agent/asks/demo" "$BATS_TEST_TMPDIR/judge.calls"
  # negative control: another type with hits is judged once
  printf '#!/usr/bin/env bash\necho "the razer monitor runs at 144 Hz"\n' > "$BATS_TEST_TMPDIR/mem0"
  fake_judge "$(SCORE_TYPE=ship_deploy score knowledge)"
  "$AGENT_ASK" post --project demo 'what refresh rate is the razer monitor?' >/dev/null
  run grep -c 'what refresh rate is the razer monitor?' "$BATS_TEST_TMPDIR/judge.calls"
  assert_output '1'
}

# ar-9015: ask Kl5TLG was answered wait on the owner's note about a paused schedule while the watch's run was a real failure
@test "judge: a wait on a triage red with no current watch output goes to the human, one that cites the output now stands" {
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  local note='What ar-5746 found: the schedule was paused on 11-29 and is running again'
  fake_judge "$(SCORE_TYPE=ship_deploy score grounded wait "a paused schedule explains the red")"
  local id; id="$("$AGENT_ASK" post --project demo --blocker fleet-bench/triage:playground-nightly --options 'fix=fix it|wait=wait for the schedule' --recommend fix --context "$note" 'Tests (all) is red: fix, wait or drop?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: human'
  assert_line 'judge_rule: grounded'
  assert_line --partial 'judge_evidence: What the watch says now: (absent)'
  refute_line 'answered_by: judge'
  # negative control: the same wait with the watch's output in the context is answered
  id="$("$AGENT_ASK" post --project demo --blocker fleet-bench/triage:links --options 'fix=fix it|wait=wait for the schedule' --recommend fix --context "$note. What the watch says now: no run is in progress, the last ran green" 'Links is red: fix, wait or drop?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: answered'
  assert_line 'answer: wait'
  # the judge reads that output: it is in the prompt it is given, beside the owner's note
  run grep -c 'What the watch says now: no run is in progress' "$BATS_TEST_TMPDIR/judge.calls"
  assert_output 1
  # a wait on a blocker that is not a triage red is left to the judge
  id="$("$AGENT_ASK" post --project demo --blocker demo/other:thing --options 'fix=fix it|wait=wait for the schedule' --recommend fix --context "$note" 'Other is red: fix, wait or drop?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'answer: wait'
}
