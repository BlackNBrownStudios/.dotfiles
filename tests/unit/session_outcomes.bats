#!/usr/bin/env bats
# agentctl-session-outcomes + session-outcomes.sh: the measured quality signal dream
# ranks sessions by, in place of eval scores that read 10/10 89% of the time.
#
# Fixture: three registry sessions in one project. A opened PR #10 (merged, kept) and
# closed a board row with --proof. B opened #11, which #12 reverted a day later. C hit an
# API error, was interrupted, had a tool call rejected, and wrote a lesson. D is a headless
# runner (entrypoint sdk-cli) that wrote a lesson. The shared schedules-sync stub (ss_script) serves
# the PR store from canned `gh pr list`-shaped JSON (`$GH_FIXTURE/prs.<owner>-<repo>`) turned into
# store rows by the real pr_row; nothing here reaches the network.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic

  SUBJECT="$REPO_ROOT/.local/bin/agentctl-session-outcomes"
  export SO_LIB_DIR="$REPO_ROOT/.local/lib"
  export SO_SESSIONS="$HOME/.agent/sessions"
  export SO_OUT="$HOME/.agent/outcomes"
  export AGENTCTL_STATE_DIR="$HOME/.local/state/agentctl"
  # fleet-bench stats, canned: serves $BENCH_FX when it exists, nothing otherwise
  export SO_BENCH=bench-stub BENCH_FX="$SANDBOX/bench.jsonl"
  printf '#!/usr/bin/env bash\n[ "$*" = "stats --json" ] || exit 9\ncat "%s" 2>/dev/null || true\n' "$BENCH_FX" > "$SANDBOX/bin/bench-stub"
  chmod +x "$SANDBOX/bin/bench-stub"
  # The PR store, canned: `prs <repo>` logs to ss.calls and serves prs.<repo, / as -> through
  # gh2store; <file>.fail is a stale store (rc 1), <file>.unlisted a repo it does not list (rc 3),
  # and no file an empty repo.
  cat > "$SANDBOX/bin/gh2store" <<'STUB'
#!/usr/bin/env python3
import json, sys
from importlib.machinery import SourceFileLoader
ss = SourceFileLoader("ss", sys.argv[1]).load_module()
repo = sys.argv[2]
forge = "forgejo" if repo.count("/") == 2 else "github"
rows = [ss.pr_row(forge, repo, {"number": p["number"], "state": "open" if p["state"] == "OPEN" else "closed",
                                "title": p.get("title"), "body": p.get("body"), "merged_at": p.get("mergedAt"),
                                "merge_commit_sha": (p.get("mergeCommit") or {}).get("oid")},
                   None, p["state"] == "MERGED") for p in json.load(sys.stdin)]
print(json.dumps(sorted(rows, key=lambda r: -r["number"])))
STUB
  ss_script <<STUB
[ "\$1" = prs ] || exit 2
echo "\$*" >> "$SANDBOX/ss.calls"
f="$GH_FIXTURE/prs.\${2//\//-}"
[ ! -e "\$f.unlisted" ] || { echo "\$2 is not in the repo list" >&2; exit 3; }
[ ! -e "\$f.fail" ] || { echo "\$2: PR store last synced 2026-10-19T09:00:00Z" >&2; exit 1; }
[ -f "\$f" ] || { echo '[]'; exit 0; }
gh2store "$REPO_ROOT/.local/bin/schedules-sync" "\$2" < "\$f"
STUB
  chmod +x "$SANDBOX/bin/gh2store"
  # No fleet worker unless a test names one: the real roster is the workstation's.
  export SO_WORKERS=true
  # 2026-10-20T00:00:00Z; every fixture session stopped 2026-10-19.
  export SO_NOW=1792454400
  STOP=1792368000
  TR="$HOME/transcripts"
  mkdir -p "$TR" "$SO_SESSIONS/proj"

  # A: gh pr create -> PR 10 URL; a board row closed with proof; a `gh pr view` of PR 99
  # whose URL must NOT be claimed (the session only looked at it).
  cat > "$TR/a.jsonl" <<'EOF'
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"u1","name":"Bash","input":{"command":"gh pr create --title 'feat: a' --body x"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"u1","content":"https://github.com/o/r/pull/10\n"}]}}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"u2","name":"Bash","input":{"command":"notes ptask proj --agent done \"feat a\" --proof pr:10"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"u2","content":"done"}]}}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"u3","name":"Bash","input":{"command":"gh pr view 99 -R o/r"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"u3","content":"url: https://github.com/o/r/pull/99"}]}}
EOF
  # B: gh pr merge output names PR 11.
  cat > "$TR/b.jsonl" <<'EOF'
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"v1","name":"Bash","input":{"command":"gh pr merge 11 --squash -R o/r"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"v1","content":[{"type":"text","text":"Squashed and merged pull request o/r#11 (feat: b)"}]}]}}
EOF
  # C: an API error, an interrupt, a rejected tool call, a lesson appended through Bash,
  # one malformed line (a crash mid-write) and a quoted "API Error" in prose that must
  # not count.
  cat > "$TR/c.jsonl" <<'EOF'
{"type":"assistant","isApiErrorMessage":true,"message":{"content":[{"type":"text","text":"API Error: 529 overloaded"}]}}
{"type":"user","message":{"content":[{"type":"text","text":"[Request interrupted by user]"}]}}
{"type":"assistant","message":{"content":[{"type":"text","text":"the log said API Error twice"},{"type":"tool_use","id":"w1","name":"Edit","input":{"file_path":"/x/y.md"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"w1","is_error":true,"content":"The user doesn't want to proceed with this tool use. The tool use was rejected"}]}}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"w2","name":"Bash","input":{"command":"cat >> ~/.agent/lessons/proj.md <<'X'\n- lesson\nX"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"w2","content":""}]}}
{"type":"assistant","message":{"content":[{"ty
EOF
  # D: a dream sweep promoting a lesson, as `claude -p` records it.
  cat > "$TR/d.jsonl" <<'EOF'
{"type":"queue-operation"}
{"type":"user","entrypoint":"sdk-cli","message":{"content":"sweep"}}
{"type":"assistant","entrypoint":"sdk-cli","message":{"content":[{"type":"tool_use","id":"x1","name":"Bash","input":{"command":"cat >> ~/.agent/lessons/proj.md <<'X'\n- promoted\nX"}}]}}
{"type":"user","entrypoint":"sdk-cli","message":{"content":[{"type":"tool_result","tool_use_id":"x1","content":""}]}}
EOF

  # B and C both score friction 5, so cost (B 3, C 2) decides the order in `worst`.
  local s cost
  for s in a:1 b:3 c:2 d:0; do
    cost="${s#*:}" s="${s%:*}"
    jq -cn --arg s "$s" --arg t "$TR/$s.jsonl" --argjson u "$STOP" --argjson c "$cost" \
      '{session_id: ("sess-" + $s), project: "proj", transcript: $t, title: ("title " + $s),
        updated: $u, edits: 1, cost_usd: $c, tokens: {total: 100}}'
  done > "$SO_SESSIONS/proj/sessions.jsonl"

  cat > "$GH_FIXTURE/prs.o-r" <<'EOF'
[{"number":10,"state":"MERGED","title":"feat: a","mergedAt":"2026-10-19T01:00:00Z"},
 {"number":11,"state":"MERGED","title":"feat: b","mergedAt":"2026-10-19T02:00:00Z"},
 {"number":12,"state":"MERGED","title":"Revert \"feat: b (#11)\"","mergedAt":"2026-10-20T02:00:00Z"},
 {"number":99,"state":"OPEN","title":"someone else","mergedAt":null}]
EOF
}

outcome() { cat "$AGENTCTL_STATE_DIR/session-outcomes/last-outcome"; }
lines() { cat "$SO_OUT"/proj/*.jsonl; }
# field <session-letter> <jq-path> - from the newest observation of that session
field() { cat "$SO_OUT"/*/*.jsonl | jq -rs --arg s "sess-$1" "map(select(.session_id == \$s)) | last | $2"; }
# reverted <number> - so_pr_index over the shared revert fixture, as the store writes it
reverted() {
  gh2store "$REPO_ROOT/.local/bin/schedules-sync" o/r < "$BATS_TEST_TMPDIR/revs.json" |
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

# -- Forgejo PRs --
# fj_setup - session E opened PR 12 on a Forgejo host through its API, the create printing its
# html_url, and merged it the same way, which prints no URL; it also read PR 7 with a GET, which
# it must not claim. The PR store holds the repo under host/owner/repo: #12 merged, #7 closed.
fj_setup() {
  cat > "$TR/e.jsonl" <<'EOF'
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"f1","name":"Bash","input":{"command":"API=\"https://git.example.test/api/v1/repos/o/audio\"\ncurl -s -X POST -H \"Authorization: token $TOKEN\" -d @pr.json \"$API/pulls\" | jq -r '.number, .html_url'"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"f1","content":"12\nhttps://git.example.test/o/audio/pulls/12"}]}}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"f2","name":"Bash","input":{"command":"curl -s -X POST -d '{\"Do\":\"squash\"}' \"$API/pulls/12/merge\""}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"f2","content":""}]}}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"f3","name":"Bash","input":{"command":"curl -s https://git.example.test/api/v1/repos/o/audio/pulls/7 | jq -r .html_url"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"f3","content":"https://git.example.test/o/audio/pulls/7"}]}}
EOF
  jq -cn --arg t "$TR/e.jsonl" --argjson u "$STOP" \
    '{session_id: "sess-e", project: "proj", transcript: $t, title: "title e", updated: $u, edits: 1, cost_usd: 1, tokens: {total: 100}}' \
    >> "$SO_SESSIONS/proj/sessions.jsonl"
  cat > "$GH_FIXTURE/prs.git.example.test-o-audio" <<'EOF'
[{"number":12,"state":"MERGED","title":"docs: e","body":"","mergedAt":"2026-10-19T03:00:00Z","mergeCommit":{"oid":"587713a"}},
 {"number":7,"state":"CLOSED","title":"seven","body":"","mergedAt":null}]
EOF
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

