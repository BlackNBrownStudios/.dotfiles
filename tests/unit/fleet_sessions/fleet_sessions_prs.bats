#!/usr/bin/env bats
# fleet-sessions PR rows end to end, the command-line proofs left: a sibling-repo PR, a Forgejo or mirror clone's PR store, a stacked branch inside another open PR. The store ops and reads they drive (pr_of_head, pr_made_here, repo_prs, session_prs, sibling_pr, landing_of, store_fill, sync_facts) are Rust tests in src/sessions/gitfacts.rs, proof.rs, fills.rs, own_prs.rs and prs_store.rs (ar-10985, ar-11844).
# The setup and fixtures every fleet_sessions_*.bats loads are in fleet_sessions/common.bash.
# shard-seconds: 8 (3 cases left of the 14 that read 32)

load 'common'

@test "end to end: an open PR in a sibling repo is the session's PR, its CI deciding the bucket (ar-349)" {
  git init -q --bare "$SANDBOX/origin.git"
  git clone -q "$SANDBOX/origin.git" "$SANDBOX/wt" 2>/dev/null
  git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t commit -q --allow-empty -m init
  git -C "$SANDBOX/wt" push -q origin HEAD:main 2>/dev/null
  git -C "$SANDBOX/wt" checkout -q -b feat/x
  echo '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"a","name":"Bash","input":{"command":"gh pr create -t x"}}]}}' > "$SANDBOX/t.jsonl"
  echo '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"a","content":"https://github.com/o/other/pull/42"}]}}' >> "$SANDBOX/t.jsonl"
  local since=$(( $(date +%s) - 3600 ))
  printf '#!/usr/bin/env bash\necho %q\n' \
    "{\"target\":\"lab/s1:1\",\"pane\":\"lab/%7\",\"status\":\"idle\",\"plan_mode\":false,\"session_id\":\"sid-9\",\"cwd\":\"$SANDBOX/wt\",\"idle_since\":$since,\"context_tokens\":5,\"plan_file\":\"\",\"transcript\":\"$SANDBOX/t.jsonl\"}" \
    > "$SANDBOX/bin/agent-panel"
  # The cwd's repo has no PR for feat/x; o/other's #42 is open with the CI the run ledger gives its head.
  other_pr() { printf -- '-\t42\tOPEN\t%s\tfeedface0000beef\t-\n' "$1" > "$LEDGER_DIR/prs_o_other.tsv"; }
  gh_script 'case "$*" in api*) echo "[]" ;; *) exit 1 ;; esac'
  printf '#!/usr/bin/env bash\n' > "$SANDBOX/bin/fleet-assess"
  printf '#!/usr/bin/env bash\n' > "$SANDBOX/bin/fleet-bench"
  chmod +x "$SANDBOX/bin/fleet-assess" "$SANDBOX/bin/fleet-bench"

  other_pr FAIL
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -c '[.bucket, .reason, .pr, .pr_state, .ci, .conflicts]' <<<"$output")" = '["STALLED","PR o/other#42 CI red","42","OPEN","FAIL",null]' ]
  [ "$(jq -r .fact <<<"$output")" = 'STALLED PR o/other#42 CI red @feat/x@feedface0000' ]
  [ "$(jq -c .blockers <<<"$output")" = '["PR o/other#42 open, CI FAIL","no plan file and nothing merged"]' ]

  other_pr PENDING
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -c '[.bucket, .reason]' <<<"$output")" = '["WORKING","PR o/other#42 CI running"]' ]

  # Without its PR in the transcript the same clean branch is the human's conversation, as before.
  : > "$SANDBOX/t.jsonl"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = CHAT ]
}

