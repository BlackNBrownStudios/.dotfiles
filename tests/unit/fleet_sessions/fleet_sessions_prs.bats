#!/usr/bin/env bats
# fleet-sessions PRs (lib/core.sh pass_store, src/sessions/fills.rs, own_prs.rs): the PR store and its reads, session_prs, sibling_pr, pr_of_head, Forgejo hosts and the PR a session made.
# The setup and fixtures every fleet_sessions_*.bats loads are in fleet_sessions/common.bash.
# shard-seconds: 32 (share of fleet_sessions.bats and fleet_sessions_part2.bats, 313.1 s and 150.7 s in main run 46508954763; tests/shard.sh reads it until main's table lists this file)

load 'common'

@test "a conflict on a red or running PR stays in its other bucket, named in the reason" {
  # 2026-11-02: ~30 PRs drew 55 conflict nudges in 6h, most of them red or still gating.
  run b idle 0 0 0 30 1 0 0 1092 OPEN FAIL 1 - 1/3 x yes
  assert_output 'STALLED PR #1092 CI red, conflicts with the default branch'
  run b idle 0 0 0 30 1 0 0 1092 OPEN PENDING 1 - 1/3 x yes
  assert_output 'WORKING PR #1092 CI running, conflicts with the default branch'
  run b busy 0 0 0 0 1 0 0 1092 OPEN FAIL 1 - 1/3 x yes
  assert_output 'WORKING busy, conflicts with the default branch'
  run b shell 0 0 0 5 1 0 0 1092 OPEN PENDING 1 - 1/3 x yes
  assert_output 'WORKING shell, conflicts with the default branch'
  # no checks: ready once the session is idle past FLEET_IDLE_MIN, not before
  run b busy 0 0 0 0 1 0 0 1092 OPEN NONE 1 - 1/3 x yes
  assert_output 'WORKING busy, conflicts with the default branch'
  run b idle 0 0 0 19 1 0 0 1092 OPEN NONE 1 - 1/3 x yes
  assert_output 'WORKING idle 19m, conflicts with the default branch'
  run b idle 0 0 0 20 1 0 0 1092 OPEN NONE 1 - 1/3 x yes
  assert_output 'STALLED PR #1092 conflicts with the default branch'
}

@test "merged is LANDED only with a clean tree and nothing after the PR" {
  run b idle 0 0 0 30 1 2 0 875 MERGED PASS 1
  assert_output 'STALLED PR #875 merged, 2 dirty file(s) left'
  run b idle 0 0 0 30 1 0 3 875 MERGED PASS 0
  assert_output 'STALLED commits after merged PR #875'
  # ahead of main after a squash merge is normal and does not block LANDED
  run b idle 0 0 0 30 1 0 3 875 MERGED PASS 1 - 1/2 'ship it'
  assert_output --partial LANDED
}

@test "pr_of_head: the PR holding HEAD wins, then the branch's or upstream's; no PRs or no match is nothing (ar-2304)" {
  git init -q "$SANDBOX/c"; git -C "$SANDBOX/c" remote add origin 'git@github.com:o/c.git'
  git -C "$SANDBOX/c" -c user.name=t -c user.email=t@t commit -q --allow-empty -m one
  local head; head="$(git -C "$SANDBOX/c" rev-parse HEAD)"; CACHE="$SANDBOX/pass"; mkdir -p "$CACHE"
  printf 'x\t5\tOPEN\tPASS\t%s\t-\nmain\t4\tMERGED\tPASS\t2222\t-\nother\t3\tOPEN\tPASS\t3333\t-\n' "$head" > "$LEDGER_DIR/prs_o_c.tsv"
  run pr_of_head "$SANDBOX/c" other
  assert_output "$(printf 'x\t5\tOPEN\tPASS\t%s\t-' "$head")"
  CACHE="$SANDBOX/pass2"; mkdir -p "$CACHE"
  printf 'main\t4\tMERGED\tPASS\t2222\t-\nother\t3\tOPEN\tPASS\t3333\t-\n' > "$LEDGER_DIR/prs_o_c.tsv"
  run pr_of_head "$SANDBOX/c" other
  assert_output "$(printf 'other\t3\tOPEN\tPASS\t3333\t-')"
  # an open PR of the upstream whose head holds HEAD outranks a newer finished one of the slot name (ar-1582)
  local top; git -C "$SANDBOX/c" -c user.name=t -c user.email=t@t commit -q --allow-empty -m two
  top="$(git -C "$SANDBOX/c" rev-parse HEAD)"; git -C "$SANDBOX/c" reset -q --hard "$head"
  CACHE="$SANDBOX/pass4"; mkdir -p "$CACHE"
  printf 'agent-69\t9\tMERGED\tPASS\t9999\t-\nfeat/y\t3\tOPEN\tPASS\t%s\t-\nmain\t2\tOPEN\tPASS\t%s\t-\n' "$top" "$top" > "$LEDGER_DIR/prs_o_c.tsv"
  run pr_of_head "$SANDBOX/c" agent-69 "$head" feat/y
  assert_output "$(printf 'feat/y\t3\tOPEN\tPASS\t%s\t-' "$top")"
  # negative controls: an upstream that is the default branch names no PR, and with no open one holding
  # HEAD the newest of the names is still it
  run pr_of_head "$SANDBOX/c" agent-69 "$head" main
  assert_output "$(printf 'agent-69\t9\tMERGED\tPASS\t9999\t-')"
  CACHE="$SANDBOX/pass5"; mkdir -p "$CACHE"
  printf 'agent-69\t9\tMERGED\tPASS\t9999\t-\nfeat/y\t3\tOPEN\tPASS\t3333\t-\n' > "$LEDGER_DIR/prs_o_c.tsv"
  run pr_of_head "$SANDBOX/c" agent-69 "$head" feat/y
  assert_output "$(printf 'agent-69\t9\tMERGED\tPASS\t9999\t-')"
  # a detached HEAD (no branch name) matches no row, and an empty store prints nothing at all
  run pr_of_head "$SANDBOX/c" ''
  assert_output ''
  CACHE="$SANDBOX/pass3"; mkdir -p "$CACHE"; : > "$LEDGER_DIR/prs_o_c.tsv"
  run pr_of_head "$SANDBOX/c" ''
  assert_output ''
}

