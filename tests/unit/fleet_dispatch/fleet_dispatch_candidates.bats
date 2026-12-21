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
  assert_equal "$(jq -r '"\(.stage) \(.owner) \(.prio) \(.tier) \(.repo)"' <<<"$output")" "beta human 1 1 $SANDBOX/repos/game"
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

@test "candidates: a row costs no hasher of its own: line and details sigs come in one walk-facts call a board, and held reads a map (ar-4512)" {
  local u=$'\xc3\xbcn\xc3\xafcode'   # multibyte text, which the walk must hash byte for byte
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] fix(game): one #high $T <!-- id:gm-1 -->"
  row game agent gm-2 "- [ ] chore(game): two #low $T <!-- id:gm-2 -->"
  row game agent gm-3 "- [ ] feat(game): three $u \$HOME [x] $T <!-- id:gm-3 -->"
  board_row game agent gm-1 '[]' '["the jump clips on ledges", "repro: level 2"]'
  board_row game agent gm-3 '[]' "[\"$u: a \\\"quoted\\\" word\"]"
  verdict game agent gm-2 skip
  eval "real_$(declare -f dispatch_store)"
  dispatch_store() { echo "$1" >> "$SANDBOX/store.calls"; real_dispatch_store "$@"; }
  run cmd_candidates
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'gm-1,gm-3'
  # The line sig is sha256sum's 12-digit prefix of the said text, its priority tag left out; the dsig, of the details json.
  sha() { printf '%s' "$1" | sha256sum | cut -c1-12; }
  assert_equal "$(jq -r 'select(.key == "gm-1") | .line' <<<"$output")" "$(sha "- [ ] fix(game): one $T")"
  assert_equal "$(jq -r 'select(.key == "gm-3") | .line' <<<"$output")" "$(sha "- [ ] feat(game): three $u \$HOME [x] $T")"
  assert_equal "$(jq -r 'select(.key == "gm-3") | .dsig' <<<"$output")" "$(sha "$(jq -c 'select(.key == "gm-3") | .details' <<<"$output")")"
  # One single hash, the policy's (judged_keys), and one walk-facts call for the board with open rows, however many rows.
  assert_equal "$(grep -cx policy-sig "$SANDBOX/store.calls")" 1
  assert_equal "$(grep -cx walk-facts "$SANDBOX/store.calls")" 1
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

@test "candidates: a failed walk-facts call fails the walk loud, and a failed item-tier call reads as tier 3, never a quiet tier 1" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash' "- [ ] fix crash $T"
  dispatch_store() { [ "$1" != walk-facts ] && [ "$1" != item-tier ] || return 1; "$SPLIT_BIN/fleet-dispatch" store "$@"; }
  run cmd_candidates
  assert_failure
  assert_output --partial "store walk-facts failed or answered short, so game's human rows wait a pass"
  run item_tier '{"project": "game", "title": "fix: x"}'
  assert_failure
  assert_line 3
  assert_output --partial 'counts as tier 3'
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

