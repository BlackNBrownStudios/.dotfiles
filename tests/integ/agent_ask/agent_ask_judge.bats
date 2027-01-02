#!/usr/bin/env bats
# agent-ask judge: the answer judge in shadow: its verdict and criteria, the policy, impact levels, and the asks it never takes.
# One file per ask at ~/.agent/asks/{project}/{id}.md, flat `key: value`; HOME is sandboxed, so ASKS_ROOT lands inside the test tmpdir.
# The setup and helpers are in common.bash beside it.

load 'common'

# human_hold <name> <by> <reason>: a hold file, as agent-hold set writes one.
human_hold() {
  mkdir -p "$HOME/.agent/holds"
  printf 'resource: %s\nkind: resource\nsince: 2026-11-19T16:39:08-0800\nby: %s\nroster: \ngranted: \nreason: %s\n' \
    "$1" "$2" "$3" > "$HOME/.agent/holds/$1"
}

@test "a hold the human set is no judge input, and a verdict naming one settles nothing" {
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  sandbox_runner_on ask-judge
  human_hold release-cut human 'No playground release until epic ucp-2709 lands'
  local opts='tag=cut the tag now|wait=wait for the release cleanup' id
  # A hold narrows by agent-hold grant, which the queue's gate reads, never by its reason text.
  fake_judge "$(score external wait | jq -c '.settled_by = "hold:release-cut"')"
  id="$("$AGENT_ASK" post --project demo --options "$opts" --recommend tag 'cut the release tag?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  refute_line 'answered_by: hold'
  refute grep -q 'release-cut' "$BATS_TEST_TMPDIR/judge.calls"
  run "$AGENT_ASK" sweep demo
  refute_output --partial 'hold release-cut'
  grep -qx 'status: pending' "$(ask_file "$id")"
}

@test "judge scores an approval's level and never answers it: the judge stays the human, the rule gate" {
  fake_judge "$(SCORE_LEVEL=repo score ship_deploy approve "fine to merge")"
  local id; id="$("$AGENT_ASK" post --project demo --kind approval 'merge #1?')"
  run "$AGENT_ASK" judge "$id"
  assert_success
  grep -q -- "## The ask" "$BATS_TEST_TMPDIR/judge.calls"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  assert_line 'judge: human'
  assert_line 'judge_rule: gate'
  assert_line 'judge_level: repo'
  assert_line --partial 'judge_call:'
  assert_line --partial 'judge_reason: an approval with no recommendation is the human'
  refute_line --partial 'answer: approve'
  refute_line --partial 'judge_settled_by:'
  # A level once scored stands: another pass makes no second call.
  local calls; calls="$(grep -c -- '## The ask' "$BATS_TEST_TMPDIR/judge.calls")"
  run "$AGENT_ASK" judge "$id"
  assert_success
  assert_equal "$(grep -c -- '## The ask' "$BATS_TEST_TMPDIR/judge.calls")" "$calls"
}

@test "judge: an approval the judge cannot score stays unlevelled, so it pages" {
  printf '#!/usr/bin/env bash\nexit 1\n' > "$BATS_TEST_TMPDIR/judge"
  chmod +x "$BATS_TEST_TMPDIR/judge"
  export AGENT_ASK_JUDGE_CMD="$BATS_TEST_TMPDIR/judge"
  sandbox_runner_on ask-judge
  local id; id="$("$AGENT_ASK" post --project demo --kind approval 'merge #3?')"
  run "$AGENT_ASK" judge "$id"
  assert_failure
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: error'
  refute_line --partial 'judge_level:'
}

@test "count --all is Home's Question figure through hub-figure, ? when unread; a project's count is its own pending files" {
  post demo 'ship it?' >/dev/null
  printf '#!/bin/sh\n[ "$1" = needs_question ] && echo 17 || echo "?"\n' >"$SANDBOX/bin/hub-figure"
  chmod +x "$SANDBOX/bin/hub-figure"
  assert_equal "$("$AGENT_ASK" count --all)" 17
  assert_equal "$("$AGENT_ASK" count demo)" 1
  # Negative control: an unread figure, no count; never a 0. A reader that fails, not a removed
  # one: removed, PATH found the workstation's own hub-figure and its live count (ar-4589).
  printf '#!/bin/sh\nexit 1\n' >"$SANDBOX/bin/hub-figure"
  assert_equal "$("$AGENT_ASK" count --all)" '?'
}

