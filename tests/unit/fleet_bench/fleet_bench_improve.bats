#!/usr/bin/env bats
# fleet-bench, improve, retro and upsert: the KPI to work on next, its claim and verdict, retro's guard rows, and board_upsert under the cap.
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.
# shard-seconds: 17 (estimated at 0.9 s a test, the rate the old fleet_bench_reports.bats measured; tests/shard.sh reads it until main's table lists this file)

load 'common'
bats_require_minimum_version 1.5.0

@test "improve: the KPI furthest past its threshold, relative to it; a live claim's KPI is skipped; exit 1 when none is past, whatever is claimed" {
  kpi_setup; kpi_fixture
  run "$SUBJECT_TRIAGE" improve --json
  assert_success
  assert_output '{"kpi":"revert_rate","value":0.25,"threshold":0.1,"bound":"max","last":null}'
  run "$SUBJECT_TRIAGE" improve
  assert_output 'revert_rate 7d 0.25 past max 0.1'
  claim ar-139 revert_rate 0.3 max 0.1 2
  run "$SUBJECT_TRIAGE" improve --json
  [ "$(jq -r .kpi <<<"$output")" = interrupts_per_day ]
  printf '%s\n' revert_rate_max=1 interrupts_per_day_max=5 > "$KPI_THRESHOLDS"
  : > "$FLEET_BENCH_DIR/effect.jsonl"
  run "$SUBJECT_TRIAGE" improve
  assert_failure 1
}

@test "improve: board_days past board_days_max is never picked; the watch alerts instead" {
  kpi_setup; kpi_fixture
  printf '%s\n' revert_rate_max=1 interrupts_per_day_max=5 board_days_max=1 > "$KPI_THRESHOLDS"
  agent_feed open open open
  run "$SUBJECT" kpi --check '^board_days$'
  assert_failure 1
  run "$SUBJECT_TRIAGE" improve --json
  assert_failure 1
  assert_output ''
  # nor the row count, should a board_open_max come back
  printf '%s\n' revert_rate_max=1 interrupts_per_day_max=5 board_open_max=1 > "$KPI_THRESHOLDS"
  run "$SUBJECT" kpi --check '^board_open$'
  assert_failure 1
  run "$SUBJECT_TRIAGE" improve --json
  assert_failure 1
  assert_output ''
}

@test "improve: systems_no_skill reads skill-drift --systems, is past its max in kpi, and is never picked (report-only)" {
  kpi_setup; kpi_fixture
  printf '%s\n' revert_rate_max=1 interrupts_per_day_max=5 systems_no_skill_max=1 > "$KPI_THRESHOLDS"
  run "$SUBJECT" kpi --json
  assert_equal "$(jq -r '.systems_no_skill["7d"]' <<<"$output")" null
  printf '#!/bin/sh\necho %s\n' "'{\"no_skill\":[\"audio\",\"save\"]}'" > "$SANDBOX/bin/systems-stub"
  chmod +x "$SANDBOX/bin/systems-stub"
  export BENCH_SYSTEMS_CMD=systems-stub
  run "$SUBJECT" kpi --check '^systems_no_skill$'
  assert_failure 1
  assert_output --partial 'systems_no_skill 2 (max 1)'
  run "$SUBJECT_TRIAGE" improve --json
  assert_failure 1
  assert_output ''
  # outside the chain, so no chain-<key> watch reads it
  run "$SUBJECT" chain --json
  assert_equal "$(jq -r 'has("systems_no_skill")' <<<"$output")" false
}

@test "improve file: one row tagged #kpi/<k> with its check as a detail line, its id claimed with the 7d value as the baseline" {
  kpi_setup; kpi_fixture
  run "$SUBJECT_TRIAGE" improve file revert_rate 'fix(ci): retry flaky steps once'
  assert_success
  assert_output 'ar-92 claims revert_rate from 0.25'
  run grep ' add ' "$NLOG"
  assert_output 'ptask agent-runtime --owner agent add fix(ci): retry flaky steps once #kpi/revert_rate #size/s --detail check: kpi revert_rate from 0.25 (max 0.1), read 14d after the PR lands; kpi-thresholds is not edited --why runtime-fault --origin fleet-bench'
  run jq -c 'del(.at)' "$FLEET_BENCH_DIR/effect.jsonl"
  assert_output '{"type":"claim","kpi":"revert_rate","subject":"ar-92","from":0.25,"bound":"max","threshold":0.1}'
  # a size the text already carries is kept
  run "$SUBJECT_TRIAGE" improve file interrupts_per_day 'fix(brief): shorter #size/m'
  assert_success
  run grep -c '#size/m #kpi/interrupts_per_day --detail' "$NLOG"
  assert_output 1
  refute grep -q '#size/m #kpi/interrupts_per_day #size/s' "$NLOG"
}

@test "improve file: a claimed KPI, one not past, or a failed add writes no claim; an open twin exits 3 and says to claim it" {
  kpi_setup; kpi_fixture
  claim ar-139 revert_rate 0.3 max 0.1 2
  run "$SUBJECT_TRIAGE" improve file revert_rate 'another try'
  assert_failure 1
  assert_output --partial 'already claimed by ar-139'
  run "$SUBJECT_TRIAGE" improve file ci_red_per_pr 'fewer reds'
  assert_failure 1
  assert_output --partial 'not past its threshold (ok)'
  ADD_RC=3 run "$SUBJECT_TRIAGE" improve file interrupts_per_day 'shorter briefs'
  assert_failure 3
  assert_output --partial 'fleet-triage improve claim interrupts_per_day <its id>'
  ADD_RC=1 run "$SUBJECT_TRIAGE" improve file interrupts_per_day 'shorter briefs'
  assert_failure 1
  [ "$(wc -l < "$FLEET_BENCH_DIR/effect.jsonl")" -eq 1 ]
}

