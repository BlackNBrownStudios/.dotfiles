#!/usr/bin/env bats
# fleet-sessions CI facts (lib/core.sh, src/sessions/runs.rs, health.rs, bucket.rs): main_state and the nightly red, the run ledger, a red gate line, the landing train,
# the landing queue and the slot holder, each read as a wait or a red.
# The setup and fixtures every fleet_sessions_*.bats loads are in fleet_sessions/common.bash.
# shard-seconds: 65 (share of fleet_sessions.bats and fleet_sessions_part2.bats, 313.1 s and 150.7 s in main run 46508954763; tests/shard.sh reads it until main's table lists this file)

load 'common'

@test "a green PR that conflicts with the default branch is STALLED whatever the status" {
  # 2026-10-28: five PRs conflicted on the unity-core pin while reading "WORKING shell".
  run b shell 0 0 0 5 1 0 0 1092 OPEN PASS 1 - 1/3 x yes
  assert_output 'STALLED PR #1092 conflicts with the default branch'
  run b busy 0 0 1 0 1 2 0 1099 OPEN PASS 1 - - - yes
  assert_output 'STALLED PR #1099 conflicts with the default branch'
  # an ask still outranks it: the human is needed first
  run b busy 0 1 0 0 1 0 0 1099 OPEN PASS 1 - - - yes
  assert_output 'NEEDS 1 pending ask(s)'
  # unknown or clean sync, or a conflict with no open PR, changes nothing
  run b shell 0 0 0 5 1 0 0 1092 OPEN PASS 1 - 1/3 x -
  assert_output 'WORKING shell'
  run b shell 0 0 0 5 1 0 0 1092 OPEN PASS 1 - 1/3 x no
  assert_output 'WORKING shell'
  run b busy 0 0 0 0 1 3 0 - - - 1 - - - yes
  assert_output 'WORKING busy'
}

@test "a merged PR suspected of turning a nightly red is STALLED, not LANDED" {
  run b idle 0 0 0 30 1 0 0 875 MERGED PASS 1 'Tests @f1602292 (#875)'
  assert_output 'STALLED nightly red after PR #875: Tests @f1602292 (#875)'
  # a nightly red wins over a dirty tree: fixing it comes first
  run b idle 0 0 0 30 1 2 0 875 MERGED PASS 1 'Tests'
  assert_output --partial 'STALLED nightly red'
  run b idle 0 0 0 30 1 0 0 875 MERGED PASS 1 - 1/2 'ship it'
  assert_output --partial 'LANDED PR #875 merged, tree clean'
}

@test "main_state names each workflow whose latest decided run failed, with its last green" {
  run main_state <<<"[$(r Tests success g1 1),$(r Tests failure r1 2),$(r Checks success c1 3)]"
  assert_output "$(printf 'Tests\tr1\tg1\t-')"
  # a red streak names its FIRST red, so the fact holds still while the streak runs on
  run main_state <<<"[$(r Tests success g1 1),$(r Tests failure r1 2),$(r Tests failure r2 3)]"
  assert_output "$(printf 'Tests\tr1\tg1\t-')"
  run main_state <<<"[$(r Cat failure r1 1),$(r Cat failure r2 2)]"
  assert_output "$(printf 'Cat\tr1\t-\t-')"
  # a red followed by a green is healthy
  run main_state <<<"[$(r Tests failure r1 1),$(r Tests success g2 2)]"
  assert_output ''
  # cancelled and running runs decide nothing; never green in the window reads -
  run main_state <<<"[$(r Multi failure r1 1),$(r Multi cancelled x 2),{\"workflowName\":\"Multi\",\"status\":\"in_progress\",\"conclusion\":\"\",\"headSha\":\"y\",\"createdAt\":\"2026-10-25T10:09:00Z\"}]"
  assert_output "$(printf 'Multi\tr1\t-\t-')"
  run main_state <<<'[]'
  assert_output ''
}

@test "main_state passes over a red that failed only in setup: it neither starts nor ends a streak (ar-8046)" {
  # su <run title> <sha> <minute>: a red the ledger stamped setup_only (2026-11-30: a GnuTLS checkout fetch, run 46504212196)
  su() { r "$1" failure "$2" "$3" | jq -c '. + {setupOnly: true}'; }
  run main_state <<<"[$(r Tests success g1 1),$(su Tests s1 2)]"
  assert_output ''
  # it does not hide a real red before it, nor end the wait on an open run after a one-run red
  run main_state <<<"[$(r Tests success g1 1),$(r Tests failure r1 2),$(su Tests s1 3)]"
  assert_output "$(printf 'Tests\tr1\tg1\t-')"
  local at4; at4="$(date -ud 2026-10-25T10:04:00Z +%s)"
  run main_state <<<"[$(r Tests failure r1 2),$(su Tests s1 3),{\"workflowName\":\"Tests\",\"workflowPath\":\"Tests.yml\",\"status\":\"queued\",\"conclusion\":null,\"headSha\":\"n1\",\"createdAt\":\"2026-10-25T10:04:00Z\"}]"
  assert_output "$(printf 'Tests\tr1\t-\t%s' "$at4")"
  # NEGATIVE CONTROL: the same red not stamped is a real red
  run main_state <<<"[$(r Tests success g1 1),$(r Tests failure s1 2)]"
  assert_output "$(printf 'Tests\ts1\tg1\t-')"
}

@test "main_state names the start of a later run still open after a one-run red, and nothing after a second red (ar-7198)" {
  # o <name> <status> <sha> <minute> [path]: a run the ledger still holds open
  o() { printf '{"workflowName":"%s","workflowPath":"%s","status":"%s","conclusion":null,"headSha":"%s","createdAt":"2026-10-25T10:%02d:00Z"}' "$1" "${5:-$1.yml}" "$2" "$3" "$4"; }
  local at4
  at4="$(date -ud 2026-10-25T10:04:00Z +%s)"
  # 2026-12-01: a curl flake on one run, the next two running; the newest open run is named, so an
  # older one stuck queued does not end the wait early
  run main_state <<<"[$(r Image success g1 1),$(r Image failure r1 2),$(o Image in_progress n1 4),$(o Image queued n0 3)]"
  assert_output "$(printf 'Image\tr1\tg1\t%s' "$at4")"
  # a cancelled run between them decides nothing
  run main_state <<<"[$(r Image failure r1 2),$(r Image cancelled x 3),$(o Image in_progress n1 4)]"
  assert_output "$(printf 'Image\tr1\t-\t%s' "$at4")"
  # NEGATIVE CONTROLS: a second red is a real red, due at once
  run main_state <<<"[$(r Image success g1 1),$(r Image failure r1 2),$(r Image failure r2 3),$(o Image in_progress n1 4)]"
  assert_output "$(printf 'Image\tr1\tg1\t-')"
  # an open run older than the red, or another workflow's, says nothing about it
  run main_state <<<"[$(o Image in_progress n0 1),$(r Image failure r1 2)]"
  assert_output "$(printf 'Image\tr1\t-\t-')"
  run main_state <<<"[$(r Image failure r1 2),$(o Tests in_progress t1 4)]"
  assert_output "$(printf 'Image\tr1\t-\t-')"
}

@test "main_state passes over a workflow with no run in MAIN_STALE_HOURS before the branch's newest run (ar-1892)" {
  # a parked workflow's last red, four days before the branch's newest run
  old='{"workflowName":"HD","workflowPath":"hd.yml","status":"completed","conclusion":"failure","headSha":"h1","createdAt":"2026-10-21T10:00:00Z"}'
  run main_state <<<"[$old,$(r Tests success g1 1)]"
  assert_output ''
  # a fresh red beside the stale one still reads red
  run main_state <<<"[$old,$(r Tests failure t1 1)]"
  assert_output "$(printf 'Tests\tt1\t-\t-')"
  # a quiet branch keeps its red: the window counts back from the newest run, not from now
  run main_state <<<"[$old]"
  assert_output "$(printf 'HD\th1\t-\t-')"
  # a run with no createdAt keeps no workflow live, and with none dated every run passes
  run main_state <<<"[$old,$(r Tests success g1 1),{\"workflowName\":\"Multi\",\"workflowPath\":\"multi.yml\",\"status\":\"completed\",\"conclusion\":\"failure\",\"headSha\":\"m1\",\"createdAt\":null}]"
  assert_output ''
  run main_state <<<'[{"workflowName":"Multi","workflowPath":"multi.yml","status":"completed","conclusion":"failure","headSha":"m1","createdAt":null}]'
  assert_output "$(printf 'Multi\tm1\t-\t-')"
  # NEGATIVE CONTROL: inside the window the same red reads red
  MAIN_STALE_HOURS=200
  run main_state <<<"[$old,$(r Tests success g1 1)]"
  assert_output "$(printf 'HD\th1\t-\t-')"
  # a window that is not a number fails loudly, which main_health reads as UNKNOWN, never OK
  MAIN_STALE_HOURS=x
  run main_state <<<"[$old]"
  assert_failure
}

@test "main_state reads a workflow by its file, so a run title that moves on leaves no red behind (ar-1048)" {
  # NEGATIVE CONTROL: grouped by title, the old title stays red once the file's runs carry a new one
  run main_state <<<"[$(r 'Multi (nightly)' failure r1 1),$(r 'Multi (all)' success g1 2)]"
  assert_output ''
  # a streak spanning two titles is one red, named by its first run, so the fact holds still
  run main_state <<<"[$(r 'Multi (all)' success g1 1),$(r 'Multi (nightly)' failure r1 2),$(r 'Multi (all)' failure r2 3)]"
  assert_output "$(printf 'Multi (nightly)\tr1\tg1\t-')"
  # one title in two files is two workflows
  run main_state <<<"[$(r Tests failure r1 1 a.yml),$(r Tests success g1 2 b.yml)]"
  assert_output "$(printf 'Tests\tr1\t-\t-')"
}

@test "main_state: a run of part of the suite neither clears nor raises a red (ar-1048)" {
  # NEGATIVE CONTROL: with the file as the only key, this hand run hides the nightly's red
  run main_state <<<"[$(r 'Multi (all)' failure r1 1),$(r 'Multi (named)' success g1 2)]"
  assert_output "$(printf 'Multi (all)\tr1\t-\t-')"
  run main_state <<<"[$(r 'Multi (all)' success g1 1),$(r 'Multi (named)' failure r1 2),$(r 'Tests (affected)' failure r2 3)]"
  assert_output ''
  FLEET_PARTIAL_RUNS='^$' run main_state <<<"[$(r 'Multi (all)' success g1 1),$(r 'Multi (named)' failure r1 2)]"
  assert_output "$(printf 'Multi (named)\tr1\tg1\t-')"
}

@test "an open PR is STALLED when red or green-unmerged, WORKING while CI runs" {
  run b idle 0 0 0 30 1 0 1 9 OPEN FAIL 1
  assert_output 'STALLED PR #9 CI red'
  run b idle 0 0 0 30 1 0 1 9 OPEN PASS 1
  assert_output 'STALLED PR #9 green, not merged'
  run b idle 0 0 0 30 1 0 1 9 OPEN PENDING 1
  assert_output 'WORKING PR #9 CI running'
}

@test "an open PR whose item closed without landing it is the item's: DONE, never green-unmerged (ar-5878)" {
  # db-527 closed cancelled with unity-core #1271 left open for a later run; agent-20 read STALLED 9.6h
  run b idle 0 0 0 30 1 0 1 1271 OPEN PASS 1 - 1/1 - - - - - 'moved:db-527 moved on (cancelled)'
  assert_output 'DONE PR #1271 stays with its item db-527, which moved on (cancelled)'
  session_finished idle 0 0 0 30 1 0 1 1271 OPEN PASS 1 - 1/1 - - - - - 'moved:db-527 moved on (cancelled)'
  # the PR the item recorded, a sibling repo's included; a cancel drops the phases left with it
  run b idle 0 0 0 30 1 0 1 o/r#9 OPEN PENDING 1 - - - - - - - 'moved:s moved on (failed pr 9)'
  assert_output 'DONE PR #o/r#9 stays with its item s, which moved on (failed pr 9)'
  [ -z "$(work_blockers '' idle 0 0 0 30 1 0 1 1271 OPEN PASS 1 - 0/2 p2 - - - - 'moved:db-527 moved on (failed)')" ]
  # not one: an item that landed, one requeued or running elsewhere, a PR the item did not record, a red PR,
  # work outside the PR, or a live gate or landing-queue waiter
  for m in 'moved:s moved on (done)' 'moved:s moved on (queued)' 'moved:s moved on (running in lab:s2)' 'moved:s moved on (cancelled pr 8)'; do
    run b idle 0 0 0 30 1 0 1 9 OPEN PASS 1 - - - - - - - "$m"
    assert_output 'STALLED PR #9 green, not merged'
  done
  run b idle 0 0 0 30 1 0 1 9 OPEN FAIL 1 - - - - - - - 'moved:s moved on (cancelled)'
  assert_output 'STALLED PR #9 CI red'
  run b idle 0 0 0 30 1 2 1 9 OPEN PASS 1 - - - - - - - 'moved:s moved on (cancelled)'
  assert_output 'STALLED PR #9 green, not merged'
  run b idle 0 0 0 30 1 0 1 9 OPEN PASS 0 - - - - - - - 'moved:s moved on (cancelled)'
  assert_output 'STALLED PR #9 green, not merged'
  for j in gate queue; do
    run b idle 0 0 0 30 1 0 1 9 OPEN PASS 1 - - - - "$j" - - 'moved:s moved on (cancelled)'
    assert_output 'STALLED PR #9 green, not merged'
  done
  run b idle 0 0 0 30 1 0 1 9 OPEN PASS 1 - - - - - - - 'own:s'
  assert_output 'STALLED PR #9 green, not merged'
  # a wait the facts name outranks it
  run b idle 0 0 0 30 1 0 1 9 OPEN PASS 1 - - - - - - - 'moved:s moved on (cancelled)' 'train #12'
  assert_output 'WORKING PR #9 waiting on train #12'
}

