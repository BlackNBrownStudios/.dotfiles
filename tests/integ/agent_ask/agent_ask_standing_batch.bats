#!/usr/bin/env bats
# agent-ask standing orders from precedent and the daily Decisions batch.
# One file per ask at ~/.agent/asks/{project}/{id}.md, flat `key: value`; HOME is sandboxed, so ASKS_ROOT lands inside the test tmpdir.
# The setup and helpers are in common.bash beside it.
# shard-seconds: 7 (split from the old agent_ask.bats, pro rata to its lines; an estimate, never measured)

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
  for n in 1 2 3; do seed_answered resumed approval "Send the post \"title $n\"?" yes human 'run: mkt answer x'; done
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

@test "batch lists only self, repo and fleet asks that are not audits: a levelled approval too" {
  export AGENT_ASK_BATCH="$BATS_TEST_TMPDIR/batch" AGENT_ASK_PARK_CONF="$BATS_TEST_TMPDIR/park.conf"
  printf 'PARK_DAYS="urgent=1 high=3 normal=7 low=14"\n' > "$AGENT_ASK_PARK_CONF"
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
  run "$AGENT_ASK" batch
  assert_success
  assert_output --partial "$a"
  assert_output --partial "$d"
  refute_output --partial "$b"
  refute_output --partial "$c"
  refute_output --partial "$e"
  refute_output --partial "$f"
  refute_output --partial "$g"
}

