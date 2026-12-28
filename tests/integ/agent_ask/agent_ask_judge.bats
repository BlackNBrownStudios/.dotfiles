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
  assert_line --partial 'judge_reason: an approval is the human'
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
  id="$(CLAUDE_CODE_SESSION_ID=sid-7 "$AGENT_ASK" post --project demo --options 'a=a|b=b' 'pick?')"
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

@test "judge: a reply with no type is no verdict" {
  fake_judge "$(score ship_deploy | jq -c 'del(.type)')"
  local id; id="$(post demo 'which?')"
  run "$AGENT_ASK" judge "$id"
  assert_failure
  run "$AGENT_ASK" show "$id"; assert_line 'judge: error'
}

@test "judge: its own answer wins over the recommendation, and judge_met lists what held" {
  fake_judge "$(score engineering_design no)"
  local id; id="$("$AGENT_ASK" post --project demo --options 'yes=do it|no=leave it' --recommend yes 'which?')"
  "$AGENT_ASK" judge "$id"
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: answer:no'
  assert_line 'judge_met: reversible grounded'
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
  run --separate-stderr env CLAUDE_CODE_SESSION_ID=sid-ab "$AGENT_ASK" post --project demo --options 'a=drop it|b=keep it' \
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
