#!/usr/bin/env bats
# fleet-sessions CI facts (src/sessions/runs.rs, health.rs, bucket.rs): the nightly red, the run ledger, an open PR's CI and
# its landing waits (its chain, its validate verdict, GitHub's merge queue), each read as a wait or a red.
# The setup and fixtures every fleet_sessions_*.bats loads are in fleet_sessions/common.bash.

load 'common'

@test "main_state: a MAIN_STALE_HOURS that is not a number fails loudly, which main_health reads as UNKNOWN, never OK (ar-1892)" {
  MAIN_STALE_HOURS=x
  run main_state <<<"[$(r Tests failure t1 1)]"
  assert_failure
}

@test "store main-state and pr-stuck read the rules from the environment (ar-1892, ar-1048)" {
  old='{"workflowName":"HD","workflowPath":"hd.yml","status":"completed","conclusion":"failure","headSha":"h1","createdAt":"2026-10-21T10:00:00Z"}'
  runs="[$old,$(r Tests success g1 1),$(r 'Multi (all)' success g2 2),$(r 'Multi (named)' failure r1 3)]"
  run main_state <<<"$runs"
  assert_output ''
  MAIN_STALE_HOURS=200 run main_state <<<"$runs"
  assert_output "$(printf 'HD\th1\t-\t-')"
  FLEET_PARTIAL_RUNS='^$' run main_state <<<"$runs"
  assert_output "$(printf 'Multi (named)\tr1\tg2\t-')"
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
  # work outside the PR, or a live gate or queue gate waiter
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
  run b idle 0 0 0 30 1 0 1 9 OPEN PASS 1 - - - - - - - 'moved:s moved on (cancelled)' "GitHub's merge queue"
  assert_output "WORKING PR #9 waiting on GitHub's merge queue"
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

  # negative control: red on two branches makes no row
  printf '%s\t%s\t%s\t%s\n' $((now - 900)) wt feat/x T.Shared $((now - 800)) uc-b feat/b T.Shared > "$f"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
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

@test "end to end: a green PR whose item is after: an open prereq is WORKING waiting on it, not STALLED green-not-merged (ar-4420)" {
  landed_fixture
  export MAIN_CACHE="$SANDBOX/cache"
  ledger feat/x '[]'; open_pr PASS
  chained_item review dep-item
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = WORKING ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 waiting on after: dep-item' ]
  jq -e '.blockers | index("PR #9 open, waiting on after: dep-item")' <<<"$output" >/dev/null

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
# fix-wave-save naming its validate item, and that item, as agent-land's validate gate leaves them (ar-5286).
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
  export MAIN_CACHE="$SANDBOX/cache"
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
  # agent-land's validate gate files a new validate item for it (2026-12-15 #5896)
  git -C "$SANDBOX/wt" reset -q --hard HEAD~1; main_change again
  git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t merge -q --no-commit origin/main
  echo own > "$SANDBOX/wt/b.txt"; git -C "$SANDBOX/wt" add b.txt
  git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t commit -q --no-edit
  open_pr PASS
  validated_item queued "validate-fix-wave-save-${oid:0:8}" done fail "$oid"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 green, not merged' ]
  # nor does a live review of the old head carry to it, so no pass on that head lands the resolution (ar-11515)
  validated_item running "validate-fix-wave-save-${oid:0:8}" running
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 green, not merged' ]
}

@test "end to end: a closed PR another PR replaced reads landed through its done item's merged PR (ar-1324)" {
  # 2026-11-10 ucp-342: #2178 merged #2166's commits and closed it; agent-land recorded #2178 on the
  # item, but the transcript named only #2166, so the session read STALLED closed without merging.
  landed_fixture
  panel "$SANDBOX/wt"
  local oid d="$HOME/.agent/queue/done/$(date +%F)"
  oid="$(git -C "$SANDBOX/wt" rev-parse HEAD)"
  printf 'feat/x\t2166\tCLOSED\tFAIL\t%s\n' "$oid" > "$LEDGER_DIR/prs.tsv"
  # done_item <status> <merged> [<pr>] [<sessions>]: the item this session (sid-9) worked, done with the merged PR recorded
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

@test "an open PR whose red jobs ran no steps is WORKING, waiting on billing; a job with a step is a real red (ar-2606)" {
  landed_fixture
  export MAIN_CACHE="$SANDBOX/cache"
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
  export MAIN_CACHE="$SANDBOX/cache" SO_FORGEJO_HOSTS=fj.example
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