@test "improve: a row tagged #kpi/<k> no claim names is claimed, open before closed; a tagged outbox line owns its KPI; no twin is filed (ar-11979)" {
  kpi_setup; kpi_fixture
  # a row improve file sent to the outbox (notes add exit 4) owns its KPI while it waits there
  printf '1\t- [ ] fix(ci): retry flaky steps once #kpi/revert_rate #agent\n' > "$BOARD.outbox"
  run "$SUBJECT_TRIAGE" improve --json
  assert_success
  assert_equal "$(jq -r .kpi <<<"$output")" interrupts_per_day
  run "$SUBJECT_TRIAGE" improve file revert_rate 'fix(ci): retry flaky steps once'
  assert_failure 1
  assert_output --partial 'waits in the outbox'
  refute grep -q ' add ' "$NLOG"
  # inbox-triage gave it an id: the newest open row is claimed from its filed check line, before the
  # closed one or the older twin. A closed row is claimed only from its check line, never a dup; a row of
  # another lane, project or profile, one whose claim already got its verdict, and a KPI not past are left
  rm "$BOARD.outbox"
  export BENCH_BOARD_CMD='notes board --json'
  jq -nc 'def r($id; $k): {id: $id, project: "agent-runtime", owner: "agent", profile: "personal", tags: ["kpi/\($k)"]};
    def chk($k; $v): {details: ["was: x", "check: kpi \($k) from \($v) (max 1), read 14d after the PR lands; kpi-thresholds is not edited"]};
    {rows: [r("ar-50"; "revert_rate"), r("ar-51"; "revert_rate") + chk("revert_rate"; 0.4), r("ar-52"; "ci_red_per_pr"),
            r("ar-70"; "interrupts_per_day") + {owner: "human"}, r("ar-71"; "interrupts_per_day") + {project: "game"},
            r("ar-72"; "interrupts_per_day") + {profile: "work"}],
     done: [r("ar-60"; "revert_rate") + chk("revert_rate"; 0.3), r("ar-61"; "interrupts_per_day") + chk("interrupts_per_day"; 1),
            r("ar-62"; "interrupts_per_day"), r("ar-64"; "interrupts_per_day") + chk("interrupts_per_day"; 0.6) + {dup: "ar-1"},
            r("ar-65"; "interrupts_per_day") + chk("interrupts_per_day"; 0.5)]}' > "$BOARD.feed"
  jq -nc '{type: "claim", at: 1, kpi: "interrupts_per_day", subject: "ar-61", from: 1, bound: "max", threshold: 0.2},
    {type: "verdict", at: 2, kpi: "interrupts_per_day", subject: "ar-61", verdict: "flat"}' > "$FLEET_BENCH_DIR/effect.jsonl"
  run "$SUBJECT_TRIAGE" improve --json
  assert_failure 1
  run jq -sc '[.[] | select(.at > 2) | del(.at)] | sort_by(.subject)' "$FLEET_BENCH_DIR/effect.jsonl"
  assert_output '[{"type":"claim","kpi":"revert_rate","subject":"ar-51","from":0.4,"bound":"max","threshold":0.1},{"type":"claim","kpi":"interrupts_per_day","subject":"ar-65","from":0.5,"bound":"max","threshold":0.2}]'
  # a rerun claims nothing more
  run "$SUBJECT_TRIAGE" improve --json
  [ "$(wc -l < "$FLEET_BENCH_DIR/effect.jsonl")" -eq 4 ]
}

@test "improve claim: a row id or item:slug adopts a KPI with no board write; a bad subject exits 2, a claimed KPI is refused; list shows both" {
  kpi_setup; kpi_fixture
  run "$SUBJECT_TRIAGE" improve claim revert_rate ar-141
  assert_success
  assert_output 'ar-141 claims revert_rate from 0.25'
  run "$SUBJECT_TRIAGE" improve claim interrupts_per_day 'ar-1; rm -rf'
  assert_failure 2
  run "$SUBJECT_TRIAGE" improve claim revert_rate item:judge-stage-3
  assert_failure 1
  assert_output --partial 'already claimed by ar-141'
  run "$SUBJECT_TRIAGE" improve claim interrupts_per_day item:judge-stage-3
  assert_success
  # a claim makes no board write: its one notes call reads the outbox
  ! grep -v '^outbox list$' "$NLOG" || fail "a claim called notes: $(cat "$NLOG")"
  run "$SUBJECT_TRIAGE" improve list
  assert_line 'live claims: 2, 2 on open work'
  assert_line '  ar-141 revert_rate from 0.25 (max 0.1), 0d'
  assert_line '  item:judge-stage-3 interrupts_per_day from 0.286 (max 0.2), 0d'
}