@test "batch --take leaves a batched approval pending, as an agent or as the human, and answers the questions beside it" {
  export AGENT_ASK_BATCH="$BATS_TEST_TMPDIR/batch" AGENT_ASK_PARK_CONF="$BATS_TEST_TMPDIR/park.conf"
  printf 'PARK_DAYS="urgent=1 high=3 normal=7 low=14"\n' > "$AGENT_ASK_PARK_CONF"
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

@test "batch parks what the last batch listed and nobody answered, and is idempotent within a day" {
  export AGENT_ASK_BATCH="$BATS_TEST_TMPDIR/batch" AGENT_ASK_PARK_CONF="$BATS_TEST_TMPDIR/park.conf"
  printf 'PARK_DAYS="urgent=1 high=3 normal=7 low=14"\n' > "$AGENT_ASK_PARK_CONF"
  local old new
  old="$(batch_ask demo repo 'old?' yes)"
  printf '2000-01-01\t%s\tdemo\tyes\told?\n' "$old" > "$AGENT_ASK_BATCH"
  new="$(batch_ask demo fleet 'new?' no)"
  run "$AGENT_ASK" batch
  assert_success
  assert_equal "$("$AGENT_ASK" show "$old" | sed -n 's/^parked_until: //p' | cut -c1-1)" 2
  run bash -c '"$AGENT_ASK" batch 2>/dev/null | cut -f1'
  assert_output "$new"
  assert_equal "$(cut -f1 "$AGENT_ASK_BATCH" | sort -u)" "$(date +%F)"
  # a second pass the same day parks nothing more and prints the same batch
  local late; late="$(batch_ask demo repo 'late?' yes)"
  run bash -c '"$AGENT_ASK" batch 2>/dev/null | cut -f1'
  assert_output "$new"
  assert_equal "$("$AGENT_ASK" show "$late" | sed -n 's/^parked_until: //p')" ''
}

@test "batch parks a decision once: back from its batch park it stays in the batch; a hand park does not use up the batch's" {
  export AGENT_ASK_BATCH="$BATS_TEST_TMPDIR/batch" AGENT_ASK_PARK_CONF="$BATS_TEST_TMPDIR/park.conf"
  printf 'PARK_DAYS="urgent=1 high=3 normal=7 low=14"\n' > "$AGENT_ASK_PARK_CONF"
  local back hand
  back="$(batch_ask demo repo 'back?' yes)"
  printf '2000-01-01\t%s\tdemo\tyes\tback?\n' "$back" > "$AGENT_ASK_BATCH"
  "$AGENT_ASK" batch >/dev/null 2>&1
  local stamp; stamp="$("$AGENT_ASK" show "$back" | sed -n 's/^batch_parked: //p')"
  [ -n "$stamp" ]
  # the batch marks its park, so expire can unpark it once a row is gated on it (ar-10221)
  assert_equal "$("$AGENT_ASK" show "$back" | sed -n 's/^parked_by: //p')" batch
  # an unpark and a park by hand leave the stamp: the batch's one park is spent
  "$AGENT_ASK" unpark "$back" 2>/dev/null
  "$AGENT_ASK" park "$back" 2>/dev/null
  assert_equal "$("$AGENT_ASK" show "$back" | sed -n 's/^batch_parked: //p')" "$stamp"
  assert_equal "$("$AGENT_ASK" show "$back" | sed -n 's/^parked_by: //p')" ''
  # its park runs out, and a later batch still lists it from yesterday
  sed -i 's/^parked_until: .*/parked_until: 2000-01-02T00:00:00Z/' "$(ask_file "$back")"
  # negative control: an ask parked by hand, now back, has its one batch park still to come
  hand="$(batch_ask demo repo 'hand?' yes)"
  "$AGENT_ASK" park "$hand" 2>/dev/null
  sed -i 's/^parked_until: .*/parked_until: 2000-01-02T00:00:00Z/' "$(ask_file "$hand")"
  printf '2000-01-03\t%s\tdemo\tyes\tback?\n2000-01-03\t%s\tdemo\tyes\thand?\n' "$back" "$hand" > "$AGENT_ASK_BATCH"
  run bash -c '"$AGENT_ASK" batch 2>/dev/null | cut -f1'
  assert_success
  assert_output "$back"
  assert_equal "$("$AGENT_ASK" show "$back" | sed -n 's/^parked_until: //p')" 2000-01-02T00:00:00Z
  [[ "$("$AGENT_ASK" show "$hand" | sed -n 's/^parked_until: //p')" > "$(date -u +%Y-%m-%dT%H:%M:%SZ)" ]]
  [ -n "$("$AGENT_ASK" show "$hand" | sed -n 's/^batch_parked: //p')" ]
}

@test "batch never parks a decision sheet or an ask a board row is gated on, and parks nothing when the board cannot be read (ar-10075)" {
  export AGENT_ASK_BATCH="$BATS_TEST_TMPDIR/batch" AGENT_ASK_PARK_CONF="$BATS_TEST_TMPDIR/park.conf"
  printf 'PARK_DAYS="urgent=1 high=3 normal=7 low=14"\n' > "$AGENT_ASK_PARK_CONF"
  local q sheet gated plain
  # the question opens as fleet-dispatch writes a sheet's, so a drift between its SHEET_Q and agent-ask's fails here
  q="$(sed -n "s/^SHEET_Q='\(.*\)'\$/\1/p" "$REPO_ROOT/.local/src/fleet-dispatch/lib/verdicts.sh")"
  [ -n "$q" ] || fail "verdicts.sh sets no SHEET_Q"
  sheet="$("$AGENT_ASK" post --project demo --kind approval --options 'recs=each line|leave-all=leave' "$q start or leave each demo agent row below?")"
  printf 'judge_level: repo\n' >> "$(ask_file "$sheet")"
  gated="$(batch_ask demo repo 'gated?' yes)"
  plain="$(batch_ask demo repo 'plain?' yes)"
  jq -cn --arg g "${gated,,}" '{rows: [{id: "demo-1", tags: ["ask/\($g)/line"]}], later: []}' > "$NOTES_FIXTURE/board.json"
  printf '2000-01-01\t%s\tdemo\t\tsheet\n2000-01-01\t%s\tdemo\tyes\tgated?\n2000-01-01\t%s\tdemo\tyes\tplain?\n' "$sheet" "$gated" "$plain" > "$AGENT_ASK_BATCH"
  # a board that cannot be read parks nothing: no row's ask is hidden on a failed read
  rm "$NOTES_FIXTURE/board.json"
  run bash -c '"$AGENT_ASK" batch 2>&1 >/dev/null'
  assert_success
  assert_output --partial 'the board could not be read'
  local id
  for id in "$sheet" "$gated" "$plain"; do
    assert_equal "$("$AGENT_ASK" show "$id" | sed -n 's/^parked_until: //p')" ''
  done
  # read, it parks the plain ask and leaves the sheet and the gated ask in the batch
  jq -cn --arg g "${gated,,}" '{rows: [], later: [{id: "demo-1", tags: ["ask/\($g)/line"]}]}' > "$NOTES_FIXTURE/board.json"
  printf '2000-01-01\t%s\tdemo\t\tsheet\n2000-01-01\t%s\tdemo\tyes\tgated?\n2000-01-01\t%s\tdemo\tyes\tplain?\n' "$sheet" "$gated" "$plain" > "$AGENT_ASK_BATCH"
  run bash -c '"$AGENT_ASK" batch 2>/dev/null | cut -f1 | sort'
  assert_success
  assert_output "$(printf '%s\n' "$sheet" "$gated" | sort)"
  [[ "$("$AGENT_ASK" show "$plain" | sed -n 's/^parked_until: //p')" > "$(date -u +%Y-%m-%dT%H:%M:%SZ)" ]]
  assert_equal "$("$AGENT_ASK" show "$sheet" | sed -n 's/^parked_until: //p')" ''
  assert_equal "$("$AGENT_ASK" show "$gated" | sed -n 's/^parked_until: //p')" ''
  assert_equal "$("$AGENT_ASK" show "$gated" | sed -n 's/^batch_parked: //p')" ''
}

@test "batch: a park that fails drops the stamp, so the next batch still has its one park" {
  export AGENT_ASK_BATCH="$BATS_TEST_TMPDIR/batch" AGENT_ASK_PARK_CONF="$BATS_TEST_TMPDIR/park.conf"
  printf 'PARK_DAYS="urgent=x high=x normal=x low=x"\n' > "$AGENT_ASK_PARK_CONF"
  local id; id="$(batch_ask demo repo 'fails?' yes)"
  printf '2000-01-01\t%s\tdemo\tyes\tfails?\n' "$id" > "$AGENT_ASK_BATCH"
  run bash -c '"$AGENT_ASK" batch 2>&1 >/dev/null'
  assert_success
  assert_output --partial "could not park $id"
  assert_equal "$("$AGENT_ASK" show "$id" | sed -n 's/^batch_parked: //p')" ''
  assert_equal "$("$AGENT_ASK" show "$id" | sed -n 's/^parked_until: //p')" ''
}

@test "batch --take answers each pending pick with its recommendation and skips an ask with none" {
  export AGENT_ASK_BATCH="$BATS_TEST_TMPDIR/batch" AGENT_ASK_PARK_CONF="$BATS_TEST_TMPDIR/park.conf"
  printf 'PARK_DAYS="urgent=1 high=3 normal=7 low=14"\n' > "$AGENT_ASK_PARK_CONF"
  local a b
  a="$(batch_ask demo repo 'pick a?' yes)"
  b="$(batch_ask demo repo 'pick b?')"
  "$AGENT_ASK" batch >/dev/null 2>&1
  run "$AGENT_ASK" batch --take
  assert_success
  assert_equal "$("$AGENT_ASK" show "$a" | sed -n 's/^status: //p')" answered
  assert_equal "$("$AGENT_ASK" show "$b" | sed -n 's/^status: //p')" pending
}

@test "batch refuses an unknown argument" {
  run "$AGENT_ASK" batch --bogus
  assert_failure 2
}