@test "prs-cell: merged over total, ? while a state is unknown, - with none" {
  run sess_store prs-cell <<<'[]'
  [ "$output" = - ]
  run sess_store prs-cell <<<'[{"state":"MERGED"},{"state":"OPEN"},{"state":"CLOSED"}]'
  assert_output '1/3'
  run sess_store prs-cell <<<'[{"state":"MERGED"},{"state":null}]'
  assert_output '1/2?'
}

@test "session_prs: each PR with its state from its own repo's store, viewed PRs not counted, one read per repo a pass" {
  seed_pr_store; pr_transcript "$SANDBOX/t.jsonl"
  run session_prs "$SANDBOX/t.jsonl"
  assert_success
  [ "$(jq -c 'map([.repo, .number, .state, .merged_at])' <<<"$output")" = '[["o/one",7,"OPEN",null],["o/two",9,"MERGED","2026-10-30T12:00:00Z"]]' ]
  run session_prs "$SANDBOX/t.jsonl"
  [ "$(grep -c '^prs ' "$LEDGER_DIR/calls")" -eq 2 ] # the second call in the pass reuses both
  run session_prs "$SANDBOX/no-such-file"
  assert_output '[]'
}

@test "session_prs: a repo the store cannot answer leaves a null state, is read once a pass, and not kept past it" {
  seed_pr_store; pr_transcript "$SANDBOX/t.jsonl"
  touch "$LEDGER_DIR/PRS_FAIL_o_two"
  run session_prs "$SANDBOX/t.jsonl"
  assert_success
  [ "$(jq -c 'map(.state)' <<<"$output")" = '["OPEN",null]' ]
  run session_prs "$SANDBOX/t.jsonl"
  [ "$(grep -c '^prs o/two' "$LEDGER_DIR/calls")" -eq 1 ]
  # the next pass reads again, and the answer is now known
  rm "$LEDGER_DIR/PRS_FAIL_o_two"; CACHE="$SANDBOX/pass2"; mkdir -p "$CACHE"
  run session_prs "$SANDBOX/t.jsonl"
  [ "$(jq -c 'map(.state)' <<<"$output")" = '["OPEN","MERGED"]' ]
}

@test "session_prs: a Forgejo PR (host/owner/repo) takes its state from the store under that name, never gh" {
  gh_script 'echo "$*" >> "$SANDBOX/gh.log"'; export SANDBOX
  {
    echo '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"a","name":"Bash","input":{"command":"curl -s -X POST -d @pr.json https://git.example.test/api/v1/repos/o/audio/pulls"}}]}}'
    echo '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"a","content":"https://git.example.test/o/audio/pulls/12"}]}}'
  } > "$SANDBOX/t.jsonl"
  printf -- '-\t12\tMERGED\tPASS\t-\t-\t2026-10-30T12:00:00Z\n' > "$LEDGER_DIR/prs_git.example.test_o_audio.tsv"
  export SO_FORGEJO_HOSTS=git.example.test; CACHE="$SANDBOX/pass"; mkdir -p "$CACHE"
  run session_prs "$SANDBOX/t.jsonl"
  assert_success
  [ "$(jq -c 'map([.repo, .number, .state, .merged_at])' <<<"$output")" = '[["git.example.test/o/audio",12,"MERGED","2026-10-30T12:00:00Z"]]' ]
  [ ! -s "$SANDBOX/gh.log" ]
  # the clone's origin names owner/repo only: the PR is still this session's, and never a sibling for gh
  git init -q "$SANDBOX/audio"; git -C "$SANDBOX/audio" remote add origin ssh://git@git.example.test:2222/o/audio.git
  run pr_made_here "$SANDBOX/audio" 12 - '[{"repo":"git.example.test/o/audio","number":12,"state":"MERGED"}]' /dev/null -
  assert_success
  run sibling_pr "$SANDBOX/one-missing" '[{"repo":"git.example.test/o/audio","number":13,"state":"OPEN"}]'
  assert_success
  assert_output ""
  [ ! -s "$SANDBOX/gh.log" ]
}