@test "improve claim: one row claims each KPI its lever moved, beside any other live claim, and each claim ends on its own verdict" {
  kpi_setup; kpi_fixture
  claim ar-7 cost_per_pr 2 max 1 1
  run "$SUBJECT_TRIAGE" improve claim revert_rate ar-596
  assert_success
  run "$SUBJECT_TRIAGE" improve claim interrupts_per_day ar-596
  assert_success
  assert_output 'ar-596 claims interrupts_per_day from 0.286'
  run "$SUBJECT_TRIAGE" improve claim revert_rate ar-596
  assert_failure 1
  assert_output --partial 'already claimed by ar-596'
  run "$SUBJECT_TRIAGE" improve list --json
  [ "$(jq -c '[.live[] | [.subject, .kpi]] | sort' <<<"$output")" = '[["ar-596","interrupts_per_day"],["ar-596","revert_rate"],["ar-7","cost_per_pr"]]' ]
  # a verdict on one KPI of the row leaves its other claim live
  printf '%s\n' '{"type":"verdict","at":9999999999,"kpi":"revert_rate","subject":"ar-596","verdict":"flat"}' >> "$FLEET_BENCH_DIR/effect.jsonl"
  run "$SUBJECT_TRIAGE" improve list --json
  [ "$(jq -c '[.live[] | [.subject, .kpi]] | sort' <<<"$output")" = '[["ar-596","interrupts_per_day"],["ar-7","cost_per_pr"]]' ]
}

# check_fixture: one claim of each kind, closed 15 days ago unless said
check_fixture() {
  claim ar-1 revert_rate 0.5 max 0.1 20                        # 0.5 -> 0.25: improved
  claim ar-2 interrupts_per_day 0.286 max 0.2 20            # 0.286 -> 0.286: flat
  claim ar-3 merged_prs 8 min 1 20                         # 8 -> 2: regressed
  claim ar-4 ci_red_per_pr 3 max 5 20                           # dropped: unproven
  claim ar-5 revert_rate 0.5 max 0.1 20                         # merged 3 days ago: still live
  claim ar-6 cost_per_pr 2 max 1 20                             # open: still live
  claim item:judge-stage-3 interrupts_per_day 4 max 1 30    # item done with a PR: 4 -> 0.286 improved
  closed '{id: "ar-1", action: "done", why: "pr:981 commit:abc", ts: ago(15)}'
  closed '{id: "ar-2", action: "done", why: "pr:982 commit:abd", ts: ago(15)}'
  closed '{id: "ar-3", action: "done", why: "pr:983 commit:abe", ts: ago(15)}'
  closed '{id: "ar-4", action: "dropped", ts: ago(15)}'
  closed '{id: "ar-5", action: "done", why: "pr:985", ts: ago(3)}'
  closed '{id: "ar-6", action: "added", ts: ago(20)}'
  # notes writes its local time with nanoseconds and an offset
  closed '{item: "judge-stage-3", action: "item-moved", to: "done", pr: 990, ts: (ago(16) | sub("Z$"; "") | strptime("%Y-%m-%dT%H:%M:%S") | mktime - 28800 | strftime("%Y-%m-%dT%H:%M:%S.270291638-08:00"))}'
}

@test "retro check: a verdict per claim closed 14d ago from the 7d value against its baseline; dropped is unproven; under 14d or open stays live" {
  kpi_setup; kpi_fixture; check_fixture
  run "$SUBJECT_TRIAGE" retro
  assert_success
  assert_output --partial '5 checked: 2 improved, 1 flat, 1 regressed, 1 unproven'
  # the log is read back as far as the oldest live claim, and no further
  run cat "$NOTES_LOG.args"
  assert_output '--days 32'
  run jq -sc '[.[] | select(.type == "verdict") | [.subject, .verdict, .from, .after, .pr]] | sort' "$FLEET_BENCH_DIR/effect.jsonl"
  assert_output '[["ar-1","improved",0.5,0.25,"981"],["ar-2","flat",0.286,0.286,"982"],["ar-3","regressed",8,2,"983"],["ar-4","unproven",3,null,null],["item:judge-stage-3","improved",4,0.286,990]]'
  run "$SUBJECT_TRIAGE" improve list --json
  run jq -c '[.live[].subject] | sort' <<<"$output"
  assert_output '["ar-5","ar-6","ar-92"]'
  run outcome
  assert_output --partial WORKED
}

@test "retro check: a row closed with no log line gets its verdict from the feed's close; list counts the claims on open work (ar-4768)" {
  kpi_setup; kpi_fixture
  claim ar-579 revert_rate 0.5 max 0.1 16
  claim ar-575 cost_per_pr 3 max 0.2 16
  claim ar-2777 ci_red_per_pr 9 max 5 2
  # ar-579 and ar-2777 closed by a path that wrote no log line; only the feed's marker says so
  jq -n '{rows: [{id: "ar-579", state: "done", closed: "'"$(date -u -d @$((T0 - 15 * 86400)) +%F)"'", marker: "id:ar-579 done pr:1765", prs: ["1765"]},
                 {id: "ar-2777", state: "done", closed: "'"$(date -u -d @$((T0 - 86400)) +%F)"'", marker: "id:ar-2777 done", prs: ["o/r#3115"]},
                 {id: "ar-575", state: "done", closed: "'"$(date -u -d @$((T0 - 15 * 86400)) +%F)"'", marker: "id:ar-575 done pr:1700", prs: ["1700"]},
                 {id: "ar-575", state: "open"}]}' > "$BOARD.feed"
  # ar-575 was reopened: its old close stays in a version note, but the open copy means it is open
  run "$SUBJECT_TRIAGE" improve --json
  assert_success
  [ "$(jq -r .kpi <<<"$output")" = interrupts_per_day ]
  run "$SUBJECT_TRIAGE" improve list
  assert_line 'live claims: 3, 1 on open work'
  assert_line --partial 'ar-579 revert_rate from 0.5 (max 0.1), 16d, closed: waits for its verdict'
  # ar-579 closed 15d ago: its verdict comes now; ar-2777's is not due, and ar-575 is open
  run "$SUBJECT_TRIAGE" retro
  assert_success
  run jq -sc '[.[] | select(.type == "verdict") | [.subject, .verdict, .from, .after, .pr]]' "$FLEET_BENCH_DIR/effect.jsonl"
  assert_output '[["ar-579","improved",0.5,0.25,"1765"]]'
}