@test "candidates: a backfill project's rows give the backfill reason while it waits, read once BACKFILL_OPEN is set, and stay covered" {
  board_workers
  mkdir -p "$SANDBOX/repos/web" "$SANDBOX/repos/fin"
  project webapp prod "$SANDBOX/repos/web"
  project finance beta "$SANDBOX/repos/fin"
  export DISPATCH_BACKFILL_PROJECTS=finance
  row webapp agent 'web fix' '- [ ] fix(api): the login redirect loops'
  row finance agent 'fin fix' '- [ ] fix(ledger): the totals are off'
  wait='backfill: finance waits until other boards have no row (#dispatch/backfill)'

  OFF_SAY=1 run --separate-stderr cmd_candidates
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'web fix'
  assert_equal "$stderr" "fleet-dispatch: $wait"
  run --separate-stderr cmd_suggest --json
  assert_equal "$(jq -r 'select(.project == "finance") | "\(.key)=\(.auto)/\(.blocked | join("; "))"' <<<"$output")" "fin fix=false/$wait"
  # covered keeps it: its rows are agent work that starts later, so inbox-triage still files them for a worker.
  run cmd_covered
  assert_equal "$(paste -sd, <<<"$output")" 'finance,webapp'
  # Open (the pass found nothing elsewhere): its row is a candidate like any other.
  BACKFILL_OPEN=1 run --separate-stderr cmd_candidates
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd,)" 'fin fix,web fix'
  # The off list still wins over an open backfill.
  BACKFILL_OPEN=1 DISPATCH_OFF_PROJECTS=finance run off_project finance
  assert_output 'no worker covers finance: it is on DISPATCH_OFF_PROJECTS, so its rows stay with the human'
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
  jq -cn --arg sig "$(policy_sig)" '{project: "game", owner: "agent", key: "retagged", verdict: "skip", rule: "fits", policy: $sig, line: "old"}' \
    >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  # One failure expires the row's verdict, so it is judged again; DISPATCH_FIX_TRIES (2) hold it.
  verdict game agent 'died' dispatch
  verdict game agent 'died twice' dispatch
  jq -cn '{project: "game", owner: "agent", key: "died", verdict: "failed"}' >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  jq -cn '{project: "game", owner: "agent", key: "died twice", verdict: "failed"}' >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  jq -cn '{project: "game", owner: "agent", key: "died twice", verdict: "failed"}' >> "$FLEET_DISPATCH_DIR/verdicts.jsonl"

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
  echo '{"verdicts":[{"project":"game","owner":"agent","key":"ga-1","tier":1,"size":"S","clear":true,"agent_only":true,"area":"jump","verdict":"dispatch","rule":"fits","reason":"small"},{"project":"game","owner":"agent","key":"ga-3","tier":1,"size":"S","clear":false,"agent_only":true,"area":"x","verdict":"skip","rule":"unclear","reason":"vague"}]}' > "$NOTES_FIXTURE/judge.out"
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
  run grep -c 'ptask game --owner agent --exact start' "$NOTES_FIXTURE/calls.log"
  assert_output 0

  printf 'infra\tx\n' > "$NOTES_FIXTURE/rbw.list"
  rm -f "$NOTES_FIXTURE/rbw.calls"
  GATES_LOADED=''; load_gates   # as cmd_run does, once a pass
  DRY=0 JUDGE_RC='' fill_day
  # Committed work: no judge call and no verdict, yet it is queued.
  run grep -c 'judge called' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  [[ " $(item_tags ga-1) " == *" rbw:infra/x "* ]]
  run grep -c 'ptask game --owner agent tag --remove rbw/infra/x ga-1' "$NOTES_FIXTURE/calls.log"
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
  promote "$(jq -cn '{profile: "bnb", project: "game", owner: "agent", key: "ga-2"}')" '' 'fix(game): the door' >/dev/null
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
  DRY=0 JUDGE_RC='' fill_day
  [[ " $(item_tags ga-1) " == *" rbw:infra/Key "* ]]
  run grep -c 'ptask game --owner agent tag --remove rbw/infra/Key ga-1' "$NOTES_FIXTURE/calls.log"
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
  DRY=0 JUDGE_RC='' fill_day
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
  notes ptask game --owner agent done ga-1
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
  run grep -c 'pull-after ga-1: row ga-4 was not queued: skip game: ga-4 waits on rbw infra/x' "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  run grep -c 'row ga-2 was not queued' "$FLEET_DISPATCH_JOURNAL"
  assert_output 0
  run grep -c 'ptask game --owner agent tag --remove after/ga-1 ga-2' "$NOTES_FIXTURE/calls.log"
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