@test "repo-prs: one prs read per repo per pass, under a pass cache whose path has capitals (mktemp -d)" {
  CACHE="$SANDBOX/PassCache"; mkdir -p "$CACHE"
  printf 'feat/x\t11\tOPEN\tPENDING\tabc\t-\t\n' > "$LEDGER_DIR/prs_o_r.tsv"
  : > "$LEDGER_DIR/calls"
  run pass_store repo-prs o/r
  assert_success
  [ "$(jq -r '.[0].number' <<<"$output")" = 11 ]
  pr_states o/r >/dev/null
  pass_store repo-prs o/r >/dev/null
  [ "$(grep -c '^prs ' "$LEDGER_DIR/calls")" = 1 ]
  ss_script 'exit 3'
  run pass_store repo-prs o/other
  assert_failure 3
}

@test "landing_of: the depth and slot holders of the repo a gate lands in, not the session checkout's (ar-10111)" {
  # 2026-12-16 unity-core sessions landing unity-core-playground PRs read "0 PRs in the landing queue", unity-core's,
  # while playground had #3978 in the slot and 2 queued.
  git init -q "$SANDBOX/uc"; git -C "$SANDBOX/uc" remote add origin 'git@github.com:O/unity-core.git'
  CACHE="$SANDBOX/PassCache"; mkdir -p "$CACHE"
  : > "$LEDGER_DIR/prs_O_unity-core.tsv"
  printf 'a\t3978\tOPEN\tPENDING\t-\t-\t\tt\tlanding-slot\nb\t3979\tOPEN\tPASS\t-\t-\t\tt\tlanding-queue\nc\t3980\tOPEN\tPASS\t-\t-\t\tt\tlanding-queue,urgent\nd\t3970\tMERGED\tPASS\t-\t-\t\tt\tlanding-queue\n' \
    > "$LEDGER_DIR/prs_O_unity-core-playground.tsv"
  run landing_of "$SANDBOX/uc" O/unity-core-playground
  assert_success
  assert_output "$(printf '2\t3978')"
  # negative control: with no gate repo the checkout's own repo answers, which has none queued and no slot holder
  run landing_of "$SANDBOX/uc" -
  assert_output "$(printf '0\t-')"
  # a gate repo the store cannot read, or does not list, says nothing, never the checkout's counts, and names no
  # unreadable PR store (held_pr_now_read would refuse a held session's close on it)
  touch "$LEDGER_DIR/PRS_FAIL_other"
  run landing_of "$SANDBOX/uc" O/other
  assert_output "$(printf -- '-\t-')"
  rm "$LEDGER_DIR/PRS_FAIL_other"; touch "$LEDGER_DIR/PRS_UNLISTED"
  run landing_of "$SANDBOX/uc" O/unlisted
  assert_output "$(printf -- '-\t-')"
  ! grep -q '^PR store' "$CACHE/unreadable" 2>/dev/null
  [ ! -e "$CACHE/blind_row" ]
}

@test "prs_prefetch: one prs all read a pass fills every repo's file, repo-prs takes it without a call, a repo it lacks reads its own (ar-7952)" {
  CACHE="$SANDBOX/PassCache"; mkdir -p "$CACHE"
  printf '{"O/R":[{"number":11,"state":"OPEN","ci":"PASS"}],"git.example.test/o/x":[]}\n' > "$LEDGER_DIR/prs_by_repo.json"
  : > "$LEDGER_DIR/calls"
  prs_prefetch
  [ "$(grep -c '^prs ' "$LEDGER_DIR/calls")" = 1 ]
  grep -qx 'prs all --checks --by-repo' "$LEDGER_DIR/calls"
  run pass_store repo-prs o/r
  assert_success
  [ "$(jq -c 'map([.number, .ci])' <<<"$output")" = '[[11,"PASS"]]' ]
  run pass_store repo-prs git.example.test/o/x
  assert_output '[]'
  [ "$(grep -c '^prs ' "$LEDGER_DIR/calls")" = 1 ]
  pass_store repo-prs o/other >/dev/null
  [ "$(grep -c '^prs ' "$LEDGER_DIR/calls")" = 2 ]
  # a close --self pass reads each repo after its store_refresh, so it prefetches nothing
  CACHE="$SANDBOX/pass2"; mkdir -p "$CACHE"; : > "$LEDGER_DIR/calls"
  CLOSE_SELF=1 prs_prefetch
  [ ! -s "$LEDGER_DIR/calls" ]
  # a stale store lists nothing: every repo keeps its own read
  CACHE="$SANDBOX/pass3"; mkdir -p "$CACHE"; touch "$LEDGER_DIR/PRS_FAIL"
  prs_prefetch
  [ -z "$(ls "$CACHE"/prsraw_* 2>/dev/null)" ]
}

@test "so_checkout_store_key: a Forgejo alias host is the store's host, a GitHub origin is owner/repo (ar-2786)" {
  printf '{"forges":{"forgejo":"store.example"}}\n' > "$SANDBOX/map.json"
  export SO_PROJECT_MAP="$SANDBOX/map.json" SO_FORGEJO_HOSTS="store.example alias.example"
  local c="$SANDBOX/clone"
  git init -q "$c"
  git -C "$c" remote add origin https://alias.example/o/r.git
  run so_checkout_store_key "$c"
  assert_output store.example/o/r
  git -C "$c" remote set-url origin https://store.example/o/r.git
  run so_checkout_store_key "$c"
  assert_output store.example/o/r
  git -C "$c" remote set-url origin https://github.com/o/r.git
  run so_checkout_store_key "$c"
  assert_output o/r
  # negative control: no origin is no key, so prs_for reads no PRs rather than a wrong repo's
  git -C "$c" remote remove origin
  run so_checkout_store_key "$c"
  assert_failure
  assert_output ''
}

