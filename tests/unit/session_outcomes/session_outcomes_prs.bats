#!/usr/bin/env bats
# agentctl-session-outcomes, PRs and reports: pr-link records, reverts, Forgejo claims, detectors, activity and the worst, ran, ended and card reports.
# One of the tests/unit/session_outcomes/*.bats files, split so CI shards can spread them; the fixtures and setup they share are in common.bash beside it.
# shard-seconds: 92 (estimated by test share of the old session_outcomes.bats; tests/shard.sh reads it until main's table lists this file)

load 'common'

# reverted <number> - so_pr_index over the shared revert fixture, as the store writes it
reverted() {
  gh2store "$REPO_ROOT/.local/src/schedules-sync" o/r < "$BATS_TEST_TMPDIR/revs.json" |
    (. "$REPO_ROOT/.local/lib/session-outcomes.sh"; so_pr_index 7) | jq -r --arg n "$1" '.[$n].reverted'
}

# The shapes the old title-only rule missed. 241 is private #241, which undid #240 by
# re-arming a timer with "Reverts #240" in its body and no revert in its title.
revert_fixture() {
  cat > "$BATS_TEST_TMPDIR/revs.json" <<'EOF'
[{"number":240,"state":"MERGED","title":"chore(agentctl): park the fleet-dispatch timer","body":"","mergedAt":"2026-10-27T14:55:14Z","mergeCommit":{"oid":"1111111aaaa"}},
 {"number":241,"state":"MERGED","title":"chore(agentctl): re-arm the fleet-dispatch timer","body":"Reverts #240: the 2h dispatch loop stays on.","mergedAt":"2026-10-27T14:59:28Z","mergeCommit":{"oid":"2222222bbbb"}},
 {"number":5,"state":"MERGED","title":"feat: five","body":"","mergedAt":"2026-10-27T10:00:00Z","mergeCommit":{"oid":"abcdef1234567"}},
 {"number":50,"state":"MERGED","title":"feat: fifty","body":"","mergedAt":"2026-10-27T10:00:00Z","mergeCommit":{"oid":"5555555cccc"}},
 {"number":60,"state":"MERGED","title":"fix: undo five","body":"This reverts commit abcdef1.","mergedAt":"2026-10-27T12:00:00Z","mergeCommit":{"oid":"6666666dddd"}},
 {"number":61,"state":"MERGED","title":"feat: sixty-one","body":"","mergedAt":"2026-10-27T10:00:00Z","mergeCommit":{"oid":"7777777eeee"}},
 {"number":62,"state":"MERGED","title":"docs: revert-safe parsing","body":"Follows #61.\nWe may revert this later.","mergedAt":"2026-10-27T12:00:00Z","mergeCommit":{"oid":"8888888ffff"}},
 {"number":63,"state":"MERGED","title":"chore: tidy","body":"reverting #50 would break nothing","mergedAt":"2026-10-20T12:00:00Z","mergeCommit":{"oid":"9999999aaaa"}},
 {"number":64,"state":"MERGED","title":"feat: x again","body":"Re-applies #61 (reverted in #62) without the menu change.","mergedAt":"2026-10-27T13:00:00Z","mergeCommit":{"oid":"aaaaaaa1111"}}]
EOF
}

# fj_alias_setup - the transcript prints the public ROOT_URL host (git.public.test), the PR store and the
# project map's forges.forgejo hold the repo under git.example.test; both hosts are in SO_FORGEJO_HOSTS.
fj_alias_setup() {
  fj_setup
  sed -i 's#git\.example\.test#git.public.test#g' "$TR/e.jsonl"
  export SO_FORGEJO_HOSTS="git.example.test git.public.test"
  jq -n '{forges: {forgejo: "git.example.test"}, trackers: {audio: {forgejo: "o/audio"}}}' > "$SANDBOX/map.json"
  export SO_PROJECT_MAP="$SANDBOX/map.json"
}

# One API message split across two records, a commit message that names a
# test command, a test run, a CI poll, an edit, then a message spent after it, ending on a
# write to its own notes, which does not reset the count.
activity_of() {
  # shellcheck source=/dev/null
  . "$SO_LIB_DIR/session-outcomes.sh"
  so_transcript_metrics "$1" | jq -c .activity
}

# worst --by reads rows straight from the outcome store: x1 and x2 are in the window, x3 is 40 days old.
by_rows() {
  mkdir -p "$SO_OUT/wb"
  local old=$((SO_NOW - 40 * 86400)) new=$((SO_NOW - 86400))
  {
    jq -cn --argjson u "$new" '{session_id:"x1",project:"p1",updated_epoch:$u,cost_usd:4,hard_errors:{denied:1},
      guards:{"focus-gate":2,"block-poll":1},uses:{skills:{"wind-down":1,"final-pass":2}}}'
    jq -cn --argjson u "$new" '{session_id:"x2",project:"p2",updated_epoch:$u,cost_usd:2,
      guards:{"focus-gate":1},uses:{skills:{"wind-down":1}}}'
    jq -cn --argjson u "$old" '{session_id:"x3",project:"p1",updated_epoch:$u,cost_usd:6,
      guards:{"focus-gate":9},uses:{skills:{"wind-down":9}}}'
  } > "$SO_OUT/wb/2026-10.jsonl"
}

# bench_fx: fleet-bench stats rows for A (2 nudges, 1 CI red before merge, 30 lines) and for
# a session the registry does not know, which must not become a row.
bench_fx() {
  printf '%s\n' \
    '{"session_id":"sess-a","project":"proj","target":"lab/proj-agent-1:1","plan":"p","phase":"1/1","ticked":1,"minutes":{"WORKING":90,"NEEDS":20},"nudges":2,"escalations":1,"peak_context":150000,"first_epoch":1,"last_epoch":2,"merged":{"prs":1,"lines_added":25,"lines_deleted":5,"ci_runs":3,"ci_reds":1}}' \
    '{"session_id":"sess-zz","project":"other","sampled":false,"merged":null}' > "$BENCH_FX"
}

@test "three sessions -> three lines, WORKED, one PR store read for the one repo and no gh call" {
  run "$SUBJECT" run
  assert_success
  assert_equal "$(lines | wc -l)" 3
  assert_equal "$(outcome)" WORKED
  assert_equal "$(grep -cx 'prs o/r' "$SANDBOX/ss.calls")" 1
  ! grep -q '^gh pr' "$GH_FIXTURE/calls.log" 2>/dev/null || fail "gh was asked for PRs"
  [ -f "$SO_OUT/proj/2026-10.jsonl" ]
}

@test "merged PR kept: A has one merged PR, no revert, a proof row, and did not claim #99" {
  "$SUBJECT" run
  assert_equal "$(field a '[.prs[].number] | join(",")')" 10
  assert_equal "$(field a .prs_merged)" 1
  assert_equal "$(field a .reverted_7d)" 0
  assert_equal "$(field a .board_done.proof)" 1
}

@test "pr-link records: a subagent's PR and a persisted-output PR reach .prs once, also when gh printed it; a malformed record is skipped" {
  cat > "$TR/e.jsonl" <<'EOF2'
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"e1","name":"Agent","input":{"subagent_type":"general-purpose","prompt":"open the PR"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"e1","content":[{"type":"text","text":"Done, the PR is open."}]}]}}
{"type":"pr-link","sessionId":"sess-e","prNumber":20,"prUrl":"https://github.com/o/r/pull/20","prRepository":"o/r"}
{"type":"pr-link","sessionId":"sess-e","prNumber":20,"prUrl":"https://github.com/o/r/pull/20","prRepository":"o/r"}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"e2","name":"Bash","input":{"command":"gh pr create --title 'feat: e' --body x"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"e2","content":"<persisted-output>\nOutput too large (37.6KB). Full output saved to: /tmp/tool-results/e2.txt\n</persisted-output>"}]}}
{"type":"pr-link","sessionId":"sess-e","prNumber":21,"prUrl":"https://github.com/o/r/pull/21","prRepository":"o/r"}
{"type":"pr-link","sessionId":"sess-e","prUrl":"https://github.com/o/r/pull/22"}
{"type":"pr-link","sessionId":"sess-e","prNumber":"23","prRepository":"o/r"}
{"type":"pr-link","sessionId":"sess-e","prNumber":24,"prRepository":""}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"e3","name":"Bash","input":{"command":"gh pr merge 20 --squash -R o/r"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"e3","content":"Squashed and merged pull request o/r#20 (feat: e1)"}]}}
EOF2
  jq -cn --arg t "$TR/e.jsonl" --argjson u "$STOP" \
    '{session_id: "sess-e", project: "proj", transcript: $t, title: "title e", updated: $u, edits: 1, cost_usd: 1, tokens: {total: 100}}' \
    >> "$SO_SESSIONS/proj/sessions.jsonl"
  cat > "$GH_FIXTURE/prs.o-r" <<'EOF2'
[{"number":10,"state":"MERGED","title":"feat: a","mergedAt":"2026-10-19T01:00:00Z"},
 {"number":20,"state":"MERGED","title":"feat: e1","mergedAt":"2026-10-19T03:00:00Z"},
 {"number":21,"state":"MERGED","title":"feat: e","mergedAt":"2026-10-19T04:00:00Z"}]
EOF2
  "$SUBJECT" run
  assert_equal "$(field e '[.prs[].number] | join(",")')" "20,21"
  assert_equal "$(field e .prs_merged)" 2
  assert_equal "$(field a '[.prs[].number] | join(",")')" 10
}