@test "a green PR a second agent failed is never green-unmerged: DONE once its item moved on, else the fix is here (ar-5286)" {
  run b idle 0 0 0 30 1 0 1 9 OPEN PASS 1 - - - - - - - 'moved:s moved on (queued)' 'failed validate-s-abc'
  assert_output 'DONE PR #9 failed validation (validate-s-abc), its item went back to the queue with the findings'
  run b idle 0 0 0 30 1 2 1 9 OPEN PASS 1 - - - - - - - 'moved:s moved on (queued)' 'failed validate-s-abc'
  assert_output 'STALLED PR #9 failed validation (validate-s-abc), its item went back to the queue, and work here is outside the PR'
  run b idle 0 0 0 30 1 0 1 9 OPEN PASS 1 - - - - - - - 'own:s,t' 'failed validate-s-abc'
  assert_output 'STALLED PR #9 failed validation (validate-s-abc): fix its findings (agent-queue show s) and push'
  run b idle 0 0 0 30 1 0 1 9 OPEN PASS 1 - - - - - - - 'own:s' "validate-s-abc, a second agent's review"
  assert_output "WORKING PR #9 waiting on validate-s-abc, a second agent's review"
}

@test "end to end: a red that failed only in a checkout fetch raises no NIGHTLY row and no nightly red stall (ar-8046)" {
  git init -q --bare "$SANDBOX/origin.git"
  git clone -q "$SANDBOX/origin.git" "$SANDBOX/wt" 2>/dev/null
  git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t commit -q --allow-empty -m init
  green="$(git -C "$SANDBOX/wt" rev-parse HEAD)"
  git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t commit -q --allow-empty -m 'feat: x (#4187)'
  red="$(git -C "$SANDBOX/wt" rev-parse HEAD)"
  git -C "$SANDBOX/wt" push -q origin HEAD:main 2>/dev/null
  git -C "$SANDBOX/wt" fetch -q origin
  git -C "$SANDBOX/wt" checkout -q -b feat/x "$red"
  phases_plan '- [ ] Phase 1: fix main'
  panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  gh_script 'exit 1'; printf 'feat/x\t4187\tMERGED\tPASS\t%s\n' "$red" > "$LEDGER_DIR/prs.tsv"
  printf '#!/usr/bin/env bash\n' > "$SANDBOX/bin/fleet-assess"
  chmod +x "$SANDBOX/bin/fleet-assess"
  # 2026-11-30: shell tests run 46504212196 failed only in a GnuTLS checkout fetch; agent-30 was stalled for #4187
  ledger main "[$(r Tests success "$green" 1),$(r Tests failure "$red" 2 | jq -c '. + {setupOnly: true}')]"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ -z "$(jq -c 'select(.bucket == "NIGHTLY")' <<<"$output")" ]
  refute_output --partial 'nightly red after'
  # NEGATIVE CONTROL: the same red not stamped setup_only is the nightly red it always was
  ledger main "[$(r Tests success "$green" 1),$(r Tests failure "$red" 2)]"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json --fresh
  assert_success
  [ "$(jq -r 'select(.bucket != "NIGHTLY") | .reason' <<<"$output")" = "nightly red after PR #4187: Tests @${red:0:8} (#4187)" ]
}

# pr <branch> <conclusion> <id> <minute> [event] [workflow]: one PR run of the gate guard, as main_runs gives it
pr() { r "${6:-Gate guard}" "$2" "s$3" "$4" guard.yml | jq -c --arg b "$1" --argjson id "$3" --arg e "${5:-pull_request_target}" '. + {headBranch: $b, id: $id, event: $e}'; }

@test "pr_stuck names a PR-only workflow whose newest run on each of N branches failed to start (ar-9632)" {
  FLEET_PR_STUCK_RUNS=3
  run pr_stuck <<<"[$(pr feat/a startup_failure 11 1),$(pr feat/b startup_failure 12 2),$(pr feat/c startup_failure 13 3)]"
  assert_output "$(printf 'Gate guard\t13\t3')"
  # a branch's later run that started clears it: that branch's newest run decides
  run pr_stuck <<<"[$(pr feat/a startup_failure 11 1),$(pr feat/b startup_failure 12 2),$(pr feat/c startup_failure 13 3),$(pr feat/a success 14 4)]"
  assert_output ''
  # so does a later run still queued or open: it started
  run pr_stuck <<<"[$(pr feat/a startup_failure 11 1),$(pr feat/b startup_failure 12 2),$(pr feat/c startup_failure 13 3),$(pr feat/a success 14 4 | jq -c '. + {status: "in_progress", conclusion: ""}')]"
  assert_output ''
  # a bad threshold falls back to 3, never 0 (which would name every PR-only workflow)
  FLEET_PR_STUCK_RUNS=0
  run pr_stuck <<<"[$(pr feat/a startup_failure 11 1),$(pr feat/b startup_failure 12 2)]"
  assert_output ''
  FLEET_PR_STUCK_RUNS=3
  # more runs on one branch are one branch
  run pr_stuck <<<"[$(pr feat/a startup_failure 11 1),$(pr feat/a startup_failure 12 2),$(pr feat/a startup_failure 13 3)]"
  assert_output ''
  # a workflow that runs on the default branch too is main_state's, not this
  run pr_stuck <<<"[$(pr feat/a startup_failure 11 1),$(pr feat/b startup_failure 12 2),$(pr feat/c startup_failure 13 3),$(pr main startup_failure 14 4 push)]"
  assert_output ''
  # NEGATIVE CONTROL: a single failed PR run raises nothing
  run pr_stuck <<<"[$(pr feat/a startup_failure 11 1)]"
  assert_output ''
  # the fact key that keeps it one fact across new runs: fleet crate sessions::ledger, a_fact_key_keeps_what_names_the_fact_and_drops_what_moves
}

@test "end to end: a PR-only workflow failing to start on every PR is its own NIGHTLY row, not a base red; one failed PR run none (ar-9632)" {
  git init -q --bare "$SANDBOX/origin.git"
  git clone -q "$SANDBOX/origin.git" "$SANDBOX/wt" 2>/dev/null
  git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t commit -q --allow-empty -m init
  green="$(git -C "$SANDBOX/wt" rev-parse HEAD)"
  git -C "$SANDBOX/wt" push -q origin HEAD:main 2>/dev/null
  git -C "$SANDBOX/wt" fetch -q origin
  git -C "$SANDBOX/wt" checkout -q -b feat/x
  phases_plan '- [ ] Phase 1: x'
  panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  gh_script 'exit 1'
  printf '#!/usr/bin/env bash\n' > "$SANDBOX/bin/fleet-assess"
  chmod +x "$SANDBOX/bin/fleet-assess"
  ledger main "[$(r Tests success "$green" 1)]"
  # 2026-12-03..08: dotfiles gate guard ended startup_failure on every PR, unseen for 4 days (ar-9630)
  ledger feat/a "[$(pr feat/a startup_failure 11 2)]"
  ledger feat/b "[$(pr feat/b startup_failure 12 3)]"
  ledger feat/c "[$(pr feat/c startup_failure 13 4)]"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  main="$(jq -c 'select(.bucket == "NIGHTLY")' <<<"$output")"
  [ "$(jq -sr 'length' <<<"$main")" = 1 ]
  [ "$(jq -r .reason <<<"$main")" = "origin PR-only workflow fails to start on PRs: Gate guard (3 branches, newest run 13)" ]
  # no base red: the session's row does not read main_red, so pr_wait parks no PR red behind it
  [ "$(jq -r 'select(.bucket != "NIGHTLY") | .main_red' <<<"$output")" != true ]
  # NEGATIVE CONTROL: a single failed PR run raises nothing
  rm "$LEDGER_DIR/feat_b.json" "$LEDGER_DIR/feat_c.json"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json --fresh
  assert_success
  [ -z "$(jq -c 'select(.bucket == "NIGHTLY")' <<<"$output")" ]
}

@test "end to end: a nightly red after a merge names the merging session as owner" {
  git init -q --bare "$SANDBOX/origin.git"
  git clone -q "$SANDBOX/origin.git" "$SANDBOX/wt" 2>/dev/null
  git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t commit -q --allow-empty -m init
  green="$(git -C "$SANDBOX/wt" rev-parse HEAD)"
  git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t commit -q --allow-empty -m 'feat: x (#875)'
  red="$(git -C "$SANDBOX/wt" rev-parse HEAD)"
  git -C "$SANDBOX/wt" push -q origin HEAD:main 2>/dev/null
  git -C "$SANDBOX/wt" fetch -q origin
  git -C "$SANDBOX/wt" checkout -q -b feat/x "$red"
  phases_plan '- [ ] Phase 1: fix main'
  panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  ledger main "[$(r Tests success "$green" 1),$(r Tests failure "$red" 2)]"
  gh_script 'exit 1'; printf 'feat/x\t875\tMERGED\tPASS\t%s\n' "$red" > "$LEDGER_DIR/prs.tsv"
  printf '#!/usr/bin/env bash\n' > "$SANDBOX/bin/fleet-assess"
  chmod +x "$SANDBOX/bin/fleet-assess"

  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  session="$(jq -c 'select(.bucket != "NIGHTLY")' <<<"$output")"
  main="$(jq -c 'select(.bucket == "NIGHTLY")' <<<"$output")"
  [ "$(jq -r .bucket <<<"$session")" = STALLED ]
  [ "$(jq -r .reason <<<"$session")" = "nightly red after PR #875: Tests @${red:0:8} (#875)" ]
  [ "$(jq -r .target <<<"$main")" = origin ]
  [ "$(jq -r '.owners | join(",")' <<<"$main")" = sid-9 ]
  [ "$(jq -r .fact <<<"$main")" = "NIGHTLY origin red: Tests @${red:0:8} (#875)" ]
  [ "$(jq -r .nudged <<<"$main")" = false ]
  # the table a person reads names the bucket NIGHTLY, never MAIN
  run "$REPO_ROOT/.local/bin/fleet-sessions" --fresh
  assert_success
  assert_line NIGHTLY
  assert_output --partial 'nightly red after PR #875'
  refute_output --partial MAIN
  refute_output --partial 'main red'
  refute_output --partial '(nudged)'

  # the shepherd's nudge to the owners is the ledger's fact, so the row reads it (ar-151: it printed 0 always)
  "$REPO_ROOT/.local/bin/fleet-sessions" mark "$(jq -r .session_id <<<"$main")" "$(jq -r .fact <<<"$main")"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r 'select(.bucket == "NIGHTLY") | .nudged' <<<"$output")" = true ]
  [ "$(jq -r 'select(.bucket == "NIGHTLY") | .escalated' <<<"$output")" = false ]
  run "$REPO_ROOT/.local/bin/fleet-sessions" --fresh
  assert_line --partial 'origin red: Tests'
  assert_output --partial '(nudged)'
  FLEET_STATE_FILE="$SANDBOX/state.json" "$REPO_ROOT/.local/bin/fleet-sessions" --write
  [ "$(jq -r '.main[0].nudged' "$SANDBOX/state.json")" = true ]
  [ "$(jq -r '.main[0].fact' "$SANDBOX/state.json")" = "NIGHTLY origin red: Tests @${red:0:8} (#875)" ]

  # an unreadable CI is reported, never read as green
  touch "$LEDGER_DIR/FAIL"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r 'select(.bucket == "NIGHTLY") | .reason' <<<"$output")" = 'origin main CI unreadable (the run ledger has no fresh sync of it)' ]
  # a new fact on the same row is not the one nudged
  [ "$(jq -r 'select(.bucket == "NIGHTLY") | .nudged' <<<"$output")" = false ]
  [ "$(jq -r 'select(.bucket != "NIGHTLY") | .bucket' <<<"$output")" = LANDED ]

  # the ledger's path reaches main_state: the same file green under a new title leaves no NIGHTLY row (ar-1048)
  rm "$LEDGER_DIR/FAIL"
  ledger main "[$(r 'Tests (nightly)' success "$green" 1),$(r 'Tests (nightly)' failure "$red" 2),$(r 'Tests (all)' success "$red" 3)]"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ -z "$(jq -c 'select(.bucket == "NIGHTLY")' <<<"$output")" ]

  # a red smoke that probes a deployment, not the branch, is still the repo's NIGHTLY row but blames no merge (ar-3072)
  ledger main "[$(r 'Binks Production Smoke' success "$green" 1),$(r 'Binks Production Smoke' failure "$red" 2)]"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r 'select(.bucket != "NIGHTLY") | .bucket' <<<"$output")" = LANDED ]
  [ "$(jq -r 'select(.bucket == "NIGHTLY") | .fact' <<<"$output")" = "NIGHTLY origin red: Binks Production Smoke @${red:0:8} (probes a deployment)" ]
  [ "$(jq -r 'select(.bucket == "NIGHTLY") | .owners | length' <<<"$output")" = 0 ]
  # negative control: with the probe list off, the same red blames #875 again
  FLEET_DEPLOY_PROBES= run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r 'select(.bucket != "NIGHTLY") | .reason' <<<"$output")" = "nightly red after PR #875: Binks Production Smoke @${red:0:8} (#875)" ]

  # a merge is blamed only for the reds whose range names it: Release builds broke after #876 and
  # Phone release has no green in view, so both stay on the NIGHTLY row and out of #875's reason (ar-3985)
  red2="$(git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t commit-tree -p "$red" -m 'fix: y (#876)' "$red^{tree}")"
  ledger main "[$(r Tests success "$green" 1),$(r Tests failure "$red" 2),$(r 'Release builds' success "$red" 3),$(r 'Release builds' failure "$red2" 4),$(r 'Phone release' failure "$red2" 5)]"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r 'select(.bucket != "NIGHTLY") | .reason' <<<"$output")" = "nightly red after PR #875: Tests @${red:0:8} (#875)" ]
  [ "$(jq -r 'select(.bucket == "NIGHTLY") | .fact' <<<"$output")" = "NIGHTLY origin red: Phone release (no green in window), Release builds @${red2:0:8} (#876), Tests @${red:0:8} (#875)" ]
  [ "$(jq -r 'select(.bucket == "NIGHTLY") | .owners | join(",")' <<<"$output")" = sid-9 ]
  # with Tests green again, the reds left name no merge of this session's, so it has landed
  ledger main "[$(r Tests success "$red" 2),$(r 'Release builds' success "$red" 3),$(r 'Release builds' failure "$red2" 4)]"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r 'select(.bucket != "NIGHTLY") | .bucket' <<<"$output")" = LANDED ]
  [ "$(jq -r 'select(.bucket == "NIGHTLY") | .owners | length' <<<"$output")" = 0 ]
}