# 2026-11-07: the judge answered itX9A3 under a queued phase, and agent-queue releases an ask only
# on the human's answer, so the phase would have waited for good.
@test "sweep answers live an ask a queue item waits on, as it does a free one" {
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0 AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  local held free
  held="$("$AGENT_ASK" post --project demo --options 'fix=fix it|wait=wait' --recommend fix 'fix the flake?')"
  free="$("$AGENT_ASK" post --project other --options 'fix=fix it|wait=wait' --recommend fix 'fix the flake too?')"
  AQ="$AGENT_ASK_QUEUE_CMD" legacy p3 "tags: ask:$held=fix tier3" --project demo "the live phase" >/dev/null
  fake_judge "$(score ship_deploy "" "rules say fix failing CI yourself.")"
  run "$AGENT_ASK" sweep --all
  assert_success
  run "$AGENT_ASK" show "$held"; assert_line 'answered_by: judge'
  run "$AGENT_ASK" show "$free"; assert_line 'answered_by: judge'
}

@test "a judge answer typed into a live session names the judge, its rule and its reason" {
  sandbox_runner_on ask-resume
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  printf '{"session_id":"sid-7","pane":"%%7","status":"idle"}\n' > "$NOTES_FIXTURE/agent-panel.list"
  local id; id="$(CLAUDE_CODE_SESSION_ID=sid-7 "$AGENT_ASK" post --project demo --options 'fix=fix it|wait=wait' --recommend fix 'fix it here?')"
  fake_judge "$(score ship_deploy "" "rules say fix failing CI yourself.")"
  "$AGENT_ASK" sweep demo >/dev/null; "$AGENT_ASK" deliver --all 2>/dev/null
  assert_called "agent-panel send --pane %7 Answer to ask $id: fix (the judge, ship_deploy: rules say fix failing CI yourself; the human can override in this session)"
  # negative control: a human answer keeps the plain text
  id="$(CLAUDE_CODE_SESSION_ID=sid-7 "$AGENT_ASK" post --no-recommend knowledge --project demo --options 'a=a|b=b' 'pick?')"
  "$AGENT_ASK" answer "$id" b 2>/dev/null; "$AGENT_ASK" deliver --all 2>/dev/null
  assert_called "agent-panel send --pane %7 Answer to ask $id: b"
}

@test "judge: prose around a verdict is an error (negative control)" {
  fake_judge 'thinking...
ASK-JUDGE-START
{"call":"human","rule":"taste","answer":"","reason":"x"}
ASK-JUDGE-END'
  id="$(SETTINGS_OVERRIDES="$(judge_off)" post demo 'wrapped?')"
  run "$AGENT_ASK" judge "$id"
  assert_failure
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: error'
}

@test "judge: grounded is noted, never a stop: a live type answers, a shadow type only says so" {
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  sandbox_runner_on ask-judge
  fake_judge "$(SCORE_TYPE=ship_deploy score not-grounded)"
  local id; id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'ship it?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: answered'
  assert_line 'answered_by: judge'
  assert_line 'judge_met: reversible'
  # negative control: the same score on a type that is not live stays with the human
  fake_judge "$(SCORE_TYPE=engineering_design score not-grounded)"
  id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'quarantine it?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  assert_line 'judge_rule: engineering_design'
}

@test "judge: the policy, the schema and the derive name the same criteria and types" {
  . "$REPO_ROOT/.local/lib/judge.sh"
  local policy schema derive="$REPO_ROOT/.local/lib/judge.sh" file="$REPO_ROOT/.config/agent-ask/policy.md"
  local verdict="$REPO_ROOT/.config/agent-ask/verdict.schema.json"
  policy=$(agent-core judge rules "$file" | grep -vx gate | sort)
  schema=$(jq -r '.properties.decisions.items.properties | keys[] | select(. != "decision" and . != "impact")' "$verdict" | sort)
  assert_equal "$policy" "$schema"
  assert_equal "$(printf '%s\n' $JUDGE_HUMAN_CRITERIA $JUDGE_NEEDED_CRITERIA grounded | sort)" "$schema"
  types() { sed -n 's/^- `\([a-z_]*\)`: .*/\1/p' "$1" | sort; }
  assert_equal "$(types "$file")" "$(jq -r '.properties.type.enum[]' "$verdict" | sort)"
  assert [ "$(types "$file" | wc -l)" -ge 13 ]
  # negative control: a type dropped from the policy no longer matches the schema
  sed '/^- `ship_deploy`/d' "$file" > "$BATS_TEST_TMPDIR/policy.md"
  refute [ "$(types "$BATS_TEST_TMPDIR/policy.md")" = "$(jq -r '.properties.type.enum[]' "$verdict" | sort)" ]
}