# fj_alias_setup - the transcript prints the public ROOT_URL host (git.public.test), the PR store and the
# project map's forges.forgejo hold the repo under git.example.test; both hosts are in SO_FORGEJO_HOSTS.
fj_alias_setup() {
  fj_setup
  sed -i 's#git\.example\.test#git.public.test#g' "$TR/e.jsonl"
  export SO_FORGEJO_HOSTS="git.example.test git.public.test"
  jq -n '{forges: {forgejo: "git.example.test"}, trackers: {audio: {forgejo: "o/audio"}}}' > "$SANDBOX/map.json"
  export SO_PROJECT_MAP="$SANDBOX/map.json"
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

@test "so_canon_claims: only a listed alias host is rewritten; GitHub claims, other hosts and a null metrics pass through" {
  # shellcheck source=/dev/null
  . "$REPO_ROOT/.local/lib/session-outcomes.sh"
  export SO_FORGEJO_HOSTS="git.example.test GIT.public.test"
  printf '{"forges":{"forgejo":"git.example.test"}}' > "$BATS_TEST_TMPDIR/m.json"
  run so_canon_claims "$BATS_TEST_TMPDIR/m.json" <<<'{"prs":[{"repo":"git.public.test/o/r","number":1},{"repo":"git.example.test/o/r","number":1},{"repo":"o/r","number":2},{"repo":"git.other.test/o/r","number":3}]}'
  assert_output '{"prs":[{"repo":"git.example.test/o/r","number":1},{"repo":"git.example.test/o/r","number":1},{"repo":"o/r","number":2},{"repo":"git.other.test/o/r","number":3}]}'
  run so_canon_claims "$BATS_TEST_TMPDIR/m.json" <<<'null'
  assert_output null
  run so_canon_claims "$BATS_TEST_TMPDIR/none.json" <<<'{"prs":[{"repo":"git.public.test/o/r","number":1}]}'
  assert_output '{"prs":[{"repo":"git.public.test/o/r","number":1}]}'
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

# One API message split across two records, a commit message that names a
# test command, a test run, a CI poll, an edit, then a message spent after it, ending on a
# write to its own notes, which does not reset the count.
activity_of() {
  # shellcheck source=/dev/null
  . "$SO_LIB_DIR/session-outcomes.sh"
  so_transcript_metrics "$1" | jq -c .activity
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

# bench_fx: fleet-bench stats rows for A (2 nudges, 1 CI red before merge, 30 lines) and for
# a session the registry does not know, which must not become a row.
bench_fx() {
  printf '%s\n' \
    '{"session_id":"sess-a","project":"proj","target":"lab/proj-agent-1:1","plan":"p","phase":"1/1","ticked":1,"minutes":{"WORKING":90,"NEEDS":20},"nudges":2,"escalations":1,"peak_context":150000,"first_epoch":1,"last_epoch":2,"merged":{"prs":1,"lines_added":25,"lines_deleted":5,"ci_runs":3,"ci_reds":1}}' \
    '{"session_id":"sess-zz","project":"other","sampled":false,"merged":null}' > "$BENCH_FX"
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

# Langfuse push. `curl-lf` stands in for curl: it records each request body and argv,
# answers LF_CODE (default 207) with LF_ERRORS per-event errors (default none), and never
# reaches the network. The key comes from the rbw stub's fixture.
lf_setup() {
  printf 'pk-lf-test:sk-lf-secret' > "$RBW_FIXTURE/langfuse-api"
  cat > "$SANDBOX/bin/curl-lf" <<'STUB'
#!/usr/bin/env bash
cat > /dev/null    # the -K - config carrying the key
out="" body=""
while [ $# -gt 0 ]; do
  case "$1" in
    -o) out="$2"; shift ;;
    --data-binary) body="${2#@}"; shift ;;
  esac
  shift
done
printf '%s\n' "$*" >> "$BATS_TEST_TMPDIR/lf.argv"
cat "$body" >> "$BATS_TEST_TMPDIR/lf.posted"; echo >> "$BATS_TEST_TMPDIR/lf.posted"
errs="[]"; [ "${LF_ERRORS:-0}" -gt 0 ] && errs='[{"id":"x","status":400,"message":"bad"}]'
printf '{"successes":[],"errors":%s}' "$errs" > "$out"
printf '%s' "${LF_CODE:-207}"
STUB
  chmod +x "$SANDBOX/bin/curl-lf"
  export SO_CURL=curl-lf SO_LF_URL=http://langfuse.test
}
posted() { jq -c '.batch[]' "$BATS_TEST_TMPDIR/lf.posted"; }
report() { tail -1 "$AGENTCTL_STATE_DIR/session-outcomes/activity.log"; }
mark() { cat "$AGENTCTL_STATE_DIR/session-outcomes/langfuse-mark" 2>/dev/null; }

@test "langfuse: with no URL the push is skipped" {
  printf 'pk-lf-test:sk-lf-secret' > "$RBW_FIXTURE/langfuse-api"
  run "$SUBJECT" run
  assert_success
  report | grep -q 'langfuse: no URL (SO_LF_URL)'
  run grep -c '^rbw' "$RBW_FIXTURE/calls.log"
  assert_output 0
}

@test "langfuse: with no key the run still works and says it skipped the push" {
  export SO_LF_URL=http://langfuse.test
  run "$SUBJECT" run
  assert_success
  assert_equal "$(outcome)" WORKED
  report | grep -q 'langfuse: no key (rbw langfuse-api)'
  [ -z "$(mark)" ]
}

@test "langfuse: one score per measure per session, keyed on sessionId, a runner sends no corrections" {
  lf_setup
  run "$SUBJECT" run
  assert_success
  report | grep -q 'langfuse: 38 score(s) for 4 session(s)'
  assert_equal "$(posted | jq -s 'length')" 38
  assert_equal "$(posted | jq -r 'select(.body.sessionId == "sess-d") | .body.name' | grep -c -E 'interrupts|lessons_written')" 0
  assert_equal "$(posted | jq -r 'select(.body.sessionId == "sess-b" and .body.name == "reverted_7d") | .body.value')" 1
  assert_equal "$(posted | jq -r 'select(.body.sessionId == "sess-c" and .body.name == "friction") | .body.value')" 5
  assert_equal "$(posted | jq -r 'select(.body.sessionId == "sess-a" and .body.name == "prs_merged") | .body.id')" so:sess-a:prs_merged
  assert_equal "$(posted | jq -r 'select(.body.name == "nudges")' | wc -l)" 0   # no bench row, no score
  assert_equal "$(posted | jq -r 'select(.body.sessionId == "sess-d" and .body.name == "friction") | .body.metadata | has("agent")')" true
  assert_equal "$(mark)" 2026-10-20T00:00:00Z
}

@test "langfuse: the key never appears in curl's argv" {
  lf_setup
  "$SUBJECT" run
  run grep -c 'sk-lf-secret' "$BATS_TEST_TMPDIR/lf.argv"
  assert_output 0
}

@test "langfuse: a second run sends nothing new; --all resends the same score ids" {
  lf_setup
  "$SUBJECT" run
  local first; first=$(posted | jq -r .body.id | sort)
  assert_equal "$(wc -l <<<"$first")" 38
  : > "$BATS_TEST_TMPDIR/lf.posted"
  "$SUBJECT" run
  report | grep -q 'langfuse: nothing new'
  [ ! -s "$BATS_TEST_TMPDIR/lf.posted" ]
  run "$SUBJECT" langfuse --all
  assert_success
  assert_equal "$(posted | jq -r .body.id | sort)" "$first"
}

@test "langfuse: a failed push leaves the mark, says FAILED, and the next run sends it again" {
  lf_setup
  LF_CODE=500 run "$SUBJECT" run
  assert_success
  assert_equal "$(outcome)" WORKED
  report | grep -q 'langfuse: FAILED (HTTP 500)'
  [ -z "$(mark)" ]
  : > "$BATS_TEST_TMPDIR/lf.posted"
  "$SUBJECT" run
  assert_equal "$(outcome)" NOOP
  assert_equal "$(posted | jq -s 'length')" 38
  assert_equal "$(mark)" 2026-10-20T00:00:00Z
}

@test "langfuse: a 207 carrying per-event errors is a failure" {
  lf_setup
  LF_ERRORS=1 "$SUBJECT" run
  report | grep -q 'langfuse: FAILED (HTTP 207)'
  [ -z "$(mark)" ]
}

# lf_ingest alone, batches of 2: `curl-lf2` rejects the first event of batch 1 the way Langfuse
# does (a zod issue list as a JSON string in `error`), and e5 in batch 3 with the list as an
# array under a 200; or answers LF_CODE with no body. It records each body.
lf_ingest_setup() {
  cat > "$SANDBOX/bin/curl-lf2" <<'STUB'
#!/usr/bin/env bash
cat > /dev/null
out="" body=""
while [ $# -gt 0 ]; do
  case "$1" in -o) out="$2"; shift ;; --data-binary) body="${2#@}"; shift ;; esac
  shift
done
cat "$body" >> "$BATS_TEST_TMPDIR/lf.posted"; echo >> "$BATS_TEST_TMPDIR/lf.posted"
[ -n "${LF_CODE:-}" ] && { : > "$out"; printf '%s' "$LF_CODE"; exit 0; }
first="$(jq -r '.batch[0].id' "$body")"
if [ "$first" = e1 ]; then
  printf '%s' '{"successes":[{"id":"e2","status":201}],"errors":[{"id":"e1","status":400,"message":"Invalid request data","error":"[{\"code\":\"invalid_format\",\"path\":[\"timestamp\"]}]"}]}' > "$out"
elif [ "$first" = e5 ]; then
  printf '%s' '{"successes":[],"errors":[{"id":"e5","status":400,"message":"Invalid request data","error":[{"code":"invalid_type","path":["body","value"]}]}]}' > "$out"
  printf 200; exit 0
else
  jq -c '{successes: [.batch[] | {id, status: 201}], errors: []}' "$body" > "$out"
fi
printf 207
STUB
  chmod +x "$SANDBOX/bin/curl-lf2"
  for i in 1 2 3 4 5; do printf '{"id":"e%s","type":"score-create"}\n' "$i"; done > "$BATS_TEST_TMPDIR/ev"
}
lf_ingest_run() {
  bash -c '. "$1/langfuse.sh"; LF_BATCH=2; lf_ingest curl-lf2 http://langfuse.test k "$2" "$3"; rc=$?
    echo "rc=$rc sent=$LF_SENT status=$LF_STATUS"' _ "$SO_LIB_DIR" "$BATS_TEST_TMPDIR/ev" "$BATS_TEST_TMPDIR"
}

@test "lf_ingest: a rejected event fails the push but the rest of its batch and later batches still go (ar-2148)" {
  lf_ingest_setup
  run --separate-stderr lf_ingest_run
  # LF_STATUS is the first batch not taken whole, never a later batch's 200
  assert_output 'rc=1 sent=3 status=207'
  assert_equal "$(jq -c '[.batch[].id]' "$BATS_TEST_TMPDIR/lf.posted" | paste -sd' ')" '["e1","e2"] ["e3","e4"] ["e5"]'
  assert_equal "$stderr" 'langfuse: batch 1: 1 of 2 event(s) rejected (HTTP 207), first: e1 400 Invalid request data, field timestamp
langfuse: batch 3: 1 of 1 event(s) rejected (HTTP 200), first: e5 400 Invalid request data, field body.value'
}

@test "lf_ingest: a batch Langfuse did not answer stops the push there" {
  lf_ingest_setup
  LF_CODE=500 run --separate-stderr lf_ingest_run
  assert_output 'rc=1 sent=0 status=500'
  assert_equal "$(wc -l < "$BATS_TEST_TMPDIR/lf.posted")" 1
  [[ "$stderr" == 'langfuse: batch 1 failed (HTTP 500)'* ]]
}

@test "langfuse: sessions past the 90-day trace TTL are not sent" {
  lf_setup
  "$SUBJECT" run
  : > "$BATS_TEST_TMPDIR/lf.posted"
  SO_NOW=$((SO_NOW + 91 * 86400)) run "$SUBJECT" langfuse --all
  assert_success
  assert_output --partial 'langfuse: nothing new'
}

# ── the work ledger: cost and time onto queue items ──────────────────────────
# queue_stub -- a queue that serves $SANDBOX/items.jsonl to `list` and logs every `set`.
queue_stub() {
  export SO_QUEUE=queue-stub
  printf '#!/usr/bin/env bash\ncase "$1" in list) cat "%s/items.jsonl" ;; set) echo "set ${*:2}" >> "%s/sets.log" ;; *) exit 9 ;; esac\n' \
    "$SANDBOX" "$SANDBOX" > "$SANDBOX/bin/queue-stub"
  chmod +x "$SANDBOX/bin/queue-stub"
}

@test "ledger: an item gets the summed cost and work time of the sessions it lists, and only a change is written" {
  queue_stub
  mkdir -p "$SO_OUT/proj"
  # A session observed before, with agent-panel time: not due, still counted.
  jq -cn '{session_id: "sess-old", project: "proj", observed: "2026-10-18T00:00:00Z", updated: 1, cost_usd: 2, time_use: {work_min: 30}}' > "$SO_OUT/proj/2026-10.jsonl"
  {
    jq -cn '{slug: "it-ab", sessions: "sess-a sess-b"}'
    jq -cn '{slug: "it-old", sessions: "sess-old sess-a"}'
    jq -cn '{slug: "it-unseen", sessions: "sess-nobody"}'
    jq -cn '{slug: "it-hand"}'
  } > "$SANDBOX/items.jsonl"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(sort "$SANDBOX/sets.log")" "$(printf 'set it-ab cost_usd=4\nset it-old cost_usd=3 work_min=30')"
  assert_equal "$(outcome)" WORKED
  # Already carrying those values, nothing is written again.
  { jq -cn '{slug: "it-ab", sessions: "sess-a sess-b", cost_usd: "4"}'; jq -cn '{slug: "it-old", sessions: "sess-old sess-a", cost_usd: "3", work_min: "30"}'; } > "$SANDBOX/items.jsonl"
  rm "$SANDBOX/sets.log"
  run "$SUBJECT" run --all
  assert_success
  [ ! -f "$SANDBOX/sets.log" ] || fail "wrote again: $(cat "$SANDBOX/sets.log")"
}

@test "ledger: an item whose sessions priced nothing gets no cost, never a 0" {
  queue_stub
  mkdir -p "$SO_OUT/proj"
  {
    jq -cn '{session_id: "sess-free", project: "proj", observed: "2026-10-18T00:00:00Z", updated: 1, cost_usd: null}'
    jq -cn '{session_id: "sess-paid", project: "proj", observed: "2026-10-18T00:00:00Z", updated: 1, cost_usd: 2}'
  } > "$SO_OUT/proj/2026-10.jsonl"
  {
    jq -cn '{slug: "it-free", sessions: "sess-free"}'
    jq -cn '{slug: "it-mixed", sessions: "sess-free sess-paid"}'
  } > "$SANDBOX/items.jsonl"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(cat "$SANDBOX/sets.log")" "set it-mixed cost_usd=2"
}

@test "ledger: a queue it cannot read changes nothing and the run still works" {
  export SO_QUEUE=false
  run "$SUBJECT" run
  assert_success
  assert_equal "$(outcome)" WORKED
  assert_equal "$(lines | wc -l)" 3
}

# Judge verdicts: an ask file's judge_* fields and dispatch's verdicts.jsonl, each linked by
# judge_call to its line in calls.jsonl, whose session_id is the trace the score lands on.
judge_fixture() {
  export AGENT_ASK_ROOT="$HOME/.agent/asks" SO_VERDICTS="$HOME/.agent/dispatch/verdicts.jsonl"
  export AGENTCTL_CALLS="$HOME/.local/state/agentctl/calls.jsonl"
  mkdir -p "$AGENT_ASK_ROOT/demo" "${SO_VERDICTS%/*}" "${AGENTCTL_CALLS%/*}"
  # judged_at as agent-ask writes it (fmt.sh now_iso): a basic offset, no colon
  printf '%s\n' 'id: ask-1' 'project: demo' 'question: open the PR?' 'judge: take-recommend' \
    'judge_rule: ship_deploy' 'judge_reason: landing is standing authorization' 'judge_level: repo' \
    'judge_call: c1' 'judged_at: 2026-10-19T10:00:00-0700' > "$AGENT_ASK_ROOT/demo/ask-1.md"
  # a gate: never sent to the model, so no call and no score
  printf '%s\n' 'id: ask-2' 'project: demo' 'judge: human' 'judge_rule: gate' \
    'judged_at: 2026-10-19T10:00:00-07:00' > "$AGENT_ASK_ROOT/demo/ask-2.md"
  printf '%s\n' \
    '{"project":"p","lane":"agent","key":"k1","verdict":"skip","rule":"tier3","reason":"tier 3","tier":3,"judge_call":"c2","at":"2026-10-19T11:00:00-07:00"}' \
    '{"project":"p","lane":"agent","key":"k2","verdict":"error","reason":"call failed (exit 7): x","judge_call":"c3","at":"2026-10-19T11:00:00-07:00"}' \
    '{"project":"p","lane":"agent","key":"k3","verdict":"dispatch","reason":"old, no call","at":"2026-10-19T11:00:00-07:00"}' \
    > "$SO_VERDICTS"
  # c3 failed before it had a session: nothing to hang a score on
  printf '%s\n' '{"id":"c1","session_id":"js-1"}' '{"id":"c2","session_id":"js-2"}' '{"id":"c3"}' > "$AGENTCTL_CALLS"
}
judge_posted() { posted | jq -c 'select(.body.dataType == "CATEGORICAL")'; }

@test "langfuse: each judge verdict with a call session is one CATEGORICAL score, named for its agent, valued with its call" {
  lf_setup; judge_fixture
  run "$SUBJECT" run
  assert_success
  report | grep -q 'langfuse: 38 score(s) for 4 session(s); judge: 2 score(s)'
  assert_equal "$(judge_posted | wc -l)" 2
  run judge_posted
  assert_line --partial '"id":"jv:c1:ask-1","sessionId":"js-1","name":"ask-judge","value":"take-recommend"'
  assert_line --partial '"comment":"ship_deploy: landing is standing authorization"'
  assert_line --partial '"id":"jv:c2:p/agent/k1","sessionId":"js-2","name":"dispatch-judge","value":"skip"'
  assert_line --partial '"comment":"tier3: tier 3"'
  # the level rides on the same score as its tag, never a second score: the ask's, dispatch's tier
  assert_equal "$(judge_posted | jq -r '.body.metadata.level' | sort | paste -sd,)" "repo,tier 3"
  # every timestamp is UTC with a Z: Langfuse's datetime check rejects the ask's -0700 (ar-2148)
  assert_equal "$(posted | jq -r 'select(.body.dataType == "CATEGORICAL") | .timestamp' | sort | paste -sd,)" \
    "2026-10-19T17:00:00Z,2026-10-19T18:00:00Z"
  # its own mark: the latest verdict's epoch (11:00 at -07:00 is 18:00Z)
  assert_equal "$(cat "$AGENTCTL_STATE_DIR/session-outcomes/langfuse-judge-mark")" "$(date -d 2026-10-19T18:00:00Z +%s)"
}

@test "langfuse: a second run sends no judge score again, a new verdict goes alone, and no verdicts add nothing to the report" {
  lf_setup; judge_fixture
  "$SUBJECT" run
  : > "$BATS_TEST_TMPDIR/lf.posted"
  "$SUBJECT" run
  report | grep -q 'langfuse: nothing new$'
  [ ! -s "$BATS_TEST_TMPDIR/lf.posted" ]
  printf '%s\n' '{"project":"p","lane":"agent","key":"k4","verdict":"dispatch","rule":"fits","reason":"small","judge_call":"c4","at":"2026-10-19T12:00:00-07:00"}' >> "$SO_VERDICTS"
  printf '%s\n' '{"id":"c4","session_id":"js-4"}' >> "$AGENTCTL_CALLS"
  "$SUBJECT" run
  report | grep -q 'langfuse: nothing new; judge: 1 score(s)'
  assert_equal "$(judge_posted | jq -r .body.id)" jv:c4:p/agent/k4
  # a verdict with no level recorded carries no level key, rather than an empty one
  assert_equal "$(judge_posted | jq -c '.body.metadata | has("level")')" false
}

@test "langfuse: a failed judge push keeps its mark and says FAILED" {
  lf_setup; judge_fixture
  "$SUBJECT" run
  printf '%s\n' '{"project":"p","lane":"agent","key":"k4","verdict":"dispatch","rule":"fits","reason":"small","judge_call":"c4","at":"2026-10-19T12:00:00-07:00"}' >> "$SO_VERDICTS"
  printf '%s\n' '{"id":"c4","session_id":"js-4"}' >> "$AGENTCTL_CALLS"
  local before; before="$(cat "$AGENTCTL_STATE_DIR/session-outcomes/langfuse-judge-mark")"
  LF_CODE=500 "$SUBJECT" run
  report | grep -q '; judge: FAILED (HTTP 500) after 0 score(s), retried next run'
  assert_equal "$(cat "$AGENTCTL_STATE_DIR/session-outcomes/langfuse-judge-mark")" "$before"
}

# ── opencode sessions and gateway cost ───────────────────────────────────────
# oc_db -- an opencode DB as 2.1.4 writes it, the columns this reads: a root session that stopped
# at $STOP with a child subagent, and one `gh pr create` that printed #10 beside a `gh pr view` of #99.
oc_db() {
  export SO_OPENCODE_DB="$SANDBOX/opencode.db" SO_PROJECT_LIB="$SANDBOX/project-name.sh"
  echo 'resolve_project_name() { basename "$1"; }' > "$SO_PROJECT_LIB"
  local stop_ms=$((STOP * 1000)) create view
  create=$(jq -cn '{content: [{type: "tool", name: "bash", state: {status: "completed", input: {command: "gh pr create --fill"}, content: [{type: "text", text: "https://github.com/o/r/pull/10\n"}]}}]}')
  view=$(jq -cn '{content: [{type: "tool", name: "bash", state: {status: "completed", input: {command: "gh pr view 99"}, content: [{type: "text", text: "https://github.com/o/r/pull/99"}]}}]}')
  sqlite3 "$SO_OPENCODE_DB" <<EOF
CREATE TABLE session_v2 (id text, parent_id text, directory text, title text, model text, summary_files integer, cost real, tokens_input integer, tokens_output integer, tokens_reasoning integer, tokens_cache_read integer, tokens_cache_write integer, time_created integer, time_updated integer);
CREATE TABLE session_message (session_id text, type text, data text);
INSERT INTO session_v2 VALUES ('ses_root', NULL, '/w/proj', 'fix-menu', '{"id":"claude-sonnet-5","providerID":"litellm"}', 2, 1.5, 10, 20, 0, 100, 30, $((stop_ms - 600000)), $((stop_ms - 5000)));
INSERT INTO session_v2 VALUES ('ses_child', 'ses_root', '/w/proj', 'sub', NULL, NULL, 0.25, 1, 2, 3, 4, 5, $((stop_ms - 300000)), $stop_ms);
INSERT INTO session_message VALUES ('ses_root', 'assistant', '$create');
INSERT INTO session_message VALUES ('ses_child', 'assistant', '$view');
EOF
}

@test "an opencode session gets one line: milliseconds read as seconds, its child rolled in, its own PR, not one it looked at" {
  oc_db
  run "$SUBJECT" run
  assert_success
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs '[.[].session_id | select(startswith("ses_"))] | join(" ")')" ses_root
  r() { cat "$SO_OUT"/proj/*.jsonl | jq -rs "map(select(.session_id == \"ses_root\")) | last | $1"; }
  assert_equal "$(r '[.harness, .project, .title, .updated_epoch, .duration_s, .cost_usd, .tokens_total, .edits] | join(" ")')" "opencode proj fix-menu $STOP 600 1.75 175 2"
  assert_equal "$(r '[.prs[].number] | join(" ")')" 10
  assert_equal "$(r '.prs_merged')" 1
  assert_equal "$(r '.models | join(" ")')" claude-sonnet-5
}

@test "an opencode session with no file summary carries null edits, not 0" {
  oc_db
  sqlite3 "$SO_OPENCODE_DB" "UPDATE session_v2 SET summary_files = NULL WHERE id = 'ses_root'"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs 'map(select(.session_id == "ses_root")) | last | .edits | tostring')" null
}

# real_resolver -- the shipped project-name.sh over a registry that knows only /w/proj, and an
# unregistered git clone at $SANDBOX/w/<name>: the reader files by the resolver alone.
real_resolver() {
  export SO_PROJECT_LIB="$REPO_ROOT/.config/shared-hooks/project-name.sh" PROJECT_MAP_FILE="$SANDBOX/map.json"
  jq -n '{paths: {"/w/proj": "proj"}}' > "$PROJECT_MAP_FILE"
  git init -q "$SANDBOX/w/$1"
}

@test "an opencode session in a repo the registry does not know files under _unscoped; a known one keeps its project" {
  oc_db
  real_resolver bnb-agents
  sqlite3 "$SO_OPENCODE_DB" "INSERT INTO session_v2 VALUES ('ses_stray', NULL, '$SANDBOX/w/bnb-agents', 'smoke', NULL, 0, 0.1, 1, 1, 0, 0, 0, $(( (STOP - 120) * 1000 )), $(( (STOP - 60) * 1000 )));"
  run "$SUBJECT" run
  assert_success
  [ ! -e "$SO_OUT/bnb-agents" ]
  assert_equal "$(cat "$SO_OUT"/_unscoped/*.jsonl | jq -rs 'map(.session_id) | join(" ")')" ses_stray
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs '[.[].session_id | select(startswith("ses_"))] | join(" ")')" ses_root
}

@test "an opencode session's Forgejo PR: a POST to the pulls API that printed its html_url is claimed" {
  oc_db
  fj_setup
  local fj
  fj=$(jq -cn '{content: [{type: "tool", name: "bash", state: {status: "completed", input: {command: "curl -X POST -d @pr.json https://git.example.test/api/v1/repos/o/audio/pulls"}, content: [{type: "text", text: "https://git.example.test/o/audio/pulls/12"}]}}]}')
  sqlite3 "$SO_OPENCODE_DB" "INSERT INTO session_message VALUES ('ses_root', 'assistant', '$fj');"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs 'map(select(.session_id == "ses_root")) | last | [.prs[] | "\(.repo)#\(.number) \(.state)"] | join(",")')" \
    "o/r#10 MERGED,git.example.test/o/audio#12 MERGED"
}

@test "a sandboxed harness's sessions are read from its own run DB beside the shared one; an unreadable one loses only its lines" {
  oc_db
  export SO_HARNESSES="$SANDBOX/harnesses.json"
  jq -n --arg d "$SANDBOX/oc-free" '{harnesses: {ocfree: {launcher: "opencode", sandbox: "ocfree", config_dir: $d}, "opencode-go": {launcher: "opencode"}}}' > "$SO_HARNESSES"
  mkdir -p "$SANDBOX/oc-free/run/data/opencode"
  cp "$SO_OPENCODE_DB" "$SANDBOX/oc-free/run/data/opencode/opencode.db"
  sqlite3 "$SANDBOX/oc-free/run/data/opencode/opencode.db" "UPDATE session_v2 SET id = 'ses_free' WHERE id = 'ses_root'; UPDATE session_v2 SET parent_id = 'ses_free' WHERE parent_id = 'ses_root'; UPDATE session_message SET session_id = 'ses_free' WHERE session_id = 'ses_root';"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs '[.[].session_id | select(startswith("ses_"))] | sort | join(" ")')" 'ses_free ses_root'
  # A run DB that is not a DB: the shared one's line is still written, and the report names the bad one.
  printf 'not sqlite' > "$SANDBOX/oc-free/run/data/opencode/opencode.db"
  rm -rf "$SO_OUT"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs '[.[].session_id | select(startswith("ses_"))] | join(" ")')" ses_root
  assert_output --partial "opencode rows unread from $SANDBOX/oc-free/run/data/opencode/opencode.db"
}

@test "a run placed on a fleet worker gets its line from that worker's headless-rows; a worker that does not answer is a note, then read when it wakes" {
  oc_db
  # Each worker holds a lane DB of its own with one gateway run in it: w1 ses_eval1, w2 ses_eval2.
  local w
  for w in 1 2; do
    mkdir -p "$SANDBOX/w$w"
    cp "$SO_OPENCODE_DB" "$SANDBOX/w$w/opencode.db"
    sqlite3 "$SANDBOX/w$w/opencode.db" "UPDATE session_v2 SET id = 'ses_eval$w' WHERE id = 'ses_root'; UPDATE session_v2 SET parent_id = 'ses_eval$w' WHERE parent_id = 'ses_root'; UPDATE session_message SET session_id = 'ses_eval$w' WHERE session_id = 'ses_root';"
  done
  # The roster warns that its fetch failed but still lists both workers: passed on, never "unread".
  printf '#!/bin/sh\necho "fleet-hosts: fetch failed, so the roster is as last fetched" >&2\nprintf "w1\\nw2\\n"\n' > "$SANDBOX/bin/workers-stub"
  # w2 is asleep (ssh 255) until $SANDBOX/w2.awake exists.
  cat > "$SANDBOX/bin/worker-stub" <<STUB
#!/usr/bin/env bash
echo "\$*" >> "$SANDBOX/worker.calls"
[ "\$1" = w1 ] || [ -e "$SANDBOX/\$1.awake" ] || { echo "ssh: connect to host \$1: No route to host" >&2; exit 255; }
[ "\$2 \$4 \$5" = "timeout agentctl-session-outcomes headless-rows" ] || exit 9
SO_OPENCODE_DB="$SANDBOX/\$1/opencode.db" SO_HARNESSES=/nonexistent SO_CODEX_SESSIONS=/nonexistent SO_AGY_RUNS=/nonexistent exec "$SUBJECT" headless-rows
STUB
  chmod +x "$SANDBOX/bin/workers-stub" "$SANDBOX/bin/worker-stub"
  export SO_WORKERS=workers-stub SO_WORKER_RUN=worker-stub
  run "$SUBJECT" run
  assert_success
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs '[.[].session_id | select(startswith("ses_"))] | sort | join(" ")')" 'ses_eval1 ses_root'
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs 'map(select(.session_id == "ses_eval1")) | last | [.harness, .cost_usd, .tokens_total] | join(" ")')" "opencode 1.75 175"
  assert_output --partial "w2 rows unread (rc 255): ssh: connect to host w2"
  assert_output --partial "fleet-hosts: fetch failed, so the roster is as last fetched"
  refute_output --partial "fleet workers unread"
  grep -qx "w1 timeout 300 agentctl-session-outcomes headless-rows" "$SANDBOX/worker.calls"
  # w2 wakes: its run, never seen, is written on the next run; w1's, already seen, is not again.
  touch "$SANDBOX/w2.awake"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs '[.[].session_id | select(startswith("ses_eval"))] | join(" ")')" 'ses_eval1 ses_eval2'
  refute_output --partial "rows unread"
}

@test "an opencode session is observed once, and turns final like any other" {
  oc_db
  "$SUBJECT" run >/dev/null
  run "$SUBJECT" run
  assert_success
  assert_equal "$(outcome)" NOOP
  SO_NOW=$((SO_NOW + 8 * 86400)) run "$SUBJECT" run
  assert_success
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs 'map(select(.session_id == "ses_root")) | last | .final')" true
}

@test "the harness comes from the queue item: claude-lazer on its session, claude with no item, and an opencode item's PR joins" {
  oc_db
  queue_stub
  {
    jq -cn '{slug: "lz", agent: "claude-lazer", sessions: "sess-a"}'
    jq -cn '{slug: "oc", agent: "opencode", sessions: "ses_root", pr: "o/r#11"}'
  } > "$SANDBOX/items.jsonl"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(field a .harness) $(field b .harness)" 'claude-lazer claude'
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs 'map(select(.session_id == "ses_root")) | last | [.prs[].number] | join(" ")')" '10 11'
}

@test "a session gets the item PRs it landed: its landed_by pairs, or all of an item it alone worked; another session's landing is not its (ar-2779)" {
  # NEGATIVE CONTROL: before ar-2779 a claude session got only the PRs its transcript printed, so sess-c read zero-merge.
  queue_stub
  {
    jq -cn '{slug: "solo", sessions: "sess-c", pr: "o/r#12"}'
    jq -cn '{slug: "pair", sessions: "sess-a sess-b", pr: "o/r#99", landed_by: "sess-b=o/r#99"}'
    jq -cn '{slug: "pair-old", sessions: "sess-a sess-c", pr: "o/r#11"}'
  } > "$SANDBOX/items.jsonl"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(field a '[.prs[].number] | join(" ")')" '10'
  assert_equal "$(field b '[.prs[].number] | join(" ")')" '11 99'
  assert_equal "$(field c '[.prs[] | "\(.number) \(.state)"] | join(",")')" '12 MERGED'
}

@test "a trainee item with no landed_by credits its PR to the trainee session before the reviewer's, the run that left the diff, not the reviewer that landed it (ar-4750)" {
  # NEGATIVE CONTROL: before ar-4750 a two-session item with no landed_by credited neither session, so an approved trainee diff read as nothing landed.
  queue_stub
  jq -cn '{slug: "trn", sessions: "sess-a sess-c", pr: "o/r#11", trainee: "ocfree:beam"}' > "$SANDBOX/items.jsonl"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(field a '[.prs[].number] | join(" ")')" '10 11'
  assert_equal "$(field c '[.prs[].number] | join(" ")')" ''
}

@test "an item's host-less ref in a repo the map keeps on Forgejo is read from the PR store under host/owner/repo (ar-2779)" {
  # NEGATIVE CONTROL: keyed o/audio as the item writes it, the claim was dropped as not in the PR store.
  fj_setup
  jq -n '{forges: {forgejo: "git.example.test"}, trackers: {audio: {forgejo: "o/audio"}}}' > "$SANDBOX/map.json"
  export SO_PROJECT_MAP="$SANDBOX/map.json"
  queue_stub
  jq -cn '{slug: "fj", sessions: "sess-c", pr: "o/audio#12"}' > "$SANDBOX/items.jsonl"
  run "$SUBJECT" run
  assert_success
  refute_output --partial "claims dropped"
  assert_equal "$(field c '[.prs[] | "\(.repo)#\(.number) \(.state)"] | join(",")')" "git.example.test/o/audio#12 MERGED"
}

@test "class:the size and kind of the item's roadmap row go on its session's row; the item's type stands in for a row off the roadmap; no item, no class" {
  queue_stub
  export SO_ROADMAP=roadmap-stub
  printf '#!/usr/bin/env bash\n[ "$*" = "proj --json" ] || exit 9\necho %s\n' \
    "'[{\"rows\":[{\"id\":\"r1\",\"size\":\"m\",\"kind\":\"fix\"}]}]'" > "$SANDBOX/bin/roadmap-stub"
  chmod +x "$SANDBOX/bin/roadmap-stub"
  {
    jq -cn '{slug: "on-roadmap", row: "proj:r1", type: "feat", sessions: "sess-a"}'
    jq -cn '{slug: "off-roadmap", row: "proj:gone", type: "check", sessions: "sess-b"}'
  } > "$SANDBOX/items.jsonl"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(field a '.class|tojson')" '{"size":"m","kind":"fix"}'
  assert_equal "$(field b '.class|tojson')" '{"size":null,"kind":"check"}'
  assert_equal "$(field c '.class|tojson')" 'null'
  # the item is gone from the queue: a re-observation keeps the class the last row had
  : > "$SANDBOX/items.jsonl"
  run "$SUBJECT" run --all
  assert_success
  assert_equal "$(field a '.class|tojson')" '{"size":"m","kind":"fix"}'
}

@test "projects: a session's queue items' projects count, so worst --project reaches a project that shares the checkout" {
  queue_stub
  # two items on one session (one in its own project, one empty, one absent) and a second sibling
  {
    jq -cn '{slug: "x", project: "sibling", sessions: "sess-b"}'
    jq -cn '{slug: "y", project: "proj", sessions: "sess-b"}'
    jq -cn '{slug: "z", project: "", sessions: "sess-b"}'
    jq -cn '{slug: "w", sessions: "sess-b"}'
    jq -cn '{slug: "v", project: "other", sessions: "sess-b"}'
  } > "$SANDBOX/items.jsonl"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(field b '.projects | join(",")')" "other,proj,sibling"
  assert_equal "$(field b .project)" "proj"
  run "$SUBJECT" worst --project sibling --days 7 -n 5
  assert_success
  assert_output --partial '`sess-b`'
  refute_output --partial 'sess-c'
}

@test "class: an unreadable roadmap does not stop the run; the kind falls back to the item's type" {
  queue_stub
  export SO_ROADMAP=false
  jq -cn '{slug: "x", row: "proj:r1", type: "fix", sessions: "sess-a"}' > "$SANDBOX/items.jsonl"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(field a '.class|tojson')" '{"size":null,"kind":"fix"}'
}

@test "class: a session observed after the day its item closed still gets the item; the queue is read back a week before the oldest due session (ar-4750)" {
  # NEGATIVE CONTROL: `list --state all` alone reads only today's done items, so before ar-4750 a
  # session observed the day after its item closed had no item and no class (a landed trainee item
  # read unclassed). This queue serves its items only to a list given --since.
  export SO_QUEUE=queue-since SO_ROADMAP=false
  printf '#!/usr/bin/env bash\ncase "$1" in\n  list) echo "$*" >> %q/list.args; [[ " $* " == *" --since "* ]] || exit 0; cat %q/items.jsonl ;;\n  set) ;;\n  *) exit 9 ;;\nesac\n' \
    "$SANDBOX" "$SANDBOX" > "$SANDBOX/bin/queue-since"
  chmod +x "$SANDBOX/bin/queue-since"
  jq -cn '{slug: "closed-before", type: "fix", sessions: "sess-a"}' > "$SANDBOX/items.jsonl"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(field a '.items | join(" ")')" 'closed-before'
  assert_equal "$(field a '.class|tojson')" '{"size":null,"kind":"fix"}'
  run grep -c -- "^list --json --state all --since $(date -u -d "@$((STOP - 7 * 86400))" +%F)\$" "$SANDBOX/list.args"
  assert_output 1
}

@test "the harness is what the launcher recorded: claude on a spilled item's account try, a legacy row by the item and the map" {
  queue_stub
  export SO_HARNESSES="$SANDBOX/harnesses.json"
  jq -n '{harnesses: {"lazer-reserve": {launcher: "claude-lazer"}}}' > "$SO_HARNESSES"
  {
    jq -cn '{slug: "spilled", agent: "lazer-reserve", sessions: "sess-a sess-b sess-c sess-e sess-f"}'
  } > "$SANDBOX/items.jsonl"
  mkdir -p "$HOME/.claude-personal/projects/p"
  cp "$TR/c.jsonl" "$HOME/.claude-personal/projects/p/c.jsonl"
  # a: the reserve run; b: the item's first try on an account, which records claude; c: a row from
  # before the record, under another account's config dir; d: a hand `cl --lazer` on no item; e: a
  # row from before the record under ~/.claude takes the gateway agent; f: one an earlier run gave a
  # harness keeps it, though the item's agent and the map say otherwise.
  mkdir -p "$SO_OUT/proj"
  jq -cn '{session_id: "sess-f", harness: "claude", updated_epoch: 1}' > "$SO_OUT/proj/2026-11.jsonl"
  jq -c --arg tc "$HOME/.claude-personal/projects/p/c.jsonl" '
    if .session_id == "sess-a" then . + {harness: "lazer-reserve"}
    elif .session_id == "sess-b" then . + {harness: "claude"}
    elif .session_id == "sess-c" then .transcript = $tc
    else . + {harness: "claude-lazer"} end
    | ., (select(.session_id == "sess-d") | (.session_id = "sess-e", .session_id = "sess-f") | del(.harness))' \
    "$SO_SESSIONS/proj/sessions.jsonl" > "$SANDBOX/reg" && mv "$SANDBOX/reg" "$SO_SESSIONS/proj/sessions.jsonl"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(field a .harness) $(field b .harness) $(field c .harness) $(field d .harness) $(field e .harness) $(field f .harness)" 'lazer-reserve claude claude claude-lazer lazer-reserve claude'
  # the same rule over old outcomes rows: under ~/.claude keeps the gateway agent, another account does not
  jq -cn '{slug: "spilled", agent: "lazer-reserve", sessions: "old-gw old-acct"}' > "$SANDBOX/items.jsonl"
  mkdir -p "$SO_OUT/old"
  { jq -cn '{session_id: "old-gw", account: "claude"}'; jq -cn '{session_id: "old-acct", account: "claude-personal"}'; } > "$SO_OUT/old/2026-11.jsonl"
  run "$SUBJECT" backfill-harness 2026-11
  assert_success
  assert_equal "$(jq -r .harness "$SO_OUT/old/2026-11.jsonl" | paste -sd' ')" 'lazer-reserve claude'
}

@test "a Claude session never reads codex or opencode: not from an agent: codex item, an opencode-go item, or a codex stamp an earlier run left" {
  oc_db
  queue_stub
  export SO_HARNESSES="$SANDBOX/harnesses.json"
  jq -n '{harnesses: {"opencode-go": {launcher: "opencode"}, codex: {launcher: "codex"}, "lazer-reserve": {launcher: "claude-lazer"}}}' > "$SO_HARNESSES"
  {
    jq -cn '{slug: "cx", agent: "codex", sessions: "sess-a sess-c"}'
    jq -cn '{slug: "gl", agent: "opencode-go", sessions: "sess-b"}'
    jq -cn '{slug: "lz", agent: "lazer-reserve", sessions: "sess-d"}'
  } > "$SANDBOX/items.jsonl"
  # c: an earlier run stamped codex on it (the 8473b997 shape); the re-observation must not keep it
  mkdir -p "$SO_OUT/proj"
  jq -cn '{session_id: "sess-c", harness: "codex", updated_epoch: 1}' > "$SO_OUT/proj/2026-09.jsonl"
  jq -c 'del(.harness)' "$SO_SESSIONS/proj/sessions.jsonl" > "$SANDBOX/reg" && mv "$SANDBOX/reg" "$SO_SESSIONS/proj/sessions.jsonl"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(field a .harness) $(field b .harness) $(field c .harness)" 'claude claude claude'
  # negative controls: a gateway item still gives its Claude session the gateway harness, and an
  # opencode session's own row keeps opencode
  assert_equal "$(field d .harness)" lazer-reserve
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs 'map(select(.session_id == "ses_root")) | last | .harness')" opencode
  # with no harness map the launcher is the name itself: a codex item or prior still reads claude
  export SO_HARNESSES="$SANDBOX/no-map.json"
  run "$SUBJECT" run --all
  assert_success
  assert_equal "$(field a .harness) $(field c .harness)" 'claude claude'
  # the same rule over old outcomes rows: backfill gives a codex item's Claude session claude
  jq -cn '{slug: "cx", agent: "codex", sessions: "old-cx"}' > "$SANDBOX/items.jsonl"
  mkdir -p "$SO_OUT/old"
  jq -cn '{session_id: "old-cx", account: "claude"}' > "$SO_OUT/old/2026-11.jsonl"
  run "$SUBJECT" backfill-harness 2026-11
  assert_success
  assert_equal "$(jq -r .harness "$SO_OUT/old/2026-11.jsonl")" claude
}

@test "an opencode session on Lazer direct says so: provider lazer on its row, with its cost" {
  oc_db
  sqlite3 "$SO_OPENCODE_DB" "UPDATE session_v2 SET model = '{\"id\":\"claude-sonnet-5.5\",\"providerID\":\"lazer\"}' WHERE id = 'ses_root'"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(cat "$SO_OUT"/*/*.jsonl | jq -rs 'map(select(.session_id == "ses_root")) | last | "\(.provider) \(.cost_usd)"')" 'lazer 1.75'
  # negative control: a Claude transcript's row has no provider
  assert_equal "$(cat "$SO_OUT"/*/*.jsonl | jq -rs 'map(select(.session_id == "sess-a")) | last | .provider')" null
}

@test "backfill-harness: a month's rows with no harness get the run's rule, nothing else changes, and the old file stays as .bak" {
  queue_stub
  jq -cn '{slug: "lz", agent: "claude-lazer", sessions: "old-lz"}' > "$SANDBOX/items.jsonl"
  mkdir -p "$SO_OUT/proj" "$SO_OUT/_runner" "$SO_OUT/done"
  {
    jq -cn '{session_id: "old-lz", cost_usd: 2.5, harness: null}'
    jq -cn '{session_id: "old-cc", cost_usd: 1.25}'
    jq -cn '{session_id: "new-oc", cost_usd: 3, harness: "opencode"}'
  } > "$SO_OUT/proj/2026-11.jsonl"
  jq -cn '{session_id: "runner", cost_usd: 0.5, runner: true}' > "$SO_OUT/_runner/2026-11.jsonl"
  jq -cn '{session_id: "other-month", cost_usd: 9}' > "$SO_OUT/proj/2026-10.jsonl"
  jq -cn '{session_id: "all-set", harness: "claude"}' > "$SO_OUT/done/2026-11.jsonl"
  before=$(cat "$SO_OUT"/*/2026-11.jsonl | jq -s 'map(.cost_usd // 0) | add')
  run "$SUBJECT" backfill-harness 2026-11
  assert_success
  assert_output 'session-outcomes: 3 row(s) in 2 file(s) given a harness for 2026-11'
  assert_equal "$(jq -r .harness "$SO_OUT/proj/2026-11.jsonl" | paste -sd' ')" 'claude-lazer claude opencode'
  assert_equal "$(jq -r .harness "$SO_OUT/_runner/2026-11.jsonl")" claude
  assert_equal "$(cat "$SO_OUT"/*/2026-11.jsonl | jq -s 'map(.cost_usd // 0) | add')" "$before"
  assert_equal "$(jq -c 'del(.harness)' "$SO_OUT/proj/2026-11.jsonl" | md5sum)" "$(jq -c 'del(.harness)' "$SO_OUT/proj/2026-11.jsonl.bak" | md5sum)"
  # negative controls: another month and a file with every harness set are not touched
  assert_equal "$(jq -c .harness "$SO_OUT/proj/2026-10.jsonl")" null
  [ ! -e "$SO_OUT/done/2026-11.jsonl.bak" ] && [ ! -e "$SO_OUT/proj/2026-10.jsonl.bak" ]
  run "$SUBJECT" backfill-harness 2026-11
  assert_output 'session-outcomes: 0 row(s) in 0 file(s) given a harness for 2026-11'
}

@test "backfill-harness: a row with no session_id still gets claude; a .bak left from an earlier run leaves that file alone" {
  queue_stub
  : > "$SANDBOX/items.jsonl"
  mkdir -p "$SO_OUT/proj" "$SO_OUT/held"
  jq -cn '{cost_usd: 1}' > "$SO_OUT/proj/2026-11.jsonl"
  chmod 600 "$SO_OUT/proj/2026-11.jsonl"
  jq -cn '{session_id: "old", cost_usd: 2}' > "$SO_OUT/held/2026-11.jsonl"
  echo stale > "$SO_OUT/held/2026-11.jsonl.bak"
  run "$SUBJECT" backfill-harness 2026-11
  assert_success
  assert_output --partial 'held/2026-11.jsonl.bak from an earlier backfill is still there'
  assert_output --partial '1 row(s) in 1 file(s)'
  assert_equal "$(jq -r .harness "$SO_OUT/proj/2026-11.jsonl")" claude
  assert_equal "$(stat -c %a "$SO_OUT/proj/2026-11.jsonl")" 600
  [ ! -e "$SO_OUT/proj/2026-11.jsonl.next" ]
  assert_equal "$(jq -c .harness "$SO_OUT/held/2026-11.jsonl")" null
  assert_equal "$(cat "$SO_OUT/held/2026-11.jsonl.bak")" stale
}

@test "backfill-harness: an unreadable queue changes nothing, and a bad month is a usage error" {
  export SO_QUEUE=false
  mkdir -p "$SO_OUT/proj"
  jq -cn '{session_id: "old", cost_usd: 1}' > "$SO_OUT/proj/2026-11.jsonl"
  run "$SUBJECT" backfill-harness 2026-11
  assert_failure 1
  assert_equal "$(jq -c .harness "$SO_OUT/proj/2026-11.jsonl")" null
  run "$SUBJECT" backfill-harness 11
  assert_failure 2
}

@test "a row names every work item whose sessions list it, in ledger order, and none with no item" {
  queue_stub
  {
    jq -cn '{slug: "first", sessions: "sess-a"}'
    jq -cn '{slug: "second", sessions: "sess-old sess-a"}'
  } > "$SANDBOX/items.jsonl"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(field a '.items | join(" ")')" 'first second'
  assert_equal "$(field b '.items | length')" 0
}

@test "a reshaped opencode DB costs its own rows only: Claude sessions still write, and the report says so" {
  oc_db
  sqlite3 "$SO_OPENCODE_DB" 'ALTER TABLE session_v2 DROP COLUMN cost'
  run "$SUBJECT" run
  assert_success
  assert_output --partial 'opencode rows unread'
  assert_equal "$(outcome)" WORKED
  assert_equal "$(lines | wc -l)" 3
}

# cx_rollouts -- Codex rollout files as 0.164 writes them: a root exec session in /w/proj that ran
# 600s to $STOP, a `gh pr create` that printed #12 beside a `gh pr view` of #99, and a subagent rollout.
cx_rollouts() {
  export SO_CODEX_SESSIONS="$SANDBOX/.codex/sessions" SO_PROJECT_LIB="$SANDBOX/project-name.sh"
  echo 'resolve_project_name() { basename "$1"; }' > "$SO_PROJECT_LIB"
  mkdir -p "$SO_CODEX_SESSIONS/2026/10/19"
  local t0 t1 d="$SO_CODEX_SESSIONS/2026/10/19"
  t0=$(date -u -d "@$((STOP - 600))" +%Y-%m-%dT%H:%M:%S.000Z); t1=$(date -u -d "@$STOP" +%Y-%m-%dT%H:%M:%S.500Z)
  jq -cn --arg t0 "$t0" --arg t1 "$t1" '
    {timestamp: $t0, type: "session_meta", payload: {id: "cx-root", cwd: "/w/proj", originator: "codex_exec", source: "exec"}},
    {timestamp: $t0, type: "turn_context", payload: {model: "gpt-6.1-sol"}},
    {timestamp: $t0, type: "event_msg", payload: {type: "user_message", message: "fix the menu\nmore"}},
    {timestamp: $t0, type: "response_item", payload: {type: "custom_tool_call", name: "apply_patch", call_id: "p1", input: "x"}},
    {timestamp: $t0, type: "response_item", payload: {type: "function_call", name: "exec_command", call_id: "c1", arguments: ({cmd: "gh pr create --fill"} | tojson)}},
    {timestamp: $t0, type: "response_item", payload: {type: "function_call_output", call_id: "c1", output: "https://github.com/o/r/pull/12\n"}},
    {timestamp: $t0, type: "response_item", payload: {type: "function_call", name: "exec_command", call_id: "c2", arguments: ({cmd: "gh pr view 99"} | tojson)}},
    {timestamp: $t0, type: "response_item", payload: {type: "function_call_output", call_id: "c2", output: "https://github.com/o/r/pull/99"}},
    {timestamp: $t1, type: "event_msg", payload: {type: "token_count", info: {total_token_usage: {input_tokens: 100, cached_input_tokens: 60, output_tokens: 20}}}}
  ' > "$d/rollout-2026-10-19T00-00-00-cx-root.jsonl"
  jq -cn --arg t0 "$t0" '
    {timestamp: $t0, type: "session_meta", payload: {id: "cx-sub", cwd: "/w/proj", source: {subagent: {thread_spawn: {parent_thread_id: "cx-root"}}}}},
    {timestamp: $t0, type: "turn_context", payload: {model: "gpt-6-luna"}},
    {timestamp: $t0, type: "event_msg", payload: {type: "token_count", info: {total_token_usage: {input_tokens: 10, cached_input_tokens: 0, output_tokens: 5}}}}
  ' > "$d/rollout-2026-10-19T00-01-00-cx-sub.jsonl"
}

@test "a codex session gets one line from its rollout: uncached input, its subagent rolled in, its own PR and the queue's" {
  cx_rollouts
  queue_stub
  jq -cn '{slug: "cx", agent: "codex", sessions: "cx-root", pr: "o/r#13"}' > "$SANDBOX/items.jsonl"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs '[.[].session_id | select(startswith("cx-"))] | join(" ")')" cx-root
  r() { cat "$SO_OUT"/proj/*.jsonl | jq -rs "map(select(.session_id == \"cx-root\")) | last | $1"; }
  assert_equal "$(r '[.harness, .project, .title, .updated_epoch, .duration_s, .tokens_total, .edits] | join(" ")')" "codex proj fix the menu $STOP 600 135 1"
  assert_equal "$(r '.cost_usd')" null
  assert_equal "$(r '[.prs[].number] | join(" ")')" '12 13'
  assert_equal "$(r '.models | join(" ")')" 'gpt-6-luna gpt-6.1-sol'
}

@test "a codex session in a repo the registry does not know files under _unscoped, never a stray key the doctor fails" {
  cx_rollouts
  real_resolver qmk_firmware
  local t0
  t0=$(date -u -d "@$((STOP - 60))" +%Y-%m-%dT%H:%M:%S.000Z)
  jq -cn --arg t0 "$t0" --arg cwd "$SANDBOX/w/qmk_firmware" '
    {timestamp: $t0, type: "session_meta", payload: {id: "cx-stray", cwd: $cwd, originator: "codex_exec", source: "exec"}},
    {timestamp: $t0, type: "event_msg", payload: {type: "user_message", message: "trackball speed"}}
  ' > "$SO_CODEX_SESSIONS/2026/10/19/rollout-2026-10-19T00-02-00-cx-stray.jsonl"
  queue_stub
  run "$SUBJECT" run
  assert_success
  [ ! -e "$SO_OUT/qmk_firmware" ]
  assert_equal "$(cat "$SO_OUT"/_unscoped/*.jsonl | jq -rs 'map(.session_id) | join(" ")')" cx-stray
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs '[.[].session_id | select(startswith("cx-"))] | join(" ")')" cx-root
  # the next run reads the _unscoped line as seen and writes nothing more
  run "$SUBJECT" run
  assert_success
  assert_equal "$(cat "$SO_OUT"/_unscoped/*.jsonl | grep -c .)" 1
}

# cx_item_rollouts -- the item format 0.164 writes for a run the fleet starts: UserMessage and
# CommandExecution items with exit codes, token_usage_record per response, a turn that ended in a
# usage limit. A root with a failing test, a passing one, a gh poll, a commit that printed
# "3 files changed" and a PR create, a grep whose output looks like a commit, a FileChange item with its
# apply_patch call (one edit, not two), plus a subagent that ran one failing command.
cx_item_rollouts() {
  export SO_CODEX_SESSIONS="$SANDBOX/.codex/sessions" SO_PROJECT_LIB="$SANDBOX/project-name.sh"
  echo 'resolve_project_name() { basename "$1"; }' > "$SO_PROJECT_LIB"
  local d="$SO_CODEX_SESSIONS/2026/10/19" t0 t1 t2
  mkdir -p "$d"
  t0=$(date -u -d "@$((STOP - 600))" +%Y-%m-%dT%H:%M:%S.000Z); t1=$(date -u -d "@$((STOP - 300))" +%Y-%m-%dT%H:%M:%S.000Z)
  t2=$(date -u -d "@$STOP" +%Y-%m-%dT%H:%M:%S.000Z)
  jq -cn --arg t0 "$t0" --arg t1 "$t1" --arg t2 "$t2" '
    def cmd($c; $out; $exit): {timestamp: $t1, type: "event_msg", payload: {type: "item_completed", item: {type: "CommandExecution", command: ["/usr/bin/zsh", "-lc", $c], aggregated_output: $out, exit_code: $exit, duration: {secs: 0, nanos: 4000}}}};
    {timestamp: $t0, type: "session_meta", payload: {id: "cx-item", cwd: "/w/proj", originator: "codex_exec", source: "exec"}},
    {timestamp: $t0, type: "turn_context", payload: {model: "gpt-6.1-sol", effort: "high"}},
    {timestamp: $t0, type: "event_msg", payload: {type: "task_started"}},
    {timestamp: $t0, type: "event_msg", payload: {type: "item_completed", item: {type: "UserMessage", content: [{type: "text", text: "Read the skill and follow it for this task:\nfix the menu #size/s\nmore"}]}}},
    cmd("bats tests/unit/menu.bats"; "not ok 1"; 1),
    cmd("bats tests/unit/menu.bats"; "ok 1"; 0),
    cmd("gh pr checks 12"; "pass"; 0),
    cmd("git add -A && git commit -m x"; "[b 1a2b3c4] x\n 3 files changed, 9 insertions(+)"; 0),
    cmd("gh pr create --fill"; "https://github.com/o/r/pull/12\n"; 0),
    cmd("rg \"git commit\" notes.md"; "[b 1234567] x\n 50 files changed"; 0),
    {timestamp: $t1, type: "event_msg", payload: {type: "item_completed", item: {type: "FileChange", changes: {"a.txt": {}}}}},
    {timestamp: $t1, type: "response_item", payload: {type: "function_call", name: "apply_patch", call_id: "p1"}},
    {timestamp: $t1, type: "token_usage_record", payload: {response_id: "r1"}},
    {timestamp: $t1, type: "token_usage_record", payload: {response_id: "r2"}},
    {timestamp: $t1, type: "token_usage_record", payload: {response_id: "r2"}},
    {timestamp: $t1, type: "event_msg", payload: {type: "token_count", info: {last_token_usage: {input_tokens: 400}, total_token_usage: {input_tokens: 100, cached_input_tokens: 60, output_tokens: 20}}}},
    {timestamp: $t2, type: "event_msg", payload: {type: "token_count", info: {last_token_usage: {input_tokens: 900}, total_token_usage: {input_tokens: 200, cached_input_tokens: 100, output_tokens: 40}}}},
    {timestamp: $t2, type: "event_msg", payload: {type: "task_complete", error: {message: "limit", codex_error_info: "usage_limit_exceeded"}}}
  ' > "$d/rollout-2026-10-19T00-00-00-cx-item.jsonl"
  jq -cn --arg t0 "$t0" '
    {timestamp: $t0, type: "session_meta", payload: {id: "cx-isub", cwd: "/w/proj", source: {subagent: {thread_spawn: {parent_thread_id: "cx-item"}}}}},
    {timestamp: $t0, type: "turn_context", payload: {model: "gpt-6.1-sol", effort: "low"}},
    {timestamp: $t0, type: "event_msg", payload: {type: "item_completed", item: {type: "CommandExecution", command: ["/usr/bin/zsh", "-lc", "pytest -q"], aggregated_output: "1 failed", exit_code: 2}}},
    {timestamp: $t0, type: "event_msg", payload: {type: "token_count", info: {last_token_usage: {input_tokens: 1500}, total_token_usage: {input_tokens: 10, cached_input_tokens: 0, output_tokens: 5}}}}
  ' > "$d/rollout-2026-10-19T00-01-00-cx-isub.jsonl"
}

@test "a codex item-format row carries the Claude row's facts: errors, counts, durations, peak context, effort, account, title" {
  cx_item_rollouts
  queue_stub
  run "$SUBJECT" run
  assert_success
  r() { cat "$SO_OUT"/proj/*.jsonl | jq -rs "map(select(.session_id == \"cx-item\")) | last | $1"; }
  assert_equal "$(r '[.title, .effort, .error, .account, .transcript, .edits] | join("|")')" 'fix the menu #size/s|high|usage_limit_exceeded|.codex|true|3'
  assert_equal "$(r '.hard_errors | [.api_error, .denied, .tool_errors] | tostring')" '[1,null,2]'
  assert_equal "$(r '.activity | [.tool_calls, .test_runs, .test_failures, .ci_polls, .api_messages, .tokens] | tostring')" '[8,3,2,1,2,255]'
  assert_equal "$(r '[.delivery.peak_context, .time_use.work_min, .time_use.test_min] | tostring')" '[900,10,null]'
  assert_equal "$(r '[.prs[].number] | tostring')" '[12]'
  assert_equal "$(r '[.activity.tokens_after_last_edit, .activity.compactions, .corrections] | tostring')" '[null,null,null]'
}

@test "a codex row from the older format has null for what it lacks: no exit codes, no effort, no response ids; edits from patches" {
  cx_rollouts
  queue_stub
  run "$SUBJECT" run
  assert_success
  r() { cat "$SO_OUT"/proj/*.jsonl | jq -rs "map(select(.session_id == \"cx-root\")) | last | $1"; }
  assert_equal "$(r '.hard_errors | [.api_error, .denied, .tool_errors] | tostring')" '[0,null,null]'
  assert_equal "$(r '.activity | [.tool_calls, .test_failures, .api_messages] | tostring')" '[3,null,null]'
  assert_equal "$(r '[.effort, .error, .delivery.peak_context, .edits] | tostring')" '[null,null,null,1]'
}

@test "a codex row that edited only through shell carries null edits, not 0; one with an apply_patch counts it" {
  cx_rollouts
  local d="$SO_CODEX_SESSIONS/2026/10/19" t0
  t0=$(date -u -d "@$((STOP - 600))" +%Y-%m-%dT%H:%M:%S.000Z)
  jq -cn --arg t0 "$t0" '
    {timestamp: $t0, type: "session_meta", payload: {id: "cx-shell", cwd: "/w/proj", originator: "codex_exec", source: "exec"}},
    {timestamp: $t0, type: "turn_context", payload: {model: "gpt-6.1-sol"}},
    {timestamp: $t0, type: "response_item", payload: {type: "function_call", name: "exec_command", call_id: "c1", arguments: ({cmd: "python3 - <<EOF\nopen(\"a\", \"w\").write(\"x\")\nEOF"} | tojson)}},
    {timestamp: $t0, type: "event_msg", payload: {type: "token_count", info: {total_token_usage: {input_tokens: 10, cached_input_tokens: 0, output_tokens: 5}}}}
  ' > "$d/rollout-2026-10-19T00-02-00-cx-shell.jsonl"
  queue_stub
  run "$SUBJECT" run
  assert_success
  r() { cat "$SO_OUT"/proj/*.jsonl | jq -rs "map(select(.session_id == \"$1\")) | last | $2"; }
  assert_equal "$(r cx-shell '.edits | tostring')" 'null'
  assert_equal "$(r cx-root '.edits | tostring')" '1'
}

# cx_prices [MODEL...] -- a harness map pricing the named Codex models (USD per million tokens).
cx_prices() {
  export SO_HARNESSES="$SANDBOX/harnesses.json"
  jq -n '{harnesses: {codex: {prices: {
    "gpt-6.1-sol":  {input: 10, cached_input: 1,   output: 30},
    "gpt-6-luna":   {input: 2,  cached_input: 0.2, output: 4}}}}}' > "$SO_HARNESSES"
}

@test "a codex session is priced from the config table: uncached, cached and output tokens, its subagent's model apart" {
  cx_rollouts
  cx_prices
  queue_stub
  run "$SUBJECT" run
  assert_success
  r() { cat "$SO_OUT"/proj/*.jsonl | jq -rs "map(select(.session_id == \"cx-root\")) | last | $1"; }
  assert_equal "$(r '.cost_usd')" 0.0011
  assert_equal "$(r '.cost_by_model | to_entries | sort_by(.key) | map("\(.key)=\(.value)") | join(" ")')" 'gpt-6-luna=0.00004 gpt-6.1-sol=0.00106'
}

@test "a codex session with any model the table does not price has no cost, not a partial one" {
  cx_rollouts
  cx_prices
  jq 'del(.harnesses.codex.prices["gpt-6-luna"])' "$SO_HARNESSES" > "$SANDBOX/h2.json" && mv "$SANDBOX/h2.json" "$SO_HARNESSES"
  queue_stub
  run "$SUBJECT" run
  assert_success
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs 'map(select(.session_id == "cx-root")) | last | [.cost_usd, .cost_by_model] | tostring')" '[null,null]'
}

@test "a codex price entry missing a rate, a bad price file and a multi-model rollout cost nothing and drop no row" {
  cx_rollouts
  cx_prices
  queue_stub
  cx_cost() { cat "$SO_OUT"/proj/*.jsonl | jq -rs 'map(select(.session_id == "cx-root")) | last | [.cost_usd, .cost_src] | tostring'; }
  run "$SUBJECT" run --all
  assert_success
  assert_equal "$(cx_cost)" '[0.0011,"price"]'
  jq 'del(.harnesses.codex.prices["gpt-6-luna"].cached_input)' "$SO_HARNESSES" > "$SANDBOX/h2.json" && mv "$SANDBOX/h2.json" "$SO_HARNESSES"
  run "$SUBJECT" run --all
  assert_success
  assert_equal "$(cx_cost)" '[null,null]'
  printf '{not json\n' > "$SO_HARNESSES"
  run "$SUBJECT" run --all
  assert_success
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs '[.[].session_id | select(startswith("cx-"))] | unique | join(" ")')" cx-root
  assert_equal "$(cx_cost)" '[null,null]'
  cx_prices
  jq -c 'select(.type == "turn_context") |= (.payload.model = "gpt-6-luna")' "$SO_CODEX_SESSIONS"/2026/10/19/rollout-*-cx-root.jsonl > "$SANDBOX/r.jsonl"
  jq -cn --arg t "$(jq -r '.timestamp' "$SANDBOX/r.jsonl" | head -1)" '{timestamp: $t, type: "turn_context", payload: {model: "gpt-6.1-sol"}}' >> "$SANDBOX/r.jsonl"
  mv "$SANDBOX/r.jsonl" "$SO_CODEX_SESSIONS"/2026/10/19/rollout-2026-10-19T00-00-00-cx-root.jsonl
  run "$SUBJECT" run --all
  assert_success
  assert_equal "$(cx_cost)" '[null,null]'
}

@test "two sessions with no transcript side by side still let every PR get its state" {
  cx_rollouts
  jq -cn --arg t0 "$(date -u -d "@$STOP" +%Y-%m-%dT%H:%M:%S.000Z)" '
    {timestamp: $t0, type: "session_meta", payload: {id: "cx-two", cwd: "/w/proj", source: "exec"}}
  ' > "$SO_CODEX_SESSIONS/2026/10/19/rollout-2026-10-19T00-03-00-cx-two.jsonl"
  run "$SUBJECT" run
  assert_success
  refute_output --partial 'parse error'
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs 'map(select(.session_id == "cx-root")) | last | .prs[0] | "\(.number) \(.state)"')" '12 MERGED'
}

@test "an unreadable codex rollout costs its own line only, and the rest still write" {
  cx_rollouts
  printf '{not json\n' > "$SO_CODEX_SESSIONS/2026/10/19/rollout-2026-10-19T00-02-00-bad.jsonl"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(cat "$SO_OUT"/proj/*.jsonl | jq -rs '[.[].session_id | select(startswith("cx-"))] | join(" ")')" cx-root
}

# gw_ready -- a harness map, a reader key and a gateway serving $SANDBOX/gw.json for any tag.
gw_ready() {
  queue_stub
  printf 'sk-read\n' > "$SANDBOX/reader.key"
  export SO_HARNESSES="$SANDBOX/harnesses.json" SO_CURL=curl-gw
  jq -n --arg k "$SANDBOX/reader.key" '{gateway: {url: "https://gw.test", reader_key_file: $k}}' > "$SO_HARNESSES"
  printf '#!/usr/bin/env bash\ncat > "%s/gw.stdin"; echo "$*" >> "%s/gw.log"\ncat "%s/gw.json"\n' "$SANDBOX" "$SANDBOX" "$SANDBOX" > "$SANDBOX/bin/curl-gw"
  chmod +x "$SANDBOX/bin/curl-gw"
  echo '{"metadata":{"total_spend":3.14159,"total_api_requests":12}}' > "$SANDBOX/gw.json"
  {
    jq -cn '{slug: "oc", agent: "opencode", started: "2026-10-18T23:30:00Z", sessions: "sess-a"}'
    jq -cn '{slug: "plain", agent: "claude", started: "2026-10-18T23:30:00Z", sessions: "sess-b"}'
    jq -cn '{slug: "queued", agent: "opencode"}'
  } > "$SANDBOX/items.jsonl"
}

@test "gateway spend lands on the item by its tag and UTC dates, beside cost_usd; the key stays off the command line" {
  gw_ready
  run "$SUBJECT" run
  assert_success
  grep -qx 'set oc gateway_cost_usd=3.1416' "$SANDBOX/sets.log" || fail "no gateway cost: $(cat "$SANDBOX/sets.log")"
  grep -q '^set oc cost_usd=' "$SANDBOX/sets.log" || fail "cost_usd did not write"
  ! grep -q 'plain gateway\|queued gateway' "$SANDBOX/sets.log" || fail "wrote a gateway cost on a claude or unstarted item"
  grep -q 'tags=queue:oc&start_date=2026-10-18&end_date=2026-10-20' "$SANDBOX/gw.log" || fail "wrong query: $(cat "$SANDBOX/gw.log")"
  ! grep -q sk-read "$SANDBOX/gw.log" || fail "key on the command line"
  grep -q 'Bearer sk-read' "$SANDBOX/gw.stdin" || fail "key not handed over"
}

@test "gateway cost does not wait on a new session: the NOOP path writes it too" {
  gw_ready
  "$SUBJECT" run >/dev/null
  : > "$SANDBOX/sets.log"
  echo '{"metadata":{"total_spend":4,"total_api_requests":13}}' > "$SANDBOX/gw.json"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(outcome)" NOOP
  assert_equal "$(cat "$SANDBOX/sets.log")" 'set oc gateway_cost_usd=4'
}

@test "a failed gateway read leaves the field unset, never 0, and cost_usd still writes; so does a tag with no requests" {
  gw_ready
  printf '#!/usr/bin/env bash\nexit 22\n' > "$SANDBOX/bin/curl-gw"
  run "$SUBJECT" run
  assert_success
  ! grep -q gateway_cost_usd "$SANDBOX/sets.log" || fail "a failed read wrote a cost"
  grep -q '^set oc cost_usd=' "$SANDBOX/sets.log" || fail "cost_usd did not write"
  assert_equal "$(outcome)" WORKED
  gw_ready
  : > "$SANDBOX/sets.log"
  echo '{"metadata":{"total_spend":0,"total_api_requests":0}}' > "$SANDBOX/gw.json"
  SO_NOW=$((SO_NOW + 60)) run "$SUBJECT" run
  assert_success
  ! grep -q gateway_cost_usd "$SANDBOX/sets.log" || fail "a tag with no requests wrote \$0"
}

# rework_repo [fix|move] - a clone of o/r whose origin cannot be reached (GIT_SSH_COMMAND=false), so the
# fetch fails and the refs as they stand are read. "feat: a (#10)" lands at PR 10's merge time;
# with "fix", a fix 11h later rewrites its line and names #10; with "move", a fix naming #10 only
# renames the file; with "lock", a fix naming #10 only regenerates web/pnpm-lock.yaml and Cargo.lock
# the feat also wrote; without either, a feat rewrites it.
rework_repo() {
  R="$SANDBOX/r"; export GIT_SSH_COMMAND=false
  git init -q -b main "$R"; git -C "$R" remote add origin git@github.com:o/r.git
  c() { GIT_AUTHOR_DATE="@$1 +0000" GIT_COMMITTER_DATE="@$1 +0000" git -C "$R" -c user.name=t -c user.email=t@t commit -qam "$2"; }
  printf 'one\n' > "$R/a.sh"; mkdir "$R/web"; printf 'one\n' > "$R/web/pnpm-lock.yaml"; printf 'one\n' > "$R/Cargo.lock"
  git -C "$R" add a.sh web/pnpm-lock.yaml Cargo.lock; c 1792371600 "feat: a (#10)"
  FEAT=$(git -C "$R" rev-parse HEAD)
  case "${1:-}" in
    fix) printf 'two\n' > "$R/a.sh"; c 1792411200 "fix: a again, after #10 (#13)" ;;
    lock) printf 'two\n' > "$R/web/pnpm-lock.yaml"; printf 'two\n' > "$R/Cargo.lock"; c 1792411200 "fix: bump deps, after #10 (#13)" ;;
    move) git -C "$R" mv a.sh b.sh; c 1792411200 "fix: move a.sh to b.sh, after #10 (#13)" ;;
    *) printf 'two\n' > "$R/a.sh"; c 1792411200 "feat: a grows (#13)" ;;
  esac
  git -C "$R" update-ref refs/remotes/origin/main HEAD
  jq -cn --arg d "$R" '{paths: {($d): "proj"}}' > "$SANDBOX/map.json"; export SO_PROJECT_MAP="$SANDBOX/map.json"
  jq --arg o "$FEAT" 'map(if .number == 10 then . + {mergeCommit: {oid: $o}} else . end)' "$GH_FIXTURE/prs.o-r" > "$SANDBOX/prs" &&
    mv "$SANDBOX/prs" "$GH_FIXTURE/prs.o-r"
}

@test "rework: a fix that rewrites a merged PR's lines and names it counts candidate and verified; a fetch that fails is reported" {
  rework_repo fix
  run "$SUBJECT" run
  assert_success
  assert_output --partial "rework: o/r not fetched"
  assert_equal "$(field a '.rework | tojson')" '{"measured":1,"candidate_7d":1,"verified_30d":1}'
  assert_equal "$(field a '.prs[0].rework | {seen_days, candidate, verified, n: (.fixes | length), days: .fixes[0].days, named: .fixes[0].named} | tojson')" \
    '{"seen_days":0,"candidate":true,"verified":true,"n":1,"days":0.5,"named":true}'
  assert_equal "$(field b .rework)" null   # PR 11 has no merge commit to read
  run "$SUBJECT" card sess-a
  assert_output --partial "rework 1 candidate, 1 verified of 1"
}

@test "rework negative control: a repo with no fix commits scores 0; a project map with no clone leaves it unmeasured" {
  rework_repo
  "$SUBJECT" run
  assert_equal "$(field a '.rework | tojson')" '{"measured":1,"candidate_7d":0,"verified_30d":0}'
  rm -rf "$SO_OUT"; printf '{}' > "$SO_PROJECT_MAP"
  "$SUBJECT" run
  assert_equal "$(field a .rework)" null
}

@test "rework: a session with a merged PR is observed once more at 30d, and not after its band" {
  rework_repo fix
  SO_NOW=$((STOP + 8 * 86400)) "$SUBJECT" run
  run env SO_NOW=$((STOP + 31 * 86400)) "$SUBJECT" run
  assert_output --partial "observed 2 session(s)"   # A and B merged; C and D did not
  assert_equal "$(field a .rework_settled)" true
  assert_equal "$(field c .rework_settled)" false
  # B's PR has no merge commit to measure, so B is not settled and is read again the next night
  assert_equal "$(field b .rework_settled)" false
  run env SO_NOW=$((STOP + 32 * 86400)) "$SUBJECT" run
  assert_output --partial "observed 1 session(s)"
  # past 30d + the 7d band, a session never seen settled is not reprocessed
  rm -rf "$SO_OUT"
  SO_NOW=$((STOP + 8 * 86400)) "$SUBJECT" run
  run env SO_NOW=$((STOP + 40 * 86400)) "$SUBJECT" run
  refute_output --partial "observed 2"
}

@test "rework DIR: the repo-wide count, and --sample prints the verified pair" {
  rework_repo fix
  # a later commit, so the feat is 7d older than the newest one and joins the candidate base
  printf 'x\n' > "$R/b.sh"; git -C "$R" add b.sh; c $((STOP + 10 * 86400)) "chore: later"
  git -C "$R" update-ref refs/remotes/origin/main HEAD
  run "$SUBJECT" rework "$R" --days 30 --until @$((STOP + 20 * 86400)) --sample 5
  assert_success
  assert_line --partial "3 commits over 30 days"
  assert_line --partial "candidate: 1 of 1 non-fix commits older than 7d"
  assert_line --partial "verified:  0 of 0 non-fix commits older than 30d"
  assert_line --partial "${FEAT:0:10} feat: a (#10) <- "
  run "$SUBJECT" rework "$R" --days 0
  assert_failure 2
  run timeout 10 "$SUBJECT" rework "$R" --days
  assert_failure 2
}

@test "rework: a fix that only moves a file rewrites no line, so the change is no candidate" {
  rework_repo move
  "$SUBJECT" run
  assert_equal "$(field a '.rework | tojson')" '{"measured":1,"candidate_7d":0,"verified_30d":0}'
}

@test "rework: a fix that only regenerates a lockfile rewrites no code line, so the change is no candidate" {
  rework_repo lock
  "$SUBJECT" run
  assert_equal "$(field a '.rework | tojson')" '{"measured":1,"candidate_7d":0,"verified_30d":0}'
}

# lessons: one project, 3-day windows, now 2026-10-20 UTC. s1 and s2 stop before the 10-10 lessons,
# s3 and s4 after them, s5 before the 10-18 one; s7's transcript is pruned, so it is not counted,
# and s6 is another project's. Project tiny has one session each side, a hit then none: held on
# the ratio, but MIN_SESSIONS is 2 here, so thin. The transcript path is the registry's: an outcome
# row keeps only a boolean, which must not be read as a path.
lessons_fixture() {
  export TZ=UTC SO_OUT="$SANDBOX/lo" SO_LESSONS_DIR="$SANDBOX/lessons" SO_SESSIONS="$SANDBOX/reg" SO_LESSON_MIN_SESSIONS=2
  mkdir -p "$SO_OUT/proj" "$SO_LESSONS_DIR" "$TR/l" "$SO_SESSIONS/proj" "$SO_SESSIONS/other" "$SO_SESSIONS/tiny"
  bash_line() { jq -cn --arg c "$1" '{type: "assistant", message: {content: [{type: "tool_use", id: "x", name: "Bash", input: {command: $c}}]}}'; }
  { bash_line 'killall node'; bash_line 'cd x && chmod -R 777 y'; } > "$TR/l/s1.jsonl"
  bash_line 'ls' > "$TR/l/s2.jsonl"
  bash_line 'chmod -R 777 z' > "$TR/l/s3.jsonl"
  bash_line 'grep killall notes.md' > "$TR/l/s4.jsonl"
  bash_line 'docker system prune -af' > "$TR/l/s5.jsonl"
  bash_line 'git push --tags' > "$TR/l/t1.jsonl"
  bash_line 'ls' > "$TR/l/t2.jsonl"
  cp "$TR/l/s1.jsonl" "$TR/l/s6.jsonl"
  local s day proj
  for s in s1:2026-10-08 s2:2026-10-09 s3:2026-10-12 s4:2026-10-13 s5:2026-10-16 s7:2026-10-12 s6:2026-10-08 t1:2026-10-08 t2:2026-10-12; do
    day=$(date -d "${s#*:}T12:00:00Z" +%s)
    case "${s%%:*}" in s6) proj=other ;; t*) proj=tiny ;; *) proj=proj ;; esac
    # an older registry row first: the newest row per session is the one read
    jq -cn --arg id "${s%%:*}" --argjson at "$((day - 30 * 86400))" --arg p "$proj" '{session_id: $id, project: $p, updated: $at}' >> "$SO_SESSIONS/$proj/sessions.jsonl"
    jq -cn --arg id "${s%%:*}" --argjson at "$day" --arg p "$proj" --arg tr "$TR/l/${s%%:*}.jsonl" \
      '{session_id: $id, project: $p, updated: $at, transcript: $tr}' >> "$SO_SESSIONS/$proj/sessions.jsonl"
    jq -cn --arg id "${s%%:*}" --argjson at "$day" --arg p "$proj" \
      '{session_id: $id, project: $p, updated: ($at | todate), updated_epoch: $at, observed: $at, transcript: true}' >> "$SO_OUT/proj/2026-10.jsonl"
  done
  cat > "$SO_LESSONS_DIR/proj.md" <<'L'
- **Never killall node; name the pid.** (2026-10-10, dream sweep) <!-- sig:2026-10-10 (^|[;&|]\s*)killall\s -->
- **chmod 777 opens the key dir.** <!-- sig:2026-10-10 (^|[;&|]\s*)chmod\s+-R\s+777\b -->
- **Never rm -rf a mount.** <!-- sig:2026-10-10 (^|[;&|]\s*)rm\s+-rf\s+/mnt -->
- **docker prune takes the cache.** <!-- sig:2026-10-18 (^|[;&|]\s*)docker\s+system\s+prune -->
- A note with no sig (2026-10-11, dream sweep)
L
  printf '%s\n' '- **Push tags one by one.** <!-- sig:2026-10-10 (^|[;&|]\s*)git\s+push\s+--tags -->' > "$SO_LESSONS_DIR/tiny.md"
}

@test "lessons: held, recurring, no-baseline, thin and early from the windows before and after; whole windows only are cached" {
  lessons_fixture
  run "$SUBJECT" lessons --days 3 --json
  assert_success
  run jq -c '[.lessons[] | [.claim[0:12], .verdict, .before.hits, .before.sessions, .after.hits, .after.sessions]], [.held, .recurring, .no_baseline, .thin, .early, .dream_lessons, .dream_with_sig]' <<<"$output"
  assert_line '[["chmod 777 op","recurring",1,2,1,2],["docker prune","early",1,1,null,null],["Push tags on","thin",1,1,0,1],["Never killal","held",1,2,0,2],["Never rm -rf","no-baseline",0,2,0,2]]'
  assert_line '[1,1,1,1,1,2,1]'
  # the after window of the 10-18 lesson is not whole, so it is not cached; the other nine are
  assert_equal "$(wc -l < "$SO_OUT/lesson-effect.jsonl")" 9
  run "$SUBJECT" lessons --days 3
  assert_line --partial '| held | proj | 2026-10-10 | 1/2 50% | 0/2 0% | Never killall node'
  assert_line '1 held, 1 recurring, 1 no-baseline, 1 thin, 1 early (3d windows); 1 of 2 dream-sweep lessons carry a sig'
}

@test "lessons: a cached window is not scanned again; --cached reads only the cache; a bad arg is usage" {
  lessons_fixture
  run "$SUBJECT" lessons --cached --days 3 --json
  assert_success
  assert_equal "$(jq -c '[.held, .recurring, .early]' <<<"$output")" '[0,0,5]'
  "$SUBJECT" lessons --days 3 >/dev/null
  rm "$TR/l/s3.jsonl"   # the chmod recurrence: gone from disk, still in the cache
  run "$SUBJECT" lessons --days 3 --json
  assert_equal "$(jq -c '[.held, .recurring]' <<<"$output")" '[1,1]'
  assert_equal "$(wc -l < "$SO_OUT/lesson-effect.jsonl")" 9
  run "$SUBJECT" lessons --days 0
  assert_failure 2
}

# add_prs ARRAY [JQ_ARG...] - append the PRs in jq ARRAY to the o/r gh fixture.
add_prs() { local f="$1"; shift; jq "$@" ". + $f" "$GH_FIXTURE/prs.o-r" > "$SANDBOX/prs" && mv "$SANDBOX/prs" "$GH_FIXTURE/prs.o-r"; }

# link_fixture - PR bodies that name claude.ai/code session links, and a clone of o/r whose merge
# commits change: #20 apps/app1 (link of A's transcript), #21 apps/app1 and apps/app2 (link of A's
# subagent), #22 infra/flux/apps/prod/app2 and docs (a link no transcript recorded; C only quotes it
# in a string), #23 the same shape merged 80 days back (outside the band). app1 and app2 are the
# repo's apps in the project map, credited by the real `agent-queue credit-of`.
link_fixture() {
  R="$SANDBOX/r"; export GIT_SSH_COMMAND=false
  git init -q -b main "$R"; git -C "$R" remote add origin git@github.com:o/r.git
  c() { mkdir -p "$R/$(dirname "$2")"; echo "$1" > "$R/$2"; [ -z "${3:-}" ] || { mkdir -p "$R/$(dirname "$3")"; echo "$1" > "$R/$3"; }
        git -C "$R" add -A; git -C "$R" -c user.name=t -c user.email=t@t commit -qm "$1"; git -C "$R" rev-parse HEAD; }
  c init README >/dev/null
  O20=$(c "feat: one (#20)" apps/app1/x); O21=$(c "feat: both (#21)" apps/app1/y apps/app2/z)
  O22=$(c "chore: infra (#22)" infra/flux/apps/prod/app2/y docs/z); O23=$(c "chore: old (#23)" infra/flux/apps/prod/app2/w)
  git -C "$R" update-ref refs/remotes/origin/main HEAD
  jq -cn --arg d "$R" '{paths: {($d): "proj"}, trackers: {_comment: "a string value",
      app1: {repo: "proj", path: "apps/app1"}, app2: {repo: "proj", path: "apps/app2/"}}}' > "$SANDBOX/map.json"
  export SO_PROJECT_MAP="$SANDBOX/map.json" SO_PROJECT_LIB="$REPO_ROOT/.config/shared-hooks/project-name.sh"
  export SO_TRANSCRIPT_ROOTS="$TR" SO_QUEUE=queue-credit
  printf '#!/usr/bin/env bash\n[ "$1" = credit-of ] || exit 1\nexec %q "$@"\n' "$REPO_ROOT/.local/bin/agent-queue" > "$SANDBOX/bin/queue-credit"
  chmod +x "$SANDBOX/bin/queue-credit"
  link() { printf '{"type":"attachment","attachment":{"type":"remote_session_change","url":"https://claude.ai/code/%s","pr":"https://claude.ai/code/%s"}}\n' "$1" "$1"; }
  link session_AAA >> "$TR/a.jsonl"
  mkdir -p "$TR/a/subagents"; link session_SUB > "$TR/a/subagents/agent-1.jsonl"
  printf '%s\n' '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"q","content":"{\"type\":\"remote_session_change\",\"url\":\"https://claude.ai/code/session_CLOUD\"}"}]}}' >> "$TR/c.jsonl"
  add_prs '[
      {number: 20, state: "MERGED", title: "feat: one", mergedAt: "2026-10-19T03:00:00Z", mergeCommit: {oid: $a}, body: "x\n\nhttps://claude.ai/code/session_AAA"},
      {number: 21, state: "MERGED", title: "feat: both", mergedAt: "2026-10-19T04:00:00Z", mergeCommit: {oid: $b}, body: "https://claude.ai/code/session_SUB"},
      {number: 22, state: "MERGED", title: "chore: infra", mergedAt: "2026-10-19T05:00:00Z", mergeCommit: {oid: $c}, body: "https://claude.ai/code/session_CLOUD"},
      {number: 24, state: "OPEN", title: "chore: more infra", mergedAt: null, body: "https://claude.ai/code/session_CLOUD"},
      {number: 23, state: "MERGED", title: "chore: old", mergedAt: "2026-07-31T05:00:00Z", mergeCommit: {oid: $d}, body: "https://claude.ai/code/session_OLD"}]' \
    --arg a "$O20" --arg b "$O21" --arg c "$O22" --arg d "$O23"
}

@test "links: a PR whose body names the session's link, or its subagent's, is its PR, attributed by changed path" {
  link_fixture
  run "$SUBJECT" run
  assert_success
  assert_equal "$(field a '[.prs[] | "\(.number):\(.project)"] | join(",")')" "10:null,20:app1,21:proj"
  assert_equal "$(field a .prs_merged)" 3
  assert_equal "$(field a '.project + " " + (.projects | join(","))')" "proj app1,proj"
  assert_equal "$(field c '.prs | length')" 0   # a link quoted in a string is not C's
  # worst --project reaches a session of another project through its PRs: B (a revert, so it has
  # friction) ran in proj and its linked #25 changed app1; C has friction and no app1 PR.
  link session_BBB >> "$TR/b.jsonl"
  add_prs '[{number: 25, state: "MERGED", title: "feat: b app1", mergedAt: "2026-10-19T06:00:00Z", mergeCommit: {oid: $o}, body: "https://claude.ai/code/session_BBB"}]' --arg o "$O20"
  SO_NOW=$((SO_NOW + 60)) "$SUBJECT" run --all
  run "$SUBJECT" worst --project app1 --days 30
  assert_output --partial '`sess-b`'
  refute_output --partial '`sess-c`'
  run "$SUBJECT" worst --project proj --days 30
  assert_output --partial '`sess-c`'
}

@test "links: a cloud session split evenly between projects goes to the one with more PRs overall" {
  link_fixture
  jq '.trackers.zz = {repo: "proj", path: "zz"}' "$SANDBOX/map.json" > "$SANDBOX/m" && mv "$SANDBOX/m" "$SANDBOX/map.json"
  O26=$(c "feat: zz (#26)" zz/notes); O27=$(c "docs: notes (#27)" docs/notes)   # #27 is under no app: proj
  add_prs '[{number: 26, state: "MERGED", title: "feat: zz", mergedAt: "2026-10-19T07:00:00Z", mergeCommit: {oid: $a}, body: "https://claude.ai/code/session_CLOUD"},
            {number: 27, state: "MERGED", title: "docs: notes", mergedAt: "2026-10-19T08:00:00Z", mergeCommit: {oid: $b}, body: "https://claude.ai/code/session_CLOUD"}]' \
    --arg a "$O26" --arg b "$O27"
  run "$SUBJECT" run
  assert_success
  # one merged PR each for app2, zz and proj; the open #24 counts for proj, so proj wins over the
  # alphabetically last zz
  assert_equal "$(jq -r 'select(.harness == "claude-cloud") | .project + " " + (.projects | join(","))' "$SO_OUT"/proj/2026-10.jsonl)" "proj app2,proj,zz"
}

@test "links: a link no transcript recorded is a cloud session's line, under the app its PRs changed; an old one gets none" {
  link_fixture
  run "$SUBJECT" run
  assert_success
  assert_equal "$(jq -r '[.session_id, .project, .harness, .prs_merged, .prs_open, (.projects | join(","))] | join(" ")' "$SO_OUT"/app2/2026-10.jsonl)" \
    "session_CLOUD app2 claude-cloud 1 1 app2"
  assert_equal "$(jq -r '[.prs[] | "\(.number):\(.project)"] | join(",")' "$SO_OUT"/app2/2026-10.jsonl)" "22:app2,24:null"
  ! grep -rq session_OLD "$SO_OUT" || fail "a link merged outside the band got a line"
  SO_NOW=$((SO_NOW + 60)) run "$SUBJECT" run
  assert_equal "$(cat "$SO_OUT"/app2/*.jsonl | wc -l)" 1   # seen, nothing changed: not observed again
  SO_NOW=$((SO_NOW + 7 * 86400)) run "$SUBJECT" run
  assert_equal "$(jq -s 'last | .final' "$SO_OUT"/app2/2026-10.jsonl)" true
}

@test "links: a clone repo no due session names that cannot be listed is skipped and reported" {
  link_fixture
  X="$SANDBOX/x"; git init -q -b main "$X"; git -C "$X" remote add origin git@github.com:o/x.git
  jq --arg d "$X" '.paths[$d] = "xproj"' "$SANDBOX/map.json" > "$SANDBOX/m" && mv "$SANDBOX/m" "$SANDBOX/map.json"
  touch "$GH_FIXTURE/prs.o-x.fail"
  run "$SUBJECT" run
  assert_success
  assert_output --partial "1 clone repo(s) unlisted, last o/x"
  assert_equal "$(field a '[.prs[].number] | join(",")')" "10,20,21"
}

@test "links: an unreadable transcript makes no cloud line, since a link in it would read as one" {
  link_fixture
  link session_CLOUD > "$TR/locked.jsonl"; chmod 000 "$TR/locked.jsonl"
  run "$SUBJECT" run
  chmod 644 "$TR/locked.jsonl"
  assert_success
  [ ! -d "$SO_OUT/app2" ] || fail "a cloud line was made with a transcript unread"
  assert_output --partial "a transcript unreadable, cloud sessions unread"
}

@test "links: a transcript root holding no link at all is read, not unreadable" {
  link_fixture
  mkdir -p "$SANDBOX/nolinks"; echo '{}' > "$SANDBOX/nolinks/x.jsonl"
  SO_TRANSCRIPT_ROOTS="$SANDBOX/nolinks" run "$SUBJECT" run
  assert_success
  refute_output --partial "cloud sessions unread"
  [ -d "$SO_OUT/app2" ] || fail "the cloud session got no line"
}

@test "links negative control: with no transcript root to read, no link becomes a cloud line, and the report says so" {
  link_fixture
  SO_TRANSCRIPT_ROOTS="$SANDBOX/none" run "$SUBJECT" run
  assert_success
  [ ! -d "$SO_OUT/app2" ] || fail "a cloud line was made without knowing the local links"
  assert_equal "$(field a '[.prs[].number] | join(",")')" "10,20,21"   # the due session's own links still join
  assert_output --partial "no transcript root, cloud sessions unread"
}

@test "forgejo auth: a fleet worker's token file answers when rbw has no entry; with neither, rc 1 names the sources" {
  unset FORGEJO_TOKEN
  printf '#!/bin/sh\nexit 1\n' > "$SANDBOX/bin/rbw-none"; chmod +x "$SANDBOX/bin/rbw-none"
  mkdir -p "$HOME/.config/forgejo"; echo worker-tok > "$HOME/.config/forgejo/token"
  run bash -c '. "$SO_LIB_DIR/session-outcomes.sh"; SO_FORGEJO_HOSTS=git.example.test SO_RBW="$1"
    so_forgejo_auth git.example.test/o/r && printf "%s\n" "$SO_FORGEJO_TOKEN"' _ "$SANDBOX/bin/rbw-none"
  assert_success; assert_output worker-tok
  rm "$HOME/.config/forgejo/token"
  run bash -c '. "$SO_LIB_DIR/session-outcomes.sh"; SO_FORGEJO_HOSTS=git.example.test SO_RBW="$1"
    so_forgejo_auth git.example.test/o/r; echo "rc=$? $SO_FORGEJO_ERR"' _ "$SANDBOX/bin/rbw-none"
  assert_output --partial 'rc=1 no token: FORGEJO_TOKEN unset'
  assert_output --partial 'rbw forgejo_repo_admin unread, git.example.test/o/r unread'
}

@test "so_forgejo_git_env: a worker's git answers a listed Forgejo host with the bot token, and never stores it" {
  unset FORGEJO_TOKEN GIT_CONFIG_COUNT
  # The global store a worker's ~/.gitconfig names: it must neither answer nor save the token.
  printf '[credential]\n\thelper = store --file %s\n' "$SANDBOX/creds" > "$SANDBOX/gitconfig"
  export GIT_CONFIG_GLOBAL="$SANDBOX/gitconfig" GIT_CONFIG_NOSYSTEM=1 GIT_TERMINAL_PROMPT=0
  fill() { printf 'protocol=https\nhost=%s\n\n' "$1" | git credential fill 2>/dev/null; }
  # NEGATIVE CONTROL: no token file, so nothing is set and the workstation's own helpers stay.
  run bash -c '. "$SO_LIB_DIR/session-outcomes.sh"; SO_FORGEJO_HOSTS=git.example.test so_forgejo_git_env; echo "n=${GIT_CONFIG_COUNT:-unset}"'
  assert_output n=unset
  mkdir -p "$HOME/.config/forgejo"; echo worker-tok > "$HOME/.config/forgejo/token"
  export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=user.name GIT_CONFIG_VALUE_0=kept
  . "$SO_LIB_DIR/session-outcomes.sh"
  SO_FORGEJO_HOSTS=git.example.test so_forgejo_git_env
  run fill git.example.test
  assert_success
  assert_line password=worker-tok
  run fill other.example.test # a host not listed never gets it
  assert_failure
  printf 'protocol=https\nhost=git.example.test\nusername=token\npassword=worker-tok\n\n' | git credential approve
  [ ! -e "$SANDBOX/creds" ] || fail "the token was saved to the store"
  assert_equal "$(git config user.name)" kept
}

@test "pruned transcript writes prs null and prs_merged null, not [] and 0; queue landed PR still counts" {
  jq -cn --arg t "$TR/missing.jsonl" --argjson u "$STOP" \
    '{session_id: "sess-p1", project: "proj", transcript: $t, title: "pruned 1", updated: $u, edits: 1, cost_usd: 1, tokens: {total: 100}}' \
    >> "$SO_SESSIONS/proj/sessions.jsonl"
  jq -cn --arg t "$TR/missing2.jsonl" --argjson u "$STOP" \
    '{session_id: "sess-p2", project: "proj", transcript: $t, title: "pruned 2", updated: $u, edits: 1, cost_usd: 1, tokens: {total: 100}}' \
    >> "$SO_SESSIONS/proj/sessions.jsonl"
  cat > "$SANDBOX/bin/queue-stub" <<'STUB'
#!/usr/bin/env bash
[ "$1" = list ] || exit 2
echo '{"slug":"q-p2","project":"proj","agent":"claude","pr":"o/r#10","sessions":"sess-p2","landed_by":"sess-p2=o/r#10"}'
STUB
  chmod +x "$SANDBOX/bin/queue-stub"
  export SO_QUEUE=queue-stub
  run "$SUBJECT" run
  assert_success
  assert_equal "$(field p1 '[.transcript, .prs, .prs_merged, .prs_open, .prs_closed_unmerged, .reverted_7d] | tojson')" '[false,null,null,null,null,null]'
  assert_equal "$(field p2 '[.transcript, (.prs | length), .prs_merged] | tojson')" '[false,1,1]'
  run "$SUBJECT" card sess-p1
  assert_success
  assert_output --partial 'PRs unknown'
  assert_output --partial 'unknown (no transcript)'
}

@test "langfuse: pruned transcript skips null PR scores and deletes stale score ids; 404 is absent, 500 holds the mark" {
  lf_setup
  cat > "$SANDBOX/bin/curl-lf-del" <<'STUB'
#!/usr/bin/env bash
cat > /dev/null
out="" body="" method="POST" url=""
while [ $# -gt 0 ]; do
  case "$1" in
    -o) out="$2"; shift ;;
    -X) method="$2"; shift ;;
    --data-binary) body="${2#@}"; shift ;;
    http://*) url="$1" ;;
  esac
  shift
done
if [ "$method" = DELETE ]; then
  printf '%s\n' "$url" >> "$BATS_TEST_TMPDIR/lf.deleted"
  printf '' > "$out"
  printf '%s' "${LF_DEL_CODE:-204}"
  exit 0
fi
cat "$body" >> "$BATS_TEST_TMPDIR/lf.posted"; echo >> "$BATS_TEST_TMPDIR/lf.posted"
printf '{"successes":[],"errors":[]}' > "$out"
printf '%s' "${LF_CODE:-207}"
STUB
  chmod +x "$SANDBOX/bin/curl-lf-del"
  export SO_CURL=curl-lf-del
  jq -cn --arg t "$TR/missing.jsonl" --argjson u "$STOP" \
    '{session_id: "sess-p1", project: "proj", transcript: $t, title: "pruned", updated: $u, edits: 1, cost_usd: 1, tokens: {total: 100}}' \
    >> "$SO_SESSIONS/proj/sessions.jsonl"
  run "$SUBJECT" run
  assert_success
  assert_equal "$(posted | jq -r 'select(.body.sessionId == "sess-p1") | .body.name' | grep -c -E '^(prs_merged|prs_closed_unmerged|reverted_7d)$')" 0
  assert_equal "$(sort "$BATS_TEST_TMPDIR/lf.deleted")" "$(printf '%s\n' \
    'http://langfuse.test/api/public/scores/so:sess-p1:prs_closed_unmerged' \
    'http://langfuse.test/api/public/scores/so:sess-p1:prs_merged' \
    'http://langfuse.test/api/public/scores/so:sess-p1:reverted_7d')"
  report | grep -q '3 deleted'
  [ -n "$(mark)" ]
  # 202 is Langfuse's real answer ("Score deletion queued successfully"), a deletion like 204 (ar-4283)
  : > "$BATS_TEST_TMPDIR/lf.deleted"
  LF_DEL_CODE=202 run "$SUBJECT" langfuse --all
  assert_success
  assert_output --partial '3 deleted'
  refute_output --partial 'FAILED'
  # 404 is treated as already absent
  : > "$BATS_TEST_TMPDIR/lf.deleted"
  LF_DEL_CODE=404 run "$SUBJECT" langfuse --all
  assert_success
  refute_output --partial 'deleted'
  # 500 on delete fails and does not advance the mark
  rm -f "$AGENTCTL_STATE_DIR/session-outcomes/langfuse-mark"
  LF_DEL_CODE=500 run "$SUBJECT" langfuse
  assert_success
  assert_output --partial 'langfuse: FAILED (HTTP 500)'
  [ -z "$(mark)" ]
}