@test "end to end: a clone on a Forgejo host, or a GitHub mirror of one, the PR store does not list is never an unreadable source (ar-1116)" {
  landed_fixture
  export SO_FORGEJO_HOSTS='git.example.lan git.example.test'
  git -C "$SANDBOX/wt" remote set-url origin https://git.example.lan/o/asset-library.git
  touch "$LEDGER_DIR/PRS_UNLISTED"
  local doc="$XDG_STATE_HOME/fleet/state.json"
  run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  [ "$(jq -c .unreadable "$doc")" = '[]' ]
  [ "$(jq -r '.sessions[0].pr' "$doc")" = - ]
  grep -qx 'prs git.example.lan/o/asset-library --checks' "$LEDGER_DIR/calls"
  # one it lists reads its PRs under host/owner/repo
  rm "$LEDGER_DIR/PRS_UNLISTED"; mv "$LEDGER_DIR/prs.tsv" "$LEDGER_DIR/prs_git.example.lan_o_asset-library.tsv"
  "$REPO_ROOT/.local/bin/fleet-sessions" tick
  [ "$(jq -r '.sessions[0].pr' "$doc")" = 875 ]
  # NEGATIVE CONTROL: the same clone on a host not listed as Forgejo (GitHub, or an ssh alias of it)
  # is a GitHub repo the store does not list, and is named
  touch "$LEDGER_DIR/PRS_UNLISTED"
  git -C "$SANDBOX/wt" remote set-url origin git@github.com-work:o/asset-library.git
  "$REPO_ROOT/.local/bin/fleet-sessions" tick
  jq -e '.unreadable | index("PR store (o/asset-library)")' "$doc" >/dev/null
  # ...unless the checkout is a GitHub mirror of a Forgejo-canonical repo: its PRs are on Forgejo
  mkdir -p "$SANDBOX/wt/.forgejo/workflows"; touch "$SANDBOX/wt/.forgejo/workflows/mirror-to-github.yaml"
  "$REPO_ROOT/.local/bin/fleet-sessions" tick
  [ "$(jq -c .unreadable "$doc")" = '[]' ]
}

@test "end to end: a stacked branch inside another open PR is that PR's, not files with no PR (ar-82)" {
  # 2026-11-03 agent-51 feat/tourney-daily-cap read "N file(s) not on the default branch, no PR"
  # while its commits were inside #1674, the PR of the branch built on it.
  landed_fixture
  local g=(git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t) mid top
  "${g[@]}" checkout -q -b feat/a origin/main
  echo a > "$SANDBOX/wt/a.txt"; "${g[@]}" add a.txt; "${g[@]}" commit -q -m a
  "${g[@]}" checkout -q -B feat/x   # the branch built on it, whose PR holds feat/a's commits
  echo b > "$SANDBOX/wt/b.txt"; "${g[@]}" add b.txt; "${g[@]}" commit -q -m b
  mid="$("${g[@]}" rev-parse HEAD)"
  echo c > "$SANDBOX/wt/c.txt"; "${g[@]}" add c.txt; "${g[@]}" commit -q -m c
  top="$("${g[@]}" rev-parse HEAD)"
  "${g[@]}" checkout -q feat/a
  # Checks green, and the PR's gate runs on its own branch feat/x, not the session's feat/a
  ledger feat/x "[$(gate 'Tests (affected)' in_progress - "$mid" 5)]"; open_pr PASS
  # stack_pr <state> <head> [<state> <head>]: newest first, as the store lists them
  stack_pr() {
    local n=12
    : > "$LEDGER_DIR/prs.tsv"
    while [ $# -gt 0 ]; do
      printf 'feat/x\t%s\t%s\tPASS\t%s\t-\n' "$n" "$1" "$2" >> "$LEDGER_DIR/prs.tsv"
      n=$((n - 1)); shift 2
    done
  }
  stack_pr OPEN "$mid"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #12 CI running' ]
  # two open PRs hold it: the oldest, nearest the branch, is its PR
  stack_pr OPEN "$top" OPEN "$mid"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .pr <<<"$output")" = 11 ]

  # negative controls: an open PR that does not hold HEAD, or a closed one that does, is not it
  stack_pr OPEN "$("${g[@]}" rev-parse origin/main)"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = '1 file(s) not on the default branch, no PR' ]
  stack_pr CLOSED "$top"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = '1 file(s) not on the default branch, no PR' ]
  # and a HEAD still on the base, which every open PR holds, takes none of them
  "${g[@]}" checkout -q --detach origin/main
  stack_pr OPEN "$top"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .pr_state <<<"$output")" = null ]
}