@test "end to end: a running nightly-fix or nightly-green item for the repo owns its NIGHTLY row (ar-2467)" {
  git init -q --bare "$SANDBOX/origin.git"
  git clone -q "$SANDBOX/origin.git" "$SANDBOX/wt" 2>/dev/null
  git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t commit -q --allow-empty -m init
  green="$(git -C "$SANDBOX/wt" rev-parse HEAD)"
  git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t commit -q --allow-empty -m 'feat: x (#875)'
  red="$(git -C "$SANDBOX/wt" rev-parse HEAD)"
  git -C "$SANDBOX/wt" push -q origin HEAD:main 2>/dev/null
  git -C "$SANDBOX/wt" fetch -q origin
  git -C "$SANDBOX/wt" checkout -q -b feat/x "$red"
  phases_plan '- [ ] Phase 1: fix main'
  panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  # a deployment probe names no suspect, so only an item can own the row
  ledger main "[$(r 'Binks Production Smoke' success "$green" 1),$(r 'Binks Production Smoke' failure "$red" 2)]"
  gh_script 'exit 1'; printf 'feat/x\t875\tMERGED\tPASS\t%s\n' "$red" > "$LEDGER_DIR/prs.tsv"
  printf '#!/usr/bin/env bash\n' > "$SANDBOX/bin/fleet-assess"; chmod +x "$SANDBOX/bin/fleet-assess"
  export PROJECT_MAP_FILE="$SANDBOX/map.json"
  jq -n --arg wt "$SANDBOX/wt" '{paths: {($wt): "demo"}, trackers: {demo: {}}}' > "$PROJECT_MAP_FILE"

  # negative control: a queued nightly item, and a running item of another kind, own nothing
  nightly_item queued nightly-fix-later-dm-1 'sessions: sid-5\n'
  nightly_item running fix-wave-save 'sessions: sid-6\n'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r 'select(.bucket == "NIGHTLY") | .owners | length' <<<"$output")" = 0 ]

  # a running nightly-fix item names the Claude session it last ran in, a nightly-green one with no
  # Claude session yet its tmux session
  nightly_item running nightly-fix-throw-dm-2 'sessions: sid-7 sid-8\n'
  nightly_item running nightly-green-dm-3 ''
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r 'select(.bucket == "NIGHTLY") | .owners | sort | join(",")' <<<"$output")" = lab:demo-agent-3,sid-8 ]

  # another project's checkout is not this repo's
  jq -n --arg wt "$SANDBOX/elsewhere" '{paths: {($wt): "demo"}, trackers: {demo: {}}}' > "$PROJECT_MAP_FILE"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r 'select(.bucket == "NIGHTLY") | .owners | length' <<<"$output")" = 0 ]
}

@test "end to end: a one-run red whose next run is still open waits for it, a second red is due at once (ar-7198)" {
  # 2026-12-01: fleet-agent image went red @e4efc6dd on a curl flake; the next run was green on GitHub
  # at 08:54Z, the ledger still held it in_progress at 09:06Z, and the shepherd got a due line for it.
  git init -q --bare "$SANDBOX/origin.git"
  git clone -q "$SANDBOX/origin.git" "$SANDBOX/wt" 2>/dev/null
  git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t commit -q --allow-empty -m init
  green="$(git -C "$SANDBOX/wt" rev-parse HEAD)"
  git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t commit -q --allow-empty -m 'feat: x (#875)'
  red="$(git -C "$SANDBOX/wt" rev-parse HEAD)"
  git -C "$SANDBOX/wt" push -q origin HEAD:main 2>/dev/null
  git -C "$SANDBOX/wt" fetch -q origin
  git -C "$SANDBOX/wt" checkout -q -b feat/x "$red"
  panel "$SANDBOX/wt"
  gh_script 'exit 1'; printf 'feat/x\t875\tMERGED\tPASS\t%s\n' "$red" > "$LEDGER_DIR/prs.tsv"
  printf '#!/usr/bin/env bash\n' > "$SANDBOX/bin/fleet-assess"; chmod +x "$SANDBOX/bin/fleet-assess"
  # the open run is dated as r dates its runs, so src/streaks.rs live keeps every one of them
  local at=2026-10-25T10:05:00Z open
  open="{\"workflowName\":\"Image\",\"workflowPath\":\"Image.yml\",\"status\":\"in_progress\",\"conclusion\":null,\"headSha\":\"n1\",\"createdAt\":\"$at\"}"

  # the next run is still open: the row stands, with its fact, and waits until that run's start plus the settle
  ledger main "[$(r Image success "$green" 1),$(r Image failure "$red" 2),$open]"
  FLEET_STATE_FILE="$SANDBOX/state.json" run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_success
  [ "$(jq -r '.main[0].fact' "$SANDBOX/state.json")" = "NIGHTLY origin red: Image @${red:0:8} (#875)" ]
  [ "$(jq -r '.main[0].wait_until' "$SANDBOX/state.json")" = "$(( $(date -d "$at" +%s) + 40 * 60 ))" ]

  # NEGATIVE CONTROL: a second red before the open run is a real red, due at once
  ledger main "[$(r Image success "$green" 1),$(r Image failure "$red" 2),$(r Image failure "$red" 3),$open]"
  FLEET_STATE_FILE="$SANDBOX/state.json" run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_success
  [ "$(jq -r '.main[0].wait_until' "$SANDBOX/state.json")" = null ]
  # and so is a repo where one red workflow settles and another does not
  ledger main "[$(r Image success "$green" 1),$(r Image failure "$red" 2),$open,$(r Tests failure "$red" 4 Tests.yml)]"
  FLEET_STATE_FILE="$SANDBOX/state.json" run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_success
  [ "$(jq -r '.main[0].wait_until' "$SANDBOX/state.json")" = null ]

  # the open run lands green: no row
  ledger main "[$(r Image success "$green" 1),$(r Image failure "$red" 2),$(r Image success "$red" 9)]"
  FLEET_STATE_FILE="$SANDBOX/state.json" run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_success
  [ "$(jq -r '.main | length' "$SANDBOX/state.json")" = 0 ]
}

@test "end to end: a paged nightly red stays paged as it shrinks, and leaves once main is green (ar-10615)" {
  # 2026-12-19: fleet-agent image @93587bfe (red again at f40aff09) and shell tests were paged as one
  # fact; shell tests went green, the narrowed fact read unpaged, and two passes were handed the red
  # again, the second after 9ff87478 (run 50443867310) had turned it green.
  git init -q --bare "$SANDBOX/origin.git"
  git clone -q "$SANDBOX/origin.git" "$SANDBOX/wt" 2>/dev/null
  git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t commit -q --allow-empty -m init
  green="$(git -C "$SANDBOX/wt" rev-parse HEAD)"
  git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t commit -q --allow-empty -m 'feat: x (#875)'
  red="$(git -C "$SANDBOX/wt" rev-parse HEAD)"
  red2="$(git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t commit-tree -p "$red" -m 'fix: y (#876)' "$red^{tree}")"
  git -C "$SANDBOX/wt" push -q origin HEAD:main 2>/dev/null
  git -C "$SANDBOX/wt" fetch -q origin
  git -C "$SANDBOX/wt" checkout -q -b feat/x "$red"
  panel "$SANDBOX/wt"
  gh_script 'exit 1'
  printf '#!/usr/bin/env bash\n' > "$SANDBOX/bin/fleet-assess"; chmod +x "$SANDBOX/bin/fleet-assess"
  local reds
  reds="$(r Image success "$green" 1),$(r Image failure "$red" 2),$(r Image failure "$red" 3),$(r Tests success "$green" 1),$(r Tests failure "$red" 4)"

  # both red, paged as one fact
  ledger main "[$reds]"
  FLEET_STATE_FILE="$SANDBOX/state.json" run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_success
  [ "$(jq -r '.main[0].fact' "$SANDBOX/state.json")" = "NIGHTLY origin red: Image @${red:0:8} (#875), Tests @${red:0:8} (#875)" ]
  [ "$(jq -r '.main[0].owners | length' "$SANDBOX/state.json")" = 0 ]
  "$REPO_ROOT/.local/bin/fleet-sessions" escalate "$(jq -r '.main[0].id' "$SANDBOX/state.json")" "$(jq -r '.main[0].fact' "$SANDBOX/state.json")"

  # Tests goes green: the Image red left is the one paged, so the row reads escalated and no pass is handed it
  ledger main "[$reds,$(r Tests success "$red" 5)]"
  FLEET_STATE_FILE="$SANDBOX/state.json" run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_success
  [ "$(jq -r '.main[0].fact' "$SANDBOX/state.json")" = "NIGHTLY origin red: Image @${red:0:8} (#875)" ]
  [ "$(jq -r '.main[0].escalated' "$SANDBOX/state.json")" = true ]

  # NEGATIVE CONTROL: Image green, then red at a new sha, is a new red to hand a pass
  ledger main "[$reds,$(r Tests success "$red" 5),$(r Image success "$red" 6),$(r Image failure "$red2" 7)]"
  FLEET_STATE_FILE="$SANDBOX/state.json" run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_success
  [ "$(jq -r '.main[0].fact' "$SANDBOX/state.json")" = "NIGHTLY origin red: Image @${red2:0:8} (#876)" ]
  [ "$(jq -r '.main[0].escalated' "$SANDBOX/state.json")" = false ]

  # Image's next run lands green (9ff87478): no NIGHTLY row
  ledger main "[$reds,$(r Tests success "$red" 5),$(r Image success "$red" 6)]"
  FLEET_STATE_FILE="$SANDBOX/state.json" run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_success
  [ "$(jq -r '.main | length' "$SANDBOX/state.json")" = 0 ]

  # main read green, so the tick dropped the page: the same reds back at the same sha are a new fact
  ledger main "[$reds]"
  FLEET_STATE_FILE="$SANDBOX/state.json" run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_success
  [ "$(jq -r '.main[0].fact' "$SANDBOX/state.json")" = "NIGHTLY origin red: Image @${red:0:8} (#875), Tests @${red:0:8} (#875)" ]
  [ "$(jq -r '.main[0].escalated' "$SANDBOX/state.json")" = false ]
}