@test "pull-after: a row whose needs: line asks N days after its fix merged waits on #at/ that long after the fix's close, and starts once it passes (ar-9405)" {
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [/] fix(game): the fix <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] check(game): two days of runs $T #high #after/ga-1 <!-- id:ga-2 -->"
  row game agent ga-3 "- [ ] feat(game): the doors $T #high #after/ga-1 <!-- id:ga-3 -->"
  board_row game agent ga-2 '["high", "after/ga-1"]' '["needs: the fix merged, and start no sooner than 2 days after its merge"]'
  board_row game agent ga-3 '["high", "after/ga-1"]' '["needs: the fix merged"]'
  # The fix's item closed ok an hour ago, on a whole minute so the tag's minute is exact.
  local fin at
  fin=$(date -u -d '-1 hour' +%Y-%m-%dT%H:%M:00Z)
  at=$(date -d "@$(( $(date -d "$fin" +%s) + 2 * 86400 ))" +%Y-%m-%d/%H%M)
  started_item ga-1 x:y "" "" human done/2026-12-01
  sed -i "/^---\$/i status: ok\nfinished: $fin" "$(qitem done/2026-12-01 ga-1)"
  cmd_start() { echo "start $*" >> "$NOTES_FIXTURE/started"; }
  run cmd_pull_after ga-1
  assert_success
  assert_output --partial "skip game: ga-2 waits until #at/$at: its needs: line asks that long after ga-1 merged"
  # The #at/ takes the cleared #after/'s place on the row; the row is not queued. A row with no such line is.
  run grep -c "ptask game --owner agent tag --add at/$at --remove after/ga-1 ga-2" "$NOTES_FIXTURE/calls.log"
  assert_output 1
  assert_equal "$(awk -F'\t' '$1 == "ga-2" { print $2 }' "$NOTES_FIXTURE/rows.game.agent")" "- [ ] check(game): two days of runs $T #high #at/$at <!-- id:ga-2 -->"
  assert_equal "$(agent-queue list --state queued --json | jq -r .slug | paste -sd,)" ga-3
  # A pass while that time is ahead skips it on the #at/ (the feed fixture is static: it is told the row's tags now).
  local needs='["needs: the fix merged, and start no sooner than 2 days after its merge"]'
  : > "$NOTES_FIXTURE/board.rows"; board_row game agent ga-2 "[\"high\", \"at/$at\"]" "$needs"
  GATES_LOADED=''; load_gates
  run promote "$(jq -cn '{profile: "bnb", project: "game", owner: "agent", key: "ga-2"}')" "" task
  assert_failure
  assert_output --partial "skip game: ga-2 waits on at ${at:0:10}T${at:11:2}:${at:13:2}"
  [ -z "$(qitem queued ga-2)" ] || fail "ga-2 was queued before its #at/"
  # Once it has passed the row is queued, with no second wait.
  sed -i "s|#at/$at|#at/2026-01-01/0000|" "$NOTES_FIXTURE/rows.game.agent"
  : > "$NOTES_FIXTURE/board.rows"; board_row game agent ga-2 '["high", "at/2026-01-01/0000"]' "$needs"
  GATES_LOADED=''; load_gates
  run promote "$(jq -cn '{profile: "bnb", project: "game", owner: "agent", key: "ga-2"}')" "" task
  assert_success
  [ -n "$(qitem queued ga-2)" ] || fail "ga-2 was not queued once its #at/ passed"
  # A fix that closed more than N days ago leaves nothing to wait for: the row is queued at once.
  row game agent ga-4 "- [ ] check(game): runs since $T #high #after/ga-1 <!-- id:ga-4 -->"
  board_row game agent ga-4 '["high", "after/ga-1"]' '["needs: 2 days after the fix merged"]'
  sed -i "s/^finished: .*/finished: $(date -u -d '-3 days' +%Y-%m-%dT%H:%M:%SZ)/" "$(qitem done/2026-12-01 ga-1)"
  GATES_LOADED=""
  run cmd_pull_after ga-1
  assert_success
  refute_output --partial 'ga-4 waits until'
  [ -n "$(qitem queued ga-4)" ] || fail "ga-4 was not queued"
  # N is base 10: 08 days from a close 3 days ago is still ahead. A gate with no ok close leaves no wait.
  run bake_wait "needs: start 08 days after its merge" after/ga-1
  assert_output --regexp '^at/[0-9]{4}-[0-9]{2}-[0-9]{2}/[0-9]{4}$'
  run bake_wait "needs: start 2 days after its merge" after/ga-9
  assert_output ''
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
  notes ptask game --owner agent done ga-1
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
  run grep -c 'pull-after ga-1: row ga-2 was not queued: skip game: ga-2: no worker covers game: it is on DISPATCH_OFF_PROJECTS' "$FLEET_DISPATCH_JOURNAL"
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
  run grep -c 'ptask game --owner agent --exact start' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  [ -z "$(agent-queue list --state queued --json)" ]
  # start --now is the human's word past the switch, and the log says so.
  DISPATCH_OFF_PROJECTS=game START_NOW=1 run cmd_promote --project game --agent --raw "- [ ] fix(game): wire the keys $T <!-- id:ga-1 -->"
  assert_success
  assert_equal "$(agent-queue list --state queued --json | jq -r .slug)" ga-1
  run grep -c 'human start past #dispatch/off: game ga-1' "$FLEET_DISPATCH_JOURNAL"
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