@test "agent-core transcript prs: the claims so_transcript_metrics reports, on every PR fixture (ar-8333)" {
  fj_setup
  # gh and pr apart by an escaped tab, a pr-link record with no gh call, a PR only viewed
  cat > "$TR/t.jsonl" <<'EOF2'
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"cd /x &&\tgh\tpr create --fill"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"https://github.com/o/r/pull/31\n"}]}}
{"type":"pr-link","sessionId":"sess-t","prNumber":32,"prUrl":"https://github.com/o/r/pull/32","prRepository":"o/r"}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t2","name":"Bash","input":{"command":"gh pr view 33 -R o/r"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t2","content":"url: https://github.com/o/r/pull/33"}]}}
EOF2
  . "$REPO_ROOT/.local/lib/session-outcomes.sh"
  local f got claimed=0
  for f in "$TR"/*.jsonl; do
    got="$("$REPO_ROOT/.local/bin/agent-core" transcript prs "$f")"
    assert_equal "$got" "$(so_transcript_metrics "$f" | jq -c '{prs}')"
    [ "$(jq '.prs | length' <<<"$got")" = 0 ] || claimed=$((claimed + 1))
  done
  assert_equal "$claimed" 4
  assert_equal "$("$REPO_ROOT/.local/bin/agent-core" transcript prs "$TR/t.jsonl" | jq -r '[.prs[].number] | join(",")')" "31,32"
}

@test "agent-core transcript prs: a transcript it cannot read fails the call, and so does so_transcript_metrics (ar-8333)" {
  # shellcheck source=/dev/null
  . "$REPO_ROOT/.local/lib/session-outcomes.sh"
  local core="$REPO_ROOT/.local/bin/agent-core"
  run "$core" transcript prs "$TR/missing.jsonl"
  assert_failure
  assert_output --partial "$TR/missing.jsonl: unreadable"
  run so_transcript_metrics "$TR/missing.jsonl"
  assert_failure
  # no built agent-core: the read fails and says so, never a bare ENOENT
  run env SO_LIB="$TR/nolib" bash -c '. "$1/.local/lib/session-outcomes.sh"; SO_LIB="$2"; so_transcript_metrics "$3"' _ "$REPO_ROOT" "$TR/nolib" "$TR/missing.jsonl"
  assert_failure
  assert_output --partial "agent-core is not built at $TR/nolib/../bin/agent-core"
  : > "$TR/empty.jsonl"
  run "$core" transcript prs "$TR/empty.jsonl"
  assert_success
  assert_output '{"prs":[]}'
  # a raw NUL in the file is read as text, the claim after it kept
  { printf '{"type":"user","message":{"content":"x\0y"}}\n'
    printf '%s\n' '{"type":"pr-link","sessionId":"sess-n","prNumber":51,"prUrl":"https://github.com/o/r/pull/51","prRepository":"o/r"}'; } > "$TR/nul.jsonl"
  assert_equal "$("$core" transcript prs "$TR/nul.jsonl" | jq -r '[.prs[].number] | join(",")')" 51
}

@test "so_transcript_metrics: a subagent's PR is in .prs, and an unreadable subagent file fails the call (ar-8333 on P1 ar-5419)" {
  # shellcheck source=/dev/null
  . "$REPO_ROOT/.local/lib/session-outcomes.sh"
  printf '%s\n' '{"type":"pr-link","sessionId":"sess-s","prNumber":41,"prUrl":"https://github.com/o/r/pull/41","prRepository":"o/r"}' > "$TR/s.jsonl"
  mkdir -p "$TR/s/subagents"
  cat > "$TR/s/subagents/agent-1.jsonl" <<'EOF2'
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"g1","name":"Bash","input":{"command":"gh pr create --title 'feat: s' --body x"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"g1","content":"https://github.com/o/r/pull/42\n"}]}}
EOF2
  assert_equal "$(so_transcript_metrics "$TR/s.jsonl" | jq -r '[.prs[].number] | join(",")')" "41,42"
  chmod 000 "$TR/s/subagents/agent-1.jsonl"
  run so_transcript_metrics "$TR/s.jsonl"
  chmod 644 "$TR/s/subagents/agent-1.jsonl"
  assert_failure
}

@test "a PR a subagent opened is the session's even when the parent then viewed it; a session with no subagents is unchanged (P1 ar-5419)" {
  # NEGATIVE CONTROL: before this a coordinator whose subagent opened a PR, and which then ran
  # `gh pr view` on it, dropped the PR (the view filter ate its pr-link).
  cat > "$TR/f.jsonl" <<'EOF2'
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"f1","name":"Agent","input":{"subagent_type":"general-purpose","prompt":"ship phase 1"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"f1","content":[{"type":"text","text":"Merged #40."}]}]}}
{"type":"pr-link","sessionId":"sess-f","prNumber":40,"prUrl":"https://github.com/o/r/pull/40","prRepository":"o/r"}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"f2","name":"Bash","input":{"command":"gh pr view 40 -R o/r --json state"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"f2","content":"{\"state\":\"MERGED\"}"}]}}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"f3","name":"Bash","input":{"command":"gh pr merge 11 --squash -R o/r"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"f3","content":"Squashed and merged pull request o/r#11 (feat: b)"}]}}
EOF2
  mkdir -p "$TR/f/subagents"
  printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"text","text":"read only, no PR"}]}}' > "$TR/f/subagents/agent-0.jsonl"
  cat > "$TR/f/subagents/agent-1.jsonl" <<'EOF2'
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"g1","name":"Bash","input":{"command":"gh pr create --title 'feat: f' --body x"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"g1","content":"https://github.com/o/r/pull/40\n"}]}}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"g2","name":"Bash","input":{"command":"gh pr view 99 -R o/r"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"g2","content":"url: https://github.com/o/r/pull/99"}]}}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"g3","name":"Bash","input":{"command":"gh pr merge 11 --squash -R o/r"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"g3","content":"Squashed and merged pull request o/r#11 (feat: b)"}]}}
EOF2
  jq -cn --arg t "$TR/f.jsonl" --argjson u "$STOP" \
    '{session_id: "sess-f", project: "proj", transcript: $t, title: "title f", updated: $u, edits: 1, cost_usd: 1, tokens: {total: 100}}' \
    >> "$SO_SESSIONS/proj/sessions.jsonl"
  cat > "$GH_FIXTURE/prs.o-r" <<'EOF2'
[{"number":10,"state":"MERGED","title":"feat: a","mergedAt":"2026-10-19T01:00:00Z"},
 {"number":11,"state":"MERGED","title":"feat: b","mergedAt":"2026-10-19T02:00:00Z"},
 {"number":40,"state":"MERGED","title":"feat: f","mergedAt":"2026-10-19T03:00:00Z"},
 {"number":99,"state":"OPEN","title":"someone else","mergedAt":null}]
EOF2
  "$SUBJECT" run
  assert_equal "$(field f '[.prs[].number] | join(",")')" 11,40
  assert_equal "$(field f .prs_merged)" 2
  assert_equal "$(field b '[.prs[].number] | join(",")')" 11
}

@test "an unreadable subagent transcript fails the session's metrics and names the file, never a silent PR-less row (P1 ar-5419)" {
  mkdir -p "$TR/a/subagents"
  printf '%s\n' '{"type":"pr-link","prNumber":10,"prRepository":"o/r"}' > "$TR/a/subagents/agent-1.jsonl"
  chmod 000 "$TR/a/subagents/agent-1.jsonl"
  run "$SUBJECT" run
  chmod 644 "$TR/a/subagents/agent-1.jsonl"
  assert_output --partial "$TR/a/subagents/agent-1.jsonl: unreadable"
  assert_equal "$(field a .transcript)" false
  assert_equal "$(field b '[.prs[].number] | join(",")')" 11
}

@test "pr-link records: a PR the session only viewed or commented on is not claimed, one gh printed or one never named still is" {
  cat > "$TR/v.jsonl" <<'EOF2'
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"v1","name":"Bash","input":{"command":"gh pr view 30 -R o/r --json state,title | head -c 500"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"v1","content":"{\"state\":\"OPEN\"}"}]}}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"v2","name":"Bash","input":{"command":"gh pr comment https://github.com/o/r/pull/31 --body 'quarantined'"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"v2","content":"https://github.com/o/r/pull/31#issuecomment-1"}]}}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"v3","name":"Bash","input":{"command":"gh pr create --title 'feat: v' --body x && gh pr view 32 -R o/r"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"v3","content":"https://github.com/o/r/pull/32"}]}}
{"type":"pr-link","sessionId":"sess-v","prNumber":30,"prUrl":"https://github.com/o/r/pull/30","prRepository":"o/r"}
{"type":"pr-link","sessionId":"sess-v","prNumber":31,"prUrl":"https://github.com/o/r/pull/31","prRepository":"o/r"}
{"type":"pr-link","sessionId":"sess-v","prNumber":32,"prUrl":"https://github.com/o/r/pull/32","prRepository":"o/r"}
{"type":"pr-link","sessionId":"sess-v","prNumber":33,"prUrl":"https://github.com/o/r/pull/33","prRepository":"o/r"}
EOF2
  jq -cn --arg t "$TR/v.jsonl" --argjson u "$STOP" \
    '{session_id: "sess-v", project: "proj", transcript: $t, title: "title v", updated: $u, edits: 1, cost_usd: 1, tokens: {total: 100}}' \
    >> "$SO_SESSIONS/proj/sessions.jsonl"
  cat > "$GH_FIXTURE/prs.o-r" <<'EOF2'
[{"number":10,"state":"MERGED","title":"feat: a","mergedAt":"2026-10-19T01:00:00Z"},
 {"number":30,"state":"OPEN","title":"feat: theirs 30"},
 {"number":31,"state":"OPEN","title":"feat: theirs 31"},
 {"number":32,"state":"MERGED","title":"feat: v","mergedAt":"2026-10-19T03:00:00Z"},
 {"number":33,"state":"MERGED","title":"feat: subagent","mergedAt":"2026-10-19T04:00:00Z"}]
EOF2
  "$SUBJECT" run
  # 30 and 31 were only looked at; 32 was printed by gh pr create; 33 is a subagent's, never named
  assert_equal "$(field v '[.prs[].number] | join(",")')" "32,33"
}

@test "pr-link records: only a command that runs and names the PR first drops it (heredoc, quoted text, a flag value, another repo's PR, checks keep the claim)" {
  cat > "$TR/w.jsonl" <<'EOF2'
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"w1","name":"Bash","input":{"command":"gh pr comment 40 -R o/r --body 'quarantined 2 tests'"}}]}}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"w2","name":"Bash","input":{"command":"cat >> t.bats <<'X'\ngh pr view 41 -R o/r\nX\nrg 'gh pr view 42' x; gh pr checks 43 --interval 10; gh pr view 44 -R other/repo"}}]}}
{"type":"pr-link","sessionId":"sess-w","prNumber":2,"prUrl":"https://github.com/o/r/pull/2","prRepository":"o/r"}
{"type":"pr-link","sessionId":"sess-w","prNumber":10,"prUrl":"https://github.com/o/r/pull/10","prRepository":"o/r"}
{"type":"pr-link","sessionId":"sess-w","prNumber":40,"prUrl":"https://github.com/o/r/pull/40","prRepository":"o/r"}
{"type":"pr-link","sessionId":"sess-w","prNumber":41,"prUrl":"https://github.com/o/r/pull/41","prRepository":"o/r"}
{"type":"pr-link","sessionId":"sess-w","prNumber":42,"prUrl":"https://github.com/o/r/pull/42","prRepository":"o/r"}
{"type":"pr-link","sessionId":"sess-w","prNumber":43,"prUrl":"https://github.com/o/r/pull/43","prRepository":"o/r"}
{"type":"pr-link","sessionId":"sess-w","prNumber":44,"prUrl":"https://github.com/o/r/pull/44","prRepository":"o/r"}
EOF2
  jq -cn --arg t "$TR/w.jsonl" --argjson u "$STOP" \
    '{session_id: "sess-w", project: "proj", transcript: $t, title: "title w", updated: $u, edits: 1, cost_usd: 1, tokens: {total: 100}}' \
    >> "$SO_SESSIONS/proj/sessions.jsonl"
  cat > "$GH_FIXTURE/prs.o-r" <<'EOF2'
[{"number":2,"state":"MERGED","title":"feat: two","mergedAt":"2026-10-19T01:00:00Z"},
 {"number":10,"state":"MERGED","title":"feat: a","mergedAt":"2026-10-19T01:30:00Z"},
 {"number":40,"state":"OPEN","title":"feat: theirs"},
 {"number":41,"state":"MERGED","title":"feat: 41","mergedAt":"2026-10-19T02:00:00Z"},
 {"number":42,"state":"MERGED","title":"feat: 42","mergedAt":"2026-10-19T03:00:00Z"},
 {"number":43,"state":"MERGED","title":"feat: 43","mergedAt":"2026-10-19T04:00:00Z"},
 {"number":44,"state":"MERGED","title":"feat: 44","mergedAt":"2026-10-19T05:00:00Z"}]
EOF2
  "$SUBJECT" run
  # 40 is the only one a command ran against: 41 and 42 are text, 2 and 10 are a flag value and a body word, 44 is another repo's
  assert_equal "$(field w '[.prs[].number] | join(",")')" "2,10,41,42,43,44"
}

@test "a claim in a repo the PR store does not list (a fixture's pr-link, a search's output) is dropped and named, the run still WORKED" {
  cat > "$TR/f.jsonl" <<'EOF2'
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"g1","name":"Bash","input":{"command":"rg -n 'gh pr create|pull/' tests/unit/x.bats"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"g1","content":"36: https://github.com/x/fixture/pull/10"}]}}
{"type":"pr-link","sessionId":"sess-f","prNumber":99,"prUrl":"https://github.com/x/fixture/pull/99","prRepository":"x/fixture"}
{"type":"pr-link","sessionId":"sess-f","prNumber":10,"prUrl":"https://github.com/o/r/pull/10","prRepository":"o/r"}
EOF2
  jq -cn --arg t "$TR/f.jsonl" --argjson u "$STOP" \
    '{session_id: "sess-f", project: "proj", transcript: $t, title: "title f", updated: $u, edits: 1, cost_usd: 1, tokens: {total: 100}}' \
    >> "$SO_SESSIONS/proj/sessions.jsonl"
  touch "$GH_FIXTURE/prs.x-fixture.unlisted"
  run "$SUBJECT" run
  assert_success
  assert_output --partial "claims dropped, not in the PR store: x/fixture"
  assert_equal "$(outcome)" WORKED
  assert_equal "$(field f '[.prs[] | "\(.repo)#\(.number)"] | join(",")')" "o/r#10"
  assert_equal "$(field a '[.prs[].number] | join(",")')" 10
  # negative control: a listed repo the store is stale for is no missing repo, it stalls the run
  rm "$GH_FIXTURE/prs.x-fixture.unlisted"; touch "$GH_FIXTURE/prs.x-fixture.fail"
  rm -rf "$SO_OUT"
  run "$SUBJECT" run
  assert_failure
  assert_equal "$(outcome)" STALLED
}

@test "reverted PR: B's #11 is reverted by #12 within the window" {
  "$SUBJECT" run
  assert_equal "$(field b '.prs[0].number')" 11
  assert_equal "$(field b .reverted_7d)" 1
}

@test "hard errors: C counts the flagged API error only, the interrupt, the denial, the lesson" {
  "$SUBJECT" run
  assert_equal "$(field c .hard_errors.api_error)" 1
  assert_equal "$(field c .hard_errors.denied)" 1
  assert_equal "$(field c .corrections.interrupts)" 1
  assert_equal "$(field c .corrections.lessons_written)" 1
  assert_equal "$(field c '.prs | length')" 0
}

@test "a headless runner files under _runner and its lesson is not a correction" {
  "$SUBJECT" run
  [ -f "$SO_OUT/_runner/2026-10.jsonl" ]
  assert_equal "$(field d .project)" _runner
  assert_equal "$(field d .runner)" true
  assert_equal "$(field d .corrections)" null
  assert_equal "$(field c .runner)" false
  # no calls.jsonl line names it, so its agent is unknown rather than guessed
  assert_equal "$(field d .agent)" null
}

@test "a runner session carries the agent calls.jsonl names for it; a human session never does" {
  mkdir -p "$AGENTCTL_STATE_DIR"
  # sess-c is interactive: a stray call line on its id must not make it a runner
  printf '%s\n' '{"id":"c1","agent":"dream","session_id":"sess-d"}' '{"id":"c2","agent":"ask-judge","session_id":"sess-c"}' \
    '{"id":"c3","agent":"dream"}' > "$AGENTCTL_STATE_DIR/calls.jsonl"
  AGENTCTL_CALLS="$AGENTCTL_STATE_DIR/calls.jsonl" "$SUBJECT" run
  assert_equal "$(field d .agent)" dream
  assert_equal "$(field c .agent)" null
  assert_equal "$(field a .agent)" null
}

@test "revert in a body: #241 Reverts #240" {
  revert_fixture
  assert_equal "$(reverted 240)" true
  assert_equal "$(reverted 241)" false
}

@test "revert by commit: This reverts commit <sha> of #5's merge commit, not #50" {
  revert_fixture
  assert_equal "$(reverted 5)" true
  assert_equal "$(reverted 50)" false
}

@test "not a revert: revert-safe, a revert word on another line, reverted in #N, outside the window" {
  revert_fixture
  assert_equal "$(reverted 61)" false
  assert_equal "$(reverted 62)" false
}

@test "second run is NOOP and writes nothing" {
  "$SUBJECT" run
  run "$SUBJECT" run
  assert_success
  assert_equal "$(outcome)" NOOP
  assert_equal "$(lines | wc -l)" 3
}

@test "run --all observes every session again, so a fixed detector reaches final rows" {
  "$SUBJECT" run
  local before; before=$(cat "$SO_OUT"/*/*.jsonl | wc -l)
  SO_NOW=$((SO_NOW + 60)) run "$SUBJECT" run --all
  assert_success
  assert_equal "$(outcome)" WORKED
  assert_equal "$(cat "$SO_OUT"/*/*.jsonl | wc -l)" $((before * 2))
}