@test "retro check: regressed files one #high find-the-cause row and claims it from the new value; a rerun files nothing" {
  kpi_setup; kpi_fixture; check_fixture
  "$SUBJECT_TRIAGE" retro
  run grep ' add ' "$NLOG"
  # no done item landed ar-3, so the bare pr:983 names no repo
  assert_output 'ptask agent-runtime --owner agent add fix(kpi): find why merged_prs went from 8 to 2 after PR 983 (repo unknown); revert it only if it is the cause #kpi/merged_prs #high #size/s --detail check: kpi merged_prs from 2 (min 1), read 14d after the PR lands; kpi-thresholds is not edited --why runtime-fault --origin fleet-bench --cause kpi:merged_prs'
  run jq -c 'select(.subject == "ar-92") | del(.at)' "$FLEET_BENCH_DIR/effect.jsonl"
  assert_output '{"type":"claim","kpi":"merged_prs","subject":"ar-92","from":2,"bound":"min","threshold":1}'
  : > "$NLOG"
  run "$SUBJECT_TRIAGE" retro
  assert_success
  assert_output --partial '3 improvement claims not yet due'
  refute grep -q ' add ' "$NLOG"
  run outcome
  assert_output --partial NOOP
  # merged_prs still reads 2, worse than the 8 it fell from: the find-the-cause row stays open
  run grep -c 'cause:kpi:merged_prs origin:fleet-bench' "$BOARD"
  assert_output 1
  # a later regression from 2 that the 7d value is back to reads flat: the KPI recovered, so its row retires (P6)
  # bounded: a test fixture value
  jq -cn --argjson t "$T0" '{type: "verdict", at: ($t + 1), kpi: "merged_prs", subject: "ar-9", from: 2, verdict: "regressed", bound: "min", threshold: 1}' >> "$FLEET_BENCH_DIR/effect.jsonl"
  run "$SUBJECT_TRIAGE" retro
  assert_success
  run grep -c 'cause:kpi:merged_prs' "$BOARD"
  assert_output 0
}

@test "retro check: a regressed claim whose row goes to the outbox gets its verdict and no new claim; a rerun files nothing (ar-10995)" {
  kpi_setup; kpi_fixture; check_fixture
  # notes add exits 4: the row waits in the outbox with no id yet
  export ADD_RC=4
  run "$SUBJECT_TRIAGE" retro
  assert_success
  assert_output --partial '5 checked: 2 improved, 1 flat, 1 regressed, 1 unproven'
  run grep -c 'add fix(kpi): find why merged_prs' "$NLOG"
  assert_output 1
  run jq -sc '[.[] | select(.kpi == "merged_prs") | [.type, .subject, .verdict]]' "$FLEET_BENCH_DIR/effect.jsonl"
  assert_output '[["claim","ar-3",null],["verdict","ar-3","regressed"]]'
  # NEGATIVE CONTROL: before ar-10995 the claim stayed live, so each pass filed the row again
  run "$SUBJECT_TRIAGE" retro
  assert_success
  assert_output --partial '2 improvement claims not yet due'
  run grep -c 'add fix(kpi): find why merged_prs' "$NLOG"
  assert_output 1
}

@test "retro check: a row closed with a bare pr:N names <owner/repo>#N from the done item that landed it, and asks for the cause (ar-8315)" {
  kpi_setup; kpi_fixture
  claim ar-579 revert_rate 0.1 max 0.1 16
  jq -n '{rows: [{id: "ar-579", state: "done", closed: "'"$(date -u -d @$((T0 - 15 * 86400)) +%F)"'", marker: "id:ar-579 done pr:1765 commit:1b81d639af25", prs: ["1765"]}]}' > "$BOARD.feed"
  # the item that landed the row carries the repo; another row's item with the same number does not count
  printf '%s\n' '{"slug":"ar-579","row":"agent-runtime:ar-579","pr":"Kblack0610/.dotfiles#1765 kblack0610/.dotfiles-private#202"}' \
    '{"slug":"ar-9","row":"agent-runtime:ar-9","pr":"o/other#1765"}' > "$SANDBOX/done.jsonl"
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$SANDBOX/done.jsonl" > "$SANDBOX/bin/done-stub"
  chmod +x "$SANDBOX/bin/done-stub"
  BENCH_DONE_ITEMS_CMD=done-stub run "$SUBJECT_TRIAGE" retro
  assert_success
  run grep ' add ' "$NLOG"
  assert_output --partial 'add fix(kpi): find why revert_rate went from 0.1 to 0.25 after Kblack0610/.dotfiles#1765; revert it only if it is the cause #kpi/revert_rate #high #size/s --detail'
  # NEGATIVE CONTROL: before ar-8315 this row read "fix(kpi): revert 1765, ...", a revert of a bare number
  refute grep -qE 'revert [0-9]' "$NLOG"
  run jq -sc '[.[] | select(.type == "verdict") | [.subject, .verdict, .pr]]' "$FLEET_BENCH_DIR/effect.jsonl"
  assert_output '[["ar-579","regressed","Kblack0610/.dotfiles#1765"]]'
}