@test "end to end: one test red on three branches in the window is one SHARED row, escalated once per episode" {
  # ar-185: one test red on several agents' gates at once is a shared cause, and each session chased it alone.
  landed_fixture
  local now f doc="$XDG_STATE_HOME/fleet/state.json"
  now="$(date +%s)" f="$XDG_STATE_HOME/unity-test-runs/test-failures.tsv"
  mkdir -p "${f%/*}"
  # T.Shared: an episode from 2.5h ago (gaps under 2h), red on feat/x (this session's worktree), a
  # detached agent-3 (counted by its worktree) and feat/b twice. T.Two has two branches, T.Old three
  # outside the window; a future line and a malformed one are skipped.
  printf '%s\t%s\t%s\t%s\n' \
    $((now - 9000)) old feat/old T.Shared  $((now - 3600)) wt feat/x T.Shared \
    $((now - 1800)) uc-agent-3 - T.Shared  $((now - 600)) uc-b feat/b T.Shared  $((now - 300)) uc-b feat/b T.Shared \
    $((now - 600)) uc-b feat/b T.Two  $((now - 500)) wt feat/x T.Two \
    $((now - 9000)) a feat/a T.Old  $((now - 8900)) b feat/b T.Old  $((now - 8800)) c feat/c T.Old \
    $((now + 600)) z feat/z T.Two  junk wt feat/x T.Two > "$f"

  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  shared="$(jq -c 'select(.bucket == "SHARED")' <<<"$output")"
  [ "$(jq -s length <<<"$shared")" = 1 ]
  [ "$(jq -r .target <<<"$shared")" = T.Shared ]
  [ "$(jq -r .reason <<<"$shared")" = 'T.Shared red on 3 branches in 2h: feat/x, uc-agent-3, feat/b' ]
  [ "$(jq -r .fact <<<"$shared")" = "SHARED T.Shared @$((now - 9000))" ]
  [ "$(jq -r '.owners | join(",")' <<<"$shared")" = sid-9 ]
  [ "$(jq -r .escalated <<<"$shared")" = false ]
  # the session keeps its own bucket: the red is not its work
  [ "$(jq -r 'select(.bucket != "SHARED") | .bucket' <<<"$output")" = LANDED ]
  run "$REPO_ROOT/.local/bin/fleet-sessions" --fresh
  assert_line SHARED
  assert_output --partial 'T.Shared red on 3 branches in 2h'

  # the state document lists it under shared, never as a session
  run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_success
  [ "$(jq -r '.shared | length' "$doc")" = 1 ]
  [ "$(jq -r '.shared[0] | "\(.test) \(.id) \(.escalated)"' "$doc")" = 'T.Shared shared-T_Shared false' ]
  [ "$(jq -r '[.sessions[].bucket] | join(",")' "$doc")" = LANDED ]
  [ "$(jq -r '.counts | has("SHARED")' "$doc")" = false ]

  # escalated once; a fourth branch in the same episode is the same fact, so it does not page again
  "$REPO_ROOT/.local/bin/fleet-sessions" escalate shared-T_Shared "SHARED T.Shared @$((now - 9000))"
  printf '%s\tuc-c\tfeat/c\tT.Shared\n' $((now - 60)) >> "$f"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  shared="$(jq -c 'select(.bucket == "SHARED")' <<<"$output")"
  [ "$(jq -r .reason <<<"$shared")" = 'T.Shared red on 4 branches in 2h: feat/x, uc-agent-3, feat/b, feat/c' ]
  [ "$(jq -r .escalated <<<"$shared")" = true ]

  # a quiet gap longer than the window ends the episode: the same test red again is a new fact
  printf '%s\t%s\t%s\t%s\n' $((now - 20000)) old feat/old T.Shared \
    $((now - 900)) wt feat/x T.Shared $((now - 800)) uc-b feat/b T.Shared $((now - 700)) uc-c feat/c T.Shared > "$f"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  shared="$(jq -c 'select(.bucket == "SHARED")' <<<"$output")"
  [ "$(jq -r .fact <<<"$shared")" = "SHARED T.Shared @$((now - 900))" ]
  [ "$(jq -r .escalated <<<"$shared")" = false ]

  # negative control: a higher bar makes no row
  FLEET_SHARED_RED_BRANCHES=4 run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ -z "$(jq -c 'select(.bucket == "SHARED")' <<<"$output")" ]
}

@test "end to end: the pool's ledger counts toward SHARED, a branch red on both gates once (ar-171)" {
  # Gates moved to the runner pool (playground #1256), so most reds never reached the local ledger.
  landed_fixture
  local now l p
  now="$(date +%s)" l="$XDG_STATE_HOME/unity-test-runs/test-failures.tsv" p="$XDG_STATE_HOME/unity-test-runs/pool-failures.tsv"
  mkdir -p "${l%/*}"
  # feat/x red locally and on the pool, feat/b and feat/c only on the pool (feat/c has no worktree here)
  printf '%s	wt	feat/x	T.Pool
' $((now - 900)) > "$l"
  printf '%s	%s	%s	%s
' $((now - 800)) wt feat/x T.Pool $((now - 700)) uc-b feat/b T.Pool $((now - 600)) - feat/c T.Pool > "$p"

  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  shared="$(jq -c 'select(.bucket == "SHARED")' <<<"$output")"
  [ "$(jq -r .reason <<<"$shared")" = 'T.Pool red on 3 branches in 2h: feat/x, feat/b, feat/c' ]
  [ "$(jq -r .fact <<<"$shared")" = "SHARED T.Pool @$((now - 900))" ]
  [ "$(jq -r '.owners | join(",")' <<<"$shared")" = sid-9 ]

  # the pool ledger alone, with no local one, still makes the row
  rm "$l"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r 'select(.bucket == "SHARED") | .target' <<<"$output")" = T.Pool ]

  # negative control: feat/x on both gates is one branch, so without feat/c it is two
  printf '%s	wt	feat/x	T.Pool
' $((now - 900)) > "$l"
  sed -i '/feat\/c/d' "$p"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ -z "$(jq -c 'select(.bucket == "SHARED")' <<<"$output")" ]
}

@test "end to end: a baseline-count test over by a different delta on each branch is per-branch, not SHARED (ar-2448)" {
  # 2026-11-14: NoFlakePatternCountIsAboveItsBaseline tripped on agent-4 and agent-23, each by its own diff,
  # and the SHARED line handed both to an owner that could not fix either.
  landed_fixture
  local now f
  now="$(date +%s)" f="$XDG_STATE_HOME/unity-test-runs/test-failures.tsv"
  mkdir -p "${f%/*}"
  # feat/b's first run carried delta +1, its latest +3: a branch counts by its latest fingerprint
  printf '%s\t%s\t%s\t%s\t%s\n' $((now - 900)) wt feat/x T.Count over+1 \
    $((now - 800)) uc-b feat/b T.Count over+1 $((now - 700)) uc-b feat/b T.Count over+3 $((now - 600)) uc-c feat/c T.Count over+2 > "$f"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ -z "$(jq -c 'select(.bucket == "SHARED")' <<<"$output")" ]

  # the same delta on all three is a shared cause (a base over its baseline)
  printf '%s\t%s\t%s\t%s\t%s\n' $((now - 900)) wt feat/x T.Count over+1 \
    $((now - 800)) uc-b feat/b T.Count over+1 $((now - 600)) uc-c feat/c T.Count over+1 > "$f"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r 'select(.bucket == "SHARED") | .reason' <<<"$output")" = 'T.Count red on 3 branches in 2h: feat/x, feat/b, feat/c' ]

  # an unknown fingerprint (a 4-column line, or -) may be either, so it counts toward the bar
  printf '%s\t%s\t%s\t%s\t%s\n' $((now - 900)) wt feat/x T.Count over+1 $((now - 800)) uc-b feat/b T.Count over+1 > "$f"
  printf '%s\tuc-c\tfeat/c\tT.Count\n' $((now - 600)) >> "$f"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r 'select(.bucket == "SHARED") | .target' <<<"$output")" = T.Count ]
  printf '%s\t%s\t%s\t%s\t%s\n' $((now - 900)) wt feat/x T.Count over+1 $((now - 800)) uc-b feat/b T.Count - $((now - 600)) uc-c feat/c T.Count over+2 > "$f"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ -z "$(jq -c 'select(.bucket == "SHARED")' <<<"$output")" ]

  # a fourth branch over by its own delta is left out of the row, and its session is no owner
  printf '%s\t%s\t%s\t%s\t%s\n' $((now - 900)) wt feat/x T.Count over+5 $((now - 800)) uc-b feat/b T.Count over+1 \
    $((now - 700)) uc-c feat/c T.Count over+1 $((now - 600)) uc-d feat/d T.Count over+1 > "$f"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  shared="$(jq -c 'select(.bucket == "SHARED")' <<<"$output")"
  [ "$(jq -r .reason <<<"$shared")" = 'T.Count red on 3 branches in 2h: feat/b, feat/c, feat/d' ]
  [ "$(jq -r '.owners | length' <<<"$shared")" = 0 ]
}

@test "end to end: a test FLEET_SHARED_RED_OWN names is each branch's own red on any number of branches, not SHARED (ar-7454)" {
  # 2026-12-03: agents 53, 55 and 58 each bumped the unity-core pin, so NetProtocolTests printed a new hash on
  # each, and the SHARED row sent all three to a merge-main.sh tooling item instead of to their own append.
  landed_fixture
  local now f t=Playground.Tests.NetProtocolTests.TheWireShapeMatchesTheProtocol
  now="$(date +%s)" f="$XDG_STATE_HOME/unity-test-runs/test-failures.tsv"
  mkdir -p "${f%/*}"
  printf '%s\t%s\t%s\t%s\n' $((now - 900)) wt feat/x "$t" $((now - 800)) uc-b feat/b "$t" $((now - 600)) uc-c feat/c "$t" \
    $((now - 500)) uc-d feat/d "$t.Other" $((now - 400)) uc-e feat/e "$t.Other" $((now - 300)) uc-f feat/f "$t.Other" > "$f"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  # a test whose name only starts like it is still shared
  [ "$(jq -r 'select(.bucket == "SHARED") | .target' <<<"$output")" = "$t.Other" ]
  # negative control: with the list off, the same reds are one SHARED row
  FLEET_SHARED_RED_OWN='' run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r 'select(.bucket == "SHARED") | .target' <<<"$output" | sort | paste -sd' ')" = "$t $t.Other" ]
}

@test "a repo's runs are read from the run ledger once per pass; a failed read is UNKNOWN, a repo it does not sync has no runs" {
  # 2026-10-29: every caller listed actions/runs itself, and the fleet spent GitHub's 5,000/hr REST
  # limit; the ledger has one writer (schedules-sync), and every reader goes through it.
  git init -q --bare "$SANDBOX/origin.git"
  git clone -q "$SANDBOX/origin.git" "$SANDBOX/wt" 2>/dev/null
  git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t commit -q --allow-empty -m init
  git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t commit -q --allow-empty -m 'feat: x (#875)'
  green="$(git -C "$SANDBOX/wt" rev-parse HEAD)"
  git -C "$SANDBOX/wt" push -q origin HEAD:main 2>/dev/null
  git -C "$SANDBOX/wt" fetch -q origin
  git -C "$SANDBOX/wt" checkout -q -b feat/x "$green"
  phases_plan '- [ ] Phase 1: x'
  panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  ledger main "[$(r Tests success "$green" 1)]"
  gh_script 'exit 1'; printf 'feat/x\t875\tMERGED\tPASS\t%s\n' "$green" > "$LEDGER_DIR/prs.tsv"
  printf '#!/usr/bin/env bash\n' > "$SANDBOX/bin/fleet-assess"
  chmod +x "$SANDBOX/bin/fleet-assess"

  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r 'select(.bucket != "NIGHTLY") | .main_red' <<<"$output")" = false ]
  [ "$(grep -c '^runs ' "$LEDGER_DIR/calls")" -eq 1 ]

  # a failed read is UNKNOWN and named unreadable, never the last green
  touch "$LEDGER_DIR/FAIL"
  FLEET_STATE_FILE="$SANDBOX/state.json" run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  [ "$(jq -r '.main[0].reason' "$SANDBOX/state.json")" = 'origin main CI unreadable (the run ledger has no fresh sync of it)' ]
  jq -e '.unreadable | index("run ledger (wt)")' "$SANDBOX/state.json" >/dev/null

  # exit 3, a repo the ledger does not sync, is no runs: no NIGHTLY row and nothing unreadable
  rm "$LEDGER_DIR/FAIL"
  # (runs only: a GitHub repo the PR store does not list is unreadable by design)
  ss_script '[ "$1" = runs ] && exit 3; echo "[]"'
  FLEET_STATE_FILE="$SANDBOX/state.json" run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  [ "$(jq -r '.main | length' "$SANDBOX/state.json")" = 0 ]
  [ "$(jq -r '.unreadable | length' "$SANDBOX/state.json")" = 0 ]
}