@test "session_prs: a PR printed under a Forgejo alias host is read under the store's host (ar-2786)" {
  printf '{"forges":{"forgejo":"store.example"}}\n' > "$SANDBOX/map.json"
  export SO_PROJECT_MAP="$SANDBOX/map.json" SO_FORGEJO_HOSTS="store.example alias.example"
  {
    echo '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"a","name":"Bash","input":{"command":"curl -s -X POST -d @pr.json https://alias.example/api/v1/repos/o/r/pulls"}}]}}'
    echo '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"a","content":"https://alias.example/o/r/pulls/12"}]}}'
  } > "$SANDBOX/t.jsonl"
  printf -- '-\t12\tMERGED\tPASS\t-\t-\t2026-11-19T06:45:00Z\n' > "$LEDGER_DIR/prs_store.example_o_r.tsv"
  CACHE="$SANDBOX/pass"; mkdir -p "$CACHE"
  run session_prs "$SANDBOX/t.jsonl"
  assert_success
  [ "$(jq -c 'map([.repo, .number, .state])' <<<"$output")" = '[["store.example/o/r",12,"MERGED"]]' ]
}

@test "session_prs: a project map that cannot be read makes the row blind, not a session with no PRs (ar-2786)" {
  printf '{not json\n' > "$SANDBOX/map.json"
  export SO_PROJECT_MAP="$SANDBOX/map.json" SO_FORGEJO_HOSTS="store.example"
  {
    echo '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"a","name":"Bash","input":{"command":"curl -s -X POST -d @pr.json https://store.example/api/v1/repos/o/r/pulls"}}]}}'
    echo '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"a","content":"https://store.example/o/r/pulls/12"}]}}'
  } > "$SANDBOX/t.jsonl"
  CACHE="$SANDBOX/pass"; mkdir -p "$CACHE"
  run session_prs "$SANDBOX/t.jsonl"
  assert_output '[]'
  grep -q '^PR claims' "$CACHE/unreadable"
}

@test "sibling_pr: the last open PR in another repo, its CI from one cached gh pr view; a failed view is unreadable, asked once a pass" {
  git init -q "$SANDBOX/one"; git -C "$SANDBOX/one" remote add origin git@github.com:o/One.git
  gh_script <<'SH'
echo "$*" >> "$SANDBOX/gh.log"
[ -n "${VIEW_FAIL:-}" ] && exit 1
echo '{"headRefOid":"abc123","statusCheckRollup":[{"conclusion":"SUCCESS"},{"state":"PENDING"}]}'
SH
  export SANDBOX FLEET_MAIN_TTL=300 MAIN_CACHE="$SANDBOX/cache"; CACHE="$SANDBOX/pass"; mkdir -p "$CACHE"
  local prs='[{"repo":"o/one","number":5,"state":"OPEN"},{"repo":"o/three","number":3,"state":"OPEN"},{"repo":"o/two","number":9,"state":"MERGED"}]'
  # o/one is this clone's own repo (GitHub names are case-blind), and o/two's PR is not open.
  run sibling_pr "$SANDBOX/one" "$prs"
  assert_success
  assert_output "$(printf 'o/three\t3\tPENDING\tabc123')"
  run sibling_pr "$SANDBOX/one" "$prs"
  [ "$(grep -c 'pr view 3 --repo o/three' "$SANDBOX/gh.log")" -eq 1 ] # reused across passes
  run sibling_pr "$SANDBOX/one" '[{"repo":"o/one","number":5,"state":"OPEN"}]'
  assert_output ''
  # A view gh cannot answer adopts the PR with CI unknown (-), is named unreadable, and is not asked again this pass.
  export VIEW_FAIL=1 FLEET_MAIN_TTL=0
  run sibling_pr "$SANDBOX/one" "$prs"
  assert_output "$(printf 'o/three\t3\t-\t-')"
  run sibling_pr "$SANDBOX/one" "$prs"
  assert_output "$(printf 'o/three\t3\t-\t-')"
  [ "$(grep -c 'pr view 3' "$SANDBOX/gh.log")" -eq 2 ]
  grep -qx 'gh pr view o/three#3' "$CACHE/unreadable"
  # The store's state decides what is open: a PR it lists as merged or closed is never adopted on a failed view.
  run sibling_pr "$SANDBOX/one" '[{"repo":"o/three","number":3,"state":"MERGED"},{"repo":"o/four","number":4,"state":"CLOSED"}]'
  assert_output ''
}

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
  # The cwd's repo has no PR for feat/x; o/other's #42 is open with the CI in $SANDBOX/ci.
  printf -- '-\t42\tOPEN\tNONE\t-\t-\n' > "$LEDGER_DIR/prs_o_other.tsv"
  gh_script <<'SH'
