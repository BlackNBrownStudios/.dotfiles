#!/usr/bin/env bats
# fleet-dispatch, which rows and queue items are candidates, the row gates, and the skip exits.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in main.bash beside it.
# shard-seconds: 82 (estimated at 1.6 s a test, the rate its sibling files measured; tests/shard.sh reads it until main's table lists this file)

load 'main'

@test "candidates: draft and notes-only projects, started rows and judged rows are left out" {
  project game beta "$SANDBOX/repos/game"
  project idea draft "$SANDBOX/repos/app"
  project notesonly prod -
  row game human 'fix crash' "- [ ] fix crash #high $T"
  row game human 'taken row' "- [/] taken row $T"
  row game agent 'judged row' "- [ ] judged row $T"
  row idea human 'draft row' "- [ ] draft row $T"
  row notesonly human 'paper row' "- [ ] paper row $T"
  verdict game agent 'judged row' skip

  run cmd_candidates
  assert_success
  assert_equal "$(jq -r .key <<<"$output")" 'fix crash'
  assert_equal "$(jq -r '"\(.stage) \(.lane) \(.prio) \(.tier) \(.repo)"' <<<"$output")" "beta human 1 1 $SANDBOX/repos/game"
}

@test "candidates: a lane's row kinds come from one notes row parse, not one per row" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] fix(game): one $T <!-- id:gm-1 -->"
  row game agent gm-2 "- [ ] chore(game): two $T <!-- id:gm-2 -->"
  row game agent gm-3 "- [ ] feat(game): three $T <!-- id:gm-3 -->"
  row game agent gm-4 "- [ ] bare row $T <!-- id:gm-4 -->"
  run cmd_candidates
  assert_success
  assert_equal "$(jq -r '"\(.key):\(.kind)"' <<<"$output" | paste -sd,)" 'gm-1:fix,gm-2:chore,gm-3:feat,gm-4:'
  assert_equal "$(grep -c '^notes row parse' "$NOTES_FIXTURE/calls.log")" 1
}

@test "candidates: a row costs no hasher of its own: line and details sigs come in one batch, and held reads a map (ar-4512)" {
  local u=$'\xc3\xbcn\xc3\xafcode'   # multibyte text, which the batch must hash byte for byte
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] fix(game): one $T <!-- id:gm-1 -->"
  row game agent gm-2 "- [ ] chore(game): two #low $T <!-- id:gm-2 -->"
  row game agent gm-3 "- [ ] feat(game): three $u \$HOME [x] $T <!-- id:gm-3 -->"
  board_row game agent gm-1 '[]' '["the jump clips on ledges", "repro: level 2"]'
  board_row game agent gm-3 '[]' "[\"$u: a \\\"quoted\\\" word\"]"
  verdict game agent gm-2 skip
  # The batch hash is the one sig gives, string by string.
  for s in 'fix(game): one' "$u \$HOME [x] * @" '["a", "b\\nc"]'; do
    SIG_OF=(); sigs_load "$s"; sig_set "$s"
    assert_equal "$SIG" "$(printf '%s' "$s" | sig)"
  done
  # The baseline, every sig made by a fork: then each row's sig must match it.
  SIG_OF=()
  local want; want=$(cmd_candidates | jq -c '[.key, .line, .dsig]')
  stub sha256sum "echo x >> $(printf %q "$SANDBOX/sha.calls"); exec $(command -v sha256sum) \"\$@\""
  SIG_OF=()
  run cmd_candidates
  assert_success
  assert_equal "$(jq -c '[.key, .line, .dsig]' <<<"$output")" "$want"
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'gm-1,gm-3'
  # One hash, the policy's (judged_keys), however many rows.
  assert_equal "$(wc -l < "$SANDBOX/sha.calls")" 1
  # held: a verdict's exact line and dsig, its line with any details, or a failure's "*" for both.
  held_load "$(printf '%s\n' $'p\tagent\tk1\tL\tD' $'p\tagent\tk2\tL\t*' $'p\tagent\tk3\t*\t*')"
  held p agent k1 L D
  ! held p agent k1 L E
  ! held p agent k1 M D
  held p agent k2 L E
  ! held p agent k2 M E
  held p agent k3 M E
  ! held p human k3 M E
}

@test "candidates: a dev project is built by agents; a project with no stage is not" {
  project build dev "$SANDBOX/repos/game"
  project unset '' "$SANDBOX/repos/app"
  row build human 'dev row' "- [ ] dev row #high $T"
  row unset human 'unset row' "- [ ] unset row #high $T"

  run cmd_candidates
  assert_success
  assert_equal "$(jq -r '"\(.project) \(.stage)"' <<<"$output")" 'build dev'
}

@test "candidates: only rows assigned to this worker, at a tier it may take" {
  project game beta "$SANDBOX/repos/game"
  row game human 'untagged' '- [ ] untagged #high'
  row game human 'tier only' '- [ ] tier only #tier/1'
  row game human 'other worker' '- [ ] other worker #worker/night #tier/1'
  row game human 'no tier' '- [ ] no tier #worker/fleet'
  row game human 'too high' '- [ ] too high #worker/fleet #tier/2'
  row game human 'assigned' "- [ ] assigned $T"
  row game human 'stamped' '- [ ] stamped <!-- #worker/fleet #tier/1 -->'

  run cmd_candidates
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'assigned'
}

@test "candidates: a ci: or infra: row is tier 3 and never a candidate, however it is tagged" {
  project game beta "$SANDBOX/repos/game"
  echo '{"fleet": {"max_tier": 9}}' > "$DISPATCH_WORKERS"   # even a registry that asks for everything
  row game agent 'ci: suite.sh retries a batch' "- [ ] ci: suite.sh retries a batch $T"
  row game agent 'infra: bump the runner' "- [ ] INFRA: bump the runner $T"
  row game agent 'typed ci' "- [ ] ci(runner): retry the batch $T"
  row game agent 'typed infra' "- [ ] infra(k3s): bump the runner $T"
  row game agent 'scoped ci' "- [ ] fix(ci): the gate times out $T"
  row game agent 'gate row' '- [ ] gate row #worker/fleet #tier/3'
  row game agent 'tier two' '- [ ] tier two #worker/fleet #tier/2'

  run cmd_candidates
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'tier two'
}

@test "candidates: a worker missing from the registry takes nothing" {
  project game beta "$SANDBOX/repos/game"
  row game human 'assigned' "- [ ] assigned $T"
  echo '{}' > "$DISPATCH_WORKERS"
  run cmd_candidates
  assert_output ''
}

@test "candidates: the requested worker takes only #requested rows, in any project, never tier 3" {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  echo '{"requested": {"max_tier": 9, "only_tag": "requested"}}' > "$DISPATCH_WORKERS"
  row game agent 'real ask' '- [ ] real ask #requested #worker/requested #tier/2'
  row game agent 'tagged no ask' '- [ ] tagged no ask #worker/requested #tier/2'
  row game agent 'lookalike' '- [ ] lookalike #requests #worker/requested #tier/2'
  row game agent 'tier three' '- [ ] tier three #requested #worker/requested #tier/3'
  row game agent 'other worker' '- [ ] other worker #requested #worker/fleet #tier/1'
  row app agent 'other project' '- [ ] other project #requested #worker/requested #tier/2'

  run cmd_candidates
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'real ask,other project'
}

@test "candidates: stage decides which projects dispatch: a prod project's row is judged, an off project's is refused with the off-list reason, a draft's is not read" {
  board_workers
  mkdir -p "$SANDBOX/repos/web" "$SANDBOX/repos/fin" "$SANDBOX/repos/sketch"
  project webapp prod "$SANDBOX/repos/web"
  project finance beta "$SANDBOX/repos/fin"
  project sketch draft "$SANDBOX/repos/sketch"
  export DISPATCH_OFF_PROJECTS=finance
  row webapp agent 'web fix' '- [ ] fix(api): the login redirect loops'
  row finance agent 'fin fix' '- [ ] fix(ledger): the totals are off'
  row finance agent 'fin ci' '- [ ] ci(ledger): cache the test deps #tier/3'
  row sketch agent 'sketch row' '- [ ] fix(ui): the button is off'
  off='no worker covers finance: it is on DISPATCH_OFF_PROJECTS, so its rows stay with the human'

  OFF_SAY=1 run --separate-stderr cmd_candidates
  assert_success
  assert_equal "$(jq -r '"\(.key)=\(.worker)"' <<<"$output" | paste -sd,)" 'web fix=board'
  assert_equal "$stderr" "fleet-dispatch: $off"
  # Judged: the next judge call gets the prod row, never a finance row, from the day or the tier-3 path.
  run --separate-stderr unjudged_rows
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'web fix'
  # Only the command and a pass's judge read say it (OFF_SAY), so the many reads of one pass log it once.
  assert_equal "$stderr" ''
  # suggest lists each finance row with the off-list reason, never auto.
  run --separate-stderr cmd_suggest --json
  assert_equal "$(jq -r 'select(.project == "finance") | "\(.key)=\(.auto)/\(.blocked | join("; "))"' <<<"$output" | paste -sd,)" \
    "fin fix=false/$off,fin ci=false/$off"
  run cmd_covered
  assert_output 'webapp'
  # Negative control: with no off list, finance dispatches like any project at its stage.
  OFF_SAY=1 DISPATCH_OFF_PROJECTS='' run --separate-stderr cmd_candidates
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd,)" 'fin fix,web fix'
  assert_equal "$stderr" ''
}

@test "candidates: a draft project's stage rollup row and the rows under it dispatch, its other rows do not, and a project with no stage gets neither (ar-7190, ar-7218)" {
  board_workers
  mkdir -p "$SANDBOX/repos/sketch" "$SANDBOX/repos/nostage"
  project sketch draft "$SANDBOX/repos/sketch"
  project nostage - "$SANDBOX/repos/nostage"
  row sketch agent sk-1 "- [ ] chore(stage): meet the dev stage standard #of/sk-9 #size/m <!-- id:sk-1 -->"
  row sketch agent sk-2 "- [ ] fix(ui): the button is off <!-- id:sk-2 -->"
  row nostage agent ns-1 "- [ ] chore(stage): meet the dev stage standard #size/m <!-- id:ns-1 -->"
  # Rows under the rollup by #of/, to any depth (a parent is skipped, so the leaves dispatch: sk-1 and sk-5 do not, sk-6 does), and an older rollup titled by its first gap's area (mkt-32);
  # a row under a row that is no rollup (sk-7 under sk-2) stays out.
  row sketch agent sk-5 "- [ ] docs(docs): write the one-pager brief #of/sk-1 <!-- id:sk-5 -->"
  row sketch agent sk-6 "- [ ] docs(docs): name the target load #of/sk-5 <!-- id:sk-6 -->"
  row sketch agent sk-7 "- [ ] fix(ui): the label clips #of/sk-2 <!-- id:sk-7 -->"
  row sketch agent sk-8 "- [ ] chore(deploy): meet the dev stage standard #of/sk-9 #size/m <!-- id:sk-8 -->"

  run cmd_candidates
  assert_success
  assert_equal "$(jq -r '"\(.project)/\(.key)=\(.stage)"' <<<"$output" | sort | paste -sd,)" 'sketch/sk-6=draft,sketch/sk-8=draft'
  # The tier-3 walk (t3_rows) reads the same rule.
  row sketch agent sk-3 "- [ ] chore(stage): meet the beta stage standard #tier/3 <!-- id:sk-3 -->"
  row sketch agent sk-4 "- [ ] fix(ci): retry the runner probe #tier/3 <!-- id:sk-4 -->"
  pr_lane_verdict sk-3 ci true S sketch
  pr_lane_verdict sk-4 ci true S sketch
  run t3_rows ''
  assert_success
  assert_equal "$(jq -r '"\(.project)/\(.key)"' <<<"$output" | sort | paste -sd,)" 'sketch/sk-3,sketch/sk-6,sketch/sk-8'
  # Negative control: at dev the plain row dispatches too (sk-3 and sk-4 hold verdicts).
  printf 'Version: v1.0.0 #dev\n' > "$SANDBOX/sheets/sketch/README.md"
  run cmd_candidates
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd,)" 'sk-6,sk-7,sk-8'
  run t3_rows ''
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd,)" 'sk-3,sk-4,sk-6,sk-7,sk-8'
  # The fixture's title is the one project-stage-check files, so a reword there fails here.
  grep -q 'chore(stage): meet the $TARGET stage standard' "$BATS_TEST_DIRNAME/../../../.local/bin/project-stage-check"
}