@test "a run ledger down for every repo (a gh rate limit) is one NIGHTLY row naming its reset, never a CI unreadable row per repo (ar-230)" {
  # 2026-10-26 13:32: one 403 left all 3 repos' ledger entries stale, and each became a NIGHTLY
  # "main CI unreadable" row, three urgent due lines the shepherd would page high for one cause.
  local i red reset rows
  git init -q --bare "$SANDBOX/origin1.git"
  git clone -q "$SANDBOX/origin1.git" "$SANDBOX/wt1" 2>/dev/null
  git -C "$SANDBOX/wt1" -c user.email=t@t -c user.name=t commit -q --allow-empty -m init
  git -C "$SANDBOX/wt1" -c user.email=t@t -c user.name=t commit -q --allow-empty -m 'feat: x (#875)'
  red="$(git -C "$SANDBOX/wt1" rev-parse HEAD)"
  git -C "$SANDBOX/wt1" push -q origin HEAD:main 2>/dev/null
  for i in 2 3; do
    git init -q --bare "$SANDBOX/origin$i.git"
    git -C "$SANDBOX/wt1" push -q "$SANDBOX/origin$i.git" HEAD:main 2>/dev/null
    git clone -q "$SANDBOX/origin$i.git" "$SANDBOX/wt$i" 2>/dev/null
  done
  rows=""
  for i in 1 2 3; do
    git -C "$SANDBOX/wt$i" fetch -q origin
    git -C "$SANDBOX/wt$i" checkout -q -b feat/x
    rows+="$(printf '{"target":"lab/s%s:1","pane":"lab/%%%s","status":"idle","plan_mode":false,"session_id":"sid-%s","cwd":"%s","idle_since":%s,"context_tokens":5,"plan_file":""}' \
      "$i" "$i" "$i" "$SANDBOX/wt$i" "$(( $(date +%s) - 3600 ))")"$'\n'
  done
  printf '#!/usr/bin/env bash\ncat %q\n' "$SANDBOX/panel.jsonl" > "$SANDBOX/bin/agent-panel"
  printf '%s' "$rows" > "$SANDBOX/panel.jsonl"
  ledger main "[$(r Tests failure "$red" 2)]"
  gh_script 'exit 1'
  printf '#!/usr/bin/env bash\n' > "$SANDBOX/bin/fleet-assess"
  chmod +x "$SANDBOX/bin/agent-panel" "$SANDBOX/bin/fleet-assess"
  local doc="$XDG_STATE_HOME/fleet/state.json"

  # a good read: each repo red on its own row
  "$REPO_ROOT/.local/bin/fleet-sessions" tick
  [ "$(jq -r '[.main[].reason | select(endswith(" red: Tests (no green in window)"))] | length' "$doc")" = 3 ]
  cp "$FLEET_SHEPHERD_DIR/watch.state" "$SANDBOX/state.ok"
  : > "$FLEET_SHEPHERD_DIR/watch.log"

  # rate limited: one row, its reset in local time, nothing per repo
  reset="$(date -u -d '+20 min' +%FT%TZ)"
  echo "ledger down: GitHub API rate limit hit, resets $reset" > "$LEDGER_DIR/DOWN"
  run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  [ "$(jq -r '.main | length' "$doc")" = 1 ]
  [ "$(jq -r '.main[0].id' "$doc")" = main-run-ledger ]
  [ "$(jq -r '.main[0].fact' "$doc")" = "NIGHTLY CI run ledger unreadable: GitHub API rate limit hit, resets $(date -d "$reset" +%H:%M)" ]
  [ "$(jq -r '.main[0].reason' "$doc")" = "CI run ledger unreadable: GitHub API rate limit hit, resets $(date -d "$reset" +%H:%M) (main CI of origin1, origin2, origin3 waits on it)" ]
  [ "$(jq -r '.main[0].wait_until' "$doc")" = "$(( $(date -d "$reset" +%s) + 15 * 60 ))" ]
  [ "$(jq -r '[.main[].reason | select(test("CI unreadable"))] | length' "$doc")" = 0 ]
  [ "$(jq -c '[.unreadable[] | select(startswith("run ledger"))]' "$doc")" = '["run ledger: GitHub API rate limit hit, resets '"$reset"'"]' ]
  # each repo's session rows keep their last cells: the tick logs no blink for them
  cmp "$SANDBOX/state.ok" "$FLEET_SHEPHERD_DIR/watch.state"
  [ ! -s "$FLEET_SHEPHERD_DIR/watch.log" ]

  # negative control: one repo stale for its own reason is still its own CI unreadable row
  rm "$LEDGER_DIR/DOWN"; touch "$LEDGER_DIR/FAIL"
  FLEET_STATE_FILE="$SANDBOX/state.json" run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  [ "$(jq -r '[.main[].reason | select(endswith("main CI unreadable (the run ledger has no fresh sync of it)"))] | length' "$SANDBOX/state.json")" = 3 ]
  [ "$(jq -r '[.main[] | select(.id == "main-run-ledger")] | length' "$SANDBOX/state.json")" = 0 ]
}

@test "end to end: Checks green does not make a PR green while its dispatched gate is queued or red (ar-191)" {
  landed_fixture
  local oid old; oid="$(git -C "$SANDBOX/wt" rev-parse HEAD)" old="$(git -C "$SANDBOX/wt" rev-parse HEAD~1)"
  export FLEET_MAIN_TTL=0
  ledger feat/x "[$(gate 'Tests (affected)' queued - "$oid" 5)]"
  open_pr PASS
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI running' ]

  # a red gate newer than a green one is red; an older green does not hide it
  ledger feat/x "[$(gate 'Tests (affected)' completed success "$old" 1),$(gate 'Tests (affected)' completed failure "$oid" 5)]"
  open_pr PASS
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI red' ]

  # a workflow is its file, not its run title (ar-1094): a newer green 'Tests (all)' of the same
  # Tests.yml supersedes an older red 'Tests (affected)'; a red in another gate file still counts
  ledger feat/x "[$(gate 'Tests (affected)' completed failure "$oid" 1),$(gate 'Tests (all)' completed success "$oid" 5)]"
  open_pr PASS
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 green, not merged' ]
  ledger feat/x "[$(gate 'Tests (affected)' completed failure "$oid" 1),$(gate 'Tests (all)' in_progress - "$oid" 5)]"
  open_pr PASS
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI running' ]
  ledger feat/x "[$(gate 'Multi (affected)' completed failure "$oid" 1),$(gate 'Tests (all)' completed success "$oid" 5)]"
  open_pr PASS
  FLEET_GATE_WORKFLOWS='^(Tests|Multi)( |$)' run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI red' ]

  # a cancelled run decides nothing, a pull_request run is the rollup's, and a run on a commit the
  # head does not hold (a reused slot branch's old PR) is not this PR's gate
  ledger feat/x "[$(gate 'Tests (affected)' completed success "$oid" 1),$(gate 'Tests (affected)' completed cancelled "$oid" 3),$(gate Checks completed failure "$oid" 4 pull_request),$(gate Shots completed failure 0000000000000000000000000000000000000000 5)]"
  open_pr PASS
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 green, not merged' ]

  # an older green alone adds nothing: whether it still covers the head is Checks' call
  ledger feat/x "[$(gate 'Tests (affected)' completed success "$old" 1)]"
  open_pr NONE
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .ci <<<"$output")" = PASS ]

  # only a gate workflow counts, and a stale run decides nothing, as in src/streaks.rs
  ledger feat/x "[$(gate 'Multi (named)' completed failure "$oid" 4),$(gate 'Tests (affected)' completed stale "$oid" 5)]"
  open_pr PASS
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 green, not merged' ]
  FLEET_GATE_WORKFLOWS='^(Tests|Multi)( |$)' run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI red' ]

  # a rollup still running stays running, whatever the gate says
  ledger feat/x "[$(gate 'Tests (affected)' completed failure "$oid" 5)]"
  open_pr PENDING
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI running' ]
}