@test "run with an unknown arg fails and writes nothing" {
  run "$SUBJECT" run --bogus
  assert_failure 2
  [ ! -d "$SO_OUT/proj" ]
}

@test "turning FINAL_DAYS old re-observes once with final=true" {
  "$SUBJECT" run
  assert_equal "$(field a .final)" false
  SO_NOW=$((SO_NOW + 8 * 86400)) "$SUBJECT" run
  assert_equal "$(lines | wc -l)" 6
  assert_equal "$(field a .final)" true
  SO_NOW=$((SO_NOW + 9 * 86400)) run "$SUBJECT" run
  assert_equal "$(outcome)" NOOP
}

@test "a stale PR store for a due session's repo is STALLED, exits 1, and writes nothing" {
  touch "$GH_FIXTURE/prs.o-r.fail"
  run "$SUBJECT" run
  assert_failure
  assert_equal "$(outcome)" STALLED
  [ ! -d "$SO_OUT/proj" ]
}

@test "SO_PR_JQ: pr_cmd takes gh pr create|merge and a POST to a Forgejo pulls API; pr_refs keys a Forgejo PR by host/owner/repo" {
  # shellcheck source=/dev/null
  . "$SO_LIB_DIR/session-outcomes.sh"
  cmd() { jq -rn --arg c "$1" "$SO_PR_JQ"'$c | pr_cmd'; }
  assert_equal "$(cmd 'gh pr create --fill')" true
  assert_equal "$(cmd 'gh pr merge 3 --squash')" true
  assert_equal "$(cmd 'curl -X POST https://h/api/v1/repos/o/r/pulls')" true
  assert_equal "$(cmd 'curl --data @b.json "$API/pulls" # API=https://h/api/v1/repos/o/r')" true
  assert_equal "$(cmd 'curl -s -X POST -H "Authorization: token $TOKEN" -d @/tmp/pr.json "$API/pulls" | jq -r .html_url')" true
  assert_equal "$(cmd "curl -s -d'{\"Do\":\"squash\"}' \"\$API/pulls/12/merge\"")" true
  assert_equal "$(cmd 'curl -s https://h/api/v1/repos/o/r/pulls/7')" false
  assert_equal "$(cmd 'curl -X POST https://h/api/v1/repos/o/r/issues')" false
  assert_equal "$(cmd 'curl -X POST -d @r.json "$API/pulls/12/reviews"')" false
  assert_equal "$(cmd 'curl -X POST -d @c.json "$API/issues/12/comments"')" false
  assert_equal "$(cmd 'gh pr view 9')" false
  # run as a command: after a separator, sh -c, assignments or a wrapper; a search or quote is not one
  assert_equal "$(cmd 'cd w && GH_TOKEN=$(t) gh pr create --title "a b"')" true
  assert_equal "$(cmd 'bash -lc "gh pr merge 3"')" true
  assert_equal "$(cmd "ssh mini 'gh pr create --fill'")" true
  assert_equal "$(cmd 'if x; then timeout 30 gh pr merge 3; fi')" true
  assert_equal "$(cmd 'GH_TOKEN=$(rbw get x) sudo gh pr create')" true
  assert_equal "$(cmd $'git push\ngh pr create --fill')" true
  assert_equal "$(cmd $'git commit -m "$(cat <<\'E\'\nsay "hi\nE\n)" && gh pr create')" true
  assert_equal "$(cmd "rg -n 'gh pr create|pull/' tests/unit/session_outcomes.bats")" false
  assert_equal "$(cmd 'grep -c "gh pr merge" x')" false
  assert_equal "$(cmd 'echo gh pr create')" false
  # an assignment's value is matched one way, so 60 quoted and $(...) values do not hit jq's retry limit (ar-920)
  local i many=""
  for i in $(seq 20); do many+="A$i=\"x\" B$i=\$(y) C$i='z' "; done
  assert_equal "$(cmd "${many}gh pr view 9" 2>&1)" false
  assert_equal "$(cmd "${many}gh pr create" 2>&1)" true
  assert_equal "$(cmd 'X="a"b Y=a"b c" Z= gh pr merge 3')" true
  assert_equal "$(cmd "MSG=don't gh pr create")" true
  assert_equal "$(cmd 'X=$(a P=$HOME gh pr merge 3')" true
  refs() { jq -cn --arg t "$1" "$SO_PR_JQ"'$t | pr_refs'; }
  assert_equal "$(refs 'https://github.com/o/r/pull/10')" '[{"repo":"o/r","number":10}]'
  assert_equal "$(refs 'Squashed and merged pull request o/r#11 (x)')" '[{"repo":"o/r","number":11}]'
  assert_equal "$(refs '{"html_url":"https://git.example.test/o/audio/pulls/12","diff_url":"https://git.example.test/o/audio/pulls/12.diff"}')" '[{"repo":"git.example.test/o/audio","number":12}]'
  assert_equal "$(refs 'https://github.com/o/r/pulls/3 https://h/api/v1/repos/o/r/pulls/4')" '[]'
}