@test "judge: every policy rule id is a hard stop, so no DELAY_RULES row can name one" {
  . "$REPO_ROOT/.local/lib/judge.sh"
  local id; for id in $(agent-core judge rules "$REPO_ROOT/.config/agent-ask/policy.md"); do
    [[ " $JUDGE_HARD_STOPS " == *" $id "* ]] || fail "$id is not in JUDGE_HARD_STOPS"
  done
  local t; for t in product_taste human_fact human_physical_action credential_or_account ci_capacity_ops other; do
    [[ " $JUDGE_HARD_STOPS " == *" $t "* ]] || fail "$t is not in JUDGE_HARD_STOPS"
  done
}

@test "judge: impact is recorded as judge_level, a bundle takes its widest item, external or irreversible is human-only beside it" {
  local id
  id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'open the PR?')"
  fake_judge "$(SCORE_LEVEL=repo score ship_deploy)"
  "$AGENT_ASK" judge "$id"
  run "$AGENT_ASK" show "$id"
  assert_line 'judge_level: repo'; assert_line 'judge_level_evidence: q impact'; assert_line 'judge_level_raised: false'
  refute_line --partial 'judge_human_only'
  fake_judge "$(jq -cs '{type: .[0].type, decisions: map(.decisions[0]), reason: "x", answer: ""}' \
    <(score ship_deploy) <(SCORE_LEVEL=fleet score ship_deploy))"
  "$AGENT_ASK" judge "$id"
  run "$AGENT_ASK" show "$id"
  assert_line 'judge_level: fleet'; assert_line 'judge_level_raised: false'
  assert_equal "$(grep -c '^judge_level: ' "$(ask_file "$id")")" 1
  local c; for c in external not-reversible; do
    fake_judge "$(SCORE_LEVEL=repo score "$c")"
    "$AGENT_ASK" judge "$id"
    run "$AGENT_ASK" show "$id"
    # human-only is a flag beside the judge's own level, never a level, and no floor raised it
    assert_line 'judge_level: repo'; assert_line 'judge_level_evidence: q impact'; assert_line 'judge_level_raised: false'
    assert_line 'judge_human_only: true'; assert_line 'judge: human'
  done
  assert_line 'judge_human_only_evidence: q not'
  assert_equal "$(grep -c '^judge_human_only: ' "$(ask_file "$id")")" 1
  run "$AGENT_ASK" trace "$id" --json
  assert_output --partial 'level repo; human-only'
  refute_output --partial 'raised by a floor name'
  # negative control: the next verdict with no human-stop rule drops the flag
  fake_judge "$(score ship_deploy)"
  "$AGENT_ASK" judge "$id"
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: take-recommend'; refute_line --partial 'judge_human_only'
}

