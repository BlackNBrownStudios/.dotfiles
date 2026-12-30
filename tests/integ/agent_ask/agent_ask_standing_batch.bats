#!/usr/bin/env bats
# agent-ask standing orders from precedent and the daily Decisions batch.
# One file per ask at ~/.agent/asks/{project}/{id}.md, flat `key: value`; HOME is sandboxed, so ASKS_ROOT lands inside the test tmpdir.
# The setup and helpers are in common.bash beside it.

load 'common'

# -- standing orders from precedent --

# seed_answered <project> <kind> <question> <answer> [<answered_by>] [<resume>] [<days old>] [<status>]: one answered ask file.
seed_answered() {
  local d="$HOME/.agent/asks/$1" id; mkdir -p "$d"
  id="s$(find "$HOME/.agent/asks" -name 's*.md' | wc -l)"
  printf 'id: %s\nproject: %s\nkind: %s\nstatus: %s\nquestion: %s\noptions: yes|no\nrecommend: yes\nanswer: %s\nanswered_by: %s\nanswered_at: %s\nresume: %s\ncreated: %s\n' \
    "$id" "$1" "$2" "${8-answered}" "$3" "$4" "${5-human}" "$(date -d "${7-0} days ago" +%Y-%m-%dT%H:%M:%S%z)" "${6-}" "$(date +%Y-%m-%dT%H:%M:%S%z)" > "$d/$id.md"
}

@test "standing: the same human answer three times running to one ask shape is a candidate; nothing else is" {
  local n
  for n in 11 12 13; do seed_answered demo approval "Start board row demo-$n again after its last $n runs failed?" yes; done
  # negative controls: two answers only; the last three differ; the judge's answers; a resume of its own;
  # an answer the human gave in another kind; a shape that is already an order
  for n in 1 2; do seed_answered two approval "Open the door $n?" yes; done
  for n in yes no yes; do seed_answered mixed approval "Pick a door $n?" "$n"; done
  for n in 1 2 3; do seed_answered judged question "Merge PR $n?" yes judge; done
  for n in 1 2 3; do seed_answered resumed approval "Send the post \"title $n\"?" yes human 'run: resume x'; done
  for n in 1 2 3; do seed_answered ordered approval "Rebase branch $n?" yes; done
  # ... another kind; answers older than STANDING_DAYS; a cancelled ask; long questions that differ only past 140 characters
  for n in 1 2 3; do seed_answered notice info "Read the notice $n?" yes; done
  for n in 1 2 3; do seed_answered stale approval "Prune cache $n?" yes human '' 90; done
  for n in 1 2 3; do seed_answered gone approval "Drop table $n?" yes human '' 0 cancelled; done
  local long="Start the very long board row again after the flaky test in the shared harness failed in its last runs on the nightly and the fix is still waiting on review from the owner so"
  for n in alpha beta gamma; do seed_answered longq approval "$long $n?" yes; done
  printf '%s\n' 'ordered/approval/rebase branch N?=yes' > "$BATS_TEST_TMPDIR/standing.conf"
  export AGENT_ASK_STANDING_FILE="$BATS_TEST_TMPDIR/standing.conf"
  run "$AGENT_ASK" standing
  assert_success
  assert_equal "$(grep -c . <<<"$output")" 1
  assert_output --regexp '^demo	approval	start board row demo-N again after its last N runs failed\?	yes	3	'
  # the bar is the conf's: at 4 the three are not enough
  AGENT_ASK_STANDING_BAR=4 run "$AGENT_ASK" standing
  assert_success
  assert_output ''
}