@test "end to end: a red gate line is CI running while a gate on its head runs, red once it finished (ar-82)" {
  # 2026-11-03 agent-54 #1692 read STALLED CI red: Checks ends with the Merge gate line step,
  # red until the pool gate run it waits on finishes.
  landed_fixture
  local oid old; oid="$(git -C "$SANDBOX/wt" rev-parse HEAD)" old="$(git -C "$SANDBOX/wt" rev-parse HEAD~1)"
  export FLEET_MAIN_TTL=0 MAIN_CACHE="$SANDBOX/cache"
  job 77 'Harness tests:success' 'Merge gate line:failure'
  ledger feat/x "[$(gate 'Tests (affected)' in_progress - "$oid" 5)]"; open_pr FAIL 77
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI running' ]

  # negative controls: the gate finished (green or red), there is no gate run, or the one running
  # is on an older commit, so the head has none
  for runs in "$(gate 'Tests (affected)' completed success "$oid" 5)" "$(gate 'Tests (affected)' completed failure "$oid" 5)" \
              '' "$(gate 'Tests (affected)' in_progress - "$old" 5)"; do
    ledger feat/x "[$runs]"; open_pr FAIL 77
    run "$REPO_ROOT/.local/bin/fleet-sessions" --json
    [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI red' ]
  done
  # and a real red: another step failed, the job was cancelled, another check is red, or the
  # step knob is off
  ledger feat/x "[$(gate 'Tests (affected)' in_progress - "$oid" 5)]"; open_pr FAIL 77
  job 78 'Docs within their budgets:failure' 'Merge gate line:failure'
  job 79 'Harness tests:cancelled' 'Merge gate line:skipped'
  for id in 78 79; do
    ledger feat/x "[$(gate 'Tests (affected)' in_progress - "$oid" 5)]"; open_pr FAIL "$id"
    run "$REPO_ROOT/.local/bin/fleet-sessions" --json
    [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI red' ]
  done
  ledger feat/x "[$(gate 'Tests (affected)' in_progress - "$oid" 5)]"; open_pr FAIL 77,-
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI red' ]
  ledger feat/x "[$(gate 'Tests (affected)' in_progress - "$oid" 5)]"; open_pr FAIL 77
  FLEET_GATE_LINE_STEPS='' run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI red' ]
}

@test "end to end: a gate red the ledger stamped setup_only decides nothing, and a red job of such a run is gate-line only (ar-8346)" {
  landed_fixture
  local oid; oid="$(git -C "$SANDBOX/wt" rev-parse HEAD)"
  export FLEET_MAIN_TTL=0 MAIN_CACHE="$SANDBOX/cache"
  su() { jq -c '. + {setupOnly: true}'; }
  # gate_ci: a red dispatched gate that failed only in setup is not CI red, as src/streaks.rs passes over it
  ledger feat/x "[$(gate 'Tests (affected)' completed failure "$oid" 5 | su)]"
  open_pr PASS
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 green, not merged' ]
  # it does not hide an older real red of its workflow's file: that one decides
  ledger feat/x "[$(gate 'Tests (affected)' completed failure "$oid" 1),$(gate 'Tests (affected)' completed failure "$oid" 5 | su)]"
  open_pr PASS
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI red' ]
  # NEGATIVE CONTROL: the same red not stamped is CI red
  ledger feat/x "[$(gate 'Tests (affected)' completed failure "$oid" 5)]"
  open_pr PASS
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI red' ]

  # gate_line_only: run 1 is the PR's Checks run, red in a checkout step only, while the gate (run 2) runs on the head
  job 90 'Run actions/checkout@v4:failure' 'Harness tests:skipped'
  jq '. + {conclusion: "failure", run_id: 1}' "$SANDBOX/job_90.json" > "$SANDBOX/j" && mv "$SANDBOX/j" "$SANDBOX/job_90.json"
  ledger feat/x "[$(gate Checks completed failure "$oid" 4 pull_request | su),$(gate 'Tests (affected)' in_progress - "$oid" 5)]"; open_pr FAIL 90
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI running' ]
  # NEGATIVE CONTROLS: the run not stamped, a cancelled job of the stamped run, or the ledger naming another run
  ledger feat/x "[$(gate Checks completed failure "$oid" 4 pull_request),$(gate 'Tests (affected)' in_progress - "$oid" 5)]"; open_pr FAIL 90
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI red' ]
  ledger feat/x "[$(gate Checks completed failure "$oid" 4 pull_request | su),$(gate 'Tests (affected)' in_progress - "$oid" 5)]"; open_pr FAIL 91
  job 91 'Run actions/checkout@v4:cancelled'
  jq '. + {conclusion: "cancelled", run_id: 1}' "$SANDBOX/job_91.json" > "$SANDBOX/j" && mv "$SANDBOX/j" "$SANDBOX/job_91.json"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI red' ]
  ledger feat/x "[$(gate Checks completed failure "$oid" 4 pull_request),$(gate 'Tests (affected)' in_progress - "$oid" 5),$(gate Shots completed failure "$oid" 6 | su)]"; open_pr FAIL 90
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI red' ]
  # a re-run is its own attempt: attempt 1 failed in setup, the job being read is attempt 2's
  ledger feat/x "[$(gate Checks completed failure "$oid" 4 pull_request | su | jq -c '. + {id: 1, attempt: 1}'),$(gate 'Tests (affected)' in_progress - "$oid" 5 | jq -c '. + {id: 2}')]"; open_pr FAIL 90
  jq '. + {run_attempt: 2}' "$SANDBOX/job_90.json" > "$SANDBOX/j" && mv "$SANDBOX/j" "$SANDBOX/job_90.json"
  rm -rf "$SANDBOX/cache"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI red' ]
  ledger feat/x "[$(gate Checks completed failure "$oid" 4 pull_request | su | jq -c '. + {id: 1, attempt: 2}'),$(gate 'Tests (affected)' in_progress - "$oid" 5 | jq -c '. + {id: 2}')]"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI running' ]
}

@test "end to end: a red gate line is CI running while its item is after: an open item, red once that item is done (ar-4314)" {
  # 2026-11-21 unity-core-playground #3076 and #3083 read STALLED CI red: each item was after: an open
  # item, held before a gate was dispatched, and Checks' Merge gate line stayed red.
  landed_fixture
  local oid; oid="$(git -C "$SANDBOX/wt" rev-parse HEAD)"
  export FLEET_MAIN_TTL=0 MAIN_CACHE="$SANDBOX/cache"
  job 77 'Harness tests:success' 'Merge gate line:failure'
  ledger feat/x '[]'; open_pr FAIL 77
  chained_item review dep-item
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI running' ]

  # negative controls: the dependency is done, a gate already red on the head, another step is red, no after:
  rm -r "$HOME/.agent/queue/review"; chained_item done dep-item
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI red' ]
  rm -r "$HOME/.agent/queue/done"; chained_item review dep-item
  ledger feat/x "[$(gate 'Tests (affected)' completed failure "$oid" 5)]"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI red' ]
  job 78 'Docs within their budgets:failure' 'Merge gate line:failure'
  ledger feat/x '[]'; open_pr FAIL 78
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI red' ]
  # a queued dependency holds it too: a live after: holds until it closes ok (ar-4420)
  rm -r "$HOME/.agent/queue/review" "$HOME/.agent/queue/running"; chained_item queued dep-item
  ledger feat/x '[]'; open_pr FAIL 77
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI running' ]
  # a dependency that is the session's own item waits on nobody else
  rm -r "$HOME/.agent/queue/queued"; chained_item running dep-item
  sed -i 's/^session: lab:s2$/session: lab:s1/' "$HOME/.agent/queue/running/20261103-090000-dep-item.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI red' ]
  rm -rf "$HOME/.agent/queue/review" "$HOME/.agent/queue/running"; queue_item running lab:s1
  ledger feat/x '[]'; open_pr FAIL 77
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI red' ]
}

@test "end to end: a green PR whose item is after: an open prereq is WORKING waiting on it, not STALLED green-not-merged (ar-4420)" {
  landed_fixture
  export FLEET_MAIN_TTL=0 MAIN_CACHE="$SANDBOX/cache"
  ledger feat/x '[]'; open_pr PASS
  chained_item review dep-item
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = WORKING ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 waiting on after: dep-item' ]
  jq -e '.blockers | index("PR #9 open, waiting on after: dep-item")' <<<"$output" >/dev/null
  [ "$(jq -r .landing_queue <<<"$output")" = null ]

  # a queued after: prereq holds it too
  rm -r "$HOME/.agent/queue/review"; chained_item queued dep-item
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = WORKING ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 waiting on after: dep-item' ]

  # negative controls: prereq is done, prereq is the session's own item, or no after:
  rm -r "$HOME/.agent/queue/queued"; chained_item done dep-item
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 green, not merged' ]
  rm -r "$HOME/.agent/queue/done"; chained_item running dep-item
  sed -i 's/^session: lab:s2$/session: lab:s1/' "$HOME/.agent/queue/running/20261103-090000-dep-item.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 green, not merged' ]
  rm -rf "$HOME/.agent/queue/running"; queue_item running lab:s1
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 green, not merged' ]
}

# validated_item <author state> <validate slug> <validate item state> [<verdict> <verdict head>]: session s1's item
# fix-wave-save naming its validate item, and that item, as agent-land's validate_gate leaves them (ar-5286).
validated_item() {
  local d="$HOME/.agent/queue/$3" v=""
  rm -rf "$HOME/.agent/queue"; mkdir -p "$HOME/.agent/queue/$1"
  [ "$3" = done ] && d="$d/$(date +%F)"; mkdir -p "$d"
  [ -z "${4:-}" ] || v="verdict: $4\nverdict_head: $5\nfinished: $(date -u +%FT%TZ)\n"
  printf 'slug: fix-wave-save\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-03T10:00:00Z\nsession: lab:s1\nvalidate: %s\n---\nfix wave save\n' \
    "$2" > "$HOME/.agent/queue/$1/20261103-100000-fix-wave-save.md"
  printf "slug: %s\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-03T11:00:00Z\nsession: lab:s2\n${v}---\ncheck(validate): fix-wave-save\n" \
    "$2" > "$d/20261103-110000-$2.md"
}

@test "end to end: a green PR is landable only on its validate verdict: pending waits, a fail on its head is DONE (ar-5286)" {
  # 2026-11-24 #3435 read STALLED green, not merged after validate-ar-5194-3edd08df failed it, and the shepherd
  # nudged agent-13 to land a PR agent-land refuses.
  landed_fixture
  local oid other=0123456789abcdef0123456789abcdef01234567; oid="$(git -C "$SANDBOX/wt" rev-parse HEAD)"
  export FLEET_MAIN_TTL=0 MAIN_CACHE="$SANDBOX/cache"
  ledger feat/x '[]'; open_pr PASS
  validated_item running "validate-fix-wave-save-${oid:0:8}" queued
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = WORKING ]
  [ "$(jq -r .reason <<<"$output")" = "PR #9 waiting on validate-fix-wave-save-${oid:0:8}, a second agent's review" ]

  # the validate session failed this head: agent-land sent the item back to the queue, so nothing here lands
  validated_item queued "validate-fix-wave-save-${oid:0:8}" done fail "$oid"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  [ "$(jq -r .reason <<<"$output")" = "PR #9 failed validation (validate-fix-wave-save-${oid:0:8}), its item went back to the queue with the findings" ]
  [ "$(jq -r .finished <<<"$output")" = true ]
  [ "$(jq -r '.blockers | length' <<<"$output")" = 0 ]

  # negative controls: a pass, a fail on another head, a live validate item filed for another head
  validated_item running "validate-fix-wave-save-${oid:0:8}" done pass "$oid"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 green, not merged' ]
  validated_item running "validate-fix-wave-save-${other:0:8}" done fail "$other"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 green, not merged' ]
  validated_item running "validate-fix-wave-save-${other:0:8}" running
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 green, not merged' ]

  # a head that only merged main in since the verdict still carries it (agent-land's covers: catch_up merges first)
  git clone -q -b main "$SANDBOX/origin.git" "$SANDBOX/other" 2>/dev/null; main_change theirs
  git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t merge -q --no-edit origin/main
  open_pr PASS
  validated_item queued "validate-fix-wave-save-${oid:0:8}" done fail "$oid"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  validated_item running "validate-fix-wave-save-${oid:0:8}" running
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = "PR #9 waiting on validate-fix-wave-save-${oid:0:8}, a second agent's review" ]
  # negative control: a commit of its own after the verdict is a new head the verdict never read
  git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t commit -q --allow-empty -m more
  open_pr PASS
  validated_item queued "validate-fix-wave-save-${oid:0:8}" done fail "$oid"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 green, not merged' ]
  # a merge with a line of its own (a conflict resolved, an edit) is the author's code, so the fail no longer holds:
  # agent-land's clean_merges files a new validate item for it (2026-12-15 #5896)
  git -C "$SANDBOX/wt" reset -q --hard HEAD~1; main_change again
  git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t merge -q --no-commit origin/main
  echo own > "$SANDBOX/wt/b.txt"; git -C "$SANDBOX/wt" add b.txt
  git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t commit -q --no-edit
  open_pr PASS
  validated_item queued "validate-fix-wave-save-${oid:0:8}" done fail "$oid"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 green, not merged' ]
}

@test "end to end: a PR riding an open landing train is WORKING waiting on the train, not CI red (ar-2160)" {
  # 2026-11-13 agent-7 #2415, agent-28 #2417 and agent-31 #2444 read STALLED CI red and were nudged:
  # each rode train #2467 (train.py), whose PlayMode shard sat queued on a full unity pool, and each
  # one's own Checks was red only because the landing slot turned it away.
  landed_fixture
  local g=(git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t) oid tip
  oid="$("${g[@]}" rev-parse HEAD)"
  "${g[@]}" checkout -q -b train/20261113T101500Z-a1b2 origin/main
  "${g[@]}" merge -q --no-ff -m '#2415' feat/x
  tip="$("${g[@]}" rev-parse HEAD)"
  "${g[@]}" checkout -q feat/x
  # store <train state> <train branch> <title> [<member ci>]: the member PR and its train, newest first
  store() {
    printf '%s\t2467\t%s\tPENDING\t%s\t-\t\t%s\n' "$2" "$1" "$tip" "$3" > "$LEDGER_DIR/prs.tsv"
    printf 'feat/x\t2415\tOPEN\t%s\t%s\t-\n' "${4:-FAIL}" "$oid" >> "$LEDGER_DIR/prs.tsv"
  }
  local title='chore(train): land #2415, #2417, #2444'
  store OPEN train/20261113T101500Z-a1b2 "$title"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = WORKING ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #2415 waiting on train #2467' ]
  jq -e '.blockers | index("PR #2415 open, waiting on train #2467")' <<<"$output" >/dev/null
  # a member whose own gate is green waits on the train too, not on a lander
  store OPEN train/20261113T101500Z-a1b2 "$title" PASS
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #2415 waiting on train #2467' ]

  # negative controls: the train does not name it (#24150 is not #2415), it closed, its branch is
  # not a train's, the knob is off, or the session pushed past the head the train holds
  for t in 'OPEN train/20261113T101500Z-a1b2 chore(train): land #24150, #2417' "CLOSED train/20261113T101500Z-a1b2 $title" \
           "OPEN feat/y $title"; do
    read -r st br ti <<<"$t"; store "$st" "$br" "$ti"
    run "$REPO_ROOT/.local/bin/fleet-sessions" --json
    [ "$(jq -r .reason <<<"$output")" = 'PR #2415 CI red' ]
  done
  store OPEN train/20261113T101500Z-a1b2 "$title"
  FLEET_TRAIN_BRANCH='' run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #2415 CI red' ]
  "${g[@]}" commit -q --allow-empty -m fix
  oid="$("${g[@]}" rev-parse HEAD)"; store OPEN train/20261113T101500Z-a1b2 "$title"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #2415 CI red' ]
}

@test "end to end: a train nobody lands is STALLED once the session's own gate exited, WORKING while anything lands it (ar-5089)" {
  # 2026-11-24 agent-8 #3214 read WORKING idle 120m on train #3222: the train sat green with no lander from 02:21Z
  # to 04:47Z, and every member's gate-and-land had exited ("run this again").
  landed_fixture
  export FLEET_TRAIN_DRIVERS="$SANDBOX/gate-line"
  local g=(git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t) oid tip driver gate lander ci d
  oid="$("${g[@]}" rev-parse HEAD)"
  "${g[@]}" checkout -q -b train/20261124T022100Z-c3d4 origin/main
  "${g[@]}" merge -q --no-ff -m '#3214' feat/x
  tip="$("${g[@]}" rev-parse HEAD)"
  "${g[@]}" checkout -q feat/x
  # store <train ci>: the member PR (its own Checks red, the slot turned it away) and its open train
  store() {
    printf 'train/20261124T022100Z-c3d4\t3222\tOPEN\t%s\t%s\t-\t\tchore(train): land #3214, #3212\n' "$1" "$tip" > "$LEDGER_DIR/prs.tsv"
    printf 'feat/x\t3214\tOPEN\tFAIL\t%s\t-\n' "$oid" >> "$LEDGER_DIR/prs.tsv"
  }
  store PASS
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #3214 rides train #3222 with nobody landing it: run its gate again' ]
  jq -e '.blockers | index("PR #3214 open, train #3222 has nobody landing it")' <<<"$output" >/dev/null

  # the train's gate is not finished: its own CI pending, never started (billing) or not reported yet
  for ci in PENDING NOSTART -; do
    store "$ci"
    run "$REPO_ROOT/.local/bin/fleet-sessions" --json
    [ "$(jq -r .reason <<<"$output")" = 'PR #3214 waiting on train #3222' ]
  done
  # a red train nobody lands is the member's too: train.py ejects it, and it rides alone
  store FAIL
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]

  # started <pid> <text>: the background process <pid> runs <text>, a bounded spin (no event says exec is done)
  started() { local i; for ((i = 0; i < 200000; i++)); do grep -qaF "$2" "/proc/$1/cmdline" 2>/dev/null && return 0; done; return 1; }
  # train.py land's recorded lander is alive; a dead, unreadable or recycled (not a train.py) one lands nothing
  store PASS
  mkdir -p "$FLEET_TRAIN_DRIVERS" "$SANDBOX/lander"
  printf 'sleep 60\n' > "$SANDBOX/lander/train.py"
  (cd "$SANDBOX/lander" && exec -a x bash train.py land 3222) >/dev/null 2>&1 3>&- &
  lander=$!; LIVE_PIDS="$lander"   # teardown kills it, pass or fail
  started "$lander" train.py
  driver="$FLEET_TRAIN_DRIVERS/driver-$(printf %s "$SANDBOX/origin.git" | sha1sum | cut -c1-10)-3222"
  [ "$(git -C "$SANDBOX/wt" config remote.origin.url)" = "$SANDBOX/origin.git" ]
  echo "$lander" > "$driver"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #3214 waiting on train #3222' ]
  for d in 999999999 junk "$$"; do
    echo "$d" > "$driver"
    run "$REPO_ROOT/.local/bin/fleet-sessions" --json
    [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  done
  # another repo's driver for the same train number is not this train's lander
  rm "$driver"; echo "$lander" > "$FLEET_TRAIN_DRIVERS/driver-0000000000-3222"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]

  # the session's own queue gate still runs (gate-and-land.sh waiting its turn)
  mkdir -p "$SANDBOX/wt/scripts/test"
  printf 'sleep 60\n' > "$SANDBOX/wt/scripts/test/gate-and-land.sh"
  (cd "$SANDBOX/wt" && exec -a x bash scripts/test/gate-and-land.sh) >/dev/null 2>&1 3>&- &
  gate=$!; LIVE_PIDS="$lander $gate"
  started "$gate" gate-and-land.sh
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = WORKING ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #3214 waiting on train #3222' ]
}