@test "a Forgejo PR: claimed from its create's html_url, read from the PR store under host/owner/repo, merged; a GET is not claimed" {
  fj_setup
  run "$SUBJECT" run
  assert_success
  assert_equal "$(outcome)" WORKED
  assert_equal "$(field e '[.prs[] | "\(.repo)#\(.number) \(.state)"] | join(",")')" "git.example.test/o/audio#12 MERGED"
  assert_equal "$(field e .prs_merged)" 1
  assert_equal "$(grep -cx 'prs git.example.test/o/audio' "$SANDBOX/ss.calls")" 1
  # GitHub sessions are untouched beside it
  assert_equal "$(field a '[.prs[].number] | join(",")')" 10
  assert_equal "$(field a .prs_merged)" 1
}

@test "a Forgejo repo the PR store cannot answer for holds that session back, writes the rest, and a later run records it" {
  fj_setup
  touch "$GH_FIXTURE/prs.git.example.test-o-audio.fail"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(outcome)" WORKED
  assert_equal "$(field e .session_id)" null
  assert_equal "$(field a .prs_merged)" 1
  tail -1 "$AGENTCTL_STATE_DIR/session-outcomes/activity.log" | grep -q 'forgejo: git.example.test/o/audio: PR store last synced .*; 1 session(s) held for the next run'

  rm "$GH_FIXTURE/prs.git.example.test-o-audio.fail"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(field e '[.prs[] | "\(.repo)#\(.number) \(.state)"] | join(",")')" "git.example.test/o/audio#12 MERGED"
}

@test "a Forgejo repo the PR store does not list: its claims are dropped, the report names it, nothing is held" {
  fj_setup
  touch "$GH_FIXTURE/prs.git.example.test-o-audio.unlisted"
  run "$SUBJECT" run
  assert_success
  assert_output --partial "claims dropped, not in the PR store: git.example.test/o/audio"
  assert_equal "$(field e '.prs | length')" 0
}

@test "a Forgejo claim printed with the public ROOT_URL host reads the PR store's repo: one alias list, SO_FORGEJO_HOSTS" {
  fj_alias_setup
  run "$SUBJECT" run
  assert_success
  assert_equal "$(outcome)" WORKED
  assert_equal "$(field e '[.prs[] | "\(.repo)#\(.number) \(.state)"] | join(",")')" "git.example.test/o/audio#12 MERGED"
  assert_equal "$(field e .prs_merged)" 1
  refute_output --partial "claims dropped"
  assert_equal "$(grep -c 'git.public.test' "$SANDBOX/ss.calls" || true)" 0
}

@test "a host SO_FORGEJO_HOSTS does not list is no alias: its claim is dropped and named" {
  fj_alias_setup
  export SO_FORGEJO_HOSTS="git.example.test"
  touch "$GH_FIXTURE/prs.git.public.test-o-audio.unlisted"
  run "$SUBJECT" run
  assert_success
  assert_output --partial "claims dropped, not in the PR store: git.public.test/o/audio"
}

# moved_setup -> sess-m claims PR 20 on Kblack0610/.dotfiles and sess-n PR 21 on kblack0610-lab/.dotfiles, two
# old slugs the store does not list; the store holds both PRs under NewOrg/.dotfiles.
moved_setup() {
  local s n slug
  for s in m:20:Kblack0610 n:21:kblack0610-lab; do
    IFS=: read -r s n slug <<<"$s"
    cat > "$TR/$s.jsonl" <<EOF2
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"${s}1","name":"Bash","input":{"command":"gh pr create --title 'fix: $s' --body x"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"${s}1","content":"https://github.com/$slug/.dotfiles/pull/$n\\n"}]}}
EOF2
    jq -cn --arg t "$TR/$s.jsonl" --arg s "$s" --argjson u "$STOP" \
      '{session_id: "sess-\($s)", project: "proj", transcript: $t, title: "title \($s)", updated: $u, edits: 1, cost_usd: 1, tokens: {total: 100}}' \
      >> "$SO_SESSIONS/proj/sessions.jsonl"
    touch "$GH_FIXTURE/prs.$slug-.dotfiles.unlisted"
  done
  printf '[{"number":20,"state":"MERGED","title":"fix: m","mergedAt":"2026-10-19T03:00:00Z"},{"number":21,"state":"MERGED","title":"fix: n","mergedAt":"2026-10-19T03:00:00Z"}]\n' \
    > "$GH_FIXTURE/prs.NewOrg-.dotfiles"
}

@test "a claim on either old slug of a moved repo is counted under the slug GitHub answers now, not dropped (ar-8857)" {
  moved_setup
  gh_script <<'EOF2'
echo "$*" >> "$GH_FIXTURE/gh.calls"
case "$*" in
  "api repos/Kblack0610/.dotfiles --jq .full_name"|"api repos/kblack0610-lab/.dotfiles --jq .full_name") echo NewOrg/.dotfiles ;;
  *) exit 1 ;;