@test "upsert: a key a person started on the human sheet is neither filed nor reopened; an open copy dispatch left there is a stray, so the key is filed again (ar-6265)" {
  kpi_setup
  printf 'board.md\t5\tcheck(watch): board-chain tripped since 2026-11-24, x (agent row ar-77)\t- [/] check(watch): board-chain tripped since 2026-11-24, x (agent row ar-77) <!-- %s -->\n' "$(caused 'check(watch): board-chain tripped since' hm-5)" > "$BOARD.agent-runtime"
  rows=$(printf '%s\t%s\t%s\n' 'check(watch): board-chain tripped since' 'check(watch): board-chain tripped since 2026-11-25, y' '#high')
  up() { bash -c '. "$1"; board_upsert "$2" && upsert_report "$2"; echo "$UPSERT_ADDED"' _ "$SUBJECT_TRIAGE" "$rows" 2>&1; }
  run up
  assert_success
  assert_line --partial 'started on the human sheet, left there'
  assert_line '0'
  run grep -c -- '--owner agent add' "$NLOG"
  assert_output 0
  # Negative control: an open, unstarted copy is no person's work, so the red is the agent board's again
  # (triage_twins then drops the copy).
  sed -i 's/- \[\/\] check/- [ ] check/' "$BOARD.agent-runtime"
  run up
  assert_success
  assert_line '1'
  run grep -c -- '--owner agent add' "$NLOG"
  assert_output 1
}

@test "room: board_days past board_days_max says full, and the upsert still files every row" {
  kpi_setup
  agent_feed open doing open
  # a human-lane row, one in a project with automation off and one in another profile are not the agent
  # board's. Their weight stays off board_days, and so do closes with no PR, in another profile or with automation off.
  jq -c '.rows += [{profile: "personal", project: "game", owner: "human", state: "open", weight: 50}, {profile: "personal", project: "off", owner: "agent", state: "open", automation: false, weight: 50}, {profile: "work", project: "other", owner: "agent", state: "open", weight: 50}]
    | .done += [{profile: "personal", project: "game", owner: "agent", prs: [], weight: 70}, {profile: "work", project: "other", owner: "agent", prs: ["o/r#2"], weight: 70}, {profile: "personal", project: "off", owner: "agent", automation: false, prs: ["o/r#3"], weight: 70}, {profile: "personal", project: "game", owner: "human", prs: ["o/r#4"], weight: 70}]' "$BJSON" > "$BJSON.new" && mv "$BJSON.new" "$BJSON"
  echo board_days_max=2 >> "$KPI_THRESHOLDS"
  run "$SUBJECT" room
  assert_failure
  assert_output 'full: board_days 3 past board_days_max 2, board_open 3'
  # days reads weight, not rows: rows of weight 1, 8 and 1 against 1 shipped a day read 10
  jq -c '.rows[1].weight = 8' "$BJSON" > "$BJSON.new" && mv "$BJSON.new" "$BJSON"
  run "$SUBJECT" room
  assert_output 'full: board_days 10 past board_days_max 2, board_open 3'
  jq -c '.rows[1].weight = 1' "$BJSON" > "$BJSON.new" && mv "$BJSON.new" "$BJSON"
  rows=$(printf '%s\n' 'fix(x): one' 'fix(x): one #size/s' '#high' 'fix(x): asked' 'fix(x): asked #requested' '#low' | paste - - -)
  up() { bash -c '. "$1"; board_upsert "$2" && upsert_report "$2"; echo "$UPSERT_ADDED"' _ "$SUBJECT_TRIAGE" "$rows" 2>&1; }
  run up
  assert_line --partial '2 added, 0 refreshed'
  refute_output --partial held
  assert_line '2'
  run grep -c ' add ' "$NLOG"
  assert_output 2
  # Negative control: under the limit the room line says so.
  echo board_days_max=10 >> "$KPI_THRESHOLDS"
  run "$SUBJECT" room
  assert_success
  assert_output 'room: board_days 3 of board_days_max 10, board_open 3'
  # nothing shipped with a PR in the window floors the rate at 1 a day, so a stuck board trips, never a quiet ?
  echo board_days_max=2 >> "$KPI_THRESHOLDS"
  jq -c '.done = [.done[] | select(.prs | length == 0)]' "$BJSON" > "$BJSON.new" && mv "$BJSON.new" "$BJSON"
  run "$SUBJECT" room
  assert_failure
  assert_output 'full: board_days 3 past board_days_max 2, board_open 3'
  # an empty board that shipped nothing reads 0 days
  jq -c '.rows = []' "$BJSON" > "$BJSON.new" && mv "$BJSON.new" "$BJSON"
  run "$SUBJECT" room
  assert_success
  assert_output 'room: board_days 0 of board_days_max 2, board_open 0'
  # and a feed that cannot be read says so, never full
  BENCH_BOARD_CMD=false run "$SUBJECT" room
  assert_success
  assert_output 'room: board_days ?, the board feed is unreadable'
}

