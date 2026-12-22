# shellcheck shell=bash
# agentctl-session-outcomes + session-outcomes.sh: the measured quality signal dream
# ranks sessions by, in place of eval scores that read 10/10 89% of the time.
#
# Fixture: three registry sessions in one project. A opened PR #10 (merged, kept) and
# closed a board row with --proof. B opened #11, which #12 reverted a day later. C hit an
# API error, was interrupted, had a tool call rejected, and wrote a lesson. D is a headless
# runner (entrypoint sdk-cli) that wrote a lesson. The shared schedules-sync stub (ss_script) serves
# the PR store from canned `gh pr list`-shaped JSON (`$GH_FIXTURE/prs.<owner>-<repo>`) turned into
# store rows by the real pr_row; nothing here reaches the network.
# One file of the setup and fixtures every tests/unit/session_outcomes/*.bats file loads; the old tests/unit/session_outcomes.bats is split by concern so CI shards can spread it.

bats_require_minimum_version 1.5.0

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/sandbox'
  sandbox_init basic

  SUBJECT="$REPO_ROOT/.local/bin/agentctl-session-outcomes"
  export SO_LIB_DIR="$REPO_ROOT/.local/lib"
  export TIME_USE_CONF="$REPO_ROOT/.config/agent-panel/time-use.conf"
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
sys.path.insert(0, sys.argv[1])
from schedules_sync.prs import pr_row
repo = sys.argv[2]
forge = "forgejo" if repo.count("/") == 2 else "github"
rows = [pr_row(forge, repo, {"number": p["number"], "state": "open" if p["state"] == "OPEN" else "closed",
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
gh2store "$REPO_ROOT/.local/src/schedules-sync" "\$2" < "\$f"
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
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"u2","name":"Bash","input":{"command":"notes ptask proj --owner agent done \"feat a\" --proof pr:10"}}]}}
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
    # bounded: a test fixture value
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
  # bounded: a test fixture value
  jq -cn --arg t "$TR/e.jsonl" --argjson u "$STOP" \
    '{session_id: "sess-e", project: "proj", transcript: $t, title: "title e", updated: $u, edits: 1, cost_usd: 1, tokens: {total: 100}}' \
    >> "$SO_SESSIONS/proj/sessions.jsonl"
  cat > "$GH_FIXTURE/prs.git.example.test-o-audio" <<'EOF'
[{"number":12,"state":"MERGED","title":"docs: e","body":"","mergedAt":"2026-10-19T03:00:00Z","mergeCommit":{"oid":"587713a"}},
 {"number":7,"state":"CLOSED","title":"seven","body":"","mergedAt":null}]
EOF
}

# ── the work ledger: cost and time onto queue items ──────────────────────────
# queue_stub -- a queue that serves $SANDBOX/items.jsonl to `list` and logs every `set`.
queue_stub() {
  export SO_QUEUE=queue-stub
  printf '#!/usr/bin/env bash\ncase "$1" in list) cat "%s/items.jsonl" ;; set) echo "set ${*:2}" >> "%s/sets.log" ;; *) exit 9 ;; esac\n' \
    "$SANDBOX" "$SANDBOX" > "$SANDBOX/bin/queue-stub"
  chmod +x "$SANDBOX/bin/queue-stub"
}