case "$*" in
  api*) echo "[]" ;;
  *"pr view 42 --repo o/other"*) printf '{"headRefOid":"feedface0000beef","statusCheckRollup":[{"conclusion":"%s"}]}\n' "$(cat "$SANDBOX/ci")" ;;
esac
SH
  printf '#!/usr/bin/env bash\n' > "$SANDBOX/bin/fleet-assess"
  printf '#!/usr/bin/env bash\n' > "$SANDBOX/bin/fleet-bench"
  chmod +x "$SANDBOX/bin/fleet-assess" "$SANDBOX/bin/fleet-bench"
  export SANDBOX XDG_CACHE_HOME="$SANDBOX/xdg"

  echo FAILURE > "$SANDBOX/ci"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -c '[.bucket, .reason, .pr, .pr_state, .ci, .conflicts]' <<<"$output")" = '["STALLED","PR o/other#42 CI red","42","OPEN","FAIL",null]' ]
  [ "$(jq -r .fact <<<"$output")" = 'STALLED PR o/other#42 CI red @feat/x@feedface0000' ]
  [ "$(jq -c .blockers <<<"$output")" = '["PR o/other#42 open, CI FAIL","no plan file and nothing merged"]' ]

  echo IN_PROGRESS > "$SANDBOX/ci"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -c '[.bucket, .reason]' <<<"$output")" = '["WORKING","PR o/other#42 CI running"]' ]

  # Without its PR in the transcript the same clean branch is the human's conversation, as before.
  : > "$SANDBOX/t.jsonl"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = CHAT ]
}

@test "end to end: a sibling-repo PR whose gh pr view fails is adopted with CI unknown and read as unlanded (ar-4257)" {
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
  printf -- '-\t42\tOPEN\tNONE\t-\t-\n' > "$LEDGER_DIR/prs_o_other.tsv"
  gh_script 'exit 1'
  printf '#!/usr/bin/env bash\n' > "$SANDBOX/bin/fleet-assess"
  printf '#!/usr/bin/env bash\n' > "$SANDBOX/bin/fleet-bench"
  chmod +x "$SANDBOX/bin/fleet-assess" "$SANDBOX/bin/fleet-bench"
  export SANDBOX XDG_CACHE_HOME="$SANDBOX/xdg"

  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -c '[.bucket, .pr, .pr_state, .ci, .finished, .close.verdict]' <<<"$output")" = '["STALLED","42","OPEN",null,false,"keep"]' ]
  [ "$(jq -r .close.why <<<"$output")" = 'land it: PR o/other#42 open, CI -' ]
  [ "$(jq -r .reason <<<"$output")" = 'PR o/other#42 open, CI unknown, not merged' ]
  [ "$(jq -c .blockers <<<"$output")" = '["PR o/other#42 open, CI -","no plan file and nothing merged"]' ]
}

# reviewer_item <state> <tags> [verdict] [review_pr]: session s1's own queue item, a review of fix-wave-save (after:, on
# lab:s2) PR <review_pr> (default o/c#9), tagged <tags>, recording <verdict> on the PR head when given; done items finish now.
reviewer_item() {
  local d="$HOME/.agent/queue/$1" v="" oid; oid="$(git -C "$SANDBOX/wt" rev-parse HEAD)"
  rm -rf "$HOME/.agent/queue"; mkdir -p "$HOME/.agent/queue/queued"
  [ "$1" = done ] && d="$d/$(date +%F)"; mkdir -p "$d"
  [ -z "${3:-}" ] || v="verdict: $3\nverdict_head: $oid\n"
  [ "$1" != done ] || v="${v}finished: $(date -u +%FT%TZ)\n"
  printf 'slug: fix-wave-save\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-03T10:00:00Z\nsession: lab:s2\n---\nfix wave save\n' \
    > "$HOME/.agent/queue/queued/20261103-100000-fix-wave-save.md"
  printf "slug: validate-fix-wave-save-${oid:0:8}\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: auto:validate\nagent: claude\nqueued: 2026-11-03T11:00:00Z\nsession: lab:s1\nafter: fix-wave-save\nreview_pr: %s\ntags: %s\n${v}---\ncheck(validate): fix-wave-save, apociseum#9\n" \
    "${4:-o/c#9}" "$2" > "$d/20261103-110000-validate-fix-wave-save-${oid:0:8}.md"
}