@test "candidates: a worker with no projects or only_tag is unlimited by them" {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  row game agent 'one' "- [ ] one $T"
  row app agent 'two' "- [ ] two $T"

  run cmd_candidates
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd,)" 'one,two'
}

@test "candidates: a verdict whose rule the policy dropped, or for the row's older text, is judged again" {
  project game beta "$SANDBOX/repos/game"
  row game agent 'stale policy' "- [ ] stale policy $T"
  row game agent 'retagged' "- [ ] retagged $T"
  row game agent 'current' "- [ ] current $T"
  row game agent 'died' "- [ ] died $T"
  row game agent 'died twice' "- [ ] died twice $T"
  verdict game agent 'stale policy' dispatch
  verdict game agent 'current' skip
  echo 'policy v2' > "$DISPATCH_POLICY"
  verdict game agent 'current' skip
  jq -cn --arg sig "$(policy_sig)" '{project: "game", lane: "agent", key: "retagged", verdict: "skip", rule: "fits", policy: $sig, line: "old"}' \
    >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  # One failure expires the row's verdict, so it is judged again; DISPATCH_FIX_TRIES (2) hold it.
  verdict game agent 'died' dispatch
  verdict game agent 'died twice' dispatch
  jq -cn '{project: "game", lane: "agent", key: "died", verdict: "failed"}' >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  jq -cn '{project: "game", lane: "agent", key: "died twice", verdict: "failed"}' >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  jq -cn '{project: "game", lane: "agent", key: "died twice", verdict: "failed"}' >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"

  run cmd_candidates
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'stale policy,retagged,died'
}

@test "candidates: an edit that adds #of/, a priority tag or a comment field keeps the verdict; a scope or title edit re-judges" {
  project game beta "$SANDBOX/repos/game"
  local k
  for k in linked prio scoped titled; do row game agent "$k" "- [ ] chore(plan): $k it $T <!-- id:$k -->"; verdict game agent "$k" skip; done
  : > "$NOTES_FIXTURE/rows.game.agent"
  row game agent linked "- [ ] chore(plan): linked it $T #of/ga-1 <!-- id:linked -->"
  row game agent prio "- [ ] chore(plan): prio it   $T #high <!-- id:prio run:3 -->"
  row game agent scoped "- [ ] chore(gameplay): scoped it $T <!-- id:scoped -->"
  row game agent titled "- [ ] chore(plan): titled it now $T <!-- id:titled -->"

  run cmd_candidates
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'scoped,titled'
}

@test "candidates: the judge reads a row's details, and an edit to them re-judges only a verdict that recorded them" {
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [ ] fix the jump $T <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] old verdict $T <!-- id:ga-2 -->"
  row game agent ga-3 "- [ ] no details $T <!-- id:ga-3 -->"
  board_row game agent ga-1 '[]' '["the jump clips on ledges", "repro: level 2"]'
  board_row game agent ga-2 '[]' '["first words"]'
  verdict game agent ga-2 skip   # from before details were read: no dsig
  stub judge-stub 'printf "%s" "$2" > "$NOTES_FIXTURE/prompt"; cat "$NOTES_FIXTURE/judge.out"'
  echo '{"verdicts":[{"project":"game","lane":"agent","key":"ga-1","tier":1,"size":"S","clear":true,"agent_only":true,"area":"jump","verdict":"dispatch","rule":"fits","reason":"small"},{"project":"game","lane":"agent","key":"ga-3","tier":1,"size":"S","clear":false,"agent_only":true,"area":"x","verdict":"skip","rule":"unclear","reason":"vague"}]}' > "$NOTES_FIXTURE/judge.out"
  run judge "$(cmd_candidates)"
  assert_success
  grep -qF '"key":"ga-1","text":"- [ ] fix the jump' "$NOTES_FIXTURE/prompt" || fail "$(cat "$NOTES_FIXTURE/prompt")"
  grep -qF '"details":"the jump clips on ledges\nrepro: level 2"' "$NOTES_FIXTURE/prompt" || fail "$(cat "$NOTES_FIXTURE/prompt")"
  # negative control: a row with no details sends none
  run grep -F '"key":"ga-3"' "$NOTES_FIXTURE/prompt"
  refute_output --partial '"details"'
  run cmd_candidates
  assert_output ''
  # Details change under all three: ga-1's verdict recorded them and is judged again; ga-2's is
  # older than dsig and holds on its text; ga-3 recorded "none", so new details re-judge it too.
  : > "$NOTES_FIXTURE/board.rows"
  board_row game agent ga-1 '[]' '["the jump clips on ledges", "repro: level 3"]'
  board_row game agent ga-2 '[]' '["other words"]'
  board_row game agent ga-3 '[]' '["now it has some"]'
  run cmd_candidates
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'ga-1,ga-3'
}

@test "candidates: a #plan row waits for inbox-plan and suggest says so" {
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [ ] define me $T #plan <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] ready $T <!-- id:ga-2 -->"
  board_row game agent ga-1 '["plan"]' '[]'
  board_row game agent ga-2 '[]' '[]'
  run cmd_candidates
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'ga-2'
  run cmd_suggest --json
  assert_success
  assert_equal "$(jq -r 'select(.key == "ga-1") | .blocked | join("; ")' <<<"$output")" 'waits on a plan'
  assert_equal "$(jq -r 'select(.key == "ga-2") | .blocked | length' <<<"$output")" 0
}

@test "candidates: a row with the retired backlog token is a candidate like any board row, so work never stops" {
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [ ] nice to have #low $T <!-- id:ga-1 tier:backlog -->"
  row game agent ga-2 "- [ ] on the board $T <!-- id:ga-2 -->"
  run cmd_candidates
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd,)" 'ga-1,ga-2'
  run cmd_suggest --json
  assert_success
  assert_equal "$(jq -r 'select(.key == "ga-1") | .blocked | length' <<<"$output")" 0
}

@test "row gates: a #rbw/ row waits on the board while rbw lacks it, the human's Start too; once listed it is promoted unjudged, the gate on its item and off its row" {
  project game beta "$SANDBOX/repos/game"
  gate_rbw
  row game agent ga-1 "- [ ] fix(game): wire the keys $T #rbw/infra/x <!-- id:ga-1 -->"
  run cmd_candidates
  assert_success
  assert_output ''
  run cmd_suggest --json
  assert_equal "$(jq -r 'select(.key == "ga-1") | .blocked | join("; ")' <<<"$output")" 'waits on rbw infra/x (not in rbw yet)'
  run cmd_promote --project game --agent --raw "- [ ] fix(game): wire the keys $T #rbw/infra/x <!-- id:ga-1 -->"
  assert_failure
  assert_output --partial 'skip game: ga-1 waits on rbw infra/x (not in rbw yet)'
  run grep -c 'ptask game --agent --exact start' "$NOTES_FIXTURE/calls.log"
  assert_output 0

  printf 'infra\tx\n' > "$NOTES_FIXTURE/rbw.list"
  rm -f "$NOTES_FIXTURE/rbw.calls"
  GATES_LOADED=''; load_gates   # as cmd_run does, once a pass
  DRY=0 JUDGE_RC='' fill_day 2
  # Committed work: no judge call and no verdict, yet it is queued.
  run grep -c 'judge called' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  [[ " $(item_tags ga-1) " == *" rbw:infra/x "* ]]
  run grep -c 'ptask game --agent tag --remove rbw/infra/x ga-1' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  assert_equal "$(cut -f2 "$NOTES_FIXTURE/rows.game.agent")" "- [/] fix(game): wire the keys $T <!-- id:ga-1 -->"
  # One rbw list for the whole pass, however many reads of the board it made.
  run grep -c '^rbw list' "$NOTES_FIXTURE/rbw.calls"
  assert_output 1
}

@test "promote: a queued row writes the promote stage's promoted step; a row that waits writes none (ar-7246)" {
  project game beta "$SANDBOX/repos/game"
  gate_rbw
  # NEGATIVE CONTROL: a row its gate holds is not promoted, so the chain log has no promote step for it.
  run cmd_promote --project game --agent --raw "- [ ] fix(game): wire the keys $T #rbw/infra/x <!-- id:ga-1 -->"
  assert_failure
  run grep -c 'ingest record --stage promote' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  row game agent ga-2 "- [ ] fix(game): the door $T <!-- id:ga-2 -->"
  GATES_LOADED=''; load_gates
  promote "$(jq -cn '{profile: "bnb", project: "game", lane: "agent", key: "ga-2"}')" '' 'fix(game): the door' >/dev/null
  run grep -F 'ingest record --stage promote' "$NOTES_FIXTURE/calls.log"
  assert_output 'notes ingest record --stage promote --action promoted --from game --id ga-2 --item ga-2 --to queued --by fleet-dispatch -- fix(game): the door'
}

@test "row gates: a gate's value keeps its case: #rbw/infra/Key waits on Key, not key, and its item holds rbw:infra/Key" {
  # notes lower-cases .tags; read from there, every #ask/<id> gate named no ask (2026-11-18).
  project game beta "$SANDBOX/repos/game"
  gate_rbw
  printf 'infra\tkey\n' > "$NOTES_FIXTURE/rbw.list"
  row game agent ga-1 "- [ ] fix(game): wire the keys $T #rbw/infra/Key <!-- id:ga-1 -->"
  run cmd_suggest --json
  assert_equal "$(jq -r 'select(.key == "ga-1") | .blocked | join("; ")' <<<"$output")" 'waits on rbw infra/Key (not in rbw yet)'
  printf 'infra\tKey\n' > "$NOTES_FIXTURE/rbw.list"
  GATES_LOADED=''; load_gates
  DRY=0 JUDGE_RC='' fill_day 2
  [[ " $(item_tags ga-1) " == *" rbw:infra/Key "* ]]
  run grep -c 'ptask game --agent tag --remove rbw/infra/Key ga-1' "$NOTES_FIXTURE/calls.log"
  assert_output 1
}