@test "row gates: cleared gates commit an agent row only, the human's row still needs its verdict, and a gated row keeps its verdict's area, which holds nothing" {
  echo '{"fleet": {"max_tier": 1}}' > "$DISPATCH_WORKERS"
  project game beta "$SANDBOX/repos/game"
  # at/0000 is past at any hour, so both rows' gates are clear.
  row game human gh-1 "- [ ] feat(game): the human's row $T #at/0000 <!-- id:gh-1 -->"
  row game agent ga-2 "- [ ] feat(game): the agent's row $T #at/0000 <!-- id:ga-2 -->"
  run cmd_candidates
  assert_equal "$(jq -r '"\(.owner) \(.key) \(.gated)"' <<<"$output" | sort | paste -sd,)" 'agent ga-2 true,human gh-1 null'
  run unjudged_rows
  assert_equal "$(jq -r .key <<<"$output")" gh-1
  # A skip verdict does not hold committed work, and the area it names no longer holds it: a running item in that area changes nothing (ar-10415).
  verdict game agent ga-2 skip S 1 wilds
  started_item other-work lab:game-agent-3 run wilds
  run picks "$(all_open)" 2
  assert_equal "$(jq -r '"\(.key) \(.area)"' <<<"$output")" 'ga-2 wilds'
}