esac
EOF2
  run "$SUBJECT" run
  assert_success
  assert_equal "$(outcome)" WORKED
  refute_output --partial "claims dropped"
  assert_equal "$(field m '[.prs[] | "\(.repo)#\(.number) \(.state)"] | join(",")')" "NewOrg/.dotfiles#20 MERGED"
  assert_equal "$(field n '[.prs[] | "\(.repo)#\(.number) \(.state)"] | join(",")')" "NewOrg/.dotfiles#21 MERGED"
  assert_equal "$(field m .prs_merged)" 1
  # The new slug is read once, each move is asked of GitHub once, and the answer is kept (repo_moved).
  assert_equal "$(grep -c '^prs NewOrg/.dotfiles' "$SANDBOX/ss.calls")" 1
  assert_equal "$(grep -c '^api repos/' "$GH_FIXTURE/gh.calls")" 2
  assert_equal "$(cat "$XDG_CACHE_HOME/repo-moved/kblack0610_.dotfiles")" NewOrg/.dotfiles
}

@test "a claim on a repo GitHub does not say moved is still dropped and named (ar-8857)" {
  moved_setup
  gh_script 'exit 1'
  run "$SUBJECT" run
  assert_success
  assert_output --partial "claims dropped, not in the PR store: "
  assert_output --partial "Kblack0610/.dotfiles"
  assert_output --partial "kblack0610-lab/.dotfiles"
  refute_output --partial "NewOrg"
  assert_equal "$(field m '.prs | length')" 0
}

@test "fleet-forge canon-claims: only a listed alias host is rewritten; GitHub claims, other hosts and a null metrics pass through" {
  # shellcheck source=/dev/null
  . "$REPO_ROOT/.local/lib/origin-repo.sh"
  export SO_FORGEJO_HOSTS="git.example.test GIT.public.test"
  printf '{"forges":{"forgejo":"git.example.test"}}' > "$BATS_TEST_TMPDIR/m.json"
  printf '%s\n' '{"prs":[{"repo":"git.public.test/o/r","number":1},{"repo":"git.example.test/o/r","number":1},{"repo":"o/r","number":2},{"repo":"git.other.test/o/r","number":3}]}' null > "$BATS_TEST_TMPDIR/in.jsonl"
  run fleet_forge canon-claims "$BATS_TEST_TMPDIR/m.json" "$BATS_TEST_TMPDIR/in.jsonl"
  assert_success
  assert_output "$(printf '%s\n' '{"prs":[{"repo":"git.example.test/o/r","number":1},{"repo":"git.example.test/o/r","number":1},{"repo":"o/r","number":2},{"repo":"git.other.test/o/r","number":3}]}' null)"
  run fleet_forge canon-claims "$BATS_TEST_TMPDIR/none.json" "$BATS_TEST_TMPDIR/in.jsonl"
  assert_success
  assert_line --index 0 --partial '{"prs":[{"repo":"git.public.test/o/r","number":1}'
  # a project map that does not parse fails the call, never a pass-through
  printf '{' > "$BATS_TEST_TMPDIR/bad.json"
  run fleet_forge canon-claims "$BATS_TEST_TMPDIR/bad.json" "$BATS_TEST_TMPDIR/in.jsonl"
  assert_failure
}

@test "so_rework_repos: a Forgejo clone on any alias host is keyed by the store's host, so its PRs find their clone and project (ar-883)" {
  # shellcheck source=/dev/null
  . "$REPO_ROOT/.local/lib/session-outcomes.sh"
  export SO_FORGEJO_HOSTS="git.example.test git.public.test"
  local d
  for d in gh fj other; do git init -q "$BATS_TEST_TMPDIR/$d"; done
  git -C "$BATS_TEST_TMPDIR/gh" remote add origin git@github.com:o/r.git
  git -C "$BATS_TEST_TMPDIR/fj" remote add origin ssh://git@git.public.test:2222/o/audio.git
  git -C "$BATS_TEST_TMPDIR/other" remote add origin https://git.other.test/o/x.git
  jq -n --arg t "$BATS_TEST_TMPDIR" '{forges: {forgejo: "git.example.test"}, paths: {"\($t)/gh": "a", "\($t)/fj": "audio", "\($t)/other": "x"}}' > "$BATS_TEST_TMPDIR/m.json"
  run so_rework_repos "$BATS_TEST_TMPDIR/m.json"
  assert_success
  assert_output "$(printf 'git.example.test/o/audio\t%s/fj\no/r\t%s/gh' "$BATS_TEST_TMPDIR" "$BATS_TEST_TMPDIR")"
  # Negative control: with no alias list the Forgejo clone is left out, as any other host is.
  unset SO_CANON_ALIASES SO_CANON_STORE; export SO_FORGEJO_HOSTS=""
  run so_rework_repos "$BATS_TEST_TMPDIR/m.json"
  assert_output "$(printf 'o/r\t%s/gh' "$BATS_TEST_TMPDIR")"
}

@test "a dropped claim in a repo the project map lists is a hard error: the run writes the rest, holds that session, ends STALLED naming the repo" {
  fj_alias_setup
  touch "$GH_FIXTURE/prs.git.example.test-o-audio.unlisted"
  run "$SUBJECT" run
  assert_failure
  assert_output --partial "the PR store lacks repos the project map lists, their sessions held: git.example.test/o/audio"
  assert_equal "$(outcome)" STALLED
  assert_equal "$(field e .session_id)" null
  assert_equal "$(field a .prs_merged)" 1
  # an unreadable project map is no "nothing is mapped": the run stalls rather than drop the claim as a note
  printf 'not json' > "$SANDBOX/bad.json"; SO_PROJECT_MAP="$SANDBOX/bad.json" run "$SUBJECT" run
  assert_failure
  assert_output --partial "could not read the Forgejo host and aliases"
  # negative control: the same drop for a repo the map does not list stays a note
  jq 'del(.trackers.audio)' "$SANDBOX/map.json" > "$SANDBOX/map2.json"; export SO_PROJECT_MAP="$SANDBOX/map2.json"
  run "$SUBJECT" run
  assert_success
  assert_output --partial "claims dropped, not in the PR store: git.example.test/o/audio"
}

@test "so_ledger_repo: HOST/OWNER/REPO is the ledger's forgejo:OWNER/REPO; any other shape is rc 1 and prints nothing" {
  # shellcheck source=/dev/null
  . "$SO_LIB_DIR/session-outcomes.sh"
  assert_equal "$(so_ledger_repo forge.test/o/r)" forgejo:o/r
  run so_ledger_repo o/r
  assert_failure 1
  assert_output ""
}

@test "so_forgejo_hosts: SO_FORGEJO_HOSTS when set, even empty; else the runner conf's" {
  # shellcheck source=/dev/null
  . "$SO_LIB_DIR/session-outcomes.sh"
  mkdir -p "$BATS_TEST_TMPDIR/conf"
  printf 'NAME=nightly-measure\nSO_FORGEJO_HOSTS="a.test b.test"\n' > "$BATS_TEST_TMPDIR/conf/nightly-measure.conf"
  export AGENTCTL_CONF_DIR="$BATS_TEST_TMPDIR/conf"
  unset SO_FORGEJO_HOSTS
  assert_equal "$(so_forgejo_hosts)" "a.test b.test"
  assert_equal "$(SO_FORGEJO_HOSTS='' so_forgejo_hosts)" ""
  assert_equal "$(SO_FORGEJO_HOSTS=c.test so_forgejo_hosts)" c.test
  assert_equal "$(AGENTCTL_CONF_DIR="$BATS_TEST_TMPDIR/none" so_forgejo_hosts)" ""
}

@test "activity: tool calls, test runs and CI polls come from the commands, each message's tokens once" {
  cat > "$TR/act.jsonl" <<'EOF'
{"type":"assistant","message":{"id":"m1","usage":{"input_tokens":1,"cache_read_input_tokens":10,"cache_creation_input_tokens":2,"output_tokens":3},"content":[{"type":"text","text":"x"}]}}
{"type":"assistant","message":{"id":"m1","usage":{"input_tokens":1,"cache_read_input_tokens":10,"cache_creation_input_tokens":2,"output_tokens":3},"content":[{"type":"tool_use","id":"a","name":"Bash","input":{"command":"git commit -m 'make test and bats pass'"}}]}}
{"type":"assistant","message":{"id":"m2","usage":{"output_tokens":100},"content":[{"type":"tool_use","id":"b","name":"Bash","input":{"command":"cd x && FOO=1 timeout 60 scripts/test/run.sh Bar"}},{"type":"tool_use","id":"c","name":"Edit","input":{"file_path":"/repo/a.sh"}}]}}
{"type":"assistant","message":{"id":"m3","usage":{"output_tokens":7},"content":[{"type":"tool_use","id":"d","name":"Bash","input":{"command":"gh pr checks 5 --watch"}},{"type":"tool_use","id":"e","name":"Write","input":{"file_path":"/home/u/.agent/lessons/p.md"}}]}}
EOF
  run activity_of "$TR/act.jsonl"
  assert_output '{"tool_calls":5,"edit_calls":2,"test_runs":1,"ci_polls":1,"api_messages":3,"tokens":123,"tokens_after_last_edit":7,"compactions":{"auto":0,"manual":0}}'
}