@test "end to end: a validate session that failed the PR it reviewed closes off it; a pass or no verdict keeps (ar-5260)" {
  # validate-ar-5194-3edd08df failed #3435 and close --self kept it: "land it: PR #3435 open", the author item's PR.
  bats_require_minimum_version 1.5.0
  landed_fixture
  export FLEET_MAIN_TTL=0 MAIN_CACHE="$SANDBOX/cache"
  panel "$SANDBOX/wt"
  ledger feat/x '[]'; open_pr FAIL
  reviewer_item done validate fail
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .pr <<<"$output")" = - ]
  [ "$(jq -r '.blockers | length' <<<"$output")" = 0 ]
  [ "$(jq -r .close.verdict <<<"$output")" = now ]
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self sid-9
  assert_success
  assert_output --regexp "^now: quiet [0-9]+m, nothing to land$"

  # no verdict yet: the review is still left here, done or running
  reviewer_item done validate
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .pr <<<"$output")" = 9 ]
  [ "$(jq -r .close.verdict <<<"$output")" = keep ]
  [[ "$(jq -r .close.why <<<"$output")" == "land it: PR #9 open, CI "* ]]
  reviewer_item running validate
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self sid-9
  assert_failure 1
  assert_line --index 0 --partial "keep: land it: PR #9 open, CI "

  # a pass keeps it: the validate session lands the PR itself
  reviewer_item done validate pass
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .pr <<<"$output")" = 9 ]
  [ "$(jq -r .close.verdict <<<"$output")" = keep ]

  # negative control: an author session (no validate tag) with the same open PR still lands it
  reviewer_item done "" fail
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .pr <<<"$output")" = 9 ]
  [ "$(jq -r .close.verdict <<<"$output")" = keep ]
  [[ "$(jq -r .close.why <<<"$output")" == "land it: PR #9 open, CI "* ]]
}

@test "end to end: a session whose item went back to a gated board row naming its PR reads close; with no new owner it keeps (ar-8167)" {
  # agent-20 handed unity-core#1271 back to row db-527 behind at/2026-12-04/0600; close --self read keep forever
  bats_require_minimum_version 1.5.0
  landed_fixture
  export FLEET_MAIN_TTL=0 MAIN_CACHE="$SANDBOX/cache"
  panel "$SANDBOX/wt"
  # red, so only the row owns it (pr_left leaves a red PR with the session)
  ledger feat/x '[]'; open_pr FAIL
  local d; d="$HOME/.agent/queue/done/$(date +%F)"; mkdir -p "$d" "$HOME/.agent/queue/queued"
  printf 'slug: db-527\nproject: dodginballs\nmode: oneshot\npriority: normal\nfrom: board:dodginballs:db-527\nagent: claude\nqueued: 2026-12-02T16:09:56Z\nsession: lab:s1\nsessions: sid-9\nstatus: cancelled\nfinished: %s\nend_reason: returned\noutcome: cancelled\n---\ndive\n' \
    "$(date -u +%FT%TZ)" > "$d/20261202-160956-db-527.md"
  # the clone's origin is a local path: origin_repo reads its last two parts as <owner>/<repo>
  local repo; repo="$(sed -E 's#\.git$##; s#.*/([^/]+/[^/]+)$#\1#' <<<"$SANDBOX/origin.git")"
  jq -n --arg t "handed back: land ${repo}#9 once the gate clears" \
    '{rows: [{project: "dodginballs", id: "db-527", state: "open", tags: ["at/2026-12-04/0600"], text: "feat(gameplay): dive", details: [$t]}], done: []}' \
    > "$NOTES_FIXTURE/board.json"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -c '[.bucket, .reason, .close.verdict]' <<<"$output")" = '["DONE","PR #9 handed back to board row db-527, which owns it","now"]' ]
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self sid-9
  assert_success
  assert_output --regexp '^now: '

  # negative control: the row gone, nobody else owns the red PR, so it is still the session's to fix and land
  rm "$NOTES_FIXTURE/board.json"
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self sid-9
  assert_failure 1
  assert_line --index 0 --partial 'keep: land it: PR #9 open'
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

@test "end to end: a clone whose origin is on neither GitHub nor a listed Forgejo host has no PRs, never an unreadable store (~/.agent)" {
  landed_fixture
  export SO_FORGEJO_HOSTS='git.example.lan'
  git -C "$SANDBOX/wt" remote set-url origin ssh://git@forge-primary.example.lan:2222/o/.agent.git
  touch "$LEDGER_DIR/PRS_UNLISTED"
  local doc="$XDG_STATE_HOME/fleet/state.json"
  run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  [ "$(jq -c .unreadable "$doc")" = '[]' ]
  [ "$(jq -r '.sessions[0].pr' "$doc")" = - ]
  # NEGATIVE CONTROL: the same repo on github.com the store does not list is named
  git -C "$SANDBOX/wt" remote set-url origin git@github.com:o/.agent.git
  "$REPO_ROOT/.local/bin/fleet-sessions" tick
  jq -e '.unreadable | index("PR store (o/.agent)")' "$doc" >/dev/null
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

@test "end to end: a slot branch whose work heads an open PR on another branch reads that PR, not its name's old one (ar-1582)" {
  # A reused slot name `agent-69` has an old merged PR of its own (#2125 in the ucp store); its work went out
  # as the open #2014 on another branch, whose head is past this HEAD. The row read "N file(s) not on the
  # default branch, no PR": the name's merged PR is another session's, so pr_made_here dropped it.
  landed_fixture
  local g=(git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t) old here top
  "${g[@]}" checkout -q -b agent-69 origin/main
  echo o > "$SANDBOX/wt/o.txt"; "${g[@]}" add o.txt; "${g[@]}" commit -q -m old; old="$("${g[@]}" rev-parse HEAD)"
  "${g[@]}" checkout -q -B agent-69 origin/main
  echo a > "$SANDBOX/wt/a.txt"; "${g[@]}" add a.txt; "${g[@]}" commit -q -m a; here="$("${g[@]}" rev-parse HEAD)"
  echo b > "$SANDBOX/wt/b.txt"; "${g[@]}" add b.txt; "${g[@]}" commit -q -m b; top="$("${g[@]}" rev-parse HEAD)"
  "${g[@]}" reset -q --hard "$here"   # the PR's head moved on past this clone's HEAD (a fix pushed elsewhere)
  printf 'agent-69\t2125\tMERGED\tPASS\t%s\t-\nfeat/beach\t2014\tOPEN\tPASS\t%s\t-\n' "$old" "$top" > "$LEDGER_DIR/prs.tsv"
  # no upstream: the open PR whose head holds HEAD is found by HEAD
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r '"\(.pr) \(.pr_state)"' <<<"$output")" = '2014 OPEN' ]
  # an upstream that names it: found by name, open before the slot name's merged one
  "${g[@]}" push -q origin "$top:refs/heads/feat/beach" 2>/dev/null
  "${g[@]}" fetch -q origin; "${g[@]}" branch -q -u origin/feat/beach
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r '"\(.pr) \(.pr_state)"' <<<"$output")" = '2014 OPEN' ]
  "${g[@]}" branch -q --unset-upstream

  # negative control: an open PR whose head does not hold HEAD is not it
  printf 'agent-69\t2125\tMERGED\tPASS\t%s\t-\nfeat/beach\t2014\tOPEN\tPASS\t%s\t-\n' "$old" "$old" > "$LEDGER_DIR/prs.tsv"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .pr <<<"$output")" != 2014 ]
}