@test "standing --propose files each candidate once as a queue-verb proposal; nothing reaches the conf" {
  local n
  for n in 11 12 13; do seed_answered demo approval "Start board row demo-$n again after its last $n runs failed?" yes; done
  printf '#!/usr/bin/env bash\nprintf "%%s\\n" "$*" >> "%s"\n' "$BATS_TEST_TMPDIR/propose.calls" > "$BATS_TEST_TMPDIR/propose"
  chmod +x "$BATS_TEST_TMPDIR/propose"
  export AGENT_ASK_PROPOSE_CMD="$BATS_TEST_TMPDIR/propose" AGENT_ASK_STANDING_FILE="$BATS_TEST_TMPDIR/standing.conf"
  run "$AGENT_ASK" standing --propose
  assert_success
  assert_output ''
  run cat "$BATS_TEST_TMPDIR/propose.calls"
  assert_equal "$(grep -c . <<<"$output")" 1
  assert_output --partial 'add --stream standing-orders --project agent-runtime --verb queue --key standing/demo/approval/'
  assert_output --partial 'demo/approval/start board row demo-N again after its last N runs failed?=yes'
  assert [ ! -e "$BATS_TEST_TMPDIR/standing.conf" ]
}

@test "post: a standing order answers a plain ask of its shape at post; a resume, a critical ask, a floor ask or an answer outside the options stays the human's" {
  sandbox_runner_on ask-judge
  fake_judge "$(score ship_deploy "" "fine")"
  export AGENT_ASK_STANDING_FILE="$BATS_TEST_TMPDIR/standing.conf"
  printf '%s\n' 'demo/approval/start board row demo-N again after its last N runs failed?=YES' \
    'demo/question/start board row demo-N again after its last N runs failed?=yes' > "$BATS_TEST_TMPDIR/standing.conf"
  run --separate-stderr "$AGENT_ASK" post --project demo --kind approval --options 'yes=go|no=stop' \
    'Start board row demo-14 again after its last 4 runs failed?'
  assert_success
  local f; f="$(the_ask)"
  [[ "$output" == "$(basename "$f" .md)" ]]
  [[ "$stderr" == *"Answered by a standing order (demo/approval/start board row demo-N again after its last N runs failed?): yes."* ]]
  run cat "$f"
  assert_line 'status: answered'
  assert_line 'answer: yes'
  assert_line 'answered_by: judge'
  assert_line --partial 'standing_order: demo/approval/start board row demo-N'
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: an ask with a resume of its own is a send or a step, so the human answers it
  run "$AGENT_ASK" post --project demo --kind approval --options 'yes=go|no=stop' --resume 'echo go' \
    'Start board row demo-14 again after its last 4 runs failed?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: another project's ask of the same words
  run "$AGENT_ASK" post --project other --kind approval --options 'yes=go|no=stop' \
    'Start board row demo-14 again after its last 4 runs failed?'
  assert_success
  run cat "$(the_ask other)"
  assert_line 'status: pending'
  rm -rf "$HOME/.agent/asks/other"
  # negative control: the judge sent it to the human as critical (external), whatever the order says
  fake_judge "$(score external "" "it posts")"
  run "$AGENT_ASK" post --project demo --options 'yes=go|no=stop' --recommend yes \
    'Start board row demo-14 again after its last 4 runs failed?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: an answer that is not one of the ask's options
  fake_judge "$(score ship_deploy "" "fine")"
  printf '%s\n' 'demo/approval/start board row demo-N again after its last N runs failed?=maybe' > "$BATS_TEST_TMPDIR/standing.conf"
  run "$AGENT_ASK" post --project demo --kind approval --options 'yes=go|no=stop' \
    'Start board row demo-14 again after its last 4 runs failed?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: a row with no answer
  printf '%s\n' 'demo/approval/start board row demo-N again after its last N runs failed?=' > "$BATS_TEST_TMPDIR/standing.conf"
  run "$AGENT_ASK" post --project demo --kind approval --options 'yes=go|no=stop' \
    'Start board row demo-14 again after its last 4 runs failed?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: no order file, no answer
  rm -f "$BATS_TEST_TMPDIR/standing.conf"
  run "$AGENT_ASK" post --project demo --kind approval --options 'yes=go|no=stop' \
    'Start board row demo-14 again after its last 4 runs failed?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
}