@test "post: an ask naming the judge's own authority is an approval and never reaches the judge" {
  export AGENT_ASK_PROMPT="$REPO_ROOT/.config/agent-ask/policy.md"
  sandbox_runner_on ask-judge
  fake_judge "$(score agent_policy)"
  run --separate-stderr "$AGENT_ASK" post --project demo --options 'a=add ship_deploy=0 to DELAY_RULES|b=leave it' --recommend a --context 'ship_deploy is the type of ask that ships a change; DELAY_RULES lists the types the judge answers' 'let the judge answer more?'
  assert_success
  assert_equal "$stderr" "agent-ask post: the ask names DELAY_RULES, the judge's own authority, so it is an approval for the human"
  local id="$output"
  run "$AGENT_ASK" show "$id"
  assert_line 'kind: approval'; assert_line 'judge: human'; assert_line 'judge_rule: gate'
  assert [ ! -e "$BATS_TEST_TMPDIR/judge.calls" ]
  # a gate naming one is raised to an approval the same way
  rm -f "$BATS_TEST_TMPDIR/judge.calls"
  id="$("$AGENT_ASK" post --project demo --kind gate --options 'a=raise the cap in ask-judge.conf|b=leave it' --recommend a --context 'ask-judge.conf is the judge settings file' 'raise the judge cap?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"; assert_line 'kind: approval'; assert_line 'judge_rule: gate'
  assert [ ! -e "$BATS_TEST_TMPDIR/judge.calls" ]
  # negative control: an ask naming no authority name goes to the judge as a question
  id="$("$AGENT_ASK" post --project demo --options 'a=add the test|b=leave it' --recommend a 'add the missing test?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'kind: question'
  assert [ -e "$BATS_TEST_TMPDIR/judge.calls" ]
  # a question posted before the floor existed is held to it when judged again
  rm "$BATS_TEST_TMPDIR/judge.calls"
  id="$(AGENT_ASK_PROMPT=/nonexistent SETTINGS_OVERRIDES="$(judge_off)" "$AGENT_ASK" post --project demo --options 'a=raise JUDGE_HARD_STOPS|b=leave it' --recommend a --context 'JUDGE_HARD_STOPS lists the asks the judge never answers' 'trim the hard stops?')"
  run "$AGENT_ASK" show "$id"; assert_line 'kind: question'
  "$AGENT_ASK" judge "$id"
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: human'; assert_line 'judge_rule: gate'; refute_line --partial 'judge_level'
  assert [ ! -e "$BATS_TEST_TMPDIR/judge.calls" ]
}

# drop_ask <slug> [<resume>]: PVqj0D's shape (ar-5962), an ask whose resume cancels a queue item.
drop_ask() {
  CLAUDE_CODE_SESSION_ID="sid-$1" "$AGENT_ASK" post --project demo --options 'drop=drop the row as moot|keep=keep it open' --recommend drop \
    --context "$1 is a queue item" --resume "${2:-run: agent-queue drop $1 --why moot --ask <id>}" "$1 is moot; drop it?"
}

# drop_items: hc-820, a #requested row dispatch promoted as in 67SUbf; mine, the human's own add; chore, a shepherd's.
drop_items() {
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  AGENT_CALLER_FAKE='{"kind":"dispatch"}' "$AGENT_ASK_QUEUE_CMD" add --project demo --from board:demo:hc-820 --tags requested --slug hc-820 "take back a lent seat" >/dev/null
  "$AGENT_ASK_QUEUE_CMD" add --project demo --from human --slug mine "the human's own add" >/dev/null
  AGENT_CALLER_FAKE='{"kind":"dispatch"}' "$AGENT_ASK_QUEUE_CMD" add --project demo --from shepherd --slug chore "a shepherd chore" >/dev/null
}