@test "plan_gate: counts every ExitPlanMode and only the gate's own denials" {
  cat > "$TR/gate.jsonl" <<'EOF'
{"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","id":"a","name":"ExitPlanMode","input":{"plan":"x"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"a","is_error":true,"content":"PreToolUse:ExitPlanMode hook error: plan-standard: 2 gap(s) for p (infra). Fix the plan file and call ExitPlanMode again."}]}}
{"type":"assistant","message":{"id":"m2","content":[{"type":"tool_use","id":"b","name":"ExitPlanMode","input":{"plan":"x"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"b","is_error":true,"content":"The user doesn't want to proceed with this tool use."}]}}
{"type":"assistant","message":{"id":"m3","content":[{"type":"tool_use","id":"c","name":"Bash","input":{"command":"ls"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"c","is_error":true,"content":"PreToolUse:Bash hook error: plan-standard: not this tool"}]}}
EOF
  run bash -c ". '$SO_LIB_DIR/session-outcomes.sh'; so_transcript_metrics '$TR/gate.jsonl' | jq -c .plan_gate"
  assert_output '{"exits":2,"denied":1}'
}

@test "guards: each hook denial counted by the name its reason leads with, PreToolUse and Stop alike" {
  cat > "$TR/guards.jsonl" <<'EOF'
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"a","is_error":true,"content":"PreToolUse:Bash hook error: block-poll: This foreground loop polls"}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"b","is_error":true,"content":"PreToolUse:Bash hook error: block-poll: `gh run watch` polls"}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"c","is_error":true,"content":"PreToolUse:ExitPlanMode hook error: plan-standard: 1 gap(s)"}]}}
{"type":"user","message":{"content":"Stop hook feedback:\nfocus-gate: this session edited files"}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"d","is_error":true,"content":"PreToolUse:Bash hook error: Use uv add instead of bare pip."}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"e","is_error":false,"content":"PreToolUse:Bash hook error: block-poll: quoted in output"}]}}
{"type":"user","message":{"content":"please mention Stop hook feedback:\nfocus-gate: in the doc"}}
EOF
  run bash -c ". '$SO_LIB_DIR/session-outcomes.sh'; so_transcript_metrics '$TR/guards.jsonl' | jq -c '[.guards, .plan_gate.denied]'"
  assert_output '[{"block-poll":2,"plan-standard":1,"focus-gate":1},1]'
}

@test "lesson_hits: a sig counts Bash commands only on days after its date; an anchored sig skips a grep for it; a bad regex never crashes" {
  cat > "$TR/sig.jsonl" <<'EOF'
{"type":"assistant","timestamp":"2026-10-02T09:00:00Z","message":{"id":"m1","content":[{"type":"tool_use","id":"a","name":"Bash","input":{"command":"killall node"}}]}}
{"type":"assistant","timestamp":"2026-10-03T09:00:00Z","message":{"id":"m2","content":[{"type":"tool_use","id":"b","name":"Bash","input":{"command":"cd x && killall node"}}]}}
{"type":"assistant","timestamp":"2026-10-04T09:00:00Z","message":{"id":"m3","content":[{"type":"tool_use","id":"c","name":"Bash","input":{"command":"killall vite"}}]}}
{"type":"assistant","timestamp":"2026-10-04T10:00:00Z","message":{"id":"m4","content":[{"type":"tool_use","id":"d","name":"Bash","input":{"command":"grep -rn 'killall node' ~/.agent/lessons"}}]}}
{"type":"assistant","timestamp":"2026-10-04T11:00:00Z","message":{"id":"m5","content":[{"type":"tool_use","id":"e","name":"Read","input":{"file_path":"killall"}}]}}
EOF
  sigs='[{"sig":"(^|[;&|]\\s*)killall\\s","since":"2026-10-02"},{"sig":"([","since":"2026-01-01"}]'
  run bash -c ". '$SO_LIB_DIR/session-outcomes.sh'; so_transcript_metrics '$TR/sig.jsonl' '$sigs' | jq -c .lesson_hits"
  assert_success
  assert_output '{"(^|[;&|]\\s*)killall\\s":2}'
  run bash -c ". '$SO_LIB_DIR/session-outcomes.sh'; so_transcript_metrics '$TR/sig.jsonl' | jq -c .lesson_hits"
  assert_output '{}'
}

@test "so_lesson_sigs: one entry per sig with its earliest date, file and bolded claim; lessons without a sig are left out" {
  L="$BATS_TEST_TMPDIR/lessons"; mkdir -p "$L"
  cat > "$L/a.md" <<'EOF'
- **2026-10-02** **Never killall node; name the pid.** It took the shared dev server down. <!-- sig:2026-10-02 (^|[;&|]\s*)killall\s -->
- **2026-10-03** a lesson with no sig
EOF
  cat > "$L/b.md" <<'EOF'
- killall again, written later in another project <!-- sig:2026-10-09 (^|[;&|]\s*)killall\s -->
- 2026-10-04: **Bare date form.** x <!-- sig:2026-10-04 bare -->
EOF
  run bash -c ". '$SO_LIB_DIR/session-outcomes.sh'; so_lesson_sigs '$L' | jq -c '.[]'"
  assert_success
  assert_output - <<'EOF'
{"sig":"(^|[;&|]\\s*)killall\\s","since":"2026-10-02","file":"a.md","claim":"Never killall node; name the pid."}
{"sig":"bare","since":"2026-10-04","file":"b.md","claim":"Bare date form."}
EOF
  run bash -c ". '$SO_LIB_DIR/session-outcomes.sh'; so_lesson_sigs '$BATS_TEST_TMPDIR/none' | jq -c ."
  assert_output '[]'
}

@test "so_lesson_seen: the highest seen marker in each lesson (the later on a tie), keyed by the lesson the lessons parser puts it in, title without markers; a file with no lesson, or none, is []; a failed parse fails" {
  L="$BATS_TEST_TMPDIR/lessons"; mkdir -p "$L"
  cat > "$L/a.md" <<'EOF'
# Lessons

## 2026-10-02

- **Never killall node.** It took the dev server down.
  <!-- seen:2 2026-11-01 -->
  <!-- seen:3 2026-11-05 -->
  <!-- seen:3 2026-11-07 -->
- **A lesson not seen.** why
- **Marker on the title line.** why <!-- seen:2 2026-11-03 -->

## A titled lesson

Text.
<!-- seen:1 2026-11-02 -->
EOF
  printf -- '- 2026-10-01: **No marker.** x\n' > "$L/b.md"
  printf -- '# Lessons\n\n<!-- seen:5 2026-11-05 -->\n' > "$L/c.md"
  run bash -c ". '$SO_LIB_DIR/session-outcomes.sh'; so_lesson_seen '$L' | jq -c 'sort_by(.seen) | .[]'"
  assert_success
  assert_output - <<'EOF'
{"title":"A titled lesson","seen":1,"last":"2026-11-02","claim":"A titled lesson","file":"a.md"}
{"title":"**Marker on the title line.** why","seen":2,"last":"2026-11-03","claim":"Marker on the title line.","file":"a.md"}
{"title":"**Never killall node.** It took the dev server down.","seen":3,"last":"2026-11-07","claim":"Never killall node.","file":"a.md"}
EOF
  run bash -c ". '$SO_LIB_DIR/session-outcomes.sh'; so_lesson_seen '$BATS_TEST_TMPDIR/none'"
  assert_output '[]'
  run bash -c ". '$SO_LIB_DIR/session-outcomes.sh'; SO_LESSONS_CMD=false so_lesson_seen '$L'"
  assert_failure
}

@test "activity: a commit ends the edit count, for edits made through Bash" {
  cat > "$TR/act.jsonl" <<'EOF'
{"type":"assistant","message":{"id":"m1","usage":{"output_tokens":100},"content":[{"type":"tool_use","id":"a","name":"Bash","input":{"command":"git add -A && git commit -m x"}}]}}
{"type":"assistant","message":{"id":"m2","usage":{"output_tokens":7},"content":[{"type":"text","text":"done"}]}}
EOF
  run activity_of "$TR/act.jsonl"
  assert_output --partial '"tokens_after_last_edit":7'
}

@test "activity: edit_calls counts edit tool calls only, not lines or Bash that name an edit tool" {
  cat > "$TR/act.jsonl" <<'EOF'
{"type":"system","subtype":"api-request-shape","tools":[{"name":"Edit"},{"name":"Write"},{"name":"MultiEdit"},{"name":"NotebookEdit"}]}
{"type":"user","message":{"content":"use the Edit and Write tools"}}
{"type":"assistant","message":{"id":"m1","usage":{"output_tokens":9},"content":[{"type":"text","text":"Edit Write"},{"type":"tool_use","id":"a","name":"Bash","input":{"command":"echo Edit Write"}}]}}
EOF
  run activity_of "$TR/act.jsonl"
  assert_output --partial '"edit_calls":0'
  cat >> "$TR/act.jsonl" <<'EOF'
{"type":"assistant","message":{"id":"m2","usage":{"output_tokens":1},"content":[{"type":"tool_use","id":"b","name":"Edit","input":{"file_path":"/r/a.sh"}},{"type":"tool_use","id":"c","name":"MultiEdit","input":{"file_path":"/r/b.sh"}}]}}
EOF
  run activity_of "$TR/act.jsonl"
  assert_output --partial '"edit_calls":2'
}

@test "uses: agents by subagent_type, Skill calls and typed /commands; quoted or tool-result tags do not count" {
  cat > "$TR/uses.jsonl" <<'EOF'
{"type":"user","message":{"content":"<command-name>/one-shot</command-name>"}}
{"type":"user","message":{"content":"<command-message>one-shot</command-message>\n<command-name>/one-shot</command-name>"}}
{"type":"user","message":{"content":"This session is being continued. Earlier: <command-name>/quoted</command-name>"}}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"a","name":"Agent","input":{"subagent_type":"Explore"}},{"type":"tool_use","id":"b","name":"Task","input":{}},{"type":"tool_use","id":"c","name":"Skill","input":{"skill":"final-pass"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"a","content":"<command-name>/inner</command-name>"},{"type":"text","text":"<command-name>/inner</command-name>"}]}}
EOF
  run bash -c '. "$SO_LIB_DIR/session-outcomes.sh"; so_transcript_metrics "$1" | jq -c .uses' _ "$TR/uses.jsonl"
  assert_output '{"subagents":{"Explore":1,"general-purpose":1},"skills":{"final-pass":1},"slash":{"one-shot":2}}'
}