@test "judge-eval and the demote check leave a standing order's answer out" {
  local d="$HOME/.agent/asks/demo"; mkdir -p "$d"
  printf 'id: so1\nproject: demo\nkind: question\nstatus: answered\nquestion: pick?\noptions: yes|no\nrecommend: yes\nanswer: yes\nanswered_by: judge\nanswered_at: %s\njudge: human\njudge_rule: external\njudge_type: ship_deploy\njudge_level: repo\njudge_call: c1\njudged_at: %s\nstanding_order: demo/question/pick?\ncreated: %s\n' \
    "$(date +%Y-%m-%dT%H:%M:%S%z)" "$(date +%Y-%m-%dT%H:%M:%S%z)" "$(date +%Y-%m-%dT%H:%M:%S%z)" > "$d/so1.md"
  # the human overrides it in the session: recorded, and no cell is demoted for it
  run "$AGENT_ASK" answer --by human so1 no
  assert_success
  run cat "$d/so1.md"
  assert_line 'judge_override: no'
  assert [ ! -s "$HOME/.local/state/agent-ask/demoted" ]
}

# ── batch: the daily Decisions batch ─────────────────────────────────────────

# batch_ask <project> <level> <question> [recommend]: a pending question the judge levelled.
batch_ask() {
  local id; id="$("$AGENT_ASK" post --project "$1" --options 'yes=do it|no=skip it' ${4:+--recommend "$4"} "$3")"
  printf 'judge_level: %s\n' "$2" >> "$(ask_file "$id")"
  printf '%s' "$id"
}

@test "batch lists only self, repo and fleet asks that are not audits: a levelled approval and a cut too" {
  export AGENT_ASK_BATCH="$BATS_TEST_TMPDIR/batch"
  local a b c d
  a="$(batch_ask demo repo 'pick a?' yes)"
  b="$(batch_ask demo critical 'pick b?' yes)"
  c="$(post demo 'unlevelled?')"
  d="$("$AGENT_ASK" post --project demo --kind approval 'approve d?')"
  printf 'judge_level: repo\n' >> "$(ask_file "$d")"
  local e f g
  e="$("$AGENT_ASK" post --project demo --kind approval 'approve e?')"
  printf 'judge_level: critical\n' >> "$(ask_file "$e")"
  f="$("$AGENT_ASK" post --project demo --kind approval 'approve f?')"
  g="$(batch_ask demo fleet 'audit g?' yes)"
  printf 'audit_of: %s\n' "$a" >> "$(ask_file "$g")"
  local h i
  h="$(batch_ask demo fleet 'cut h?' yes)"
  printf 'judge_rule: takes-away\n' >> "$(ask_file "$h")"
  i="$(batch_ask demo fleet 'host i?' yes)"
  printf 'judge_rule: fleet-scope\n' >> "$(ask_file "$i")"
  run "$AGENT_ASK" batch
  assert_success
  assert_output --partial "$i"
  assert_output --partial "$h"
  assert_output --partial "$a"
  assert_output --partial "$d"
  refute_output --partial "$b"
  refute_output --partial "$c"
  refute_output --partial "$e"
  refute_output --partial "$f"
  refute_output --partial "$g"
}

@test "batch --take leaves a batched approval pending, as an agent or as the human, and answers the questions beside it" {
  export AGENT_ASK_BATCH="$BATS_TEST_TMPDIR/batch"
  local a q
  a="$("$AGENT_ASK" post --project demo --kind approval --recommend approve 'approve a?')"
  printf 'judge_level: fleet\n' >> "$(ask_file "$a")"
  q="$(batch_ask demo repo 'pick q?' yes)"
  run "$AGENT_ASK" batch
  assert_output --partial "$a"
  run env AGENT_QUEUE_ITEM=ar-1 "$AGENT_ASK" batch --take
  assert_success
  assert_equal "$("$AGENT_ASK" show "$a" | sed -n 's/^status: //p')" pending
  run "$AGENT_ASK" batch --take
  assert_success
  assert_equal "$("$AGENT_ASK" show "$a" | sed -n 's/^status: //p')" pending
  assert_equal "$("$AGENT_ASK" show "$q" | sed -n 's/^status: //p')" answered
}