@test "judge: an answer that could take the human's work off the queue is held for them; one that drops nothing is the judge's (ar-5962)" {
  drop_items
  sandbox_runner_on ask-judge
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  fake_judge "$(score ship_deploy "" "the lending code is gone.")"
  # The 67SUbf case: the resume cancels a #requested row. The ask stays a question and the judge rules on it,
  # but its drop is held for the human.
  run --separate-stderr drop_ask hc-820
  assert_success
  local id="$output"
  assert_equal "$stderr" ""
  run "$AGENT_ASK" show "$id"
  assert_line 'kind: question'; assert_line 'status: pending'; assert_line 'judge: human'; assert_line 'judge_rule: gate'
  assert_line --partial 'judge_reason: its answer drop could take hc-820 off the queue, work the human asked for'
  refute_line 'answered_by: judge'
  assert [ -e "$BATS_TEST_TMPDIR/judge.calls" ]
  assert_equal "$("$AGENT_ASK" count demo)" 1
  # from: human and a return --drop: the same.
  id="$(drop_ask mine 'run: agent-queue return mine --why moot --drop' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"; assert_line 'kind: question'; assert_line 'status: pending'; assert_line 'judge: human'
  # A drop option on an ask naming the item, with no resume, is the answer cancel_guard reads: drop is held.
  id="$(CLAUDE_CODE_SESSION_ID=sid-o "$AGENT_ASK" post --project demo --options 'drop=drop hc-820|keep=keep it' --recommend drop \
    --context 'hc-820 is a queue item' 'drop hc-820 as moot?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'; assert_line 'judge: human'; assert_line 'judge_rule: gate'
  # An agent's drop is refused on it; its keep drops nothing and goes through.
  run env AGENT_QUEUE_ITEM=ar-1 "$AGENT_ASK" answer "$id" drop
  assert_failure 4
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'; assert_line 'judge_held_answer: drop'
  run env AGENT_QUEUE_ITEM=ar-1 "$AGENT_ASK" answer "$id" keep
  assert_success
  run "$AGENT_ASK" show "$id"; assert_line 'answer: keep'
  # The same ask recommending keep: the judge answers it (2cwwjk, Wx4WhQ: return and park waited on the human).
  id="$(CLAUDE_CODE_SESSION_ID=sid-k "$AGENT_ASK" post --project demo --options 'drop=drop hc-820|keep=keep it' --recommend keep \
    --context 'hc-820 is a queue item' 'keep hc-820 open?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"; assert_line 'kind: question'; assert_line 'answered_by: judge'; assert_line 'answer: keep'
  # With no options it offers drop|keep, so the human's drop lets the session's cancel through cancel_guard.
  id="$(CLAUDE_CODE_SESSION_ID=sid-n "$AGENT_ASK" post --project demo --context 'hc-820 is a queue item' \
    --resume 'run: agent-queue drop hc-820 --why moot --ask <id>' 'is hc-820 moot now?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"; assert_line 'kind: question'; assert_line 'options: drop|keep'
  "$AGENT_ASK" answer "$id" drop
  run "$AGENT_ASK_QUEUE_CMD" drop hc-820 --why moot --ask "$id"
  assert_success
  # Negative control: the same ask for work the human did not ask for is answered drop by the judge.
  run --separate-stderr drop_ask chore
  assert_success
  run "$AGENT_ASK" show "$output"
  assert_line 'kind: question'; assert_line 'answered_by: judge'; assert_line 'answer: drop'
  # PVqj0D's a|b options: no answer of the human's could pass cancel_guard, so post refuses it and files nothing.
  local n; n="$(find "$HOME/.agent/asks" -name '*.md' | wc -l)"
  run --separate-stderr env CLAUDE_CODE_SESSION_ID=sid-ab "$AGENT_ASK" post --no-recommend knowledge --project demo --options 'a=drop it|b=keep it' \
    --context 'mine is a queue item' --resume 'run: agent-queue drop mine --why moot --ask <id>' 'drop mine?'
  assert_failure 2
  [[ "$stderr" == *"post it again with --options 'drop="* ]]
  assert_equal "$(find "$HOME/.agent/asks" -name '*.md' | wc -l)" "$n"
  # A queue it cannot read holds any answer of an ask that runs agent-queue; one that does not is the judge's.
  id="$(AGENT_ASK_QUEUE_CMD=false drop_ask chore 2>/dev/null)"
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'; assert_line 'judge: human'
  id="$(AGENT_ASK_QUEUE_CMD=false CLAUDE_CODE_SESSION_ID=sid-q "$AGENT_ASK" post --project demo 'is the lint green?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"; assert_line 'kind: question'; refute_line 'judge_rule: gate'
}

@test "assume-due and sweep hold for the human an older ask that could take their work off the queue (ar-5962)" {
  drop_items
  sandbox_runner_on ask-judge
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=30
  fake_judge "$(score ship_deploy "" "the lending code is gone.")"
  # Posted before the rule, which found no human work: a question, armed.
  local a b
  a="$(AGENT_ASK_QUEUE_CMD=true drop_ask hc-820 2>/dev/null)"; b="$(AGENT_ASK_QUEUE_CMD=true drop_ask chore 2>/dev/null)"
  run "$AGENT_ASK" show "$a"; assert_line 'kind: question'; assert_line 'assume_answer: drop'
  due "$a"
  run --separate-stderr "$AGENT_ASK" assume-due
  assert_success
  [[ "$stderr" == *"$a not assumed: it could take hc-820 off the queue, work the human asked for"* ]]
  run "$AGENT_ASK" show "$a"; assert_line 'status: pending'; refute_line --partial 'assume_at:'
  # sweep judges it again and holds it for the human, never answered live.
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  "$AGENT_ASK" sweep demo >/dev/null
  run "$AGENT_ASK" show "$a"
  assert_line 'status: pending'; assert_line 'judge: human'; assert_line 'judge_rule: gate'
  refute_line 'answered_by: judge'
  # Negative control: the same sweep answers the chore's ask.
  run "$AGENT_ASK" show "$b"; assert_line 'status: answered'; assert_line 'answered_by: judge'
}