@test "end to end: an open PR's fact carries its head, so a new push that is still red is nudged again" {
  landed_fixture
  open_pr FAIL
  local oid; oid="$(git -C "$SANDBOX/wt" rev-parse HEAD)"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .fact <<<"$output")" = "STALLED PR #9 CI red @feat/x@${oid:0:12}" ]
  mark sid-9 "$(jq -r .fact <<<"$output")"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .nudged <<<"$output")" = true ]

  # the agent pushes a fix that is still red: same bucket, new head, new nudge
  git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t commit -q --allow-empty -m 'fix?'
  open_pr FAIL
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  [ "$(jq -r .nudged <<<"$output")" = false ]
}

@test "end to end: a conflicting PR with red checks is not a conflict nudge; with green checks it is, once" {
  conflict_fixture
  local oid; oid="$(git -C "$SANDBOX/wt" rev-parse HEAD)"
  open_pr FAIL
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .conflicts <<<"$output")" = true ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 CI red, conflicts with the default branch' ]
  [ "$(jq -r .fact <<<"$output")" = "STALLED PR #9 CI red, conflicts with the default branch @feat/x@${oid:0:12}" ]

  open_pr PASS
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  local fork; fork="$(git -C "$SANDBOX/wt" merge-base origin/main HEAD)"
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 conflicts with the default branch' ]
  [ "$(jq -r .fact <<<"$output")" = "STALLED PR #9 conflicts with the default branch @feat/x base ${fork:0:12}" ]
  [ "$(jq -r .nudged <<<"$output")" = false ]
  [ "$(jq -r .main_red <<<"$output")" = false ]
  mark sid-9 "$(jq -r .fact <<<"$output")"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .nudged <<<"$output")" = true ]
}

@test "end to end: a validate item's session reads no conflict on the PR it reviews; the author's item does (ar-10712)" {
  # 2026-12-19 the shepherd told validate-after-teh-kblab-6365f0-1434aa54 (dotfiles-agent-9) to merge main into
  # #6369, a head the reviewer must not move: resolving the conflict is the author's code.
  conflict_fixture
  export FLEET_MAIN_TTL=0 MAIN_CACHE="$SANDBOX/cache"
  ledger feat/x '[]'; open_pr PASS
  reviewer_item running validate
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .pr <<<"$output")" = 9 ]
  [ "$(jq -r .conflicts <<<"$output")" != true ]
  [[ "$(jq -r .reason <<<"$output")" != *conflicts* ]]
  [[ "$(jq -r .fact <<<"$output")" != *conflicts* ]]

  # negative controls: a validate item here that reviews another PR, and the same row as the author's
  # item (no validate tag), still read the conflict nudge
  reviewer_item running validate "" o/c#8
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 conflicts with the default branch' ]
  reviewer_item running ""
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .conflicts <<<"$output")" = true ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 conflicts with the default branch' ]
  [[ "$(jq -r .fact <<<"$output")" == "STALLED PR #9 conflicts with the default branch @feat/x base "* ]]
}

@test "end to end: the same conflict at a new head is the same fact; conflicting again after a resolve is new" {
  conflict_fixture
  open_pr PASS
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  local first; first="$(jq -r .fact <<<"$output")"
  mark sid-9 "$first"

  # a push that does not take main in, and main moving on again: still the same conflict
  local g=(git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t)
  echo 1 > "$SANDBOX/wt/b.txt"; "${g[@]}" add b.txt; "${g[@]}" commit -q -m 'more work'
  main_change 'theirs again'
  open_pr PASS
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .fact <<<"$output")" = "$first" ]
  [ "$(jq -r .nudged <<<"$output")" = true ]

  # the session resolves it (merges main in), is clean, then main conflicts with it again
  "${g[@]}" merge -q -X ours origin/main -m 'merge main' >/dev/null
  open_pr PASS
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .conflicts <<<"$output")" = false ]
  main_change 'theirs a third time'
  open_pr PASS
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #9 conflicts with the default branch' ]
  [ "$(jq -r .fact <<<"$output")" != "$first" ]
  [ "$(jq -r .nudged <<<"$output")" = false ]
}