@test "batch parks nothing: an ask the last batch listed and nobody answered is in today's batch again, still pending" {
  export AGENT_ASK_BATCH="$BATS_TEST_TMPDIR/batch"
  local old new
  old="$(batch_ask demo repo 'old?' yes)"
  printf '2000-01-01\t%s\tdemo\tyes\told?\n' "$old" > "$AGENT_ASK_BATCH"
  new="$(batch_ask demo fleet 'new?' no)"
  run bash -c '"$AGENT_ASK" batch 2>/dev/null | cut -f1 | sort'
  assert_success
  assert_output "$(printf '%s\n' "$old" "$new" | sort)"
  assert_equal "$(cut -f1 "$AGENT_ASK_BATCH" | sort -u)" "$(date +%F)"
  for id in "$old" "$new"; do
    assert_equal "$("$AGENT_ASK" show "$id" | sed -n 's/^parked_until: //p')" ''
    assert_equal "$("$AGENT_ASK" show "$id" | sed -n 's/^batch_parked: //p')" ''
  done
  # a second pass the same day prints the same batch
  local late; late="$(batch_ask demo repo 'late?' yes)"
  run bash -c '"$AGENT_ASK" batch 2>/dev/null | cut -f1 | sort'
  assert_output "$(printf '%s\n' "$old" "$new" | sort)"
  refute_output --partial "$late"
}

@test "fleet-dispatch and agent-ask open a decision sheet's question with the same words" {
  local q rs
  q="$(sed -n "s/^SHEET_Q='\(.*\)'\$/\1/p" "$REPO_ROOT/.local/src/fleet-dispatch/lib/sheet.sh")"
  [ -n "$q" ] || fail "sheet.sh sets no SHEET_Q"
  rs="$(sed -n 's/^pub(crate) const SHEET_Q: &str = "\(.*\)";$/\1/p' "$REPO_ROOT/.local/src/fleet/src/ask/due.rs")"
  assert_equal "$rs" "$q"
}

@test "batch --take answers each pending pick with its recommendation and skips an ask with none" {
  export AGENT_ASK_BATCH="$BATS_TEST_TMPDIR/batch"
  local a b
  a="$(batch_ask demo repo 'pick a?' yes)"
  b="$(batch_ask demo repo 'pick b?')"
  "$AGENT_ASK" batch >/dev/null 2>&1
  run "$AGENT_ASK" batch --take
  assert_success
  assert_equal "$("$AGENT_ASK" show "$a" | sed -n 's/^status: //p')" answered
  assert_equal "$("$AGENT_ASK" show "$b" | sed -n 's/^status: //p')" pending
}