@test "activity: a transcript with no usage counts its calls and no tokens, and reaches the row" {
  "$SUBJECT" run
  run jq -sr 'map(select(.session_id == "sess-a"))[0].activity | "\(.tool_calls) \(.tokens)"' "$SO_OUT/proj/2026-10.jsonl"
  assert_output '3 0'
}

@test "time use: the row carries what agent-panel prints, and null when it cannot say" {
  cat > "$SANDBOX/panel" <<'SH'
#!/usr/bin/env bash
[ "$1" = time-use ] || exit 2
case "$2" in
  */a.jsonl) echo '{"work_min":5,"gate_min":60,"test_min":7,"jobs_min":1,"human_min":2,"parked_min":3}' ;;
  *) exit 1 ;;
esac
SH
  chmod +x "$SANDBOX/panel"
  AGENT_PANEL="$SANDBOX/panel" "$SUBJECT" run
  run jq -sc 'map(select(.session_id == "sess-a"))[0].time_use | [.gate_min, .test_min, .parked_min]' "$SO_OUT/proj/2026-10.jsonl"
  assert_output '[60,7,3]'
  run jq -s '[.[] | select(.session_id != "sess-a" and .time_use != null)] | length' "$SO_OUT/proj/2026-10.jsonl"
  assert_output '0'
}

@test "time use: a panel that is not installed leaves the field null and the run still writes" {
  AGENT_PANEL="$SANDBOX/no-such-panel" "$SUBJECT" run
  run jq -sc 'map(select(.session_id == "sess-a"))[0] | [.time_use, .transcript]' "$SO_OUT/proj/2026-10.jsonl"
  assert_output '[null,true]'
}

@test "worst ranks the reverted session first and leaves A out" {
  "$SUBJECT" run
  run "$SUBJECT" worst --project proj --days 7 -n 5
  assert_success
  assert_line --index 2 --partial '`sess-b`'
  assert_line --index 2 --partial '5 x 1 reverted'
  refute_output --partial 'sess-a'
}

@test "worst --by hook: hooks ranked by denials, with sessions, projects, friction and mean cost, inside the window" {
  by_rows
  run "$SUBJECT" worst --by hook --days 7 --json
  assert_success
  assert_line --index 0 '{"name":"focus-gate","calls":3,"sessions":2,"projects":2,"friction_sessions":1,"mean_session_cost":3}'
  assert_line --index 1 '{"name":"block-poll","calls":1,"sessions":1,"projects":1,"friction_sessions":1,"mean_session_cost":4}'
  refute_output --partial '"calls":12'
}

@test "worst --by skill: skills ranked by calls; --project narrows; the table form names the column" {
  by_rows
  run "$SUBJECT" worst --by skill --days 7 --json
  # equal calls: more sessions ranks first
  assert_line --index 0 '{"name":"wind-down","calls":2,"sessions":2,"projects":2,"friction_sessions":1,"mean_session_cost":3}'
  assert_line --index 1 '{"name":"final-pass","calls":2,"sessions":1,"projects":1,"friction_sessions":1,"mean_session_cost":4}'
  run "$SUBJECT" worst --by skill --days 7 --project p2
  assert_line --index 0 '| skill | calls | sessions | projects | sessions with friction | mean session cost |'
  assert_line --index 2 --partial '`wind-down` | 1 | 1 | 1 | 0 | $2'
  refute_output --partial 'final-pass'
}

@test "ran: each skill's newest sessions inside the window, a runner call and an old row left out, -n caps each skill" {
  by_rows
  jq -cn --argjson u "$((SO_NOW - 3600))" '{session_id:"x6",project:"p1",title:"newest",updated:"t6",updated_epoch:$u,uses:{skills:{"wind-down":3}}}' >> "$SO_OUT/wb/2026-10.jsonl"
  jq -cn --argjson u "$((SO_NOW - 60))" '{session_id:"x7",project:"_runner",runner:true,updated_epoch:$u,uses:{skills:{"wind-down":1}}}' >> "$SO_OUT/wb/2026-10.jsonl"
  run "$SUBJECT" ran --days 7
  assert_success
  assert_line --index 0 '{"skill":"final-pass","calls":2,"session_id":"x1","project":"p1","title":null,"updated":null}'
  assert_line --index 1 '{"skill":"wind-down","calls":3,"session_id":"x6","project":"p1","title":"newest","updated":"t6"}'
  assert_equal "$(grep -c '"wind-down"' <<<"$output")" 3
  refute_output --partial '"x3"'
  refute_output --partial '"x7"'
  run "$SUBJECT" ran --days 7 -n 1
  assert_equal "$(grep -c '"wind-down"' <<<"$output")" 1
  run "$SUBJECT" ran --nope
  assert_failure 2
  for bad in "--days" "--days x" "-n" "-n 3x"; do
    run "$SUBJECT" ran $bad
    assert_failure 2
  done
}

@test "worst --by: mean cost is over the sessions that have a cost, null when none does" {
  by_rows
  jq -cn --argjson u "$((SO_NOW - 86400))" '{session_id:"x4",project:"p3",updated_epoch:$u,cost_usd:null,guards:{"focus-gate":1}}' >> "$SO_OUT/wb/2026-10.jsonl"
  jq -cn --argjson u "$((SO_NOW - 86400))" '{session_id:"x5",project:"p4",updated_epoch:$u,cost_usd:null,guards:{"only-null":1}}' >> "$SO_OUT/wb/2026-10.jsonl"
  run "$SUBJECT" worst --by hook --days 7 --json
  assert_line --index 0 '{"name":"focus-gate","calls":4,"sessions":3,"projects":3,"friction_sessions":1,"mean_session_cost":3}'
  assert_line --partial '{"name":"only-null","calls":1,"sessions":1,"projects":1,"friction_sessions":0,"mean_session_cost":null}'
}

@test "worst --by: no value, an empty value or an unknown kind is a usage error, never a hang or the sessions table" {
  by_rows
  run timeout 10 "$SUBJECT" worst --by
  assert_failure 2
  run "$SUBJECT" worst --by ''
  assert_failure 2
  run "$SUBJECT" worst --by tool
  assert_failure 2
}

@test "worst --by: a row with no guards or uses adds nothing" {
  by_rows
  run "$SUBJECT" worst --by hook --days 7 --project p9
  assert_output '_(no hook in the last 7 days)_'
}

@test "ended lists the window's sessions newest first, joins their PRs and leaves out the runners" {
  "$SUBJECT" run
  run "$SUBJECT" ended --days 3650
  assert_success
  refute_output --partial '"project":"_runner"'
  assert_equal "$(printf '%s\n' "$output" | jq -s 'length > 0')" true
  assert_equal "$(printf '%s\n' "$output" | jq -s 'map(.updated_epoch) == (map(.updated_epoch) | sort | reverse)')" true
  assert_equal "$(printf '%s\n' "$output" | jq -sc 'map(select(.session_id == "sess-a"))[0] | keys')" \
    '["account","cost_usd","harness","project","prs_merged","prs_open","session_id","title","updated_epoch"]'
  assert_equal "$(printf '%s\n' "$output" | jq -sc 'map(select(.session_id == "sess-a"))[0].prs_merged')" 1
  SO_NOW=$((SO_NOW + 3651 * 86400)) run "$SUBJECT" ended --days 1
  assert_success
  assert_output ''
}

@test "ended reads the registry, so a session shows the day it stops, before any outcome row" {
  run "$SUBJECT" ended --days 1
  assert_success
  assert_equal "$(printf '%s\n' "$output" | jq -sc 'map(.session_id) | sort')" '["sess-a","sess-b","sess-c"]'
  # no outcome row yet: its PR counts are unknown (null), not 0
  assert_equal "$(printf '%s\n' "$output" | jq -sc 'map(select(.session_id == "sess-a"))[0]')" \
    '{"session_id":"sess-a","project":"proj","title":"title a","harness":null,"account":null,"cost_usd":1,"updated_epoch":1792368000,"prs_merged":null,"prs_open":null}'
  # negative control: a stop before the window is not listed
  SO_NOW=$((STOP + 86401)) run "$SUBJECT" ended --days 1
  assert_success
  assert_output ''
}

@test "ended lists a session whose transcript is gone, and one whose transcript has no entrypoint" {
  jq -cn --argjson u "$STOP" '{session_id: "sess-gone", project: "proj", transcript: "/nonexistent/x.jsonl", title: "gone", updated: $u}' \
    >> "$SO_SESSIONS/proj/sessions.jsonl"
  run "$SUBJECT" ended --days 1
  assert_success
  assert_equal "$(printf '%s\n' "$output" | jq -sc 'map(.session_id) | sort')" '["sess-a","sess-b","sess-c","sess-gone"]'
}

@test "ended keeps an outcome row with no registry row, and leaves out a runner it filed" {
  "$SUBJECT" run
  rm "$SO_SESSIONS/proj/sessions.jsonl"
  run "$SUBJECT" ended --days 1
  assert_success
  assert_equal "$(printf '%s\n' "$output" | jq -sc 'map(.session_id) | sort')" '["sess-a","sess-b","sess-c"]'
}