@test "sibling_pr: a check run superseded by a later run of the same check is not CI red (ar-2426)" {
  # 2026-11-14 platform#1551: a pull_request edit ran Task PR gate again, the rollup kept the failed
  # "Task line" beside the passing one, and the row read CI red while gh pr checks was all green.
  git init -q "$SANDBOX/one"; git -C "$SANDBOX/one" remote add origin git@github.com:o/one.git
  gh_script 'cat "$SANDBOX/view.json"'; export SANDBOX MAIN_CACHE="$SANDBOX/cache"; CACHE="$SANDBOX/pass"; mkdir -p "$CACHE"
  check() { printf '{"__typename":"CheckRun","name":"%s","workflowName":"%s","status":"COMPLETED","conclusion":"%s","startedAt":"%s","detailsUrl":"https://github.com/o/three/actions/runs/%s/job/%s"}' "$1" "$2" "$3" "$4" "${6:-$5}" "$5"; }   # <name> <workflow> <conclusion> <started> <job> [run, else the job id]
  view() { printf '{"headRefOid":"abc123","statusCheckRollup":[%s]}\n' "$(IFS=,; echo "$*")" > "$SANDBOX/view.json"; }
  local prs='[{"repo":"o/three","number":3,"state":"OPEN"}]'
  view "$(check 'Task line' 'Task PR gate' FAILURE 2026-11-14T17:26:46Z 11)" "$(check Build CI SUCCESS 2026-11-14T17:26:46Z 12)" \
       "$(check 'Task line' 'Task PR gate' SUCCESS 2026-11-14T17:27:29Z 13)"
  run sibling_pr "$SANDBOX/one" "$prs"
  assert_output "$(printf 'o/three\t3\tPASS\tabc123')"
  # negative controls: the newer run red, and a red check of another name, are still red
  view "$(check 'Task line' 'Task PR gate' SUCCESS 2026-11-14T17:26:46Z 11)" "$(check 'Task line' 'Task PR gate' FAILURE 2026-11-14T17:27:29Z 13)"
  run sibling_pr "$SANDBOX/one" "$prs"
  assert_output "$(printf 'o/three\t3\tFAIL\tabc123')"
  view "$(check 'Task line' 'Task PR gate' SUCCESS 2026-11-14T17:27:29Z 13)" "$(check 'Task line' 'Other gate' FAILURE 2026-11-14T17:26:46Z 11)"
  run sibling_pr "$SANDBOX/one" "$prs"
  assert_output "$(printf 'o/three\t3\tFAIL\tabc123')"
  # a newer run still queued is running, not the older red
  view "$(check 'Task line' 'Task PR gate' FAILURE 2026-11-14T17:26:46Z 11)" \
       '{"name":"Task line","workflowName":"Task PR gate","status":"QUEUED","conclusion":"","startedAt":"0001-01-01T00:00:00Z","detailsUrl":"https://github.com/o/three/actions/runs/14/job/15"}'
  run sibling_pr "$SANDBOX/one" "$prs"
  assert_output "$(printf 'o/three\t3\tPENDING\tabc123')"
  # red names only the newest run's job
  view "$(check 'Task line' 'Task PR gate' FAILURE 2026-11-14T17:26:46Z 11)" "$(check 'Task line' 'Task PR gate' FAILURE 2026-11-14T17:27:29Z 13)"
  [ "$(jq -r "$CI_JQ"' red' "$SANDBOX/view.json")" = 13 ]
  # matrix shards share a name in one run: a failed shard is red whatever a later shard did
  view "$(check Test CI FAILURE 2026-11-14T17:26:46Z 21 20)" "$(check Test CI SUCCESS 2026-11-14T17:27:29Z 22 20)"
  run sibling_pr "$SANDBOX/one" "$prs"
  assert_output "$(printf 'o/three\t3\tFAIL\tabc123')"
  [ "$(jq -r "$CI_JQ"' red' "$SANDBOX/view.json")" = 21 ]
  # a cancelled matrix job of an older run of its workflow, kept under its template name, is no red
  # (dotfiles#2437, ar-3095); one of the newest run still is
  view "$(check 'fast (${{ matrix.n }})' CI CANCELLED 2026-11-14T17:26:46Z 31 30)" "$(check 'fast (1)' CI SUCCESS 2026-11-14T17:27:29Z 41 40)"
  run sibling_pr "$SANDBOX/one" "$prs"
  assert_output "$(printf 'o/three\t3\tPASS\tabc123')"
  view "$(check 'fast (${{ matrix.n }})' CI CANCELLED 2026-11-14T17:26:46Z 41 40)" "$(check 'fast (1)' CI SUCCESS 2026-11-14T17:27:29Z 31 30)"
  run sibling_pr "$SANDBOX/one" "$prs"
  assert_output "$(printf 'o/three\t3\tFAIL\tabc123')"
}