@test "batch lists the oldest five pre-cutover unqueued plans with both verbs, and --take leaves them alone" {
  export AGENT_ASK_BATCH="$BATS_TEST_TMPDIR/batch" PLAN_LEDGER="$BATS_TEST_TMPDIR/approved.jsonl"
  local now n q; now=$(date +%s)
  export PLAN_CUTOVER_EPOCH=$((now - 86400))
  mkdir -p "$HOME/.claude/plans"
  # the reads beside the board (the notes stub's): no session runs, and the queue holds one other item
  printf '#!/bin/sh\nexit 0\n' > "$SANDBOX/bin/agent-ask"
  printf '#!/bin/sh\n[ "$1" = list ] && echo %s\nexit 0\n' "'{\"slug\":\"other\",\"state\":\"queued\"}'" > "$SANDBOX/bin/agent-queue"
  chmod +x "$SANDBOX/bin/agent-ask" "$SANDBOX/bin/agent-queue"
  # p0 is on the board already; p1 is the oldest that nothing carries; new.md is approved since the cutover and done.md has no open phase
  printf '{"rows":[{"id":"ar-1","state":"open","raw":"- [ ] Phase 2 of the plan ~/.claude/plans/p0.md"}]}\n' > "$NOTES_FIXTURE/board.json"
  for n in 3 1 6 0 2 5 4; do
    printf '## Phases\n\n- [x] one\n- [ ] two\n' > "$HOME/.claude/plans/p$n.md"
    jq -nc --arg p "$HOME/.claude/plans/p$n.md" --argjson e $((now - (20 - n) * 86400)) '{epoch: $e, plan: $p, project: "game", session: "gone"}' >> "$PLAN_LEDGER"
  done
  printf '## Phases\n\n- [ ] one\n' > "$HOME/.claude/plans/new.md"
  printf '## Phases\n\n- [-] one\n' > "$HOME/.claude/plans/done.md"
  jq -nc --arg p "$HOME/.claude/plans/new.md" --argjson e "$now" '{epoch: $e, plan: $p, project: "game", session: "gone"}' >> "$PLAN_LEDGER"
  jq -nc --arg p "$HOME/.claude/plans/done.md" --argjson e $((now - 25 * 86400)) '{epoch: $e, plan: $p, project: "game", session: "gone"}' >> "$PLAN_LEDGER"
  q="$(batch_ask demo repo 'pick q?' yes)"
  run --separate-stderr "$AGENT_ASK" batch
  assert_success
  assert_equal "$(cut -f1 <<<"$output")" "$(printf '%s\n' "$q" plan plan plan plan plan)"
  assert_equal "$(grep -o 'plans/[a-z0-9]*' <<<"$output")" "$(printf 'plans/%s\n' p1 p2 p3 p4 p5)"
  assert_line --partial 'File this plan: kblab item plan ~/.claude/plans/p1.md --project game (or drop it: mark its phases - [-]; 19d).'
  run "$AGENT_ASK" batch --take
  assert_success
  assert_equal "$("$AGENT_ASK" show "$q" | sed -n 's/^status: //p')" answered
  assert_equal "$(grep -c -- '- \[ \] two' "$HOME/.claude/plans/p1.md")" 1
  # the control: a ledger that cannot be read is said, never a day with no plans
  printf 'not json\n' > "$PLAN_LEDGER"; rm "$AGENT_ASK_BATCH"
  run --separate-stderr "$AGENT_ASK" batch
  assert_success
  assert_line --partial 'The unqueued plans could not be read'
}

@test "batch --take leaves a batched cut pending, judged before or after the cut, and one raised to critical leaves the batch" {
  export AGENT_ASK_BATCH="$BATS_TEST_TMPDIR/batch"
  local cut late raised other
  cut="$(batch_ask demo fleet 'cut the slots?' yes)"
  printf 'judge_rule: takes-away\n' >> "$(ask_file "$cut")"
  late="$(batch_ask demo fleet 'cap the cores?' yes)"
  raised="$(batch_ask demo fleet 'drop the lane?' yes)"
  other="$(batch_ask demo fleet 'rerun it?' yes)"
  run "$AGENT_ASK" batch
  assert_output --partial "$cut"
  assert_output --partial "$late"
  assert_output --partial "$raised"
  printf 'judge_rule: takes-away\n' >> "$(ask_file "$late")"
  sed -i 's/^judge_level: fleet$/judge_level: critical/' "$(ask_file "$raised")"
  run "$AGENT_ASK" batch --take
  assert_success
  assert_output --partial "$cut takes something away; answer it by name"
  assert_output --partial "$late takes something away; answer it by name"
  assert_output --partial "$raised left the batch"
  assert_equal "$("$AGENT_ASK" show "$late" | sed -n 's/^status: //p')" pending
  assert_equal "$("$AGENT_ASK" show "$raised" | sed -n 's/^status: //p')" pending
  assert_equal "$("$AGENT_ASK" show "$cut" | sed -n 's/^status: //p')" pending
  # negative control: the ask beside it is taken
  assert_equal "$("$AGENT_ASK" show "$other" | sed -n 's/^status: //p')" answered
}

@test "batch refuses an unknown argument" {
  run "$AGENT_ASK" batch --bogus
  assert_failure 2
}