@test "row owner (ar-7683): cleared gates commit an #owner/agent row; an #owner/human row is judged, never picked, never a tier-3 row" {
  echo '{"fleet": {"max_tier": 1}}' > "$DISPATCH_WORKERS"
  project game beta "$SANDBOX/repos/game"
  row game agent gh-1 "- [ ] feat(game): the agent's row $T #owner/agent #at/0000 <!-- id:gh-1 -->"
  row game human ga-2 "- [ ] feat(game): the human's row $T #owner/human #at/0000 <!-- id:ga-2 -->"
  run cmd_candidates
  assert_equal "$(jq -r '"\(.key) \(.gated) \(.owner)"' <<<"$output" | sort | paste -sd,)" 'ga-2 null human,gh-1 true agent'
  run unjudged_rows
  assert_equal "$(jq -r .key <<<"$output")" ga-2
  # NEGATIVE CONTROL: with both rows judged skip, only the agent's committed row is picked
  verdict game agent gh-1 skip
  verdict game human ga-2 skip
  run picks "$(all_open)" 2
  assert_equal "$(jq -r .key <<<"$output")" gh-1
  # a tier-3 row the human owns is no tier-3 pick; untagged, the same row is
  row game agent ga-3 "- [ ] feat(game): the human's tier-3 row #owner/human #tier/3 <!-- id:ga-3 -->"
  row game agent ga-4 "- [ ] feat(game): the agent's tier-3 row #tier/3 <!-- id:ga-4 -->"
  run t3_rows ''
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" ga-4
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
  DRY=0 JUDGE_RC='' fill_day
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

@test "picks: a triage red row's unclear skip still picks; a plain row's unclear skip holds it (ar-5240)" {
  echo '{"fleet": {"max_tier": 1}}' > "$DISPATCH_WORKERS"
  project game beta "$SANDBOX/repos/game"
  row game agent gr-1 "- [ ] check(watch): game-nightly tripped since 2026-11-24, expected: green $T <!-- id:gr-1 -->"
  row game agent gr-2 "- [ ] fix the nightly somehow $T <!-- id:gr-2 -->"
  : > "$NOTES_FIXTURE/board.rows"
  board_row game agent gr-1 '[]' '[]'; board_row game agent gr-2 '[]' '[]'
  # ar-2957 (2026-11-24): the judge read the nightly red as open-ended, and its third verdict named no area.
  skipv gr-1 unclear 'open-ended nightly red' false; skipv gr-2 unclear 'vague' false
  jq -c 'if .key == "gr-1" then .area = "" else . end' "$FLEET_DISPATCH_DIR/verdicts.jsonl" > "$SANDBOX/v" && mv "$SANDBOX/v" "$FLEET_DISPATCH_DIR/verdicts.jsonl"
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
  # 2026-12-20: a spent cause read "triage queues it" while triage queued nothing and its ask held it (ar-10761)
  mkdir -p "$(dirname "$TRIAGE_SPENT_FILE")"
  # gr-5 is another key of cause c1 (its 4th column), so it waits on the same ask; c3's line is one with no 4th column
  printf 'c1\tcheck(watch): game-gate-budget tripped since\tAsk1\tcheck(watch): game-gate-budget tripped since\037check(alert): game Disk firing\nc3\tcheck(watch): game-gate-spread tripped since\t\n' > "$TRIAGE_SPENT_FILE"
  run cmd_suggest --json
  assert_success
  assert_equal "$(jq -r 'select(.key == "gr-1") | .blocked | join(";")' <<<"$output")" 'fleet-bench triage spent its cause: ask Ask1 decides it'
  assert_equal "$(jq -r 'select(.key == "gr-3") | .blocked | join(";")' <<<"$output")" 'fleet-bench triage spent its cause: no ask holds it yet'
  assert_equal "$(jq -r 'select(.key == "gr-5") | .blocked | join(";")' <<<"$output")" 'fleet-bench triage spent its cause: ask Ask1 decides it'
  # negative control: a spent file no triage pass wrote in TRIAGE_SPENT_STALE_MIN names no ask
  touch -d '-2 hours' "$TRIAGE_SPENT_FILE"
  run cmd_suggest --json
  assert_success
  assert_equal "$(jq -r 'select(.key | IN("gr-1", "gr-3", "gr-5")) | .blocked | join(";")' <<<"$output" | sort -u)" 'fleet-bench triage queues it'
  rm "$TRIAGE_SPENT_FILE"
  # negative control: on a board triage does not file on, the fill is the row's only promoter
  export KPI_BOARD=agent-runtime
  run picks "$(all_open)" 5
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd,)" 'gr-1,gr-5'
  run t3_ready "$(all_open)"
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'gr-3'
}