@test "end to end: a member PR a landing train closed reads landed through its done item's merged PR (ar-1324)" {
  # 2026-11-10 ucp-342: train #2178 merged #2166's commits and closed it; agent-land recorded #2178 on the
  # item, but the transcript named only #2166, so the session read STALLED closed without merging.
  landed_fixture
  panel "$SANDBOX/wt"
  local oid d="$HOME/.agent/queue/done/$(date +%F)"
  oid="$(git -C "$SANDBOX/wt" rev-parse HEAD)"
  printf 'feat/x\t2166\tCLOSED\tFAIL\t%s\n' "$oid" > "$LEDGER_DIR/prs.tsv"
  # done_item <status> <merged> [<pr>] [<sessions>]: the item this session (sid-9) worked, done with the train PR recorded
  done_item() {
    mkdir -p "$d"
    printf 'slug: ucp-342\nproject: shape-city\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-08T02:51:57Z\nsessions: %s\npr: %s\nmerged: %s\nstatus: %s\noutcome: %s\nfinished: %s\n---\nskater\n' \
      "${4:-sid-9}" "${3:-o/r#2178}" "$2" "$1" "$(if [ "$1" = ok ]; then echo landed; else echo "$1"; fi)" "$(date -u +%FT%TZ)" > "$d/20261108-025157-ucp-342.md"
  }
  local sha=4594309f2ba9124d2548aa0dd142217711275404
  done_item ok "$sha"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  [[ "$(jq -r .reason <<<"$output")" == 'PR #2166 closed, its PRs #2178 merged'* ]]
  [ "$(jq -r .finished <<<"$output")" = true ]
  [ "$(jq -r '.blockers | length' <<<"$output")" = 0 ]
  # an item that landed two PRs (pr: and merged: in step) names both
  done_item ok "$sha $sha" 'o/r#2178 o/p#759'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [[ "$(jq -r .reason <<<"$output")" == 'PR #2166 closed, its PRs #2178,#759 merged'* ]]

  # negative controls: an item that did not land (cancelled, nothing merged), a merged: shorter than
  # pr: (which PR lacks its merge is unknown), a transcript that names an open PR, or one still running here
  for args in "cancelled|" "ok|$sha|o/r#2178 o/p#759"; do
    IFS='|' read -r st m p <<<"$args"; done_item "$st" "$m" "$p"
    run "$REPO_ROOT/.local/bin/fleet-sessions" --json
    [ "$(jq -r .reason <<<"$output")" = 'PR #2166 closed without merging' ]
    [ "$(jq -r .finished <<<"$output")" = false ]
  done
  done_item ok "$sha"; pr_transcript "$SANDBOX/t.jsonl"; seed_pr_store
  printf -- '-\t9\tCLOSED\tPASS\t-\t-\n' > "$LEDGER_DIR/prs_o_two.tsv"
  PANEL_TRANSCRIPT="$SANDBOX/t.jsonl" panel "$SANDBOX/wt"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  # (the transcript does not name #2166, so pr_made_here drops it; the open o/one#7 keeps #2178 out and stays unlanded)
  [ "$(jq -r .reason <<<"$output")" = 'PR o/one#7 open, CI unknown, not merged' ]
  [ "$(jq -r .finished <<<"$output")" = false ]
  panel "$SANDBOX/wt"
  rm -r "$d"; mkdir -p "$HOME/.agent/queue/running"
  printf 'slug: ucp-342\nproject: shape-city\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-08T02:51:57Z\nsessions: sid-9\npr: o/r#2178\n---\nskater\n' \
    > "$HOME/.agent/queue/running/20261108-025157-ucp-342.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #2166 closed without merging' ]
}

@test "end to end: a green PR in GitHub's merge queue is WORKING waiting on it, not STALLED green, not merged (ar-9157)" {
  # 2026-12-11 #5635 and #5632 sat in the dotfiles merge queue reading STALLED green, not merged, and drew nudges.
  landed_fixture
  local oid
  oid="$(git -C "$SANDBOX/wt" rev-parse HEAD)"
  # store <ci> <mq>: the session's PR #9, in the merge queue when <mq> is set
  store() { printf 'feat/x\t9\tOPEN\t%s\t%s\t-\t\tmine\t\t\t%s\n' "$1" "$oid" "${2:-}" > "$LEDGER_DIR/prs.tsv"; }
  gh_script 'exit 1'
  store PASS queued
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = WORKING ]
  [ "$(jq -r .reason <<<"$output")" = "PR #9 waiting on GitHub's merge queue" ]
  # not the label landing queue: no depth on the row
  [ "$(jq -c .landing_queue <<<"$output")" = null ]
  # negative control: the same green PR out of the queue is STALLED
  store PASS
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 green, not merged' ]
  # a red PR in the queue (its merge_group run failed and GitHub dropped it late) still reads red
  store FAIL queued
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI red' ]
}

@test "end to end: a PR in the landing queue is WORKING waiting on the landing queue, not CI red or green-not-merged (ar-1285)" {
  # 2026-11-10 agent-2 #2149, 4th of 9 in the unity-core-playground landing queue, read STALLED CI red: its red
  # Checks was the landing slot refusing it, and gate-line.py had labelled it landing-queue.
  landed_fixture
  local oid
  oid="$(git -C "$SANDBOX/wt" rev-parse HEAD)"
  # store <ci> <labels> [<other PR's labels>] [<red job ids>]: the session's PR, and #21490 of another branch and head.
  # Its red job 78 failed only in the Merge gate line step (the slot refusing it), job 79 in a build step too.
  store() {
    printf 'feat/y\t21490\tOPEN\tFAIL\t1111111111111111111111111111111111111111\t-\t\tother\t%s\n' "${3:-}" > "$LEDGER_DIR/prs.tsv"
    printf 'feat/x\t2149\tOPEN\t%s\t%s\t%s\t\tmine\t%s\n' "$1" "$oid" "${4:-78}" "$2" >> "$LEDGER_DIR/prs.tsv"
  }
  job 78 'Docs within their budgets:success' 'Merge gate line:failure'
  job 79 'Build:failure' 'Merge gate line:failure'
  gh_script <<GH
case "\$1 \${2:-}" in "api "*/actions/jobs/*) jq -r "\${@: -1}" "$SANDBOX/job_\${2##*/}.json"; exit ;; esac
exit 1
GH
  store FAIL landing-queue
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = WORKING ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #2149 waiting on the landing queue' ]
  jq -e '.blockers | index("PR #2149 open, waiting on the landing queue")' <<<"$output" >/dev/null
  # the row carries its repo's landing-queue depth, and no wait minutes with no live gate (ar-2525)
  [ "$(jq -c '[.landing_queue, .wait_min]' <<<"$output")" = '[1,null]' ]
  # a gate-and-land.sh running in its worktree gives the wait its minutes while the PR is held, whatever the
  # transcript's open job reads (ar-3486: agent-27 #2900 behind #2539 read overdue with wait_min null)
  mkdir -p "$SANDBOX/wt/scripts/test"
  printf 'sleep 60\n' > "$SANDBOX/wt/scripts/test/gate-and-land.sh"
  (cd "$SANDBOX/wt" && exec -a x bash scripts/test/gate-and-land.sh) >/dev/null 2>&1 3>&- &
  LIVE_PIDS="$!"
  # the process is the event: wait until /proc shows its exec, bounded so a failed start fails the test
  timeout 20 bash -c 'until grep -q gate-and-land.sh "/proc/$1/cmdline" 2>/dev/null; do :; done' _ "$LIVE_PIDS" || fail "gate stand-in never started"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -c '[.landing_queue, (.wait_min | type)]' <<<"$output")" = '[1,"number"]' ]
  pkill -P "$LIVE_PIDS" || true; kill "$LIVE_PIDS" 2>/dev/null || true; wait "$LIVE_PIDS" 2>/dev/null || true; LIVE_PIDS=""   # its sleep child too
  # one label among others counts, and a green PR waits its landing turn too
  store PASS 'rides-alone,landing-queue' landing-queue
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #2149 waiting on the landing queue' ]
  [ "$(jq -r .landing_queue <<<"$output")" = 2 ]

  # negative controls: a red of its own past the refusal, no label, another label, only another PR (#21490 is
  # not #2149) queued, or the knob off
  store FAIL landing-queue '' 79
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #2149 CI red' ]
  [ "$(jq -r .landing_queue <<<"$output")" = null ]
  store FAIL ''
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #2149 CI red' ]
  store FAIL landing-slot-x
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #2149 CI red' ]
  store FAIL '' landing-queue
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #2149 CI red' ]
  store FAIL landing-queue
  FLEET_QUEUE_LABEL='' run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #2149 CI red' ]
}

@test "end to end: a PR the slot holder refused is WORKING waiting on that holder, not CI red (ar-3596)" {
  # 2026-11-19 agent-23 ucp#2913 read STALLED CI red: its only red was the Merge gate line, the landing slot that
  # train #2918 held refusing it, with no gate of its own running and no landing-queue label.
  landed_fixture
  local oid
  oid="$(git -C "$SANDBOX/wt" rev-parse HEAD)"
  # store <labels of #2918> [<red job ids of #2913>]: the slot holder, and the session's PR with no label.
  store() {
    printf 'train/x\t2918\tOPEN\tPENDING\t1111111111111111111111111111111111111111\t-\t\ttrain\t%s\n' "$1" > "$LEDGER_DIR/prs.tsv"
    printf 'feat/x\t2913\tOPEN\tFAIL\t%s\t%s\t\tmine\t\n' "$oid" "${2:-78}" >> "$LEDGER_DIR/prs.tsv"
  }
  # note <job id> <message>: the job's check-run annotation
  note() { jq -n --arg m "$2" '[{message: $m}]' > "$SANDBOX/notes_$1.json"; }
  job 78 'Docs within their budgets:success' 'Merge gate line:failure'
  job 79 'Build:failure' 'Merge gate line:failure'
  job 80 'Merge gate line:failure'
  note 78 'landing slot: #2918 holds main until 08:10, and landing this would void its gate (PlayMode).'
  note 79 'landing slot: #2918 holds main until 08:10, and landing this would void its gate (PlayMode).'
  note 80 'no CI gate green: line in the PR body'
  gh_script <<GH
case "\$1 \${2:-}" in
  "api "*/actions/jobs/*) jq -r "\${@: -1}" "$SANDBOX/job_\${2##*/}.json"; exit ;;
  "api "*/check-runs/*/annotations) id="\${2%/annotations}"; jq -r "\${@: -1}" "$SANDBOX/notes_\${id##*/}.json"; exit ;;
esac
exit 1
GH
  mkdir -p "$HOME/.agent/queue/running"
  printf 'slug: ucp-2900\nproject: unity-core-playground\nmode: oneshot\npriority: high\nfrom: board:unity-core-playground:ucp-2900\nagent: claude\nqueued: 2026-11-19T02:51:57Z\nsessions: sid-9\n---\nx\n' \
    > "$HOME/.agent/queue/running/20261119-025157-ucp-2900.md"
  jq -n '{rows: [{project: "unity-core-playground", id: "ucp-2901", state: "open", priority: "high", tags: ["after/ucp-2900"]}], done: []}' \
    > "$NOTES_FIXTURE/board.json"
  store landing-slot
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = WORKING ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #2913 waiting on slot holder #2918' ]
  [ "$(jq -r .ci <<<"$output")" = PENDING ]
  # the rows it keeps waiting see where it stands (ar-3761)
  [ "$(jq -c .critical <<<"$output")" = '{"rows":["ucp-2901 #high"],"place":"behind the slot holder #2918","item_priority":"high"}' ]
  # a gate running on its head is CI running, whatever the refusal said
  ledger feat/x "[$(gate 'Tests (affected)' in_progress - "$oid" 5)]"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #2913 CI running' ]
  ledger feat/x '[]'
  # an annotation not yet readable is read again on the next pass, not kept empty for good
  job 81 'Merge gate line:failure'; jq -n '[]' > "$SANDBOX/notes_81.json"
  store landing-slot 81
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #2913 CI red' ]
  note 81 'landing slot: #2918 holds main until 08:10, and landing this would void its gate (PlayMode).'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #2913 waiting on slot holder #2918' ]

  # negative controls: the holder let the slot go, a red of its own past the refusal, a gate line red for another
  # reason, a red with no job, or the knob off
  store ''
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #2913 CI red' ]
  for red in 79 80 78,80 78,-; do
    store landing-slot "$red"
    run "$REPO_ROOT/.local/bin/fleet-sessions" --json
    [ "$(jq -r .reason <<<"$output")" = 'PR #2913 CI red' ] || fail "red $red: $(jq -r .reason <<<"$output")"
  done
  store landing-slot
  FLEET_SLOT_LABEL='' run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #2913 CI red' ]
}