@test "upsert: two open rows on one key edit the first by its id and drop the twin as its dup, so the write never fails (ar-5690)" {
  kpi_setup
  board_row / 'check(watch): spend tripped since 2026-11-24, x <!-- id:ar-31 -->'
  board_row ' ' 'check(watch): spend tripped since 2026-11-25, y #low <!-- id:ar-32 -->'
  rows=$(printf '%s\t%s\t%s\n' 'check(watch): spend tripped since' 'check(watch): spend tripped since 2026-11-25, z' '#high')
  up() { bash -c '. "$1"; board_upsert "$2" && upsert_report "$2"' _ "$SUBJECT_TRIAGE" "$rows" 2>&1; }
  run up
  assert_success
  refute_output --partial 'board write failed'
  assert_output --partial '0 added, 1 refreshed, 1 twins dropped'
  run grep -c -- '--owner agent drop ar-32 --dup ar-31$' "$NLOG"
  assert_output 1
  run grep -c -- '--owner agent edit ar-31 --text check(watch): spend tripped since 2026-11-25 #size/s --detail z$' "$NLOG"
  assert_output 1
  run grep -c 'spend tripped since' "$BOARD"
  assert_output 1
  run grep -c '2026-11-25 #size/s <!-- id:ar-31 cause:check.watch:spend+tripped+since origin:fleet-bench -->' "$BOARD"
  assert_output 1
  # Negative control: one row on the key drops nothing, and its edit (its title moved a day) still names it by id.
  : > "$NLOG"
  rows=$(printf '%s\t%s\t%s\n' 'check(watch): spend tripped since' 'check(watch): spend tripped since 2026-11-26, w' '#high')
  run up
  assert_success
  run grep -c -- '--owner agent drop' "$NLOG"
  assert_output 0
  run grep -c -- '--owner agent edit ar-31 --text ' "$NLOG"
  assert_output 1
  # A hand row with no id or cause ahead of a row being done: the key's row is the first with its cause (the one
  # being done), the open twin after it is dropped as its dup, and the hand row is left.
  : > "$NLOG"
  mv "$BOARD" "$BOARD.rest"
  hand_row ' ' 'check(watch): spend tripped since hand'
  board_row / 'check(watch): spend tripped since d <!-- id:ar-33 -->'
  cat "$BOARD.rest" >> "$BOARD" && rm "$BOARD.rest"
  rows=$(printf '%s\t%s\t%s\n' 'check(watch): spend tripped since' 'check(watch): spend tripped since 2026-11-25, v' '#high')
  run up
  assert_success
  refute_output --partial 'board write failed'
  run grep -c -- '--owner agent drop' "$NLOG"
  assert_output 1
  run grep -c -- '--owner agent drop ar-31 --dup ar-33$' "$NLOG"
  assert_output 1
  run grep -c -- '--owner agent edit ar-33 --text ' "$NLOG"
  assert_output 1
  run grep -c 'spend tripped since hand' "$BOARD"
  assert_output 1
}

@test "upsert: a row filed as written with its leading #from/fleet-bench is found by its key, so a pass edits it and files no twin (ar-8618)" {
  kpi_setup
  board_row ' ' '#from/fleet-bench check(watch): triage-coverage tripped since 2026-12-08 #size/s <!-- id:ar-41 -->'
  rows=$(printf '%s\t%s\t%s\n' 'check(watch): triage-coverage tripped since' 'check(watch): triage-coverage tripped since 2026-12-08, a watch has no route' '#high')
  up() { bash -c '. "$1"; board_upsert "$2" && upsert_report "$2"; echo "$UPSERT_ADDED"' _ "$SUBJECT_TRIAGE" "$rows" 2>&1; }
  run up
  assert_success
  assert_output --partial '0 added'
  run grep -c -- '--owner agent add' "$NLOG"
  assert_output 0
  # twice more: still the one open row on the key
  run up
  run up
  run grep -c 'triage-coverage tripped since' "$BOARD"
  assert_output 1
  run grep -c -- '--owner agent add' "$NLOG"
  assert_output 0
  # Negative control: with no row on the key the same pass files exactly one
  : > "$NLOG"
  rows=$(printf '%s\t%s\t%s\n' 'check(watch): other-watch tripped since' 'check(watch): other-watch tripped since 2026-12-08' '#high')
  run up
  run grep -c -- '--owner agent add' "$NLOG"
  assert_output 1
}

@test "upsert: a second filer waits on the board lock, so one key never gets two rows; a held lock files nothing (ar-6078)" {
  kpi_setup
  export BENCH_UPSERT_LOCK="$SANDBOX/upsert.lock" BENCH_UPSERT_LOCK_WAIT=0
  rows=$(printf '%s\t%s\t%s\n' 'check(alert): NodeDown hp-victus firing' 'check(alert): NodeDown hp-victus firing, alertmanager-fleet tripped since 2026-11-25' '#high')
  up() { bash -c '. "$1"; board_upsert "$2" && upsert_report "$2"' _ "$SUBJECT_TRIAGE" "$rows" 2>&1; }
  # another filer holds the lock: this one writes nothing and says why, instead of racing it
  exec 8>"$BENCH_UPSERT_LOCK"; flock 8
  run up
  assert_failure
  assert_output --partial 'board upsert lock'
  [ ! -s "$NLOG" ]   # not one notes call: the board is not even read
  # Negative control: released, the same filer adds the one row, and a rerun finds it and adds nothing.
  exec 8>&-
  run up
  assert_success
  assert_output --partial '1 added'
  run up
  assert_success
  run grep -c -- '--owner agent add check(alert): NodeDown hp-victus firing' "$NLOG"
  assert_output 1
  run grep -c 'NodeDown hp-victus firing' "$BOARD"
  assert_output 1
}