# ar-8459: an approval to drop a duplicate or already-done item of the human's is refused when agent-queue drop settles it.
@test "post: an approval to drop the human's duplicate item with a live twin is refused and points at agent-queue drop" {
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  "$AGENT_ASK_QUEUE_CMD" add --project demo --slug lib-p6 --from human "chore(x): the human's phase" >/dev/null
  AGENT_CALLER_FAKE='{"kind":"dispatch"}' "$AGENT_ASK_QUEUE_CMD" add --project demo --slug lib-p3 --from shepherd "chore(x): the same change" >/dev/null
  before="$("$AGENT_ASK" list --all --pending | awk 'END { print NR }')"
  run --separate-stderr "$AGENT_ASK" post --project demo --options 'drop=cancel the duplicate|keep=leave it queued' --recommend drop 'Drop the duplicate queue item lib-p6, which lib-p3 already does?'
  assert_failure
  [[ "$stderr" == *"lib-p6 has evidence it needs no run"*"agent-queue drop lib-p6 --dup-of lib-p3"* ]]
  assert_equal "$("$AGENT_ASK" list --all --pending | awk 'END { print NR }')" "$before"
  # negative controls: no duplicate wording, or no live twin, posts as before
  run "$AGENT_ASK" post --project demo --options 'drop=cancel it|keep=leave it queued' --recommend drop 'Drop lib-p6, which waits on lib-p3?'
  assert_success
  run "$AGENT_ASK" post --project demo --options 'drop=cancel the duplicate|keep=leave it queued' --recommend drop 'Drop the duplicate queue item lib-p6?'
  assert_success
}

@test "a verdict naming an older ask on the same question joins it and cancels the new one" {
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  sandbox_runner_on ask-judge
  local first second third opts='done=I logged it in|later=not now'
  first="$(SETTINGS_OVERRIDES="$(judge_off)" CLAUDE_CODE_SESSION_ID=sid-a "$AGENT_ASK" post --no-recommend knowledge --project demo --options "$opts" 'log Codex in on razer?')"
  aged "$first" '-1 hour'
  fake_judge "$(score knowledge "" | jq -c --arg t "ask:$first" '.settled_by = $t')"
  run --separate-stderr env CLAUDE_CODE_SESSION_ID=sid-b "$AGENT_ASK" post --no-recommend knowledge --project other --options "$opts" 'sign Codex in on razer?'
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
  third="$(SETTINGS_OVERRIDES="$(judge_off)" CLAUDE_CODE_SESSION_ID=sid-c "$AGENT_ASK" post --no-recommend knowledge --project third --options "$opts" 'codex login on razer?')"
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
  run env CLAUDE_CODE_SESSION_ID=sid-d "$AGENT_ASK" post --no-recommend knowledge --project fourth --options "$opts" 'codex on razer again?'
  refute_output "$first"
  grep -qx 'status: pending' "$(ask_file "$output")"
}

# validate-settings-page-p10-94b9ecf7: a refused call (agentctl-run's exit 75 for an off runner) dropped the verdict the ask had.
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