@test "ended reads only the rows of sessions it can list, and joins a registry session's old outcome row" {
  mkdir -p "$SO_OUT/proj"
  local old=$((STOP - 30 * 86400))
  jq -cn --argjson u "$old" '{session_id: "sess-a", project: "proj", updated_epoch: $u, observed: "2026-01-01T00:00:00Z", harness: "codex", prs_merged: 2, prs_open: 0}' >> "$SO_OUT/proj/2026-01.jsonl"
  jq -cn --argjson u "$old" '{session_id: "old-only", project: "proj", updated_epoch: $u, observed: "2026-01-01T00:00:00Z", title: "old"}' >> "$SO_OUT/proj/2026-01.jsonl"
  jq -cn --argjson u "$((STOP + 60))" '{session_id: "new-only", project: "proj", updated_epoch: $u, observed: "2026-01-02T00:00:00Z", title: "new"}' >> "$SO_OUT/proj/2026-01.jsonl"
  run "$SUBJECT" ended --days 1
  assert_success
  assert_equal "$(printf '%s\n' "$output" | jq -sc 'map(.session_id) | sort')" '["new-only","sess-a","sess-b","sess-c"]'
  assert_equal "$(printf '%s\n' "$output" | jq -sc 'map(select(.session_id == "sess-a"))[0] | [.harness, .prs_merged]')" '["codex",2]'
}

@test "row: delivery is the bench's stats for the session, null when the bench never saw it" {
  bench_fx
  "$SUBJECT" run
  assert_equal "$(field a '.delivery | [.nudges, .escalations, .minutes.WORKING, .merged.ci_reds, .merged.lines_added] | @tsv')" "$(printf '2\t1\t90\t1\t25')"
  assert_equal "$(field a '.delivery | has("session_id") or has("project")')" false
  assert_equal "$(field b .delivery)" null
  assert_equal "$(lines | grep -c sess-zz)" 0
}

@test "row: a failing bench leaves delivery null, still writes, and says so in the report" {
  printf '#!/usr/bin/env bash\necho boom >&2; exit 3\n' > "$SANDBOX/bin/bench-stub"
  run "$SUBJECT" run
  assert_success
  assert_output --partial 'fleet-bench stats failed: boom'
  assert_equal "$(outcome)" WORKED
  assert_equal "$(field a .delivery)" null
}

@test "row: models, cost by model and uses from the registry and transcript; account from the transcript's config dir" {
  mkdir -p "$HOME/.claude-work/projects/-x"
  cp "$TR/a.jsonl" "$HOME/.claude-work/projects/-x/a.jsonl"
  jq -c --arg t "$HOME/.claude-work/projects/-x/a.jsonl" \
    'if .session_id == "sess-a" then . + {transcript: $t, models: ["m1", "m2"], cost_by_model: {m1: 0.75, m2: 0.25}} else . end' \
    "$SO_SESSIONS/proj/sessions.jsonl" > "$SANDBOX/reg" && mv "$SANDBOX/reg" "$SO_SESSIONS/proj/sessions.jsonl"
  "$SUBJECT" run
  assert_equal "$(field a '[.account, (.models | join(",")), .cost_by_model.m1] | @tsv')" "$(printf 'claude-work\tm1,m2\t0.75')"
  assert_equal "$(field a '.uses | keys | join(",")')" 'skills,slash,subagents'
  assert_equal "$(field b '[.account, .models, .cost_by_model] | tojson')" '[null,null,null]'
}

@test "activity: compactions count compact_boundary records by trigger" {
  cat > "$TR/compact.jsonl" <<'EOF'
{"type":"system","subtype":"compact_boundary","compactMetadata":{"trigger":"auto","preTokens":160000}}
{"type":"system","subtype":"compact_boundary","compactMetadata":{"trigger":"auto","preTokens":150000}}
{"type":"system","subtype":"compact_boundary","compactMetadata":{"trigger":"manual","preTokens":90000}}
{"type":"system","subtype":"turn_duration"}
{"type":"user","message":{"content":"compact_boundary is only a word here"}}
EOF
  run bash -c '. "$SO_LIB_DIR/session-outcomes.sh"; so_transcript_metrics "$1" | jq -c .activity.compactions' _ "$TR/compact.jsonl"
  assert_output '{"auto":2,"manual":1}'
}

@test "friction counts nudges and CI reds before merge; worst --json says why, weights included" {
  bench_fx
  "$SUBJECT" run
  run "$SUBJECT" worst --project proj --days 7 -n 5 --json
  assert_success
  run jq -sc 'map({s: .session_id, friction, why})' <<<"$output"
  assert_output --partial '{"s":"sess-a","friction":3,"why":"2 nudges + 1 CI reds before merge"}'
  assert_output --partial '{"s":"sess-b","friction":5,"why":"5 x 1 reverted"}'
}

@test "card: one session's full card, every section, by an id prefix" {
  bench_fx
  "$SUBJECT" run
  run "$SUBJECT" card sess-a
  assert_success
  assert_line --index 0 --partial 'title a (sess-a), proj, updated 2026-10-19 00:00:'
  assert_line --index 0 --partial 'friction 3, $1, 1 of 1 PRs merged'
  assert_line --index 2 '  Stages    WORKING 1h30, NEEDS 20m; phases ticked 1; nudges 2, escalations 1; peak context 150k'
  assert_line --index 4 '  Delivery  1 merged, 0 open, 0 closed unmerged, 0 reverted (#10); +25 -5 landed; CI 3 runs, 1 red before merge'
  assert_line --index 5 '  Friction  3 = 2 nudges + 1 CI reds before merge'
  assert_line --index 6 --partial '0 compactions (0 auto)'
  run "$SUBJECT" card sess-b
  assert_line --index 2 '  Stages    never sampled by fleet-bench'
  run "$SUBJECT" card sess-a --json
  assert_equal "$(jq -r '[.friction, .why] | @tsv' <<<"$output")" "$(printf '3\t2 nudges + 1 CI reds before merge')"
}

# so_newest streams the store, so it must keep the ranking the slurp it replaced had (ar-9309): the
# newest [observed, updated] per session, the later row on a tie, a missing and a null session_id as
# one group, and the sessions in session_id order.
@test "so_newest: the newest row per session, the later on a tie, in session_id order (ar-9309)" {
  run bash -c '. "$SO_LIB_DIR/session-outcomes.sh"; so_newest | jq -c "[.session_id, .n]"' <<'EOF'
{"session_id":"b","observed":"2026-12-02","updated":"2026-12-01","n":1}
{"session_id":"a","observed":"2026-12-01","updated":"2026-12-01","n":2}
{"session_id":"b","observed":"2026-12-02","updated":"2026-12-03","n":3}
{"session_id":"a","observed":"2026-12-01","updated":"2026-12-01","n":4}
{"session_id":"b","observed":"2026-12-01","updated":"2026-12-09","n":5}
{"observed":"2026-12-01","updated":"2026-12-01","n":6}
{"session_id":null,"observed":"2026-12-01","updated":"2026-12-01","n":7}
{"session_id":"a","observed":"2026-11-30","updated":"2026-12-09","n":8}
EOF
  assert_success
  assert_output "$(printf '%s\n' '[null,7]' '["a",4]' '["b",3]')"
}

# The store outgrew a slurp: 152 MB read into one jq array peaked at 1.2 GB and got the morning
# briefing killed by systemd-oomd (ar-9309). 80 MB of rows for 10 sessions under a 40 MB address-space
# cap: a slurp runs out of memory, the stream keeps 10 rows.
@test "so_newest: memory follows the sessions, not the store (ar-9309)" {
  awk 'BEGIN { p = sprintf("%20000s", ""); gsub(/ /, "x", p)
               for (i = 0; i < 4000; i++) printf "{\"session_id\":\"s%d\",\"observed\":\"%05d\",\"updated\":1,\"pad\":\"%s\"}\n", i % 10, i, p }' \
    > "$BATS_TEST_TMPDIR/store.jsonl"
  bash -c 'ulimit -v 40000; jq -n 1' >/dev/null 2>&1 || skip "jq does not start under a 40 MB address-space cap here"
  run bash -c 'ulimit -v 40000; . "$SO_LIB_DIR/session-outcomes.sh"; so_newest < "$1" | jq -r .observed' _ "$BATS_TEST_TMPDIR/store.jsonl"
  assert_success
  assert_output "$(printf '%s\n' 03990 03991 03992 03993 03994 03995 03996 03997 03998 03999)"
}

# card reads its own session's lines alone (so_latest_of), so a row that names the session only in a
# nested field is no match, and a prefix that is no id cannot reach grep as a pattern.
@test "card: only the session's own rows count, and its newest wins" {
  "$SUBJECT" run
  local f; f="$(ls "$SO_OUT"/*/*.jsonl | head -1)"
  printf '%s\n' '{"session_id":"other-x","project":"proj","title":"nested","parent":{"session_id":"sess-a"},"observed":"2099-01-01T00:00:00Z","updated":"2099-01-01T00:00:00Z","prs":[]}' >> "$f"
  run "$SUBJECT" card sess-a --json
  assert_success
  assert_equal "$(jq -r .session_id <<<"$output")" sess-a
  run "$SUBJECT" card 'sess.*'
  assert_failure 1
}

@test "card: a prefix naming no session is 1, more than one is 2 and lists them" {
  "$SUBJECT" run
  run "$SUBJECT" card nope
  assert_failure 1
  run "$SUBJECT" card sess-
  assert_failure 2
  assert_output --partial 'names 4 sessions'
  run "$SUBJECT" card
  assert_failure 2
}