@test "upsert: a filing the board door refuses because a live item owns its cause (exit 3, the owner on stdout) is a no-op, so the runner records NOOP (ar-9810)" {
  kpi_setup
  rows=$(printf '%s\t%s\t%s\n' 'fix(ci): the pr 5902 checks red' 'fix(ci): the pr 5902 checks red since 2026-12-15' '#high')
  up() { bash -c '. "$1"; board_upsert "$2" && upsert_report "$2"' _ "$SUBJECT_TRIAGE" "$rows" 2>&1; }
  ADD_RC=3 ADD_OUT=$'cause:x\tfix-item\trunning\t' run up
  assert_success
  assert_output --partial 'live item fix-item owns its cause'
  assert_output --partial '1 owned already'
  refute_output --partial 'board write failed'
  run outcome
  assert_output --partial NOOP
  run grep -c 'pr 5902 checks red' "$BOARD"
  assert_output 0
  # Negative control: with no owner the same pass files the one row and the runner WORKED
  run up
  assert_success
  assert_output --partial '1 added'
  run outcome
  assert_output --partial WORKED
  run grep -c 'pr 5902 checks red' "$BOARD"
  assert_output 1
}

@test "retro check: a flat claim ends, so improve names its KPI again with last naming it" {
  kpi_setup; kpi_fixture
  claim ar-2 interrupts_per_day 0.286 max 0.2 20
  claim ar-6 revert_rate 0.5 max 0.1 20
  closed '{id: "ar-2", action: "done", why: "pr:982", ts: ago(15)}'
  run "$SUBJECT_TRIAGE" improve --json
  assert_failure 1
  "$SUBJECT_TRIAGE" retro
  run "$SUBJECT_TRIAGE" improve --json
  assert_success
  assert_output '{"kpi":"interrupts_per_day","value":0.286,"threshold":0.2,"bound":"max","last":{"subject":"ar-2","verdict":"flat"}}'
}

@test "retro check: an edited kpi-thresholds gives the same verdicts, since it compares values, not status" {
  kpi_setup; kpi_fixture; check_fixture
  "$SUBJECT_TRIAGE" retro
  strict=$(jq -sc '[.[] | select(.type == "verdict") | [.subject, .verdict]] | sort' "$FLEET_BENCH_DIR/effect.jsonl")
  : > "$FLEET_BENCH_DIR/effect.jsonl"; : > "$NOTES_LOG"
  printf '%s\n' revert_rate_max=1 interrupts_per_day_max=5 merged_prs_min=0 > "$KPI_THRESHOLDS"
  check_fixture
  "$SUBJECT_TRIAGE" retro
  run jq -sc '[.[] | select(.type == "verdict") | [.subject, .verdict]] | sort' "$FLEET_BENCH_DIR/effect.jsonl"
  assert_output "$strict"
  assert_output --partial '["ar-2","flat"]'
}

@test "retro files no KPI row while KPIs are past their thresholds, and a failed log read is FAILED" {
  kpi_setup; kpi_fixture
  run "$SUBJECT_TRIAGE" retro
  assert_success
  assert_output --partial 'no live improvement claim'
  refute grep -q ' add \| edit ' "$NLOG"
  [ "$(wc -l < "$BOARD")" -eq 1 ]
  run outcome
  assert_output --partial NOOP
  claim ar-6 revert_rate 0.5 max 0.1 20
  BENCH_LOG_CMD=false run "$SUBJECT_TRIAGE" retro
  assert_failure
  run outcome
  assert_output --partial 'FAILED'
}

@test "retro keeps one guard row per lesson whose sig recurred in 2+ sessions, refreshed in place; one session is not enough" {
  kpi_setup; rm "$KPI_THRESHOLDS"
  mkdir -p "$SO_LESSONS_DIR"
  printf -- '- **2026-10-02** **Never killall node.** why <!-- sig:2026-10-02 (^|\\s)killall\\s -->\n' > "$SO_LESSONS_DIR/dotfiles.md"
  printf -- '- **2026-10-05** **Other.** why <!-- sig:2026-10-05 other-cmd -->\n' >> "$SO_LESSONS_DIR/dotfiles.md"
  out_row game '{session_id: "s1", project: "game", lesson_hits: {"(^|\\s)killall\\s": 1, "other-cmd": 3}}'
  out_row game '{session_id: "s2", project: "game", lesson_hits: {"(^|\\s)killall\\s": 2}}'
  run "$SUBJECT_TRIAGE" retro
  assert_success
  run grep -c '^check(lesson): guard ' <(cut -f3 "$BOARD")
  assert_output 1
  run grep 'guard ' "$BOARD"
  assert_output --partial 'lesson "never killall node." recurred in 2 sessions'
  assert_output --partial '#low'
  run grep -c -- ' --detail from dotfiles.md, written 2026-10-02; make it a hook' "$NLOG"
  assert_output 1
  out_row game '{session_id: "s3", project: "game", lesson_hits: {"(^|\\s)killall\\s": 1}}'
  : > "$NLOG"
  run "$SUBJECT_TRIAGE" retro
  assert_success
  run grep -c '^check(lesson): guard ' <(cut -f3 "$BOARD")
  assert_output 1
  run grep 'guard ' "$BOARD"
  assert_output --partial 'recurred in 3 sessions'
  run grep -Ec ' edit ar-9[0-9]+ --text check\(lesson\): guard ' "$NLOG"
  assert_output 1
  refute grep -q ' add ' "$NLOG"
}