@test "end to end: a PR held by the landing slot names the #high rows gated after its row and its place (ar-3761)" {
  # 2026-11-19: P1 #2935 sat in the unity-core-playground landing queue reading WORKING while ucp-2712, a #high row
  # gated #after/ on P1's row, waited 5h; nothing joined the row to the held PR.
  landed_fixture
  local oid
  oid="$(git -C "$SANDBOX/wt" rev-parse HEAD)"
  # store <labels of #2149> [<labels of #2140>] [<labels of #2160>] [<Item: slugs of #2149>]: the session's PR and two others queued beside it.
  store() {
    printf 'feat/y\t2160\tOPEN\tPASS\t1111111111111111111111111111111111111111\t-\t\tother\t%s\n' "${3:-landing-queue}" > "$LEDGER_DIR/prs.tsv"
    printf 'feat/x\t2149\tOPEN\tPASS\t%s\t-\t\tmine\t%s\t%s\n' "$oid" "$1" "${4:-}" >> "$LEDGER_DIR/prs.tsv"
    printf 'feat/z\t2140\tOPEN\tPASS\t2222222222222222222222222222222222222222\t-\t\tolder\t%s\n' "${2:-landing-queue}" >> "$LEDGER_DIR/prs.tsv"
  }
  mkdir -p "$HOME/.agent/queue/running"
  printf 'slug: ucp-2709-p1\nproject: unity-core-playground\nmode: oneshot\npriority: high\nfrom: board:unity-core-playground:ucp-2709\nagent: claude\nqueued: 2026-11-19T02:51:57Z\nsessions: sid-9\n---\nP1\n' \
    > "$HOME/.agent/queue/running/20261119-025157-ucp-2709-p1.md"
  # board <priority of ucp-2712>: ucp-2712 and an urgent ucp-2713 gated after ucp-2709; ucp-2714 #high after another row
  board() {
    jq -n --arg p "$1" '{rows: [
      {project: "unity-core-playground", id: "ucp-2712", state: "open", priority: $p, tags: ["after/ucp-2709"]},
      {project: "unity-core-playground", id: "ucp-2713", state: "open", priority: "urgent", tags: ["of/ucp-1", "after/ucp-2709"]},
      {project: "unity-core-playground", id: "ucp-2714", state: "open", priority: "high", tags: ["after/ucp-2700"]},
      {project: "unity-core-playground", id: "ucp-2715", state: "done", priority: "high", tags: ["after/ucp-2709"]}], done: []}' \
      > "$NOTES_FIXTURE/board.json"
  }
  board high; store landing-queue
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .reason <<<"$output")" = 'PR #2149 waiting on the landing queue' ]
  [ "$(jq -c .critical <<<"$output")" = '{"rows":["ucp-2712 #high","ucp-2713 #urgent"],"place":"about 2 of 3 in the landing queue","item_priority":"high"}' ]
  # the bump's item already urgent reads so, and the shepherd offers no bump (ar-10113)
  sed -i 's/^priority: high$/priority: urgent/' "$HOME/.agent/queue/running/20261119-025157-ucp-2709-p1.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .critical.item_priority <<<"$output")" = urgent ]
  sed -i 's/^priority: urgent$/priority: high/' "$HOME/.agent/queue/running/20261119-025157-ucp-2709-p1.md"
  # the PR body's `Item:` slug is the one gate-line.py seats it by, and it can differ from the session's own item
  # (2026-12-10: PR #3799 said Item: ucp-4607, the line bumped ucp-3998, ar-8844); the first line wins even when a later slug sorts before it
  store landing-queue landing-queue landing-queue ucp-9999,ucp-4607
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .critical.item <<<"$output")" = ucp-9999 ]
  [ "$(jq -r .item.slug <<<"$output")" = ucp-2709-p1 ]
  # the priority is the PR's item's, and the queue has no ucp-9999: none, so the line keeps the bump
  [ "$(jq -r '.critical.item_priority // "none"' <<<"$output")" = none ]
  store landing-queue
  # an urgent waiter seats first, and the slot holder says so
  store landing-queue landing-queue 'landing-queue,landing-urgent'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .critical.place <<<"$output")" = 'about 3 of 3 in the landing queue' ]
  store 'landing-queue,landing-slot'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .critical.place <<<"$output")" = 'holds the landing slot' ]
  # only the #high and #urgent rows count
  board low; store landing-queue
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -c .critical.rows <<<"$output")" = '["ucp-2713 #urgent"]' ]

  # negative controls: no row waits on it, the PR is not held by the slot, or the board cannot be read
  sed -i 's|"after/ucp-2709"|"size/s"|g' "$NOTES_FIXTURE/board.json"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .critical <<<"$output")" = null ]
  board high; store ''
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #2149 green, not merged' ]
  [ "$(jq -r .critical <<<"$output")" = null ]
  rm "$NOTES_FIXTURE/board.json"; store landing-queue
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #2149 waiting on the landing queue' ]
  [ "$(jq -r .critical <<<"$output")" = null ]
}

@test "gate_ci: a branch run list the ledger cannot read keeps the rollup's answer and is named unreadable (ar-191)" {
  gh_script 'exit 1'
  touch "$LEDGER_DIR/FAIL"
  git init -q "$SANDBOX/one"; git -C "$SANDBOX/one" remote add origin git@github.com:o/one.git
  export FLEET_MAIN_TTL=0 MAIN_CACHE="$SANDBOX/cache"; CACHE="$SANDBOX/pass"; mkdir -p "$CACHE"
  run gate_ci "$SANDBOX/one" feat/x deadbeef PASS
  assert_output PASS
  grep -qx 'run ledger (one)' "$CACHE/unreadable"
  # a red or running rollup is not asked about at all
  : > "$CACHE/unreadable"
  run gate_ci "$SANDBOX/one" feat/x deadbeef FAIL
  assert_output FAIL
  [ ! -s "$CACHE/unreadable" ]
}

@test "end to end: under a nightly red a non-owner's conflict row says main_red, and the NIGHTLY row does not own it" {
  # The shepherd leaves a non-owner's STALLED row alone while its repo has a nightly red
  # (shepherd skill, nudge step 3); these are the facts it reads to do that.
  conflict_fixture
  local tip; tip="$(git -C "$SANDBOX/wt" rev-parse origin/main)"
  ledger main "[$(r Tests failure "$tip" 1)]"
  open_pr PASS
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  session="$(jq -c 'select(.bucket != "NIGHTLY")' <<<"$output")"
  main="$(jq -c 'select(.bucket == "NIGHTLY")' <<<"$output")"
  [ "$(jq -r .reason <<<"$session")" = 'PR #9 conflicts with the default branch' ]
  [ "$(jq -r .main_red <<<"$session")" = true ]
  [ "$(jq -r '.owners | length' <<<"$main")" = 0 ]
}

@test "CI_JQ: a check of a PR_CI_NO_VERDICT workflow is neither red nor pending (ar-3499)" {
  # 2026-11-18 ucp#2870: Checks passed, and Drop closed gates' "Run Checks the slot refused", which
  # acts on other PRs, was cancelled by its concurrency group on this PR's head: the PR read CI FAIL.
  check() { printf '{"name":"%s","workflowName":"%s","conclusion":"%s","status":"%s","detailsUrl":"https://github.com/o/r/actions/runs/%s/job/%s"}' "$1" "$2" "$3" "${4:-COMPLETED}" "$5" "$5"; }
  local view
  for c in CANCELLED FAILURE ''; do
    view=$(printf '{"statusCheckRollup":[%s,%s]}' "$(check Checks Checks SUCCESS COMPLETED 1)" \
      "$(check 'Run Checks the slot refused' 'Drop closed gates' "$c" "$([ -n "$c" ] && echo COMPLETED || echo QUEUED)" 2)")
    [ "$(jq -r "$CI_JQ"' ci' <<<"$view")" = PASS ]
    [ "$(jq -r "$CI_JQ"' red' <<<"$view")" = - ]
    # negative control: with the list off, the same check counts
    [ "$(PR_CI_NO_VERDICT='' jq -r "$CI_JQ"' ci' <<<"$view")" = "$([ -n "$c" ] && echo FAIL || echo PENDING)" ]
  done
  # a workflow the list does not name is still read
  view=$(printf '{"statusCheckRollup":[%s,%s]}' "$(check Checks Checks SUCCESS COMPLETED 1)" "$(check Lint 'Drop closed gates x' CANCELLED COMPLETED 2)")
  [ "$(jq -r "$CI_JQ"' ci' <<<"$view")" = FAIL ]
}

@test "an open PR whose red jobs ran no steps is WORKING, waiting on billing; a job with a step is a real red (ar-2606)" {
  landed_fixture
  export FLEET_MAIN_TTL=0 MAIN_CACHE="$SANDBOX/cache"
  ledger feat/x '[]'
  printf '{"conclusion":"failure","steps":[]}\n' > "$SANDBOX/job_90.json"; printf '{"conclusion":"failure","steps":[]}\n' > "$SANDBOX/job_91.json"
  job 92 'Run tests:failure'
  printf '{"conclusion":"cancelled","steps":[]}\n' > "$SANDBOX/job_93.json"
  open_pr FAIL 90,91
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = WORKING ]
  [ "$(jq -r .ci <<<"$output")" = NOSTART ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI never started (its jobs ran no steps), waiting on billing' ]
  # negative controls: one job that ran a step, a cancelled job, a check that is not a job, no job ids at all
  for red in 90,92 90,93 90,- - 92; do
    open_pr FAIL "$red"
    run "$REPO_ROOT/.local/bin/fleet-sessions" --json
    [ "$(jq -r .bucket <<<"$output")" = STALLED ]
    [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI red' ]
  done
}

@test "end to end: a Forgejo checkout's red task id is a red check, read with no Actions call, so a parked session closes (ar-8760)" {
  # 2026-12-09 home-config #2308, red Forgejo task 70254: open_pr_ci read the task id as a GitHub Actions job, the mirror
  # clone's gh failed it, the row went blind and close --self said "after: this pass could not read" until killed.
  bats_require_minimum_version 1.5.0
  landed_fixture
  export FLEET_MAIN_TTL=0 MAIN_CACHE="$SANDBOX/cache" SO_FORGEJO_HOSTS=fj.example
  phases_plan '- [x] Phase 1: fix'
  ledger feat/x '[]'
  local g=(git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t)
  "${g[@]}" remote add forgejo https://fj.example/o/r.git
  mkdir -p "$SANDBOX/wt/.forgejo/workflows"; touch "$SANDBOX/wt/.forgejo/workflows/mirror-to-github.yaml"
  "${g[@]}" add .forgejo; "${g[@]}" commit -q -m mirror
  # open_pr, with every gh call logged and failed: an Actions read of the task id fails, as gh did on the mirror clone
  red_pr() { open_pr FAIL 70254; gh_script 'echo "$*" >> "$GH_FIXTURE/gh.calls"; exit 1'; }
  red_pr
  # the one-shot parked its item in review with the PR, as its blocked mode does
  mkdir -p "$HOME/.agent/queue/review"
  printf 'slug: ar-8760\nproject: dotfiles\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-12-09T10:00:00Z\nsession: lab:s1\nsessions: sid-9\npr: fj.example/o/r#9\n---\nfix\n' \
    > "$HOME/.agent/queue/review/20261209-100000-ar-8760.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -c '[.ci, .bucket, .close.verdict]' <<<"$output")" = '["FAIL","DONE","now"]' ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 parked for review, its item ar-8760 owns it' ]
  touch "$GH_FIXTURE/gh.calls"
  run -1 grep -q 'actions/jobs/70254' "$GH_FIXTURE/gh.calls"
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self sid-9
  assert_success
  assert_output --regexp '^now: '
  refute_output --partial 'could not read'

  # NEGATIVE CONTROL: without the mirror marker and the Forgejo remote the checkout lands on GitHub, so the same red is
  # an Actions job id, read through gh: that read fails here, and the session waits on it
  "${g[@]}" rm -q -r .forgejo; "${g[@]}" commit -q -m unmirror; "${g[@]}" remote remove forgejo
  red_pr
  rm -rf "$MAIN_CACHE"
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self sid-9
  assert_failure 1
  assert_output --partial 'could not read'
  grep -q 'actions/jobs/70254' "$GH_FIXTURE/gh.calls"
}