@test "judge: every human criterion beats the type, but an earlier answer alone yields to the recommendation on an undoable act" {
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
  # an undoable act that only goes against an earlier answer takes the recommendation
  local past c; past="$(score against-precedent)"
  fake_judge "$past"
  id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'move the check?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'answered_by: judge'
  assert_line 'answer: yes'
  assert_line 'judge_rule: ship_deploy'
  assert_line --regexp '^judge_met: .*against-precedent'
  # once the human turns that down, the same choice is theirs again, by the disagreement's id
  "$AGENT_ASK" answer --by human "$id" no
  sed -i 's/^judge_override_at: .*/judge_override_at: 2026-11-01T10:00:00-0800/' "$(ask_file "$id")"
  local again; again="$(jq -c --arg e "$id: the human chose no" '.decisions[0]["against-precedent"].evidence = $e' <<<"$past")"
  # held <rule> <verdict> [post flags]: the ask stays the human's under that rule
  held() {
    local rule="$1"; fake_judge "$2"; shift 2
    id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' "$@" "case $((++n)) of $rule?" 2>/dev/null)"
    run "$AGENT_ASK" show "$id"
    assert_line 'status: pending'
    assert_line "judge_rule: $rule"
  }
  local n=0
  held against-precedent "$again" --recommend yes
  # a machine added, CI resized or a production delete stays theirs, with an earlier answer in the way or not
  for c in fleet-scope ci-capacity external; do
    held "$c" "$(score "$c")" --recommend yes
  done
  held external "$(jq -c '.decisions[0].external = {evidence: "q", met: true}' <<<"$past")" --recommend yes
  held against-precedent "$(jq -c '.decisions[0]["fleet-scope"] = {evidence: "q", met: true}' <<<"$past")" --recommend yes
  held against-precedent "$(jq -c '.decisions[0]["ci-capacity"] = {evidence: "q", met: true}' <<<"$past")" --recommend yes
  held against-precedent "$(jq -c '.decisions[0].reversible = {evidence: "q", met: false}' <<<"$past")" --recommend yes
  # so does one with no recommendation, a different answer of the judge's own, or a type with no cell
  held against-precedent "$past"
  held against-precedent "$(score against-precedent no)" --recommend yes
  held against-precedent "$(SCORE_TYPE=product_taste score against-precedent)" --recommend yes
  assert_line 'judge: human'
  # one that waits on its delay leans to the recommendation, and an agent may not answer it meanwhile
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=240
  held ship_deploy "$past" --recommend yes
  assert_line 'judge: take-recommend'
  run "$AGENT_ASK" answer --by agent "$id" no
  assert_failure
  assert_output --partial 'it goes against what the human decided before'
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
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

@test "judge: the hour-gate rule is in the policy; a ci_capacity_ops ask stays with the human even when DELAY_RULES names it" {
  export AGENT_ASK_DELAY_RULES='ci_capacity_ops@repo=0 engineering_design@repo=0'
  sandbox_runner_on ask-judge
  local policy="$REPO_ROOT/.config/agent-ask/policy.md"
  # the model reads this text, so the test pins only its anchors: the hour, the cause fix, the doc, the young and unstated gate
  run grep -E '^- A merge gate the ask states has queued or run past about an hour' "$policy"
  assert_success
  assert_output --partial 'investigate and fix its cause'
  assert_output --partial '~/.local/src/docs/ci.md'
  assert_output --partial 'only minutes old, or one with no age stated, is not this rule'
  refute_output --regexp '[^ -~]'
  # the type is a hard stop, so its row is refused: the card says what the judge would do, and the ask waits
  fake_judge "$(SCORE_TYPE=ci_capacity_ops SCORE_LEVEL=repo score ci_capacity_ops)"
  local id; id="$("$AGENT_ASK" post --project demo --options 'wait=leave it open|investigate=find why the gate queued over an hour' --recommend investigate 'PR 12 gate queued over an hour: wait or investigate?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  assert_line 'judge: take-recommend'
  assert_line 'judge_type: ci_capacity_ops'
  refute_line --partial 'assume_at:'
  # negative control: the row beside it is live, so the refusal is the type's own
  fake_judge "$(SCORE_TYPE=engineering_design SCORE_LEVEL=repo score engineering_design)"
  id="$("$AGENT_ASK" post --project demo --options 'split=split the file|whole=leave it whole' --recommend split 'split the slow test file?' 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: answered'
  assert_line 'answered_by: judge'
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
  printf '#!/usr/bin/env bash\nprintf "m1\\t0.9\\tthe razer monitor runs at 144 Hz\\n"\n' > "$BATS_TEST_TMPDIR/mem0"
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
  # ar-13016: a pass whose mem0 search fails keeps the earlier count, so the next pass searches again
  AGENT_ASK_MEM0_CMD=false "$AGENT_ASK" judge "$(basename "$f" .md)"
  run cat "$f"
  assert_line 'judge_human_said: 1 lines'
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
  printf '#!/usr/bin/env bash\nprintf "m1\\t0.9\\tthe razer monitor runs at 144 Hz\\n"\n' > "$BATS_TEST_TMPDIR/mem0"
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