@test "retro files one guard row for a lesson dream found again in 3 sweeps (its seen marker), none at 2" {
  kpi_setup; rm "$KPI_THRESHOLDS"
  mkdir -p "$SO_LESSONS_DIR"
  printf -- '## 2026-10-02\n\n- **Name the pid.** why\n  <!-- seen:3 2026-11-05 -->\n- **Two is not enough.** why\n  <!-- seen:2 2026-11-05 -->\n' > "$SO_LESSONS_DIR/dotfiles.md"
  run "$SUBJECT_TRIAGE" retro
  assert_success
  run grep -c '^check(lesson): guard ' <(cut -f3 "$BOARD")
  assert_output 1
  run grep 'guard ' "$BOARD"
  assert_output --partial 'lesson "name the pid." was found again in 3 dream sweeps'
  run grep -c -- ' --detail from dotfiles.md, last 2026-11-05; make it a hook' "$NLOG"
  assert_output 1
  refute_output --partial 'two is not enough'
  sed -i 's/seen:3 /seen:6 /' "$SO_LESSONS_DIR/dotfiles.md"
  : > "$NLOG"
  run "$SUBJECT_TRIAGE" retro
  run grep -c '^check(lesson): guard ' <(cut -f3 "$BOARD")
  assert_output 1
  run grep 'guard ' "$BOARD"
  assert_output --partial 'found again in 6 dream sweeps'
  # A lesson with a sig is guarded by its sig alone: its seen marker files no second row.
  printf -- '- **Has a sig.** x <!-- sig:2026-10-01 nosuchcmd -->\n  <!-- seen:9 2026-11-05 -->\n' >> "$SO_LESSONS_DIR/dotfiles.md"
  run "$SUBJECT_TRIAGE" retro
  run grep -c '^check(lesson): guard ' <(cut -f3 "$BOARD")
  assert_output 1
}

@test "retro: a lesson file that does not read is named, files the other lessons' rows and retires none (ar-10952)" {
  kpi_setup; rm "$KPI_THRESHOLDS"
  mkdir -p "$SO_LESSONS_DIR"
  printf -- '- **2026-10-02** **Never killall node.** why <!-- sig:2026-10-02 (^|\\s)killall\\s -->\n' > "$SO_LESSONS_DIR/dotfiles.md"
  ln -s "$SANDBOX/gone" "$SO_LESSONS_DIR/a.md"
  out_row game '{session_id: "s1", project: "game", lesson_hits: {"(^|\\s)killall\\s": 1}}'
  out_row game '{session_id: "s2", project: "game", lesson_hits: {"(^|\\s)killall\\s": 2}}'
  board_row ' ' 'check(lesson): guard 0a1b2c3d: lesson "x" (a.md, last 2026-11-01) was found again in 4 dream sweeps'
  run "$SUBJECT_TRIAGE" retro
  assert_success
  assert_output --partial 'a lesson file did not read, so no lesson row retires'
  run grep -c 'lesson "never killall node." recurred in 2 sessions' "$BOARD"
  assert_output 1
  run grep -c 'guard 0a1b2c3d' "$BOARD"
  assert_output 1
  # negative control: once every file reads, the row whose lesson is gone retires
  rm "$SO_LESSONS_DIR/a.md"
  run "$SUBJECT_TRIAGE" retro
  assert_success
  refute_output --partial 'did not read'
  run grep -c 'guard 0a1b2c3d' "$BOARD"
  assert_output 0
}

@test "retro: a lesson row whose lesson no longer recurs retires by its cause; a hand row stays (P6)" {
  kpi_setup
  board_row ' ' 'check(lesson): guard 0a1b2c3d: lesson "x" (a.md, last 2026-11-01) was found again in 4 dream sweeps'
  hand_row ' ' 'check(lesson): guard 1b2c3d4e: a hand row'
  run "$SUBJECT_TRIAGE" retro
  assert_success
  run grep -c 'guard 0a1b2c3d' "$BOARD"
  assert_output 0
  run grep -c 'guard 1b2c3d4e' "$BOARD"
  assert_output 1
  run grep -c -- '--owner agent retire --origin fleet-bench --within check.lesson: --keep' "$NLOG"
  assert_output 1
  # NEGATIVE CONTROL: a retire the board refuses is said, and the row stays
  board_row ' ' 'check(lesson): guard 0a1b2c3d: lesson "x" (a.md, last 2026-11-01) was found again in 4 dream sweeps'
  touch "$BOARD.retire-fails"
  run "$SUBJECT_TRIAGE" retro
  assert_output --partial 'retro: the cleared lesson rows were not all retired'
  run grep -c 'guard 0a1b2c3d' "$BOARD"
  assert_output 1
}