@test "picks, t3_ready and suggest leave a red filed as written (#from/fleet-bench first) to triage_promote; an unrouted keyed one or a hand-filed check(watch) row still picks (ar-8987, ar-10559)" {
  echo '{"fleet": {"max_tier": 3}}' > "$DISPATCH_WORKERS"
  project game beta "$SANDBOX/repos/game"
  # 2026-12-11: the fill queued this alert row without its cause tag, so triage reopened it after its fix landed
  row game agent gt-1 "- [ ] #agent #from/fleet-bench check(alert): NodeDiskLow asus-laptop firing $T <!-- id:gt-1 -->"
  row game agent gt-2 "- [ ] #from/fleet-bench check(watch): game-gate-spread tripped since 2026-11-16, expected: x $T <!-- id:gt-2 -->"
  row game agent gt-3 "- [ ] #from/fleet-bench fix(hold): liveness-x went red $T <!-- id:gt-3 -->"
  row game agent gt-4 "- [ ] #from/fleet-bench check(lesson): guard 0123abcd: lesson recurred $T <!-- id:gt-4 -->"
  # 2026-12-20: a hand-filed row matched the loose watch key, so the fill read it as triage's while triage, which reads
  # keyed rows only, never queued it (ar-10559)
  row game agent gt-5 "- [ ] #from/ar-10350 check(watch): no watch names a PR stuck in the merge queue $T <!-- id:gt-5 -->"
  : > "$NOTES_FIXTURE/board.rows"
  for i in 1 2 3 4 5; do board_row game agent "gt-$i" '[]' '[]'; done
  verdict game agent gt-1 dispatch; verdict game agent gt-2 dispatch S 3; verdict game agent gt-3 dispatch; verdict game agent gt-4 dispatch; verdict game agent gt-5 dispatch
  # the route table queues the hold row (triage_queued_json reads it by its key) and not the lesson guard
  export TRIAGE_ROUTES="$SANDBOX/triage-routes"
  printf '%s\tagent\t-\tfix it\t-\n' '^fix\(hold\): ' > "$TRIAGE_ROUTES"
  export KPI_BOARD=game
  run picks "$(all_open)" 5
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd,)" 'gt-4,gt-5'
  run t3_ready "$(all_open)"
  assert_success
  assert_output ''
  run cmd_suggest --json
  assert_success
  assert_equal "$(jq -r 'select(.key == "gt-1" or .key == "gt-2" or .key == "gt-3") | .blocked | join(";")' <<<"$output" | sort -u)" 'fleet-bench triage queues it'
  assert_equal "$(jq -r 'select(.key == "gt-5") | .blocked | join(";")' <<<"$output")" ''
  # negative control: on a board triage does not file on, the fill is each row's only promoter
  export KPI_BOARD=agent-runtime
  run picks "$(all_open)" 5
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd,)" 'gt-1,gt-3,gt-4,gt-5'
  run t3_ready "$(all_open)"
  assert_success
  assert_equal "$(jq -r .key <<<"$output" | paste -sd,)" 'gt-2'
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

@test "human lane: the board worker judges a human row, so a human row is a candidate; an epic on it is never judged (ar-7225)" {
  board_workers
  project game beta "$SANDBOX/repos/game"
  # no #worker tag: the board worker is the only one that may take them
  row game human gh-1 "- [ ] feat(game): the human's row <!-- id:gh-1 -->"
  row game human gh-2 "- [ ] epic(game): the whole season #high <!-- id:gh-2 -->"
  row game agent ga-1 "- [ ] feat(game): the agent's row <!-- id:ga-1 -->"
  run cmd_candidates
  assert_success
  assert_equal "$(jq -r '"\(.owner):\(.key):\(.worker)"' <<<"$output" | sort | paste -sd,)" 'agent:ga-1:board,human:gh-1:board'
  # negative control: a worker pinned to the agent lane (the old workers.json) leaves the human row out
  jq '.board.lane = "agent"' "$DISPATCH_WORKERS" > "$SANDBOX/workers-pinned.json"
  DISPATCH_WORKERS="$SANDBOX/workers-pinned.json" run cmd_candidates
  assert_equal "$(jq -r '"\(.owner):\(.key)"' <<<"$output" | sort | paste -sd,)" 'agent:ga-1'
}

@test "row-state: every skip rule in the shipped policy maps to exactly one move (shape, sheet or gate)" {
  one_exit() {
    local r n bad=''
    for r in $(judge_rules "$1"); do
      [ "$r" != fits ] && [ "$r" != legal-pr ] && [ "$r" != auth-pr ] || continue   # the dispatch rules: no skip, so no exit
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

@test "verdicts: the latest verdict per row, plan true on a skip by a DISPATCH_PLAN_RULES rule (fleet-bench next_up_blocked)" {
  plan_fixture
  run "$REPO_ROOT/.local/bin/fleet-dispatch" verdicts
  assert_success
  assert_equal "$(jq -r 'select(.plan) | .key' <<<"$output" | sort | paste -sd,)" 'ga-1,ga-3,ga-5,ga-7,gh-1'
  # negative controls: a design skip and a dispatch are no split's to make
  assert_equal "$(jq -r 'select(.plan | not) | .key' <<<"$output" | sort | paste -sd,)" 'ga-2,ga-4'
  DISPATCH_PLAN_RULES=bundle run "$REPO_ROOT/.local/bin/fleet-dispatch" verdicts
  assert_equal "$(jq -r 'select(.plan) | .key' <<<"$output" | paste -sd,)" 'ga-7'
}