@test "row gates: a #hold/ row whose id or epic the hold grants is a candidate and promotes; an ungranted one waits (ar-5237)" {
  project game beta "$SANDBOX/repos/game"
  export AGENT_HOLD_DIR="$HOME/.agent/holds"
  # The real agent-hold over setup's always-clear stub: the copied agent-queue calls the one beside it.
  ln -sf "$REPO_ROOT/.local/bin/agent-hold" "$SANDBOX/bin/agent-hold"
  agent-hold set critical --kind resource --by coordinator "lockdown" >/dev/null
  agent-hold grant critical ga-1 ga-50 >/dev/null
  row game agent ga-1 "- [ ] fix(game): granted by its id $T #hold/critical <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] fix(game): granted by its epic $T #hold/critical #of/ga-50 <!-- id:ga-2 -->"
  row game agent ga-3 "- [ ] fix(game): granted nothing $T #hold/critical <!-- id:ga-3 -->"
  run cmd_candidates
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd' ')" 'ga-1 ga-2'
  run cmd_suggest --json
  [ -n "$(jq -r 'select(.key == "ga-3") | .blocked | join("; ")' <<<"$output")" ]
  run cmd_promote --project game --agent --raw "- [ ] fix(game): granted nothing $T #hold/critical <!-- id:ga-3 -->"
  assert_failure
  assert_output --partial 'skip game: ga-3 waits on'
  GATES_LOADED=''; load_gates
  DRY=0 JUDGE_RC='' fill_day 2
  # The item keeps the gate, and agent-queue reads the same grant at its start.
  [[ " $(item_tags ga-1) " == *" hold:critical "* ]]
  [[ " $(item_tags ga-2) " == *" hold:critical "* ]]
  run ls "$AGENT_QUEUE_DIR"/*/*-ga-3.md
  assert_failure
}

@test "row gates: #after/<row-id> holds the row until that row closes done" {
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [ ] feat(game): the map first <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] feat(game): then its doors $T #after/ga-1 <!-- id:ga-2 -->"
  run cmd_candidates
  assert_output ''
  run cmd_suggest --json
  assert_equal "$(jq -r 'select(.key == "ga-2") | .blocked | join("; ")' <<<"$output")" 'waits on after ga-1 (open)'
  notes ptask game --agent done ga-1
  run cmd_candidates
  assert_equal "$(jq -r '"\(.key) \(.gated) \(.gates)"' <<<"$output")" 'ga-2 true after/ga-1'
  # A gated row is never judged.
  run unjudged_rows
  assert_output ''
}

@test "pull-after promotes the open rows gated #after/<id>, that row counted clear: high starts at once, normal and low wait their turn, another pending gate holds" {
  project game beta "$SANDBOX/repos/game"
  gate_rbw
  row game agent ga-1 "- [/] feat(game): the map first <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] feat(game): then its doors $T #high #after/ga-1 <!-- id:ga-2 -->"
  row game agent ga-3 "- [ ] feat(game): the paint $T #low #after/ga-1 <!-- id:ga-3 -->"
  row game agent ga-4 "- [ ] feat(game): the keys $T #after/ga-1 #rbw/infra/x <!-- id:ga-4 -->"
  row game agent ga-5 "- [ ] feat(game): unrelated $T <!-- id:ga-5 -->"
  row game agent ga-7 "- [ ] feat(game): the sounds $T #normal #after/ga-1 <!-- id:ga-7 -->"
  cmd_start() { echo "start $*" >> "$NOTES_FIXTURE/started"; }
  run cmd_pull_after ga-1
  assert_success
  assert_output --partial "pull-after ga-1: ga-3 is low priority, so a pass starts it in its turn"
  assert_output --partial "pull-after ga-1: ga-7 is normal priority, so a pass starts it in its turn"
  assert_equal "$(cat "$NOTES_FIXTURE/started")" "start --item ga-2"
  assert_equal "$(agent-queue list --state queued --json | jq -r .slug | sort | paste -sd,)" "ga-2,ga-3,ga-7"
  assert_output --partial "skip game: ga-4 waits on rbw infra/x"
  # The row it could not queue is in the log, which outlives the closing session's stderr; ga-2 is not.
  run grep -c 'pull-after ga-1: row ga-4 was not queued: skip game: ga-4 waits on rbw infra/x' "$LOG"
  assert_output 1
  run grep -c 'row ga-2 was not queued' "$LOG"
  assert_output 0
  run grep -c 'ptask game --agent tag --remove after/ga-1 ga-2' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  # Negative controls: no id is usage; under the dispatch hold (it stops starts only) a high row is queued
  # and not started; under the promote hold nothing is pulled.
  run cmd_pull_after
  assert_failure 2
  row game agent ga-6 "- [ ] feat(game): the roof $T #high #after/ga-1 <!-- id:ga-6 -->"
  : > "$NOTES_FIXTURE/started"
  stub agent-hold '[ "$2" = dispatch ] && { echo "held: dispatch since 2026-12-01T09:00 by human: audit"; exit 1; }; exit 0'
  run cmd_pull_after ga-1
  assert_success
  assert_equal "$(agent-queue list --state queued --json | jq -r 'select(.slug == "ga-6") | .slug')" ga-6
  assert_equal "$(cat "$NOTES_FIXTURE/started")" ''
  row game agent ga-8 "- [ ] feat(game): the porch $T #high #after/ga-1 <!-- id:ga-8 -->"
  stub agent-hold '[ "$2" = promote ] && { echo "held: promote since 2026-12-01T09:00 by human: audit"; exit 1; }; exit 0'
  run cmd_pull_after ga-1
  assert_success
  assert_output --partial "pull-after ga-1: promote is held, so the rows after it stay on the board (promote since 2026-12-01T09:00 by human: audit)"
  [ -z "$(agent-queue list --state queued --json | jq -r 'select(.slug == "ga-8") | .slug')" ]
}

@test "a pass pulls the rows after a row closed with no queue item, as an ok close does, and only once (ar-4129)" {
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [/] feat(game): the map first <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] feat(game): then its doors $T #low #after/ga-1 <!-- id:ga-2 -->"
  row game agent ga-8 "- [/] feat(game): the walls <!-- id:ga-8 -->"
  row game agent ga-9 "- [ ] feat(game): then its roof $T #low #after/ga-8 <!-- id:ga-9 -->"
  mkdir -p "$FLEET_DISPATCH_DIR"
  # The first pass records what waits; nothing has cleared, so nothing is pulled.
  GATES_LOADED=''; load_gates; pull_closed_after
  assert_equal "$(sort "$AFTER_PENDING" | paste -sd,)" "ga-1,ga-8"
  [ -z "$(agent-queue list --state queued --json)" ]
  # ga-1 is closed by hand (no item ran pull_after); ga-8 is still open: the negative control.
  notes ptask game --agent done ga-1
  GATES_LOADED=''; load_gates; pull_closed_after
  assert_equal "$(agent-queue list --state queued --json | jq -r .slug | paste -sd,)" "ga-2"
  assert_equal "$(cat "$AFTER_PENDING")" "ga-8"
  # The next pass does not pull ga-1 again.
  GATES_LOADED=''; load_gates; run pull_closed_after
  refute_output --partial "pull-after ga-1"
}

@test "pull-after leaves an off project's rows on its board: DISPATCH_OFF_PROJECTS holds past an ok close" {
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [/] feat(game): the map first <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] feat(game): then its doors $T #high #after/ga-1 <!-- id:ga-2 -->"
  cmd_start() { echo "start $*" >> "$NOTES_FIXTURE/started"; }
  DISPATCH_OFF_PROJECTS=game run cmd_pull_after ga-1
  assert_success
  [ ! -e "$NOTES_FIXTURE/started" ]
  [ -z "$(agent-queue list --state queued --json)" ]
  run grep -c 'pull-after ga-1: row ga-2 was not queued: skip game: ga-2: no worker covers game: it is on DISPATCH_OFF_PROJECTS' "$LOG"
  assert_output 1
  # Negative control: back on, the same close queues and starts it.
  DISPATCH_OFF_PROJECTS='' run cmd_pull_after ga-1
  assert_equal "$(cat "$NOTES_FIXTURE/started")" "start --item ga-2"
}

@test "a hand promote leaves an off project's row on its board, and only start --now takes it (ar-7273)" {
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [ ] fix(game): wire the keys $T <!-- id:ga-1 -->"
  DISPATCH_OFF_PROJECTS=game run cmd_promote --project game --agent --raw "- [ ] fix(game): wire the keys $T <!-- id:ga-1 -->"
  assert_failure
  assert_output --partial 'skip game: ga-1: no worker covers game: it is on DISPATCH_OFF_PROJECTS'
  run grep -c 'ptask game --agent --exact start' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  [ -z "$(agent-queue list --state queued --json)" ]
  # start --now is the human's word past the switch, and the log says so.
  DISPATCH_OFF_PROJECTS=game START_NOW=1 run cmd_promote --project game --agent --raw "- [ ] fix(game): wire the keys $T <!-- id:ga-1 -->"
  assert_success
  assert_equal "$(agent-queue list --state queued --json | jq -r .slug)" ga-1
  run grep -c 'human start past #dispatch/off: game ga-1' "$LOG"
  assert_output 1
}

@test "a hand promote queues the row once its project is back on (negative control for ar-7273)" {
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [ ] fix(game): wire the keys $T <!-- id:ga-1 -->"
  DISPATCH_OFF_PROJECTS='' run cmd_promote --project game --agent --raw "- [ ] fix(game): wire the keys $T <!-- id:ga-1 -->"
  assert_success
  assert_equal "$(agent-queue list --state queued --json | jq -r .slug)" ga-1
}

@test "promote --raw finds a row aimed past the open release, as triage's every-release board read does (ar-7282)" {
  # store-sync-fresh's red row carried #v0.3.1 past the open v0.3.0: triage read it on every release, promote
  # only on the open one, so each pass refused it as changed and the trip sat 7h paged with no item (2026-12-01).
  project game beta "$SANDBOX/repos/game"
  echo v2.0.0 > "$NOTES_FIXTURE/later.version"
  row game agent ga-1 "- [ ] fix(game): the watch is red $T #v2.0.0 <!-- id:ga-1 -->"
  # NEGATIVE CONTROL: the open-release listing (what candidates read) leaves the later row out.
  run rows bnb game agent
  assert_output ''
  run row_line bnb game agent ga-1
  assert_output "- [ ] fix(game): the watch is red $T #v2.0.0 <!-- id:ga-1 -->"
  run cmd_promote --project game --agent --raw "- [ ] fix(game): the watch is red $T #v2.0.0 <!-- id:ga-1 -->"
  assert_success
  refute_output --partial 'not on the game agent board as given'
  assert_equal "$(agent-queue list --state queued --json | jq -r .slug)" ga-1
  # --row goes through the same row_line, so a later row given by its id promotes too.
  row game agent ga-2 "- [ ] fix(game): the other watch $T #v2.0.0 <!-- id:ga-2 -->"
  run cmd_promote --project game --agent --row ga-2
  assert_success
  assert_equal "$(agent-queue list --state queued --json | jq -r .slug | sort | paste -sd,)" ga-1,ga-2
}

@test "pull-after --queue-only queues the rows gated on the closed row and starts none" {
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [/] feat(game): the map first <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] feat(game): then its doors $T #high #after/ga-1 <!-- id:ga-2 -->"
  cmd_start() { echo "start $*" >> "$NOTES_FIXTURE/started"; }
  run cmd_pull_after --queue-only ga-1
  assert_success
  assert_equal "$(agent-queue list --state queued --json | jq -r .slug | paste -sd,)" "ga-2"
  [ ! -e "$NOTES_FIXTURE/started" ]
}

@test "pull-after starts every high row gated on the closed row, though a start reads stdin" {
  # Every row gated on the closed one is read, whatever a start reads from stdin (chain-after-stuck).
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [/] feat(game): the map first <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] feat(game): then its doors $T #high #after/ga-1 <!-- id:ga-2 -->"
  row game agent ga-3 "- [ ] feat(game): the paint $T #low #after/ga-1 <!-- id:ga-3 -->"
  row game agent ga-4 "- [ ] feat(game): then its roof $T #high #after/ga-1 <!-- id:ga-4 -->"
  cmd_start() { cat >/dev/null; echo "start $*" >> "$NOTES_FIXTURE/started"; }
  run cmd_pull_after ga-1
  assert_success
  assert_equal "$(paste -sd, "$NOTES_FIXTURE/started")" "start --item ga-2,start --item ga-4"
  assert_equal "$(agent-queue list --state queued --json | jq -r .slug | sort | paste -sd,)" "ga-2,ga-3,ga-4"
}

@test "row gates: cleared gates commit an agent row only, the human's row still needs its verdict, and a gated row keeps its verdict's area" {
  echo '{"fleet": {"max_tier": 1}}' > "$DISPATCH_WORKERS"
  project game beta "$SANDBOX/repos/game"
  # at/0000 is past at any hour, so both rows' gates are clear.
  row game human gh-1 "- [ ] feat(game): the human's row $T #at/0000 <!-- id:gh-1 -->"
  row game agent ga-2 "- [ ] feat(game): the agent's row $T #at/0000 <!-- id:ga-2 -->"
  run cmd_candidates
  assert_equal "$(jq -r '"\(.lane) \(.key) \(.gated)"' <<<"$output" | sort | paste -sd,)" 'agent ga-2 true,human gh-1 null'
  run unjudged_rows
  assert_equal "$(jq -r .key <<<"$output")" gh-1
  # A skip verdict does not hold committed work, but the area it names does.
  verdict game agent ga-2 skip S 1 wilds
  started_item other-work lab:game-agent-3 run wilds
  run picks "$(all_open)" 2
  assert_output ''
  agent-queue move other-work done --status ok >/dev/null
  run picks "$(all_open)" 2
  assert_equal "$(jq -r '"\(.key) \(.area)"' <<<"$output")" 'ga-2 wilds'
}

@test "row gates: #ask/<id> holds until the ask is answered, the judge's answer too, and the cleared ask goes onto the item" {
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [ ] feat(game): ship it $T #ask/a1 <!-- id:ga-1 -->"
  gate_ask a1 pending
  run cmd_candidates
  assert_output ''
  run cmd_suggest --json
  assert_equal "$(jq -r 'select(.key == "ga-1") | .blocked | join("; ")' <<<"$output")" 'waits on ask a1 (pending)'
  gate_ask a1 answered judge
  DRY=0 JUDGE_RC='' fill_day 2
  [[ " $(item_tags ga-1) " == *" ask:a1 "* ]]
}

@test "row gates: a gate read that fails starts no board row, and says so" {
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [ ] fix(game): plain $T <!-- id:ga-1 -->"
  verdict game agent ga-1 dispatch
  stub agent-queue 'exit 1'
  run all_open
  assert_output --partial 'agent-queue gate --all failed (exit 1), so no board row starts this pass'
  refute_output --partial '"key"'
}

@test "skip_exits: each skip takes its rule's exit (plan, the human sheet, improvements.md, an #after/ or #pr/ gate); a dispatch moves nothing" {
  exits_fixture
  skip_exits
  assert_equal "$PLAN_TAGGED" 2
  assert_equal "$EXITS_TAKEN" 6
  run grep -oE 'ptask game --agent tag --add [^ ]+ gx-[0-9]+' "$NOTES_FIXTURE/calls.log"
  assert_output 'ptask game --agent tag --add plan gx-1
ptask game --agent tag --add after/gx-9 gx-4
ptask game --agent tag --add plan gx-5
ptask game --agent tag --add pr/kblack0610/dotfiles/3021 gx-6'
  # a bare design skip goes on the human sheet, a #low needs-person one to improvements.md, each without
  # its #worker/ tag, and each agent row is dropped naming where it went
  grep -qxF 'notes --profile bnb ptask game add row gx-2 #tier/1 (agent row gx-2) --detail capability: physical --origin fleet-dispatch' "$NOTES_FIXTURE/calls.log"
  grep -qxF 'notes --profile bnb improve game --why dispatch skipped it (needs-person): r -- row gx-3 #low #tier/1' "$NOTES_FIXTURE/calls.log"
  grep -q 'id:gx-2 dropped: on the game sheet: dispatch skipped it (design)' "$NOTES_FIXTURE/rows.game.agent"
  grep -q 'id:gx-3 dropped: kept in game improvements.md' "$NOTES_FIXTURE/rows.game.agent"
  # each exit is on record, and the verdict that carries it is not taken again
  assert_equal "$(jq -r 'select(.exit) | "\(.key)=\(.exit)"' "$FLEET_DISPATCH_DIR/verdicts.jsonl" | paste -sd,)" \
    'gx-1=plan,gx-2=sheet,gx-3=improve,gx-4=after/gx-9,gx-5=plan,gx-6=pr/kblack0610/dotfiles/3021'
  : > "$NOTES_FIXTURE/calls.log"
  skip_exits
  assert_equal "$EXITS_TAKEN" 0
  run grep -E 'tag --add|improve|ptask game add|drop' "$NOTES_FIXTURE/calls.log"
  assert_failure
  # negative control: the dispatch verdict's row was never touched
  run grep -c 'gx-7' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "skip_exits: a #low row that is health work goes to the human sheet, not improvements.md (ar-5401)" {
  exits_fixture
  touch "$NOTES_FIXTURE/improve.health"
  skip_exits
  assert_equal "$EXITS_TAKEN" 6
  grep -q 'ptask game add row gx-3 #low #tier/1 (agent row gx-3)' "$NOTES_FIXTURE/calls.log" || fail "no sheet row for the health row"
  grep -q 'id:gx-3 dropped: on the game sheet: dispatch skipped it (needs-person)' "$NOTES_FIXTURE/rows.game.agent" || fail "$(cat "$NOTES_FIXTURE/rows.game.agent")"
  run grep -c 'improve game --why' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  assert_equal "$(jq -r 'select(.key == "gx-3" and .exit) | .exit' "$FLEET_DISPATCH_DIR/verdicts.jsonl")" sheet
}

@test "skip_exits: --dry-run lists a health row's exit as the sheet's, not improve (ar-5401)" {
  exits_fixture
  touch "$NOTES_FIXTURE/improve.health"
  run skip_exits --dry-run
  assert_success
  assert_line 'sheet	game	gx-3	needs-person'
  assert_output --partial 'exits: gate 2 plan 2 sheet 2'
}

@test "skip_exits: --dry-run lists each row's exit and the counts, and writes nothing" {
  exits_fixture
  cp "$FLEET_DISPATCH_DIR/verdicts.jsonl" "$SANDBOX/before"
  run skip_exits --dry-run
  assert_success
  assert_output 'plan	game	gx-1	unclear
sheet	game	gx-2	design
improve	game	gx-3	needs-person
after/gx-9	game	gx-4	waits
plan	game	gx-5	waits
pr/kblack0610/dotfiles/3021	game	gx-6	waits
exits: gate 2 improve 1 plan 2 sheet 1'
  cmp "$FLEET_DISPATCH_DIR/verdicts.jsonl" "$SANDBOX/before"
  run grep -E 'tag --add|improve game --why|ptask game add|drop' "$NOTES_FIXTURE/calls.log"
  assert_failure
}

@test "skip_exits: an open item's unlinked story row is linked to it and started, not moved off the board (ar-7563)" {
  exits_fixture
  # 2026-12-02: a hand outbox drain filed three plan phases' rows unlinked, each with an `item:` line; their
  # needs-person exit sent them to the human sheet and left each item with no row (the doctor briefs FAIL).
  row game agent gx-8 "- [ ] row gx-8 $T <!-- id:gx-8 -->"
  board_row game agent gx-8 '[]' '["why: triage-off", "item: game-phase-2"]'
  skipv gx-8 needs-person
  agent-queue add --project game --slug game-phase-2 "phase 2" >/dev/null
  [ -z "$(agent-queue show game-phase-2 --json | jq -r '.row // empty')" ] || agent-queue set game-phase-2 row= >/dev/null
  run skip_exits --dry-run
  assert_success
  assert_line 'link	game	gx-8	needs-person'
  assert_line 'exits: gate 2 improve 1 link 1 plan 2 sheet 1'
  skip_exits
  assert_equal "$(agent-queue show game-phase-2 --json | jq -r .row)" game:gx-8
  grep -q '^gx-8	- \[/\] row gx-8' "$NOTES_FIXTURE/rows.game.agent" || fail "$(cat "$NOTES_FIXTURE/rows.game.agent")"
  run grep -E 'ptask game add row gx-8|improve game .*gx-8|gx-8 dropped' "$NOTES_FIXTURE/calls.log" "$NOTES_FIXTURE/rows.game.agent"
  assert_failure
  # the link is an exit on record, so no pass takes it again; negative control: the other skips take theirs as before
  assert_equal "$EXITS_TAKEN" 7
  assert_equal "$(jq -r 'select(.key == "gx-8" and .exit) | .exit' "$FLEET_DISPATCH_DIR/verdicts.jsonl")" link
  grep -q 'id:gx-3 dropped: kept in game improvements.md' "$NOTES_FIXTURE/rows.game.agent"
}

@test "skip_exits: a story row whose link fails takes its human exit, so it does not sit on the board with none (ar-7563)" {
  exits_fixture
  row game agent gx-8 "- [ ] row gx-8 $T <!-- id:gx-8 -->"
  board_row game agent gx-8 '[]' '["item: game-phase-2"]'
  skipv gx-8 needs-person
  agent-queue add --project game --slug game-phase-2 "phase 2" >/dev/null
  [ -z "$(agent-queue show game-phase-2 --json | jq -r '.row // empty')" ] || agent-queue set game-phase-2 row= >/dev/null
  real=$(readlink -f "$SANDBOX/bin/agent-queue")
  stub agent-queue "[ \"\$1\" != link ] || { echo 'agent-queue: the queue lock is busy' >&2; exit 1; }; exec '$real' \"\$@\""
  run skip_exits
  assert_output --partial 'would not link (agent-queue: the queue lock is busy), so it takes its human exit'
  grep -q 'id:gx-8 dropped: on the game sheet: dispatch skipped it (needs-person)' "$NOTES_FIXTURE/rows.game.agent" || fail "$(cat "$NOTES_FIXTURE/rows.game.agent")"
  assert_equal "$(jq -r 'select(.key == "gx-8" and .exit) | .exit' "$FLEET_DISPATCH_DIR/verdicts.jsonl")" sheet
}

@test "skip_exits and picks: a triage red row's unclear skip takes no plan exit and still picks; a plain row's takes the plan exit (ar-5240)" {
  echo '{"fleet": {"max_tier": 1}}' > "$DISPATCH_WORKERS"
  project game beta "$SANDBOX/repos/game"
  row game agent gr-1 "- [ ] check(watch): game-nightly tripped since 2026-11-24, expected: green $T <!-- id:gr-1 -->"
  row game agent gr-2 "- [ ] fix the nightly somehow $T <!-- id:gr-2 -->"
  : > "$NOTES_FIXTURE/board.rows"
  board_row game agent gr-1 '[]' '[]'; board_row game agent gr-2 '[]' '[]'
  # ar-2957 (2026-11-24): the judge read the nightly red as open-ended, and its third verdict named no area.
  skipv gr-1 unclear 'open-ended nightly red' false; skipv gr-2 unclear 'vague' false
  jq -c 'if .key == "gr-1" then .area = "" else . end' "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  run skip_exits --dry-run
  assert_success
  assert_line 'plan	game	gr-2	unclear'
  refute_output --partial 'gr-1'
  # negative control: the plain row's unclear skip holds it; the red row starts, as its own area
  run picks "$(all_open)" 5
  assert_success
  assert_equal "$(jq -r '"\(.key)=\(.area)"' <<<"$output" | paste -sd,)" 'gr-1='
  # suggest lists what picks starts: the red row as dispatch, the plain row as a judge skip
  run cmd_suggest --json
  assert_success
  assert_equal "$(jq -r '"\(.key)=\(.verdict)"' <<<"$output" | sort | paste -sd,)" 'gr-1=dispatch,gr-2=skip'
  # an unclear red row that also needs the human is not a dispatch: picks skips it and suggest says skip
  jq -c 'if .key == "gr-1" then .agent_only = false else . end' "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  run picks "$(all_open)" 5
  assert_success
  assert_output ''
  run cmd_suggest --json
  assert_equal "$(jq -r 'select(.key == "gr-1") | .verdict' <<<"$output")" skip
}

@test "picks, t3_ready and suggest leave a triage red on KPI_BOARD to triage_promote; one on any other board still picks (ar-6096)" {
  echo '{"fleet": {"max_tier": 3}}' > "$DISPATCH_WORKERS"
  project game beta "$SANDBOX/repos/game"
  row game agent gr-1 "- [ ] check(watch): game-gate-budget tripped since 2026-11-16, expected: x $T <!-- id:gr-1 -->"
  row game agent gr-3 "- [ ] check(watch): game-gate-spread tripped since 2026-11-16, expected: x $T <!-- id:gr-3 -->"
  row game agent gr-5 "- [ ] check(alert): game Disk firing since 2026-11-25 $T <!-- id:gr-5 -->"
  : > "$NOTES_FIXTURE/board.rows"
  board_row game agent gr-1 '[]' '[]'; board_row game agent gr-3 '[]' '[]'; board_row game agent gr-5 '[]' '[]'
  # 2026-11-30: the judge read the owned red as a dispatch, and the fill queued it with no cause tag
  verdict game agent gr-1 dispatch; verdict game agent gr-3 dispatch S 3; verdict game agent gr-5 dispatch
  export KPI_BOARD=game
  run picks "$(all_open)" 5
  assert_success
  assert_output ''
  run t3_ready "$(all_open)"
  assert_success
  assert_output ''
  run cmd_suggest --json
  assert_success
  assert_equal "$(jq -r 'select(.key == "gr-1") | .blocked | join(";")' <<<"$output")" 'fleet-bench triage queues it'
  # negative control: on a board triage does not file on, the fill is the row's only promoter
  export KPI_BOARD=agent-runtime
  run picks "$(all_open)" 5
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd,)" 'gr-1,gr-5'
  run t3_ready "$(all_open)"
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'gr-3'
}

@test "picks and t3_ready leave a keyed KPI_BOARD row to triage_promote when its route queues it; an unrouted red or a lesson guard still picks (ar-7445)" {
  echo '{"fleet": {"max_tier": 3}}' > "$DISPATCH_WORKERS"
  project game beta "$SANDBOX/repos/game"
  row game agent gf-1 "- [ ] fix(unit): agentctl@release-window.service failed: exit-code; fix with fleet-runners: read the unit journal $T <!-- id:gf-1 -->"
  row game agent gf-2 "- [ ] fix(runner): release-window is STALLED: 2026-12-03 why: 1 failed $T <!-- id:gf-2 -->"
  row game agent gf-3 "- [ ] fix(hold): liveness-x went red $T <!-- id:gf-3 -->"
  row game agent gf-4 "- [ ] fix(logs): comms error 0123abcd: boom $T <!-- id:gf-4 -->"
  row game agent gf-5 "- [ ] check(red): watch puck is red $T <!-- id:gf-5 -->"
  row game agent gf-6 "- [ ] check(lesson): guard 0123abcd: lesson recurred $T <!-- id:gf-6 -->"
  row game agent gf-7 "- [ ] fix(unit): agentctl@x.service failed: exit-code $T <!-- id:gf-7 -->"
  row game agent gf-8 "- [ ] check(red): runner foo is red $T <!-- id:gf-8 -->"
  row game agent gf-9 "- [ ] feat(x): plain work $T <!-- id:gf-9 -->"
  : > "$NOTES_FIXTURE/board.rows"
  for i in 1 2 3 4 5 6 7 8 9; do board_row game agent "gf-$i" '[]' '[]'; done
  # 2026-12-03: triage reopened the closed unit row while ar-5746 held its cause, and the fill queued it untagged
  for i in 1 2 3 4 5 6 8 9; do verdict game agent "gf-$i" dispatch; done
  verdict game agent gf-7 dispatch S 3
  # the route table (lib/triage-routes.sh): an agent route for every keyed row but the runner red and the lesson guard
  export TRIAGE_ROUTES="$SANDBOX/triage-routes"
  printf '%s\tagent\t-\tfix it\t-\n' '^fix\((unit|runner|hold|logs)\): ' '^check\(red\): watch ' > "$TRIAGE_ROUTES"
  export KPI_BOARD=game
  run picks "$(all_open)" 9
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd,)" 'gf-6,gf-8,gf-9'
  run t3_ready "$(all_open)"
  assert_success
  assert_output ''
  # negative control: on a board triage does not file on, the fill is each row's only promoter
  export KPI_BOARD=agent-runtime
  run picks "$(all_open)" 9
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd,)" 'gf-1,gf-2,gf-3,gf-4,gf-5,gf-6,gf-8,gf-9'
  run t3_ready "$(all_open)"
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'gf-7'
  # an unreadable route table: triage_promote queues none of them, so the fill still may
  export KPI_BOARD=game TRIAGE_ROUTES="$SANDBOX/no-such-routes"
  run picks "$(all_open)" 9
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd,)" 'gf-1,gf-2,gf-3,gf-4,gf-5,gf-6,gf-8,gf-9'
}

@test "skip_exits: a waits gate needs an open row and a verdict that otherwise fits; a planned row still skipped by a plan rule is held on the agent board" {
  exits_fixture
  # the reason names no open row (zz-404 is not on the board), or the row is not clear: plan
  skipv gx-4 waits 'waits on zz-404'; skipv gx-6 waits 'waits on gx-9' false
  # gx-1 was planned and the judge read that plan (its dsig) and still skips it; gx-5's verdict predates any dsig
  jq -c 'if .id == "gx-1" or .id == "gx-5" then .details = ["goal: split it"] else . end' "$NOTES_FIXTURE/board.rows" > "$SANDBOX/b"
  mv "$SANDBOX/b" "$NOTES_FIXTURE/board.rows"
  jq -c --arg d "$(detail_sig '"goal: split it"')" 'if .key == "gx-1" then .dsig = $d else . end' \
    "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  run skip_exits --dry-run
  assert_output --partial 'hold	game	gx-1	unclear'
  assert_output --partial 'plan	game	gx-4	waits'
  assert_output --partial 'plan	game	gx-6	waits'
  refute_output --partial 'gx-5'
  refute_output --partial 'after/'
}

@test "skip_exits: no person is needed for a spent plan exit or a human rule marked agent_only true, so it is held on the agent board; a person's rule keeps its level on the sheet; a check(epics) row takes no exit (ar-5968)" {
  exits_fixture
  row game agent gp-1 "- [ ] row gp-1 #high #why/red-main $T <!-- id:gp-1 -->"
  row game agent gp-2 "- [ ] row gp-2 #high #requested $T <!-- id:gp-2 -->"
  row game agent gp-3 "- [ ] row gp-3 #high $T <!-- id:gp-3 -->"
  row game agent gp-4 "- [ ] check(epics): verify gm-1 #high $T <!-- id:gp-4 -->"
  row game agent gp-5 "- [ ] row gp-5 #high $T <!-- id:gp-5 -->"
  row game agent gp-6 "- [ ] row gp-6 #high $T <!-- id:gp-6 -->"
  for k in gp-1 gp-2 gp-3 gp-4 gp-6; do board_row game agent "$k" '[]' '["goal: split it"]'; done
  board_row game agent gp-5 '[]' '[]'
  jq -c 'if .id == "gp-2" then .requested = true elif .id == "gp-4" then .type = "check" | .area = "epics" else . end' \
    "$NOTES_FIXTURE/board.rows" > "$SANDBOX/b" && mv "$SANDBOX/b" "$NOTES_FIXTURE/board.rows"
  # gp-1, gp-2 and gp-4 were planned and the judge read the plan (dsig) and still skips them; gp-3 by a rule that names
  # a person; gp-5 is a design skip the judge marked agent_only (not yet planned), gp-6 the same, planned
  skipv gp-1 unclear; skipv gp-2 unclear; skipv gp-3 design; skipv gp-4 unclear
  SKIPV_AO=true skipv gp-5 design; SKIPV_AO=true skipv gp-6 design
  jq -c --arg d "$(detail_sig '"goal: split it"')" 'if (.key | IN("gp-1", "gp-2", "gp-3", "gp-4", "gp-6")) then .dsig = $d else . end' \
    "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  : > "$NOTES_FIXTURE/calls.log"
  run skip_exits --dry-run
  assert_output --partial 'hold	game	gp-1	unclear'
  assert_output --partial 'hold	game	gp-6	design'
  assert_output --partial 'plan	game	gp-5	design'
  skip_exits
  # a person's rule files its sheet row at the level it had
  grep -qxF "notes --profile bnb ptask game add row gp-3 #high #tier/1 (agent row gp-3) --detail capability: physical --origin fleet-dispatch" "$NOTES_FIXTURE/calls.log" ||
    fail "gp-3 not kept: $(grep 'gp-3' "$NOTES_FIXTURE/calls.log")"
  # NEGATIVE CONTROL: no held row files a sheet row, drops its agent row or reaches improvements.md
  run grep -E 'ptask game add row gp-[1256]|drop gp-[1256]|improve game.*gp-[1256]' "$NOTES_FIXTURE/calls.log"
  assert_failure
  # gp-5 is tagged for its plan first, the epic check is untouched
  grep -qE 'tag --add plan gp-5' "$NOTES_FIXTURE/calls.log" || fail "gp-5 not planned"
  run grep -c 'gp-4' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # the hold is on record, costs no exit, and a second pass takes nothing again
  assert_equal "$(jq -r 'select(.key | startswith("gp-")) | select(.exit) | "\(.key)=\(.exit)"' "$FLEET_DISPATCH_DIR/verdicts.jsonl" | sort | paste -sd,)" \
    'gp-1=hold,gp-2=hold,gp-3=sheet,gp-5=plan,gp-6=hold'
  assert_equal "$EXITS_HELD" 3
  : > "$NOTES_FIXTURE/calls.log"
  skip_exits
  assert_equal "$EXITS_HELD" 0
  run grep -E 'gp-[1236]' "$NOTES_FIXTURE/calls.log"
  assert_failure
}

# 2026-11-26 (ar-6265): fleet-bench filed the board-chain check row on the agent board, the judge skipped it
# needs-person, and skip_exits moved it to the sheet; triage dropped that copy and filed it again, an add and a
# drop on every pass. Triage's route owns a keyed row's lane, so no exit here touches one.
@test "skip_exits: a row fleet-triage triage filed by key takes no exit, whatever its skip; a plain row with the same skip still does (ar-6265)" {
  exits_fixture
  row game agent gk-1 "- [ ] check(watch): board-chain tripped since 2026-11-05, expected: x #high $T <!-- id:gk-1 -->"
  row game agent gk-2 "- [ ] check(alert): game Disk firing since 2026-11-25 #size/l $T <!-- id:gk-2 -->"
  row game agent gk-3 "- [ ] fix(runner): briefing is STALLED: no detail #high $T <!-- id:gk-3 -->"
  row game agent gk-4 "- [ ] fix(tests): game-flake flipped red 2026-11-24, expected: x #high $T <!-- id:gk-4 -->"
  board_row game agent gk-1 '[]' '[]'; board_row game agent gk-2 '[]' '[]'; board_row game agent gk-3 '[]' '[]'; board_row game agent gk-4 '[]' '[]'
  jq -c 'if .id == "gk-2" then .size = "l" else . end' "$NOTES_FIXTURE/board.rows" > "$SANDBOX/b" && mv "$SANDBOX/b" "$NOTES_FIXTURE/board.rows"
  skipv gk-1 needs-person 'Watch pages the human and pace is their call.'; skipv gk-3 design; skipv gk-4 needs-person 'flake pages the human'
  : > "$NOTES_FIXTURE/calls.log"
  run skip_exits --dry-run
  assert_success
  refute_output --partial 'gk-'
  # NEGATIVE CONTROL: the plain needs-person row in the same pass still takes its exit
  assert_line 'improve	game	gx-3	needs-person'
  skip_exits
  run grep -E 'gk-[1234]|check\((watch|alert)\)|fix\((runner|tests)\)' "$NOTES_FIXTURE/calls.log"
  assert_failure
  assert_equal "$(jq -r 'select((.key | startswith("gk-")) and .exit) | .key' "$FLEET_DISPATCH_DIR/verdicts.jsonl")" ''
  grep -q 'id:gk-1 -->$' "$NOTES_FIXTURE/rows.game.agent" || fail "gk-1 left the agent board: $(grep gk-1 "$NOTES_FIXTURE/rows.game.agent")"
}

@test "human lane: the board worker judges a human row, so a human row is a candidate; an epic on it is never judged (ar-7225)" {
  board_workers
  project game beta "$SANDBOX/repos/game"
  # no #worker tag: the board worker is the only one that may take them
  row game human gh-1 "- [ ] feat(game): the human's row <!-- id:gh-1 -->"
  row game human gh-2 "- [ ] epic(game): the whole season #high <!-- id:gh-2 -->"
  row game agent ga-1 "- [ ] feat(game): the agent's row <!-- id:ga-1 -->"
  run cmd_candidates
  assert_success
  assert_equal "$(jq -r '"\(.lane):\(.key):\(.worker)"' <<<"$output" | sort | paste -sd,)" 'agent:ga-1:board,human:gh-1:board'
  # negative control: a worker pinned to the agent lane (the old workers.json) leaves the human row out
  jq '.board.lane = "agent"' "$DISPATCH_WORKERS" > "$SANDBOX/workers-pinned.json"
  DISPATCH_WORKERS="$SANDBOX/workers-pinned.json" run cmd_candidates
  assert_equal "$(jq -r '"\(.lane):\(.key)"' <<<"$output" | sort | paste -sd,)" 'agent:ga-1'
}

@test "skip_exits: a human-lane skip takes hold whatever its rule, touches no board, and is not taken twice; an epic on the lane takes none (ar-7225)" {
  exits_fixture
  row game human gh-1 "- [ ] row gh-1 #high $T <!-- id:gh-1 -->"
  row game human gh-2 "- [ ] row gh-2 #high $T <!-- id:gh-2 -->"
  row game human gh-3 "- [ ] epic(game): the season #high <!-- id:gh-3 -->"
  board_row game human gh-1 '[]' '[]'; board_row game human gh-2 '[]' '[]'; board_row game human gh-3 '[]' '[]'
  jq -c 'if .id == "gh-3" then .type = "epic" else . end' "$NOTES_FIXTURE/board.rows" > "$SANDBOX/b" && mv "$SANDBOX/b" "$NOTES_FIXTURE/board.rows"
  # a plan rule and a person's rule: on the agent lane they would be tagged for a plan and filed on the sheet
  verdict game human gh-1 skip; verdict game human gh-2 skip; verdict game human gh-3 skip
  jq -c 'if .lane == "human" and .key == "gh-1" then .rule = "unclear" elif .lane == "human" then .rule = "design" | .agent_only = false else . end' \
    "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  : > "$NOTES_FIXTURE/calls.log"
  run skip_exits --dry-run
  assert_output --partial 'hold	game	gh-1	unclear'
  assert_output --partial 'hold	game	gh-2	design'
  refute_output --partial 'gh-3'
  skip_exits
  assert_equal "$EXITS_HELD" 2
  assert_equal "$(jq -r 'select(.exit and .lane == "human") | "\(.key)=\(.exit)"' "$FLEET_DISPATCH_DIR/verdicts.jsonl" | sort | paste -sd,)" 'gh-1=hold,gh-2=hold'
  # the agent lane's rows took their own exits, and the human rows touched no sheet
  assert_equal "$PLAN_TAGGED" 2
  run grep -E 'gh-[123]' "$NOTES_FIXTURE/calls.log"
  assert_failure
  : > "$NOTES_FIXTURE/calls.log"
  skip_exits
  assert_equal "$EXITS_HELD" 0
  assert_equal "$EXITS_TAKEN" 0
}

@test "skip_exits: an agent row of a kind kinds.json turns off leaves the lane, #high to the human sheet and #low to improvements.md; an epic, a parent and a fix stay" {
  offkind_fixture
  : > "$NOTES_FIXTURE/calls.log"
  run skip_exits --dry-run
  assert_success
  assert_output 'sheet	game	gd-1	kind
improve	game	gd-2	kind
exits: improve 1 sheet 1'
  run grep -E 'improve game --why|ptask game add|drop' "$NOTES_FIXTURE/calls.log"
  assert_failure
  skip_exits
  assert_equal "$EXITS_TAKEN" 2
  grep -qxF 'notes --profile bnb ptask game add decide(game): pick the map #tier/1 #high (agent row gd-1) --origin fleet-dispatch' "$NOTES_FIXTURE/calls.log"
  grep -qxF 'notes --profile bnb improve game --why dispatch never starts it: kind design is off (kinds.json) -- design(game): a new menu look #tier/1 #low' "$NOTES_FIXTURE/calls.log"
  grep -q 'id:gd-1 dropped: on the game sheet: dispatch never starts it: kind decide is off' "$NOTES_FIXTURE/rows.game.agent"
  assert_equal "$(jq -r 'select(.exit) | "\(.key)=\(.exit)"' "$FLEET_DISPATCH_DIR/verdicts.jsonl" | paste -sd,)" 'gd-1=sheet,gd-2=improve'
  run grep -E 'gd-[345]' "$NOTES_FIXTURE/calls.log"
  assert_failure
  # each exit is on record, so a second pass over the same board (as after a drop that failed) files no copy
  : > "$NOTES_FIXTURE/calls.log"
  skip_exits
  assert_equal "$EXITS_TAKEN" 0
  # nor does a row whose latest verdict carries an earlier judge exit (a waits skip sent to a plan)
  verdict game agent gd-1 skip
  jq -c 'if .key == "gd-1" and .verdict == "skip" and .rule != "kind" then .rule = "waits" | .exit = "plan" else . end' \
    "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  run skip_exits --dry-run
  refute_output --partial 'gd-1'
}

@test "skip_exits: a row no worker takes for a DISPATCH_T3_SKIP word leaves the lane, before a judge's skip and a size exit; a row a worker takes, a plain tier-3 row, a row whose gate waits and a draft project's stay (ar-4527)" {
  project game beta "$SANDBOX/repos/game"
  project pre draft "$SANDBOX/repos/pre"
  row game agent gh-1 "- [ ] fix(game): move the dns record #tier/3 <!-- id:gh-1 -->"
  row game agent gh-2 "- [ ] chore(game): rotate the sudo rules #tier/3 #low <!-- id:gh-2 -->"
  row game agent gh-3 "- [ ] fix(game): the dns row a worker takes $T <!-- id:gh-3 -->"
  row game agent gh-4 "- [ ] ci(game): the runner pool #tier/3 <!-- id:gh-4 -->"
  row game agent gh-5 "- [ ] feat(game): the whole dns move #size/l #tier/3 <!-- id:gh-5 -->"
  row game agent gh-6 "- [ ] fix(game): dns once the pool is in #tier/3 #after/gh-4 <!-- id:gh-6 -->"
  row pre agent gh-7 "- [ ] fix(pre): the dns record #tier/3 <!-- id:gh-7 -->"
  : > "$NOTES_FIXTURE/board.rows"
  for k in gh-1 gh-2 gh-3 gh-4 gh-5; do board_row game agent "$k" '[]' '[]'; done
  board_row game agent gh-6 '["after/gh-4"]' '[]'; board_row pre agent gh-7 '[]' '[]'
  jq -c 'if .id == "gh-5" then .size = "l" else . end' "$NOTES_FIXTURE/board.rows" > "$SANDBOX/b" && mv "$SANDBOX/b" "$NOTES_FIXTURE/board.rows"
  # a judge's skip no worker could act on (it may predate the word) does not take the row to a plan
  printf '%s\n' '- (unclear) an unclear row' >> "$DISPATCH_POLICY"
  skipv gh-1 unclear r false
  stub systemctl 'echo "$*" >> "$NOTES_FIXTURE/systemctl.log"'
  run skip_exits --dry-run
  assert_success
  assert_output 'sheet	game	gh-1	human-merge
improve	game	gh-2	human-merge
sheet	game	gh-5	human-merge
exits: improve 1 sheet 2'
  : > "$NOTES_FIXTURE/calls.log"
  skip_exits
  assert_equal "$EXITS_TAKEN" 3
  grep -qxF 'notes --profile bnb ptask game add fix(game): move the dns record #tier/3 (agent row gh-1) --origin fleet-dispatch' "$NOTES_FIXTURE/calls.log"
  grep -qxF 'notes --profile bnb improve game --why dispatch never starts it: its text names sudo, on the human-merge list (DISPATCH_T3_SKIP) -- chore(game): rotate the sudo rules #tier/3 #low' "$NOTES_FIXTURE/calls.log"
  grep -q 'id:gh-1 dropped: on the game sheet: dispatch never starts it: its text names dns' "$NOTES_FIXTURE/rows.game.agent"
  assert_equal "$(jq -r 'select(.exit) | "\(.key)=\(.rule)=\(.exit)"' "$FLEET_DISPATCH_DIR/verdicts.jsonl" | paste -sd,)" \
    'gh-1=human-merge=sheet,gh-2=human-merge=improve,gh-5=human-merge=sheet'
  run grep -E '(ptask game (add|--agent)|improve game).*gh-[3467]|tag --add plan' "$NOTES_FIXTURE/calls.log"
  assert_failure
  # each exit is on record, so a second pass over the same board files no copy
  : > "$NOTES_FIXTURE/calls.log"
  skip_exits
  assert_equal "$EXITS_TAKEN" 0
  # negative control: with no worker table every row reads as one no worker takes, so no row takes this exit
  rm "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  echo '{}' > "$DISPATCH_WORKERS"
  run skip_exits --dry-run
  assert_line --partial 'no human-merge exit this pass'
  refute_output --partial 'human-merge	'
  assert_line 'plan	game	gh-5	too-big'
  # a gate that has cleared, still on the row, holds nothing: the row takes the exit
  echo '{"fleet": {"max_tier": 1}}' > "$DISPATCH_WORKERS"
  load_gates
  GATE_ST[after/gh-4]=clear
  run skip_exits --dry-run
  assert_line 'sheet	game	gh-6	human-merge'
  refute_output --partial 'gh-7'
}

@test "skip_exits: every skip rule in the shipped policy has exactly one exit" {
  one_exit() {
    local r n bad=''
    for r in $(judge_rules "$1"); do
      [ "$r" != fits ] && [ "$r" != legal-pr ] || continue   # the dispatch rules: no skip, so no exit
      n=0
      [[ " $DISPATCH_PLAN_RULES " != *" $r "* ]] || n=$((n + 1))
      [[ " $DISPATCH_HUMAN_RULES " != *" $r "* ]] || n=$((n + 1))
      [ "$r" != waits ] || n=$((n + 1))
      [ "$n" = 1 ] || bad+=" $r"
    done
    [ -z "$bad" ] || { echo "no single exit:$bad"; return 1; }
  }
  run one_exit "$REPO_ROOT/.config/fleet-dispatch/policy.md"
  assert_success
  # negative control: a rule with no exit is caught
  cp "$REPO_ROOT/.config/fleet-dispatch/policy.md" "$SANDBOX/p.md"; echo '- (new-rule) a new skip' >> "$SANDBOX/p.md"
  run one_exit "$SANDBOX/p.md"
  assert_failure
  assert_output 'no single exit: new-rule'
}

@test "skip_exits: tags agent rows skipped as undefined and never planned, then kicks inbox-plan" {
  plan_fixture
  skip_exits
  assert_equal "$PLAN_TAGGED" 2
  run grep -o 'ptask game --agent tag --add plan [a-z0-9-]*' "$NOTES_FIXTURE/calls.log"
  assert_output 'ptask game --agent tag --add plan ga-1
ptask game --agent tag --add plan ga-7'
  # negative controls: a design skip (the human's), a planned row, a dispatch, an edited row and a human row
  run grep -E 'tag --add plan (ga-2|ga-3|ga-4|ga-5|ga-6|gh-1)' "$NOTES_FIXTURE/calls.log"
  assert_failure
  # ga-6 already waits, so inbox-plan's unit is started
  grep -qx -- '--user start --no-block agentctl@inbox-plan.service' "$NOTES_FIXTURE/systemctl.log"
}

@test "skip_exits: a requested row gets #go beside #plan, so inbox-plan does not hold it for the person's review" {
  plan_fixture
  jq -c 'if .id == "ga-7" then .requested = true else . end' "$NOTES_FIXTURE/board.rows" > "$SANDBOX/b" && mv "$SANDBOX/b" "$NOTES_FIXTURE/board.rows"
  skip_exits
  run grep -o 'ptask game --agent tag --add plan.* ga-[0-9]*' "$NOTES_FIXTURE/calls.log"
  assert_output 'ptask game --agent tag --add plan ga-1
ptask game --agent tag --add plan --add go ga-7'
}

@test "verdicts: the latest verdict per row, plan true on a skip by a DISPATCH_PLAN_RULES rule (fleet-bench next_up_blocked)" {
  plan_fixture
  run cmd_verdicts
  assert_success
  assert_equal "$(jq -r 'select(.plan) | .key' <<<"$output" | sort | paste -sd,)" 'ga-1,ga-3,ga-5,ga-7,gh-1'
  # negative controls: a design skip and a dispatch are no split's to make
  assert_equal "$(jq -r 'select(.plan | not) | .key' <<<"$output" | sort | paste -sd,)" 'ga-2,ga-4'
  DISPATCH_PLAN_RULES=bundle run cmd_verdicts
  assert_equal "$(jq -r 'select(.plan) | .key' <<<"$output" | paste -sd,)" 'ga-7'
}

@test "skip_exits: a too-big skip queues one split per row: a second pass, a planned row and a stale verdict queue none" {
  printf '%s\n' '- (too-big) an L row' >> "$DISPATCH_POLICY"
  project game beta "$SANDBOX/repos/game"
  row game agent ga-20 "- [ ] feat(game): the whole store $T <!-- id:ga-20 -->"
  : > "$NOTES_FIXTURE/board.rows"
  board_row game agent ga-20 '[]' '[]'
  verdict game agent ga-20 skip L
  jq -c '.rule = "too-big"' "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  cp "$FLEET_DISPATCH_DIR/verdicts.jsonl" "$SANDBOX/v0"
  stub systemctl 'echo "$*" >> "$NOTES_FIXTURE/systemctl.log"'
  skip_exits
  assert_equal "$PLAN_TAGGED" 1
  run grep -c 'tag --add plan ga-20' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  # without its exit on record (the first verdict only): the board now carries the tag, so nothing more
  cp "$SANDBOX/v0" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  : > "$NOTES_FIXTURE/board.rows"; board_row game agent ga-20 '["plan"]' '[]'
  skip_exits
  assert_equal "$PLAN_TAGGED" 0
  # inbox-plan wrote its goal and dropped the tag, and the verdict predates it: still none
  : > "$NOTES_FIXTURE/board.rows"; board_row game agent ga-20 '[]' '["goal: split into stories"]'
  skip_exits
  assert_equal "$EXITS_TAKEN" 0
  # negative control on the signature: the row was edited after its verdict, so it waits for a new one
  sed -i 's/the whole store/the whole store and more/' "$NOTES_FIXTURE/rows.game.agent"
  : > "$NOTES_FIXTURE/board.rows"; board_row game agent ga-20 '[]' '[]'
  skip_exits
  assert_equal "$EXITS_TAKEN" 0
  run grep -c 'tag --add plan ga-20' "$NOTES_FIXTURE/calls.log"
  assert_output 1
}

@test "skip_exits: a row sized L or XL takes the plan exit with no verdict; an epic, a parent, a gated row, a failed one, a draft project's and a human skip keep theirs, and a planned one still L takes the ask exit with its plan lines, a planned parent none (ar-7215, ar-7699)" {
  printf '%s\n' '- (needs-person) a device run' >> "$DISPATCH_POLICY"
  sized_fixture
  stub systemctl 'echo "$*" >> "$NOTES_FIXTURE/systemctl.log"'
  run skip_exits --dry-run
  assert_success
  assert_output 'plan	game	gs-1	too-big
plan	game	gs-2	too-big
sheet	game	gs-5	needs-person
plan	game	gs-6	too-big
exits: plan 3 sheet 1'
  : > "$NOTES_FIXTURE/calls.log"
  skip_exits
  assert_equal "$PLAN_TAGGED" 3
  run grep -o 'tag --add plan --add go gs-2\|tag --add plan gs-[16]' "$NOTES_FIXTURE/calls.log"
  assert_output 'tag --add plan gs-1
tag --add plan --add go gs-2
tag --add plan gs-6'
  # the exit is on record, so a second pass over the same board (the tag not yet seen) plans nothing twice
  jq -c 'if .id == "gs-6" then .details = [] else . end' "$NOTES_FIXTURE/board.rows" > "$SANDBOX/b" && mv "$SANDBOX/b" "$NOTES_FIXTURE/board.rows"
  run skip_exits --dry-run
  assert_output --regexp '^exits: *$'
  # inbox-plan planned gs-1 and left it L: a second plan would not help and a hold is a silent wait, so it
  # stays on the agent board behind one gate ask carrying its plan lines, once. gs-8 was planned too and is
  # still L, but its open child gs-9 makes it a parent, which takes no exit.
  jq -cn '{project: "game", lane: "agent", key: "gs-8", verdict: "skip", rule: "too-big", exit: "plan"}' >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  : > "$NOTES_FIXTURE/board.rows"
  board_row game agent gs-1 '[]' '["goal: split it", "done: the store ships"]'
  board_row game agent gs-8 '[]' '["goal: split it"]'; board_row game agent gs-9 '["of/gs-8"]' '[]'
  jq -c '.size = (.raw | capture("#size/(?<s>[a-z]+)").s) | .type = "feat"' "$NOTES_FIXTURE/board.rows" > "$SANDBOX/b" && mv "$SANDBOX/b" "$NOTES_FIXTURE/board.rows"
  run skip_exits --dry-run
  assert_output 'ask	game	gs-1	too-big
exits: ask 1'
  : > "$NOTES_FIXTURE/calls.log"
  stub agent-ask 'printf "%s\n" "agent-ask $*" >> "$NOTES_FIXTURE/calls.log"; [ "$1" = post ] && echo "ask-$(grep -c "^agent-ask post" "$NOTES_FIXTURE/calls.log")"; exit 0'
  skip_exits
  local post; post=$(grep '^agent-ask post' "$NOTES_FIXTURE/calls.log")
  [[ $post == *'inbox-plan planned it (goal: split it; done: the store ships)'* ]] || fail "plan lines not in the ask: $post"
  [[ $post == *'Start board row gs-1 as one session, though it is still size L after its plan?'* ]] || fail "question: $post"
  grep -q '#ask/ask-1/start.*<!-- id:gs-1 -->' "$NOTES_FIXTURE/rows.game.agent" || fail "gs-1 not gated on its ask"
  # it stays on the agent board: nothing filed on the sheet, no drop
  run grep -E 'ptask game add|drop gs-1' "$NOTES_FIXTURE/calls.log"
  assert_failure
  # NEGATIVE CONTROL: the parent files nothing and is not dropped
  run grep -E 'gs-8' "$NOTES_FIXTURE/calls.log"
  assert_failure
  run skip_exits --dry-run
  assert_output --regexp '^exits: *$'
}

@test "skip_exits: a row inbox-plan planned that is sized L later takes the ask exit, whatever verdict or rehome came after its plan (ar-5230, ar-7215, ar-7699)" {
  sized_fixture
  stub systemctl 'echo "$*" >> "$NOTES_FIXTURE/systemctl.log"'
  # gs-1 was sent to plan in another project (a rehome keeps the id), and a judge's dispatch verdict here
  # since carries no exit; gs-6 has a goal a person wrote and no plan exit on record
  jq -cn '{project: "old", lane: "agent", key: "gs-1", verdict: "skip", rule: "unclear", exit: "plan"}' >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  verdict game agent gs-1 dispatch M
  jq -c 'if .id == "gs-1" then .details = ["goal: the plan inbox-plan wrote"] else . end' "$NOTES_FIXTURE/board.rows" > "$SANDBOX/b" && mv "$SANDBOX/b" "$NOTES_FIXTURE/board.rows"
  run skip_exits --dry-run
  assert_success
  assert_line 'ask	game	gs-1	too-big'
  assert_line 'plan	game	gs-6	too-big'
  : > "$NOTES_FIXTURE/calls.log"
  stub agent-ask 'printf "%s\n" "agent-ask $*" >> "$NOTES_FIXTURE/calls.log"; [ "$1" = post ] && echo "ask-$(grep -c "^agent-ask post" "$NOTES_FIXTURE/calls.log")"; exit 0'
  skip_exits
  run grep -c 'tag --add plan gs-1' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # negative control: with no plan exit on record for gs-1, its goal reads as a person's, so it plans
  jq -c 'select(.exit != "plan" and .exit != "ask")' "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  run skip_exits --dry-run
  assert_line 'plan	game	gs-1	too-big'
}

@test "skip_exits: plan tags stop at DISPATCH_PLAN_BACKLOG open #plan rows, and the other exits go on" {
  plan_fixture
  DISPATCH_PLAN_BACKLOG=0 skip_exits
  assert_equal "$PLAN_TAGGED" 0
  assert_equal "$EXITS_TAKEN" 1   # ga-2, a design skip, to the human sheet
  run grep -c 'tag --add plan' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # ga-6 is the one #plan row open, so a room of 2 tags one more
  DISPATCH_PLAN_BACKLOG=2 skip_exits
  assert_equal "$PLAN_TAGGED" 1
}

@test "skip_exits: a row in progress takes no exit; DISPATCH_EXIT_MAX caps a pass and the next takes the rest" {
  exits_fixture
  jq -c 'if .id == "gx-1" then .state = "doing" else . end' "$NOTES_FIXTURE/board.rows" > "$SANDBOX/b"
  mv "$SANDBOX/b" "$NOTES_FIXTURE/board.rows"
  DISPATCH_EXIT_MAX=2 skip_exits
  assert_equal "$EXITS_TAKEN" 2
  skip_exits
  assert_equal "$EXITS_TAKEN" 3
  # gx-1 is doing: a session holds it, so it is never tagged, filed or dropped
  run grep -c 'gx-1' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  assert_equal "$(jq -r 'select(.exit) | .key' "$FLEET_DISPATCH_DIR/verdicts.jsonl" | sort | paste -sd,)" 'gx-2,gx-3,gx-4,gx-5,gx-6'
}

@test "skip_exits: a row filed whose agent row will not drop keeps its exit on record, so no later pass files it again" {
  exits_fixture
  np() { [[ " $* " != *" drop "* ]] || return 1; local p=$1; shift; notes --profile "$p" "$@"; }
  run skip_exits
  assert_output --partial 'skip_exits: game gx-2 is on the game sheet, but the agent row would not drop: drop it by hand'
  assert_equal "$(jq -r 'select(.key == "gx-2") | .exit // empty' "$FLEET_DISPATCH_DIR/verdicts.jsonl")" sheet
  : > "$NOTES_FIXTURE/calls.log"
  run skip_exits
  run grep -c 'ptask game add' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "skip_exits: a #low row an open row gates #after/ on goes to the human sheet, not improvements.md, so the gate has a row to follow" {
  exits_fixture
  row game agent gx-8 "- [ ] row gx-8 #after/gx-3 $T <!-- id:gx-8 -->"
  board_row game agent gx-8 '["after/gx-3"]' '[]'
  skip_exits
  grep -qxF 'notes --profile bnb ptask game add row gx-3 #low #tier/1 (agent row gx-3) --detail capability: physical --origin fleet-dispatch' "$NOTES_FIXTURE/calls.log"
  grep -q 'id:gx-3 dropped: on the game sheet' "$NOTES_FIXTURE/rows.game.agent"
  run grep -c 'improve game' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  assert_equal "$(jq -r 'select(.key == "gx-3") | .exit // empty' "$FLEET_DISPATCH_DIR/verdicts.jsonl")" sheet
}

@test "skip_exits: a row sent to the sheet takes its dependents' #after/ gates along in the same pass, so queue-starved never reads them dead (ar-3172)" {
  printf '%s\n' '- (needs-person) a device run' >> "$DISPATCH_POLICY"
  project game beta "$SANDBOX/repos/game"
  row game agent gx-2 "- [ ] row gx-2 $T <!-- id:gx-2 -->"
  row game agent gx-8 "- [ ] row gx-8 $T #after/gx-2 <!-- id:gx-8 -->"
  # the notes stand-in files no sheet row, so the copy the sheet exit writes is there from the start
  row game human hm-2 "- [ ] row gx-2 (agent row gx-2) <!-- id:hm-2 -->"
  skipv gx-2 needs-person
  skip_exits
  grep -q 'id:gx-2 dropped: on the game sheet' "$NOTES_FIXTURE/rows.game.agent"
  # NEGATIVE CONTROL: before ar-3172 gx-8 kept #after/gx-2 until the next pass's reap
  grep -q '^- \[ \] row gx-8 .*#after/hm-2 <!-- id:gx-8 -->' <(cut -f2 "$NOTES_FIXTURE/rows.game.agent")
  GATES_LOADED=''
  run dead_holds
  assert_output ''
}

@test "skip_exits: exits takes --dry-run or nothing; any other argument is a usage error that moves no row" {
  exits_fixture
  run skip_exits --dryrun
  assert_failure 2
  assert_output --partial 'usage: fleet-dispatch exits [--dry-run]'
  run grep -cE 'tag --add|improve|ptask game add|drop' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "drain: a held skip goes back to intake (dropped, text in the outbox, manifest line); a picked, unjudged, gated, plan, epic or edited row stays (ar-7226)" {
  exits_fixture
  row game human gh-1 "- [ ] feat(game): a human row #high <!-- id:gh-1 -->"
  row game human gh-2 "- [ ] feat(game): another human row <!-- id:gh-2 -->"
  row game agent ga-1 "- [ ] feat(game): a held agent row <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] feat(game): gated row #after/gx-9 <!-- id:ga-2 -->"
  row game agent ga-3 "- [ ] feat(game): picked row <!-- id:ga-3 -->"
  row game agent ga-4 "- [ ] feat(game): unjudged row <!-- id:ga-4 -->"
  row game agent ga-5 "- [ ] feat(game): edited since <!-- id:ga-5 -->"
  : > "$NOTES_FIXTURE/board.rows"
  board_row game human gh-1 '["high"]' '[]'; board_row game human gh-2 '[]' '[]'
  board_row game agent ga-1 '[]' '[]'; board_row game agent ga-2 '["after/gx-9"]' '[]'
  board_row game agent ga-3 '[]' '[]'; board_row game agent ga-4 '[]' '[]'; board_row game agent ga-5 '[]' '[]'
  local k lane
  for k in gh-1:human gh-2:human ga-1:agent ga-2:agent ga-3:agent ga-5:agent; do
    lane=${k#*:}; k=${k%:*}
    verdict game "$lane" "$k" skip
    jq -c --arg k "$k" 'if .key == $k then .rule = "unclear" | .exit = "hold" else . end' "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  done
  verdict game agent ga-3 dispatch
  # ga-5's verdict is for other text
  jq -c 'if .key == "ga-5" then .line = "stale" else . end' "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  row game human gh-6 "- [ ] feat(game): the person asked #requested <!-- id:gh-6 -->"
  board_row game human gh-6 '["requested"]' '[]'
  jq -c 'if .id == "gh-6" then .requested = true elif .id == "gh-2" then .details = ["goal: a brief", "second line"] else . end' "$NOTES_FIXTURE/board.rows" > "$SANDBOX/b" && mv "$SANDBOX/b" "$NOTES_FIXTURE/board.rows"
  verdict game human gh-6 skip
  jq -c 'if .key == "gh-6" then .rule = "unclear" | .exit = "hold" else . end' "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_drain --dry-run
  assert_success
  assert_equal "$(sort <<<"$output" | paste -sd,)" 'drain	game	agent	ga-1,drain	game	human	gh-1,drain	game	human	gh-2,drain: 3'
  run grep -E 'drop|outbox' "$NOTES_FIXTURE/calls.log"
  assert_failure
  cmd_drain
  grep -q 'id:gh-1 dropped: moved: inbox' "$NOTES_FIXTURE/rows.game.human" || fail "gh-1 not dropped"
  grep -q 'id:ga-1 dropped: moved: inbox' "$NOTES_FIXTURE/rows.game.agent" || fail "ga-1 not dropped"
  grep -q 'id:ga-2 -->$' "$NOTES_FIXTURE/rows.game.agent" || fail "ga-2 (gated) moved"
  assert_equal "$(wc -l < "$NOTES_FIXTURE/outbox.log")" 3
  grep -qxF '#p:game feat(game): another human row (was gh-2) | goal: a brief | second line' "$NOTES_FIXTURE/outbox.log" || fail "details not carried: $(cat "$NOTES_FIXTURE/outbox.log")"
  # a text already drained is not drained again (triage filed it back, the judge held it again), and #requested stays
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_drain --dry-run
  assert_output 'drain: 0'
  grep -qxF '#p:game feat(game): a human row #high (was gh-1)' "$NOTES_FIXTURE/outbox.log" || fail "$(cat "$NOTES_FIXTURE/outbox.log")"
  assert_equal "$(cut -f2-4 "$FLEET_DISPATCH_DIR/drain.tsv" | sort | paste -sd,)" 'game	agent	ga-1,game	human	gh-1,game	human	gh-2'
}

@test "drain: while inbox-triage is off nothing reads the outbox, so no row is drained; on, the same row is (ar-7321)" {
  exits_fixture
  row game agent ga-1 "- [ ] feat(game): a held agent row <!-- id:ga-1 -->"
  : > "$NOTES_FIXTURE/board.rows"
  board_row game agent ga-1 '[]' '[]'
  verdict game agent ga-1 skip
  jq -c 'if .key == "ga-1" then .rule = "unclear" | .exit = "hold" else . end' "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  stub agentctl '[ "$*" = "enabled inbox-triage" ] && exit 1; exit 0'
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_drain
  assert_success
  assert_output 'fleet-dispatch: drain: inbox-triage is off, so nothing reads the outbox and no row is drained'
  grep -q 'id:ga-1 -->$' "$NOTES_FIXTURE/rows.game.agent" || fail "ga-1 moved while triage is off"
  [ ! -s "$NOTES_FIXTURE/outbox.log" ] || fail "outbox written: $(cat "$NOTES_FIXTURE/outbox.log")"
  # NEGATIVE CONTROL: an agentctl that cannot say (exit 2) reads on, and the same row drains.
  stub agentctl 'exit 2'
  run cmd_drain
  assert_success
  grep -q 'id:ga-1 dropped: moved: inbox' "$NOTES_FIXTURE/rows.game.agent" || fail "ga-1 not drained with triage on"
}

@test "drain: an outbox line that fails reopens the row and fails the drain (ar-7226)" {
  exits_fixture
  touch "$NOTES_FIXTURE/outbox.fail"
  row game human gh-1 "- [ ] feat(game): a human row <!-- id:gh-1 -->"
  : > "$NOTES_FIXTURE/board.rows"; board_row game human gh-1 '[]' '[]'
  verdict game human gh-1 skip
  jq -c '.rule = "unclear" | .exit = "hold"' "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  run cmd_drain
  assert_failure
  assert_output --partial 'drain: 0 row(s) back to intake, 1 refused'
  [ ! -f "$FLEET_DISPATCH_DIR/drain.tsv" ] || fail "manifest written for a refused row"
  grep -q 'ptask game reopen --why .* gh-1' "$NOTES_FIXTURE/calls.log" || fail "no reopen"
  grep -q '	- \[ \] .*id:gh-1 ' "$NOTES_FIXTURE/rows.game.human" || fail "the row is still dropped"
}

@test "drain: a body with a backslash is matched in the manifest, and twin texts in one pass count once (ar-7226)" {
  exits_fixture
  row game human gh-1 '- [ ] feat(game): fix C:\temp\new path <!-- id:gh-1 -->'
  row game human gh-2 '- [ ] feat(game): fix C:\temp\new path <!-- id:gh-2 -->'
  : > "$NOTES_FIXTURE/board.rows"; board_row game human gh-1 '[]' '[]'; board_row game human gh-2 '[]' '[]'
  local k
  for k in gh-1 gh-2; do
    verdict game human "$k" skip
  done
  jq -c '.rule = "unclear" | .exit = "hold"' "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  run cmd_drain --dry-run
  assert_output --partial 'drain: 1'
  cmd_drain
  assert_equal "$(wc -l < "$FLEET_DISPATCH_DIR/drain.tsv")" 1
  assert_equal "$(wc -l < "$NOTES_FIXTURE/outbox.log")" 1
  grep -q 'id:gh-2 -->$' "$NOTES_FIXTURE/rows.game.human" || fail "the twin gh-2 was moved"
  run cmd_drain --dry-run
  assert_output 'drain: 0'
}

@test "drain: a refiled row, whose text triage kept with ' (was <id>)', matches its manifest line and is not drained again (ar-7226)" {
  exits_fixture
  row game human gh-1 '- [ ] feat(game): fix the door (was gh-0) (was gh-00) <!-- id:gh-1 -->'
  : > "$NOTES_FIXTURE/board.rows"; board_row game human gh-1 '[]' '[]'
  verdict game human gh-1 skip
  jq -c '.rule = "unclear" | .exit = "hold"' "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  printf '2026-12-01\tgame\thuman\tgh-0\tx\tfeat(game): fix the door\t-\n' > "$FLEET_DISPATCH_DIR/drain.tsv"
  run cmd_drain --dry-run
  assert_output 'drain: 0'
  rm "$FLEET_DISPATCH_DIR/drain.tsv"
  run cmd_drain --dry-run
  assert_output --partial 'drain: 1'
}

@test "drain: a human-lane row whose rule names a person stays on the sheet, and a row on a #hold/ gate keeps it (ar-7226)" {
  exits_fixture
  row game human gh-1 "- [ ] feat(game): playtest the door <!-- id:gh-1 -->"
  row game human gh-2 "- [ ] feat(game): merge the release PR <!-- id:gh-2 -->"
  row game human gh-3 "- [ ] feat(game): an unclear human row <!-- id:gh-3 -->"
  row game agent ga-1 "- [ ] feat(game): held by a stale ask #hold/row-ga-1 <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] feat(game): an unclear agent row <!-- id:ga-2 -->"
  : > "$NOTES_FIXTURE/board.rows"
  board_row game human gh-1 '[]' '[]'; board_row game human gh-2 '[]' '[]'; board_row game human gh-3 '[]' '[]'
  board_row game agent ga-1 '["hold/row-ga-1"]' '[]'; board_row game agent ga-2 '[]' '[]'
  local k lane rule
  for k in gh-1:human:needs-person gh-2:human:human-merge gh-3:human:unclear ga-1:agent:unclear ga-2:agent:unclear; do
    rule=${k##*:}; k=${k%:*}; lane=${k#*:}; k=${k%:*}
    verdict game "$lane" "$k" skip
    jq -c --arg k "$k" --arg r "$rule" 'if .key == $k then .rule = $r | .exit = "hold" else . end' "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  done
  printf '%s\n' '- (human-merge) a merge' >> "$DISPATCH_POLICY"
  run cmd_drain --dry-run
  assert_success
  assert_equal "$(sort <<<"$output" | paste -sd,)" 'drain	game	agent	ga-2,drain	game	human	gh-3,drain: 2'
  # NEGATIVE CONTROL: with no gate read for #hold/row-ga-1, it drains as before the fix
  GATES_LOADED=1 GATES_FAILED=''; declare -gA GATE_ST=()
  run cmd_drain --dry-run
  assert_output --partial "drain	game	agent	ga-1"
}
