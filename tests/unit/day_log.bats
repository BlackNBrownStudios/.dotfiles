#!/usr/bin/env bats
# day-log: one record per local day of every merged PR, what is open, what waits on the
# human and the fleet's telemetry. The PR store (schedules-sync), fleet-bench, agent-usage, agent-hold, agent-queue and
# ci-failures are stubs; the notes history and the ci-cost clone are real git repositories.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  export TZ=America/Los_Angeles
  export DAYLOG_DIR="$HOME/.agent/daylog" DAYLOG_REFS_DIR="$HOME/refs"
  export DAYLOG_STATE="$SANDBOX/state.json" DAYLOG_WATCH_LOG="$SANDBOX/watch.log" DAYLOG_FRESH_S=0   # json and show gather, as a test changes inputs between calls
  export DAYLOG_GROUPS="$SANDBOX/groups" DAYLOG_OUTCOMES_DIR="$HOME/.agent/outcomes"
  export SCHEDULES_SYNC=ss-stub DAYLOG_AUTHOR=Kblack0610 DAYLOG_AUTHORS="$SANDBOX/authors" DAYLOG_BENCH_CMD=bench-stub DAYLOG_USAGE_CMD=usage-stub
  echo fleet-worker > "$SANDBOX/authors"
  export DAYLOG_HOLD_CMD=hold-stub DAYLOG_UNITY_CMD="echo 2" DAYLOG_NEEDS_CMD=needs-stub
  GHD="$SANDBOX/gh"; mkdir -p "$GHD"
  # ss-stub: the PR store, logging every call; `prs all --state merged` serves $GHD/merged and
  # --state open $GHD/open as store rows (author kblack0610 unless a row names one), unfiltered by
  # time, so the day's window is day-log's own. $GHD/fail fails every call; $GHD/stale names a
  # repo the store is stale for: rc 1, the rest still printed. `repos` serves $SANDBOX/ci-repos, the
  # CI repo list, unlogged.
  cat > "$SANDBOX/bin/ss-stub" <<EOF
#!/usr/bin/env bash
[ "\$1" = repos ] && exec cat "$SANDBOX/ci-repos"
echo "\$*" >> "$GHD/calls"
[ -e "$GHD/fail" ] && exit 1
case "\$*" in *"--state merged"*) f="$GHD/merged" st=MERGED ;; *"--state open"*) f="$GHD/open" st=OPEN ;; *) exit 2 ;; esac
jq -c --arg st "\$st" 'map({forge: (.forge // "github"), repo: (.repo // .repository.nameWithOwner // "o/\(.repository.name)"), number, title, url,
  author: (.author // "kblack0610"), state: \$st, merged_at: (if \$st == "MERGED" then .closedAt else null end),
  created_at: .createdAt, updated_at: .updatedAt, draft: (.isDraft // false), retires: (.retires // [])})' "\$f"
[ ! -e "$GHD/stale" ] || { echo "\$(cat "$GHD/stale"): PRs last synced 2026-10-28T09:00:00Z, older than 30m" >&2; exit 1; }
EOF
  cat > "$SANDBOX/bin/bench-stub" <<'EOF'
#!/usr/bin/env bash
case "$1" in
  headline) echo "bench 24h: 2 sessions, 3 phases ticked" ;;
  sessions) echo '{"session_id":"a","target":"lab/game-agent-3:1","plan":"glad-otter","phase":"2/4","working_h":1.5,"waiting_h":0.2,"prs_merged":2,"ci_reds":0,"cost_usd":4.5}' ;;
  flow) echo '{"ticked":5,"added":2,"removed":1,"started":3,"hours":24}' ;;
  gates) echo "$*" >> "${GATES_ARGS:-/dev/null}"; [ -z "$GATES_HANG" ] || exec sleep 30; exit "${GATES_RC:-0}" ;;
esac
EOF
  # usage-stub: `fleet-cost` logs its args to $SANDBOX/fleet-cost-args and serves $SANDBOX/fleet-cost,
  # failing like an unreadable fleet cost without it; rollup rows; `tokens line --date D` serves
  # $SANDBOX/tokens-D and `tokens json --date D` $SANDBOX/tokjson-D, failing like no snapshot without
  # it; `tokens snapshot` exits $SANDBOX/snap-rc, else 0
  cat > "$SANDBOX/bin/usage-stub" <<EOF
#!/usr/bin/env bash
[ "\$1" = fleet-cost ] && { echo "\$*" >> "$SANDBOX/fleet-cost-args"; exec cat "$SANDBOX/fleet-cost" 2>/dev/null; }
[ "\$1 \$2" = "tokens snapshot" ] && exit "\$(cat "$SANDBOX/snap-rc" 2>/dev/null || echo 0)"
[ "\$1 \$2" = "tokens json" ] && exec cat "$SANDBOX/tokjson-\$4" 2>/dev/null
[ "\$1" = tokens ] && exec cat "$SANDBOX/tokens-\$4" 2>/dev/null
printf "game\\t3\\t10\\t2000000\\t12.5\\t0\\n"
EOF
  fleet_cost 10 2.5 game:5:1000000 game:5:500000 game:2.5:500000
  printf '#!/usr/bin/env bash\nprintf "unity\\t2026-10-28T15:49:30-0700\\tshepherd\\thot\\n"\n' > "$SANDBOX/bin/hold-stub"
  local f; for f in headline working need_you stalled ready_to_close chat other; do echo 0 > "$SANDBOX/sessions.$f"; done
  for f in shipped checks; do echo 0 > "$SANDBOX/done.$f"; done
  # needs-stub: hub-figure. needs_question serves $SANDBOX/needq (0 when none), "?" and exit 1 when it holds "?";
  # sessions_<part> and done_<part> serve $SANDBOX/sessions.<part> and $SANDBOX/done.<part>, "?" and exit 1 when
  # the file is absent
  printf '#!/usr/bin/env bash\ncase "$1" in\n  needs_question) n=$(cat "%s" 2>/dev/null || echo 0); echo "$n"; [ "$n" = "?" ] && exit 1; exit 0 ;;\n  sessions_*|done_*) n=$(cat "%s/${1%%%%_*}.${1#*_}" 2>/dev/null) || { echo "?"; exit 1; }; echo "$n"; exit 0 ;;\n  *) exit 2 ;;\nesac\n' "$SANDBOX/needq" "$SANDBOX" > "$SANDBOX/bin/needs-stub"
  # queue-stub: agent-queue list serves $SANDBOX/items (the work ledger), stats serves $SANDBOX/queue and logs its args;
  # each fails while its file is missing
  export DAYLOG_QUEUE_CMD=queue-stub
  printf '#!/usr/bin/env bash\n[ "$1" = list ] && exec cat "%s"\necho "$*" >> "%s"\nexec cat "%s"\n' "$SANDBOX/items" "$SANDBOX/queue-args" "$SANDBOX/queue" > "$SANDBOX/bin/queue-stub"
  : > "$SANDBOX/items"
  echo '{"flow":{"2026-10-28":{"queued":4,"started":3,"done":2,"failed":1,"lead_minutes":{"n":2,"p50":30,"p90":50},"wait_minutes":{"n":1,"p50":10,"p90":10},"run_minutes":{"n":2,"p50":20,"p90":40}}}}' > "$SANDBOX/queue"
  # fleet-stub: fleet-sessions stages --json serves $SANDBOX/stages and logs its args
  export DAYLOG_FLEET_CMD=fleet-stub
  printf '#!/usr/bin/env bash\necho "$*" >> "%s"\nexec cat "%s"\n' "$SANDBOX/fleet-args" "$SANDBOX/stages" > "$SANDBOX/bin/fleet-stub"
  echo '{"stages":{"NEEDS":{"minutes":90},"NEEDS:ask":{"minutes":60}},"ci":{"rerun_after_red":2},"ended_no_pr":3,"prs":{"open_to_merged":{"p50":16}}}' > "$SANDBOX/stages"
  # cif-stub: ci-failures --json serves $SANDBOX/cif and exits $SANDBOX/cif-rc
  export DAYLOG_CI_FAILURES_CMD=cif-stub DAYLOG_CI_CACHE="$SANDBOX/ci-cache"
  printf '#!/usr/bin/env bash\necho "$*" >> "%s"\ncat "%s"\nexit "$(cat "%s" 2>/dev/null || echo 0)"\n' "$SANDBOX/cif-args" "$SANDBOX/cif" "$SANDBOX/cif-rc" > "$SANDBOX/bin/cif-stub"
  echo '{"runs":10,"red_runs":2,"pending_runs":1,"cancelled":0,"partial":false,"buckets":{"test":2},"by_workflow":{"Tests":[8,2],"Lint":[2,0]}}' > "$SANDBOX/cif"
  echo '[{"forge":"github","repo":"O/game","base":"trunk","host":null,"clone":null}]' > "$SANDBOX/ci-repos"
  # hub-stub: hub ci pass serves $SANDBOX/pass (with --branch B: $SANDBOX/pass-B), hub ci hosts
  # $SANDBOX/hosts, logs its args, and exits $SANDBOX/pass-rc (pass-B-rc, hosts-rc)
  export DAYLOG_HUB_CMD=hub-stub
  cat > "$SANDBOX/bin/hub-stub" <<EOF
#!/usr/bin/env bash
echo "\$*" >> "$SANDBOX/hub-args"
f="$SANDBOX/pass"
[ "\$2" = hosts ] && f="$SANDBOX/hosts"
[[ "\$*" =~ --branch\ ([^ ]+) ]] && f+="-\${BASH_REMATCH[1]}"
cat "\$f"
exit "\$(cat "\$f-rc" 2>/dev/null || echo 0)"
EOF
  echo '{"github:O/game":{"runs":9,"green":7,"pass":0.7778,"workflows":{"Tests":{"runs":8,"green":6,"pass":0.75},"Lint":{"runs":1,"green":1,"pass":1.0}}},"github:O/other":{"runs":1,"green":0,"pass":0.0,"workflows":{}}}' > "$SANDBOX/pass"
  echo '{"github:o/GAME":{"runs":4,"green":3,"pass":0.75,"workflows":{}}}' > "$SANDBOX/pass-trunk"
  echo '{"aws-burst-1-unity-pool":{"runs":50,"green":42,"pass":0.84},"mac-mini-mac":{"runs":3,"green":3,"pass":1.0}}' > "$SANDBOX/hosts"
  export DAYLOG_NOTES_DIR="$SANDBOX/notes"
  # notes board --weigh: the built notes when the notes CI job names one (NOTES_BIN), so the board
  # cases prove the real contract there; else notes-stub, the same JSON for the shapes these cases
  # write (`#pts/N`, else 1; a `dropped:` or `dup:` marker; a version note's rows are closed; a row
  # is the agent's by its `#owner/` tag, else by sitting on agent/README.md, a sheet from before the
  # one-sheet move, else the human's).
  if [ -n "${NOTES_BIN:-}" ]; then
    export DAYLOG_NOTES_CMD="$NOTES_BIN"
  else
    export DAYLOG_NOTES_CMD=notes-stub
    cat > "$SANDBOX/bin/notes-stub" <<'EOF'
#!/usr/bin/env python3
import json, re, sys
lines = [re.search(r"([^/:]+)(/agent)?/(README\.md|versions/[^/:]+\.md):(.*)$", e) for e in sys.stdin.read().splitlines()]
for m in lines:
    row = m and re.match(r"\s*- (\[(.)\] )?.*<!-- id:([a-z]{2,4}-\d+)", m[4])
    if not row or (m[3] == "README.md") != bool(row[1]):
        continue
    owner = re.search(r"#owner/(human|agent)", m[4])
    if (owner[1] if owner else "agent" if m[2] else "human") != "agent":
        continue
    pts = re.search(r"#pts/(\d+)", m[4])
    closed = m[3] != "README.md" or row[2] in "xX"
    state = "open" if not closed else "dropped" if re.search(r"dropped:|dup:", m[4]) else "done"
    print(json.dumps({"project": m[1], "id": row[3], "state": state, "weight": int(pts[1]) if pts else 1}))
EOF
  fi
  sheet_commit 2026-10-20T12:00:00Z '- [ ] seed <!-- id:sd-1 -->'
  chmod +x "$SANDBOX/bin/"*-stub
  cat > "$DAYLOG_GROUPS" <<'EOF'
# test groups
@game        Games
raiders,story   Raiders
ci           Tests and CI
EOF
  echo '[]' > "$GHD/merged"; echo '[]' > "$GHD/open"
  echo '{"sessions":[],"main":[],"asks":[]}' > "$DAYLOG_STATE"
  : > "$DAYLOG_WATCH_LOG"
  # The runner rollup's sources: runs.jsonl, calls.jsonl, the confs and judge-stub (judge-eval
  # --all --json serves $SANDBOX/judge, and fails while it is missing).
  export DAYLOG_RUNS="$SANDBOX/runs.jsonl" DAYLOG_CALLS="$SANDBOX/calls.jsonl" DAYLOG_AGENTS_DIR="$SANDBOX/agents"
  export DAYLOG_JUDGE_CMD=judge-stub
  printf '#!/usr/bin/env bash\nexec cat "%s"\n' "$SANDBOX/judge" > "$SANDBOX/bin/judge-stub"
  chmod +x "$SANDBOX/bin/judge-stub"
  SUBJECT="$REPO_ROOT/.local/bin/day-log"
  # 2026-10-28 16:00 PDT
  export DAYLOG_NOW=1793228400
}

# run_row <local time on 2026-10-27/28> <name> <outcome> [minutes long] [result]: one runs.jsonl line
run_row() {
  local s; s=$(date -d "$1" +%s)
  jq -cn --arg n "$2" --arg o "$3" --argjson s "$s" --argjson f "$((s + ${4:-5} * 60))" --arg r "${5:-success}" \
    '{name: $n, invocation: "i", started: $s, finished: $f, result: $r, exit: "0", outcome: $o, out: [0, 0], err: [0, 0]}' >> "$DAYLOG_RUNS"
}
# call_row <local time> <agent> <cost>: one calls.jsonl line
call_row() {
  jq -cn --arg at "$(date -d "$1" -Iseconds)" --arg a "$2" --argjson c "$3" '{id: "c", agent: $a, at: $at, exit: 0, cost_usd: $c}' >> "$DAYLOG_CALLS"
}
# night: the night before 2026-10-28, 20:00 to 07:00, with a pass a minute either side of it
night() {
  mkdir -p "$DAYLOG_AGENTS_DIR"
  printf 'EFFECT=acts\n' > "$DAYLOG_AGENTS_DIR/dream.conf"
  printf 'CALLER=dream\nEFFECT="acts"\n' > "$DAYLOG_AGENTS_DIR/ask-sweep.conf"
  printf "EFFECT='none'\n" > "$DAYLOG_AGENTS_DIR/token-usage.conf"
  printf 'EFFECT=acts\n' > "$DAYLOG_AGENTS_DIR/fleet-dispatch.conf"
  printf 'EFFECT=acts\n' > "$DAYLOG_AGENTS_DIR/inbox-triage.conf"
  run_row '2026-10-27 19:59' dream WORKED
  run_row '2026-10-28 06:30' fleet-dispatch BLOCKED
  run_row '2026-10-28 03:04' dream WORKED 36
  run_row '2026-10-27 22:00' inbox-triage NOOP
  run_row '2026-10-28 03:42' token-usage '' 1 exit-code
  run_row '2026-10-28 05:00' fleet-dispatch WORKED
  run_row '2026-10-28 06:59' fleet-dispatch BLOCKED
  run_row '2026-10-28 07:00' session-outcomes WORKED
  # dream's own call and its ask-sweep call price its pass; one after the pass ended does not
  call_row '2026-10-28 03:10' dream 8.2
  call_row '2026-10-28 03:20' ask-sweep 0.02
  call_row '2026-10-28 04:00' dream 5
  echo '{"agents":[{"agent":"inbox-triage","score_7d":{"text":"93% untouched"}},{"agent":"ask-sweep","score_7d":{"text":"-"}}]}' > "$SANDBOX/judge"
}

# pr <repo> <number> <title> <merged-at-utc>
pr() {
  jq -cn --arg r "$1" --argjson n "$2" --arg t "$3" --arg at "$4" \
    '{number: $n, title: $t, url: "https://example.test/\($r)/\($n)", repository: {name: $r, nameWithOwner: "o/\($r)"}, closedAt: $at}'
}
merged() { jq -s . > "$GHD/merged"; }
rec() { local day="${*: -1}"; jq "${@:1:$#-1}" "$DAYLOG_DIR/$day.json"; }
# sheet_commit <utc> <sheet text>: the board as of that commit
sheet_commit() {
  local sheet="$DAYLOG_NOTES_DIR/lab/projects/current/demo/agent/README.md"
  mkdir -p "${sheet%/*}"
  [ -d "$DAYLOG_NOTES_DIR/.git" ] || git -C "$DAYLOG_NOTES_DIR" init -q
  printf '%b\n' "$2" > "$sheet"
  git -C "$DAYLOG_NOTES_DIR" add -A
  GIT_COMMITTER_DATE="$1" GIT_AUTHOR_DATE="$1" git -C "$DAYLOG_NOTES_DIR" -c user.name=t -c user.email=t@t commit -qm "$1" --allow-empty
}
# ci_clone: a clone whose origin/trunk has a canned scripts/ci/ci-cost.py; the checkout itself has not
ci_clone() {
  local origin="$SANDBOX/origin" script
  git init -q -b trunk "$origin"
  mkdir -p "$origin/scripts/ci"
  cat > "$origin/scripts/ci/ci-cost.py" <<EOF
import sys
open("$SANDBOX/cost-args", "w").write(" ".join(sys.argv[1:]))
print('{"hours":{"pool":3.5},"gate":{"wall":{"n":4,"p50":40,"p90":70}},"queue":{"Tests":{"n":4,"p50":5,"p90":9}},"regates":{"gates":2,"branches_regated":1},"reruns":1,"quarantine":{"open":6,"ending_7d":0}}')
EOF
  git -C "$origin" add -A
  git -C "$origin" -c user.name=t -c user.email=t@t commit -qm seed
  git clone -q "$origin" "$SANDBOX/clone"
  git -C "$SANDBOX/clone" rm -q scripts/ci/ci-cost.py
  git -C "$SANDBOX/clone" -c user.name=t -c user.email=t@t commit -qm 'a stale checkout'
  jq -n --arg c "$SANDBOX/clone" '[{forge: "github", repo: "O/game", base: "trunk", host: null, clone: $c}]' > "$SANDBOX/ci-repos"
}
# day_record <day> <jq filter over {merged: []}>: a stored record, for the week
day_record() { jq -n "{schema: 2, date: \"$1\", merged: []} | $2" > "$DAYLOG_DIR/$1.json"; }

# fleet_cost <cash> <burn> <project:usd:tokens>...: the agent-usage fleet-cost answer the
# usage-stub serves, one session row per argument grouped into by_project as fleet_cost does; the total
# is cash plus burn, and what the rows do not carry is its unattributed part.
fleet_cost() {
  local m="$1" e="$2"; shift 2
  printf '%s\n' "$@" | jq -Rn --argjson m "$m" --argjson e "$e" '[inputs | split(":")
    | {sid: "s\(input_line_number)", project: .[0], usd: (.[1] | tonumber), tokens: (.[2] | tonumber)}] as $s
    | {total: {usd: ($m + $e), cash: $m, burn: $e, sessions: ($s | length), tokens: ($s | map(.tokens) | add),
               unattributed: ($m + $e - ($s | map(.usd) | add))},
       by_project: ($s | group_by(.project) | map({key: .[0].project,
         value: {usd: (map(.usd) | add), sessions: length, tokens: (map(.tokens) | add)}}) | from_entries),
       by_session: $s}' > "$SANDBOX/fleet-cost"
}

@test "the day is the LOCAL day: 2026-10-28 in PDT is 07:00Z to 06:59:59Z next day, read from the PR store" {
  { pr game 1 'feat: before' 2026-10-28T06:59:59Z; pr game 2 'feat: first' 2026-10-28T07:00:00Z
    pr game 3 'feat: last' 2026-10-29T06:59:59Z; pr game 4 'feat: after' 2026-10-29T07:00:00Z; } | merged
  run "$SUBJECT" snapshot --date 2026-10-28
  assert_success
  run grep -c -- 'prs all --state merged --since 2026-10-28T07:00:00Z' "$GHD/calls"
  assert_output 1
  run rec -c '[.merged[].number]' 2026-10-28
  assert_output '[2,3]'
}

@test "the day the clocks go back is 25 hours long" {
  { pr game 1 'feat: last' 2026-11-02T07:59:59Z; pr game 2 'feat: after' 2026-11-02T08:00:00Z; } | merged
  DAYLOG_NOW=1793563200 run "$SUBJECT" snapshot --date 2026-11-01
  assert_success
  run grep -c -- '--since 2026-11-01T07:00:00Z' "$GHD/calls"
  assert_output 1
  run rec -c '[.merged[].number]' 2026-11-01
  assert_output '[1]'
}

@test "only the human's PRs list, matched on the gh login whatever its case; another author's are not" {
  { pr game 1 'feat: mine' 2026-10-28T20:00:00Z; pr game 2 'feat: theirs' 2026-10-28T20:00:00Z | jq -c '. + {author: "colleague"}'; } | merged
  run "$SUBJECT" snapshot --date 2026-10-28
  assert_success
  run rec -c '[.merged[].number]' 2026-10-28
  assert_output '[1]'
}

@test "a Forgejo PR by the human or a login in the authors file lists under its bare repo name; an unlisted author's does not" {
  printf '%s\r\n' '# fleet logins' '' '  Fleet-Worker ' > "$SANDBOX/authors"
  fj() { pr "$1" "$2" "$3" 2026-10-28T20:00:00Z | jq -c --arg a "$4" '. + {forge: "forgejo", repo: "fj.test/o/\(.repository.name)", author: $a}'; }
  { fj .dotfiles-private 1 'feat: by worker' fleet-worker; fj home-config 2 'fix: by human' kblack0610
    fj home-config 3 'fix: by stranger' colleague; pr game 4 'feat: github' 2026-10-28T20:00:00Z; } | merged
  run "$SUBJECT" snapshot --date 2026-10-28
  assert_success
  run rec -c '[.merged | sort_by(.number)[] | [.repo, .number]]' 2026-10-28
  assert_output '[[".dotfiles-private",1],["home-config",2],["game",4]]'
}

@test "an authors file that cannot be read leaves the PR store unread, never the human's PRs alone" {
  rm "$SANDBOX/authors"
  pr game 1 'feat: x' 2026-10-28T20:00:00Z | merged
  run "$SUBJECT" snapshot --date 2026-10-28
  assert_success
  run rec -c '.unreadable[0]' 2026-10-28
  assert_output '"PR store merged"'
}

@test "a repo the PR store is stale for is named, keeps the PRs the record had for it, and the rest still list" {
  { pr game 1 'feat: x' 2026-10-28T20:00:00Z; pr tools 2 'fix: y' 2026-10-28T21:00:00Z; pr web 3 'fix: z' 2026-10-28T22:00:00Z; } | merged
  "$SUBJECT" snapshot --date 2026-10-28 >/dev/null
  pr game 1 'feat: x' 2026-10-28T20:00:00Z | merged
  echo o/tools > "$GHD/stale"
  run "$SUBJECT" snapshot --date 2026-10-28
  assert_success
  run rec -c '[[.merged[] | [.repo, .number]], .unreadable]' 2026-10-28
  assert_output '[[["game",1],["tools",2]],["PR store stale: o/tools"]]'
}

@test "a merged PR is grouped by its scope, a scope list shares a group, an unmapped scope is its own" {
  { pr game 1 'feat(raiders): bosses stay home' 2026-10-28T20:00:00Z
    pr game 2 'fix(story): the intro plays once' 2026-10-28T19:00:00Z
    pr game 3 'feat(hovercraft): skirts' 2026-10-28T18:00:00Z
    pr game 4 'ci: cache the library' 2026-10-28T17:00:00Z
    pr tools 5 'feat(raiders,ci)!: both' 2026-10-28T16:00:00Z
    pr tools 6 'Bump the lockfile' 2026-10-28T15:00:00Z; } | merged
  run "$SUBJECT" snapshot --date 2026-10-28
  assert_success
  run rec -r '.merged[] | [.number, .scope, .group, .area] | @tsv' 2026-10-28
  assert_output "$(printf '%s\n' '6	other	other	tools' '5	raiders	Raiders	tools' '4	ci	Tests and CI	Games' \
    '3	hovercraft	hovercraft	Games' '2	story	Raiders	Games' '1	raiders	Raiders	Games')"
}

@test "the day's Retires guard: lines list under Done, each with the PR that carried it (ar-10452)" {
  { pr game 1 'fix(a): x' 2026-10-28T17:00:00Z | jq -c '.retires = [{tag: "ar-3", why: "the shim it pinned is gone"}, {tag: "#4", why: "moved"}]'
    pr game 2 'feat(b): y' 2026-10-28T18:00:00Z; } | merged
  run "$SUBJECT" show
  assert_success
  assert_line '### Retired guards (2)'
  assert_line '- (ar-3) the shim it pinned is gone, [game#1](https://example.test/game/1)'
  assert_line '- (#4) moved, [game#1](https://example.test/game/1)'
  run rec -c '[.merged[] | .retires]' 2026-10-28
  assert_output '[[{"tag":"ar-3","why":"the shim it pinned is gone"},{"tag":"#4","why":"moved"}],null]'
  # Negative control: a day with no Retires guard: line has no such section
  { pr game 2 'feat(b): y' 2026-10-28T18:00:00Z; } | merged
  run "$SUBJECT" show
  assert_success
  refute_line --partial 'Retired guards'
}

@test "a PR carries the project its repo is registered as, another spelling of it, or its name without the dot" {
  export PROJECT_MAP_FILE="$SANDBOX/project-map.json"
  echo '{"paths":{"/x/dev/game":"raiders-game"},"trackers":{"tools":{"names":["tool_attempt"]}}}' > "$PROJECT_MAP_FILE"
  { pr game 1 'feat: a' 2026-10-28T20:00:00Z; pr tool_attempt 2 'feat: b' 2026-10-28T19:00:00Z
    pr .cfg 3 'feat: c' 2026-10-28T18:00:00Z; } | merged
  pr .cfg 4 'feat: d' 2026-10-28T18:00:00Z | jq -s 'map(. + {createdAt: .closedAt, updatedAt: .closedAt, isDraft: false})' > "$GHD/open"
  run "$SUBJECT" snapshot --date 2026-10-28
  assert_success
  run rec -r '(.merged[] | [.number, .project] | @tsv), (.open[] | [.number, .project] | @tsv)' 2026-10-28
  assert_output "$(printf '%s\n' '3	cfg' '2	tools' '1	raiders-game' '4	cfg')"
}

@test "a merged PR is credited to the work item whose pr: is that repo and number, and takes its scope from the item's area" {
  { pr game 7 'feat(raiders): x' 2026-10-28T20:00:00Z; pr tools 7 'feat(ci): y' 2026-10-28T20:00:00Z; } | merged
  printf '%s\n' '{"slug":"raiders-x","pr":"o/game#7","area":"hovercraft"}' '{"slug":"no-pr","pr":null}' \
    '{"slug":"bad-pr","pr":"7"}' > "$SANDBOX/items"
  run "$SUBJECT" snapshot --date 2026-10-28
  assert_success
  run rec -c '[.merged[] | {repo, by, scope}]' 2026-10-28
  assert_output '[{"repo":"game","by":"raiders-x","scope":"hovercraft"},{"repo":"tools","by":null,"scope":"ci"}]'
}

@test "an item that carries one PR per repo credits each of them" {
  # NEGATIVE CONTROL: a one-ref capture read "o/game#7 o/tools#7" as no PR, so neither was credited.
  { pr game 7 'feat(raiders): x' 2026-10-28T20:00:00Z; pr tools 7 'docs(ci): y' 2026-10-28T20:00:00Z; } | merged
  printf '%s\n' '{"slug":"split","pr":"o/game#7 o/tools#7"}' > "$SANDBOX/items"
  run "$SUBJECT" snapshot --date 2026-10-28
  assert_success
  run rec -c '[.merged[] | {repo, by}]' 2026-10-28
  assert_output '[{"repo":"game","by":"split"},{"repo":"tools","by":"split"}]'
}

@test "a pass that cannot read the ledger keeps the credits its last record held and names it" {
  pr game 7 'feat: x' 2026-10-28T20:00:00Z | merged
  echo '{"slug":"raiders-x","pr":"o/game#7"}' > "$SANDBOX/items"
  "$SUBJECT" snapshot --date 2026-10-28
  rm "$SANDBOX/items"
  run "$SUBJECT" snapshot --date 2026-10-28
  assert_success
  run rec -c '[[.merged[].by], .unreadable]' 2026-10-28
  assert_output '[["raiders-x"],["queue ledger"]]'
}

@test "a blind pass keeps the last good merged list and names what it could not read" {
  pr game 1 'feat: x' 2026-10-28T20:00:00Z | merged
  "$SUBJECT" snapshot --date 2026-10-28
  touch "$GHD/fail"
  run "$SUBJECT" snapshot --date 2026-10-28
  assert_success
  run rec -c '[(.merged | length), .unreadable]' 2026-10-28
  assert_output '[1,["PR store merged","PR store open"]]'
}

@test "negative control: without a previous record a blind pass has nothing to keep" {
  touch "$GHD/fail"
  run "$SUBJECT" snapshot --date 2026-10-28
  run rec '.merged | length' 2026-10-28
  assert_output 0
}

@test "a past day keeps the live sections it last saw and does not ask the store what is open now" {
  echo '{"sessions":[{"target":"lab/game-agent-3:1","bucket":"NEEDS","reason":"a prompt","idle_min":5}],"main":[{"repo":"game","reason":"game red: Tests"}],"asks":[]}' > "$DAYLOG_STATE"
  DAYLOG_NOW=1793127600 "$SUBJECT" snapshot --date 2026-10-27    # noon on the 27th, live
  : > "$GHD/calls"
  run "$SUBJECT" snapshot --date 2026-10-27                       # now a past day
  assert_success
  run grep -c -- '--state open' "$GHD/calls"
  assert_output 0
  run rec -c '[.live, .waiting.main[0].repo, .waiting.needs[0].who, .bench.headline, .fleet.unity_runs]' 2026-10-27
  assert_output '[false,"game","game-agent-3","bench 24h: 2 sessions, 3 phases ticked",2]'
}

@test "a live record's session counts are the Sessions figures, not a count of the state document" {
  # the state document lists 3 sessions; hub-core's card counts 5 live (every host, less the fleet's own)
  echo '{"sessions":[{"target":"a/x:1","bucket":"WORKING"},{"target":"a/y:1","bucket":"NEEDS"},{"target":"a/z:1","bucket":"DONE"}],"main":[],"asks":[]}' > "$DAYLOG_STATE"
  local f; for f in headline:5 working:2 need_you:1 stalled:1 ready_to_close:1 chat:0 other:0; do echo "${f#*:}" > "$SANDBOX/sessions.${f%%:*}"; done
  DAYLOG_NOW=1793127600 "$SUBJECT" snapshot --date 2026-10-27
  run rec -c '[.fleet.sessions, .unreadable]' 2026-10-27
  assert_output '[{"headline":5,"working":2,"need_you":1,"stalled":1,"ready_to_close":1,"chat":0,"other":0},[]]'
  # Negative control: no figure from hub-core is named as unread, and nothing is counted in its place
  rm "$SANDBOX/sessions.stalled"
  DAYLOG_NOW=1793127600 "$SUBJECT" snapshot --date 2026-10-27
  run rec -c '[.fleet.sessions.stalled, .unreadable]' 2026-10-27
  assert_output '[null,["Sessions figure"]]'
}

@test "Shipped and Checks are hub-core's Done today figures, not the PRs day-log counts merged" {
  # two PRs merged; the Done today card closed 7 items with a merge and 3 without
  { pr game 1 'feat(a): x' 2026-10-28T17:00:00Z; pr game 2 'feat(b): y' 2026-10-28T18:00:00Z; } | merged
  echo 7 > "$SANDBOX/done.shipped"; echo 3 > "$SANDBOX/done.checks"
  run "$SUBJECT" show
  assert_success
  assert_line --partial '2 PRs merged in 1 repos; 7 shipped and 3 checks (queue items, hub-core Done today); '
  run rec -c '[.done, .unreadable]' 2026-10-28
  assert_output '[{"shipped":7,"checks":3},[]]'
  # Negative control: a Done figure hub-core cannot give reads ?, never the PR count, and is named
  rm "$SANDBOX/done.shipped"
  run "$SUBJECT" show
  assert_line --partial '2 PRs merged in 1 repos; ? shipped and 3 checks'
  run rec -c '[.done, .unreadable]' 2026-10-28
  assert_output '[{"checks":3},["Done figure"]]'
}

@test "json reads a past day's record and refuses a day with none, or one still to come" {
  run "$SUBJECT" json --date 2026-10-20
  assert_failure
  assert_output --partial 'no record for 2026-10-20'
  run "$SUBJECT" json --date 2026-10-29
  assert_failure 2
}

@test "finalize defaults to yesterday, files the notes ref and prints the summary line" {
  pr game 1 'feat(raiders): x' 2026-10-28T03:00:00Z | merged     # 20:00 PDT on the 27th
  run "$SUBJECT" finalize
  assert_success
  assert_output '1 PR merged across 1 repos'
  run grep -c 'game#1' "$DAYLOG_REFS_DIR/2026-10-27/shipped.md"
  assert_output 1
  # A digest to `notes report` and the knowledge engine: generated frontmatter first.
  run head -n 3 "$DAYLOG_REFS_DIR/2026-10-27/shipped.md"
  assert_output $'---\ngenerated: true\n---'
}

@test "spend is the fleet cost: a row a project, the dollars no session carries, and the total with its parts" {
  fleet_cost 4 12 game:5:1000000 game:5:500000 game:2.5:500000 tools:2.5:1000000
  run "$SUBJECT" show
  assert_success
  assert_output --partial '4 sessions spent about $16.'
  assert_output --partial '- The fleet cost, about $16: $4 API cash, $12 subscription burn (agent-usage fleet-cost).'
  assert_output --partial '| game | 3 | 2M | $12.5 |'
  assert_output --partial '| (no session) | 0 | 0 | $1 |'
  assert_output --partial '| TOTAL | 4 | 3M | $16 |'
  # the live day is read from its midnight up to now, never to a midnight still to come
  run cat "$SANDBOX/fleet-cost-args"
  assert_output --partial "--since $(date -d '2026-10-28 00:00' -Iseconds) --json"
  refute_output --partial -- '--before'
}

@test "a past day's fleet cost is read up to its own midnight, and no residual row when the sessions carry it all" {
  fleet_cost 3 0 game:3:10
  run "$SUBJECT" snapshot --date 2026-10-27
  assert_success
  run cat "$SANDBOX/fleet-cost-args"
  assert_output "fleet-cost --since $(date -d '2026-10-27 00:00' -Iseconds) --before $(date -d '2026-10-28 00:00' -Iseconds) --json"
  run jq -c '[.usage[] | .project]' "$DAYLOG_DIR/2026-10-27.json"
  assert_output '["game","TOTAL"]'
}

@test "negative control: an unreadable fleet cost says so, never \$0" {
  rm "$SANDBOX/fleet-cost"
  run "$SUBJECT" show
  assert_success
  assert_output --partial 'the fleet cost was unreadable.'
  assert_output --partial '| - | - | - | the fleet cost was unreadable |'
  refute_output --partial 'spent $0'
}

# status_day: a live day with one of each kind of line the status shape prints
status_day() {
  { pr game 1 'feat(raiders): bosses stay home' 2026-10-28T20:00:00Z
    pr tools 2 'fix: the lockfile resolves' 2026-10-28T19:00:00Z; } | merged
  jq -cn '[{number: 3, title: "feat(story): the intro plays once", url: "https://example.test/game/3",
    repository: {name: "game"}, createdAt: "2026-10-28T10:00:00Z", updatedAt: "2026-10-28T22:00:00Z", isDraft: true}]' > "$GHD/open"
  jq -cn '{main: [{repo: "game", reason: "game red: Tests (no green in window)"}],
    sessions: [
      {target: "lab/game-agent-3:1", cwd: "/w/game-agent-3", bucket: "NEEDS", reason: "1 pending ask(s)", idle_min: 2,
       next_phase: "Phase 2 (#12): **Bosses** stay home. Then the rest.", phases_done: 1, phases_total: 3},
      {target: "lab/game-agent-4:1", cwd: "/w/game-status-shape", bucket: "NEEDS", reason: "3 pending ask(s)", idle_min: 9,
       next_phase: "2. Arena: rules 4.5:1, no doubles", phases_done: 1, phases_total: 2},
      {target: "lab/game-agent-5:1", cwd: "/w/game-agent-5", bucket: "NEEDS", reason: "waiting on a prompt or permission", idle_min: 30,
       next_phase: "-", finished: false},
      {target: "lab/tools-agent-1:1", cwd: "/w/tools-agent-1", bucket: "WORKING", next_phase: "Done already", finished: true}],
    asks: [range(4) as $i | {id: "a\($i)", project: "game", kind: "question",
      question: "Question \($i)?", created: "2026-10-28T1\($i):00:00-0700"}]}' > "$DAYLOG_STATE"
}

@test "show is the status shape: Done, Doing, Next, then Needs you, before the details" {
  status_day
  run "$SUBJECT" show
  assert_success
  run bash -c "grep '^## ' <<<\"\$1\" | head -5 | paste -sd ' '" _ "$output"
  assert_output '## Done ## Doing ## Next ## Needs you ## Sessions'
}

@test "show prints Done and Doing as one plain line each, subject first and the link last" {
  status_day
  run "$SUBJECT" show
  assert_line '- Bosses stay home (13:00, no item) [game#1](https://example.test/game/1)'
  assert_line '- The intro plays once (draft) [game#3](https://example.test/game/3)'
}

@test "Next is each unfinished session's next phase under its repo's area, a worktree slug included" {
  status_day
  run "$SUBJECT" show
  run bash -c "sed -n '/^## Next/,/^## Needs you/p' <<<\"\$1\" | grep -v '^\$'" _ "$output"
  assert_output "$(printf '%s\n' '## Next' '### Games' '- Bosses stay home. (game-agent-3, 1 of 3 done)' \
    '- Arena: rules 4.5:1, no doubles (game-agent-4, 1 of 2 done)' '## Needs you')"
}

@test "Next names a session's area by the project its row carries, not by stripping its folder name" {
  status_day
  jq '.sessions += [{target: "lab/freqtrade_trading_attempt-agent-1:1", cwd: "/w/freqtrade_trading_attempt-agent-1", project: "trader",
    bucket: "WORKING", next_phase: "1. Backtest", phases_done: 0, phases_total: 2}]' "$DAYLOG_STATE" > "$SANDBOX/s.json"
  mv "$SANDBOX/s.json" "$DAYLOG_STATE"
  run "$SUBJECT" show
  run bash -c "sed -n '/^## Next/,/^## Needs you/p' <<<\"\$1\" | grep -A2 '^### trader' | grep -v '^$'" _ "$output"
  assert_output "$(printf '%s\n' '### trader' '- Backtest (freqtrade_trading_attempt-agent-1, 0 of 2 done)')"
}

@test "a next row carries its session's project, null when the session row has none (nc-162)" {
  status_day
  jq '.sessions += [{target: "lab/freqtrade_trading_attempt-agent-1:1", cwd: "/w/freqtrade_trading_attempt-agent-1", project: "trader",
    bucket: "WORKING", next_phase: "1. Backtest", phases_done: 0, phases_total: 2}]' "$DAYLOG_STATE" > "$SANDBOX/s.json"
  mv "$SANDBOX/s.json" "$DAYLOG_STATE"
  run "$SUBJECT" json
  assert_success
  run jq -c '[.next[] | {who, project}]' <<<"$output"
  assert_output '[{"who":"game-agent-3","project":null},{"who":"game-agent-4","project":null},{"who":"freqtrade_trading_attempt-agent-1","project":"trader"}]'
}

@test "Needs you groups sessions by why, and the question count is Home's figure, then the newest three rows and where to see all" {
  status_day
  echo 6 > "$SANDBOX/needq"   # Home counts 6; the status file lists 4 rows: the count is Home's
  run "$SUBJECT" show
  run bash -c "sed -n '/^## Needs you/,/^## Sessions/p' <<<\"\$1\" | grep '^- '" _ "$output"
  assert_output "$(printf '%s\n' '- Nightly red in game: Tests (no green in window)' \
    '- Questions hold up 2 sessions: game-agent-3, game-agent-4.' \
    '- 1 session is waiting on a prompt or permission: game-agent-5.' \
    '- 6 questions wait on you. List: fleet-bench asks.' \
    '- Question: Question 3? (game, 13:00)' '- Question: Question 2? (game, 12:00)' '- Question: Question 1? (game, 11:00)')"
}

@test "a question count Home cannot give reads ?, never the rows listed or 0" {
  status_day
  echo '?' > "$SANDBOX/needq"
  run "$SUBJECT" show
  run bash -c "sed -n '/^## Needs you/,/^## Sessions/p' <<<\"\$1\"" _ "$output"
  assert_line '- Questions waiting on you could not be counted. List: fleet-bench asks.'
  refute_line --partial '- Nothing.'
}

@test "a quiet day says so in each section instead of leaving it empty" {
  run "$SUBJECT" show
  assert_line '- Nothing merged.'
  assert_line '- No session has a phase left.'
  assert_line '- Nothing.'
}

@test "a long subject is clipped so the line fits the status channel's item budget" {
  pr game 1 "feat: $(printf 'word %.0s' {1..60})" 2026-10-28T20:00:00Z | merged
  run "$SUBJECT" show
  run bash -c "grep '^- Word' <<<\"\$1\" | awk '{ print length }'" _ "$output"
  assert_output 200
}

@test "show passes comms-lint --channel status" {
  status_day
  night
  export COMMS_CHANNELS="$REPO_ROOT/.config/comms-lint/channels.toml" COMMS_PROSE_CHECK="$SANDBOX/check.py"
  printf 'import sys\nsys.stdin.read()\n' > "$COMMS_PROSE_CHECK"
  "$SUBJECT" show > "$SANDBOX/show.md"
  run "$REPO_ROOT/.local/bin/comms-lint" --channel status "$SANDBOX/show.md"
  assert_success
}

@test "a snapshot of today publishes merged PRs per area and spend per project, TOTAL left out" {
  mkdir -p "$PROM_TEXTFILE_DIR"
  pr game 1 'feat(raiders): one' 2026-10-28T17:00:00Z > "$SANDBOX/p1"
  pr game 2 'fix(ci): two' 2026-10-28T18:00:00Z > "$SANDBOX/p2"
  pr web 3 'docs: three' 2026-10-28T19:00:00Z > "$SANDBOX/p3"
  cat "$SANDBOX/p1" "$SANDBOX/p2" "$SANDBOX/p3" | merged
  fleet_cost 12 0.75 game:12.5:2000000 web:0.25:10
  run "$SUBJECT" snapshot
  assert_success
  run cat "$PROM_TEXTFILE_DIR/day_log.prom"
  assert_output "$(cat <<'PROM'
# HELP agent_day_merged PRs merged today, by day-log area.
# TYPE agent_day_merged gauge
agent_day_merged{area="Games"} 2
agent_day_merged{area="web"} 1
# HELP agent_day_cost_usd Spend today in USD, by project (agent-usage).
# TYPE agent_day_cost_usd gauge
agent_day_cost_usd{project="game"} 12.5
agent_day_cost_usd{project="web"} 0.25
PROM
)"
}

@test "a snapshot on a machine that cannot tell who holds the fleet lease writes the record and publishes no day_log.prom" {
  mkdir -p "$PROM_TEXTFILE_DIR"
  FLEET_LEASE_STUB_RC=2 run "$SUBJECT" snapshot
  assert_success
  [ -s "$output" ]
  [ ! -e "$PROM_TEXTFILE_DIR/day_log.prom" ]
  # The holder (the stub's default) publishes.
  run "$SUBJECT" snapshot
  assert_success
  [ -s "$PROM_TEXTFILE_DIR/day_log.prom" ]
}

@test "today's record has one writer: a machine another holds the fleet lease on writes nothing and reads the synced copy (ar-9016)" {
  mkdir -p "$PROM_TEXTFILE_DIR" "$DAYLOG_DIR"
  local rec="$DAYLOG_DIR/2026-10-28.json"
  export FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_OUT='fleet-lease: razer-laptop holds the fleet lease until 05:00 (on origin)'
  # No synced copy yet: nothing is gathered, and json says the holder writes it.
  run --separate-stderr "$SUBJECT" snapshot
  assert_success
  assert_output ''
  [[ "$stderr" == *"razer-laptop holds the fleet lease"* ]]
  [ ! -e "$rec" ]
  run "$SUBJECT" json
  assert_failure
  assert_output --partial 'the fleet-lease holder writes it'
  # The holder's synced copy stands as it came, and json and snapshot read it.
  echo '{"schema":2,"date":"2026-10-28","gathered_at":"2026-10-28T15:55:00-0700","merged":[1,2,3]}' > "$rec"
  run --separate-stderr "$SUBJECT" snapshot
  assert_success
  assert_output "$rec"
  run --separate-stderr "$SUBJECT" json
  assert_success
  assert_output "$(cat "$rec")"
  [[ "$stderr" != *"min ago"* ]]
  [ "$(jq -r .gathered_at "$rec")" = 2026-10-28T15:55:00-0700 ]
  [ ! -e "$PROM_TEXTFILE_DIR/day_log.prom" ]
  # A copy past DAYLOG_STALE_S is still read, and says how old it is.
  jq '.gathered_at = "2026-10-28T13:00:00-0700"' "$rec" > "$rec.new" && mv "$rec.new" "$rec"
  run --separate-stderr "$SUBJECT" json
  assert_success
  [[ "$stderr" == *"gathered 180 min ago"* ]]
}

@test "json and show read today's record when the timer gathered it under DAYLOG_FRESH_S ago, and gather it when older (ar-10066)" {
  export DAYLOG_FRESH_S=600
  mkdir -p "$DAYLOG_DIR"
  local rec="$DAYLOG_DIR/2026-10-28.json"
  echo '{"schema":2,"date":"2026-10-28","gathered_at":"2026-10-28T15:55:00-0700","merged":[]}' > "$rec"   # 5 min before DAYLOG_NOW
  run "$SUBJECT" json
  assert_success
  assert_output "$(cat "$rec")"
  [ ! -e "$GHD/calls" ]
  run "$SUBJECT" show
  [ ! -e "$GHD/calls" ]
  jq '.gathered_at = "2026-10-28T15:49:00-0700"' "$rec" > "$rec.new" && mv "$rec.new" "$rec"   # 11 min
  run "$SUBJECT" json
  assert_success
  [ -e "$GHD/calls" ]
  [ "$(jq -r .gathered_at <<<"$output")" != 2026-10-28T15:49:00-0700 ]
}

@test "a fleet-lease that fails past its own exit codes writes no record of today and says why" {
  FLEET_LEASE_STUB_RC=127 run "$SUBJECT" snapshot
  assert_failure
  assert_output --partial 'fleet-lease held exit 127'
  [ ! -e "$DAYLOG_DIR/2026-10-28.json" ]
}

@test "a snapshot of a past day does not overwrite today's metrics" {
  mkdir -p "$PROM_TEXTFILE_DIR"
  run "$SUBJECT" snapshot --date 2026-10-27
  assert_success
  [ ! -e "$PROM_TEXTFILE_DIR/day_log.prom" ]
}

@test "the day carries the token-usage snapshot's row, and show prints it under the header" {
  echo 'tokens 2026-10-28: 3.3B context over 28,337 responses' > "$SANDBOX/tokens-2026-10-28"
  "$SUBJECT" snapshot --date 2026-10-28 >/dev/null
  run rec -r .tokens 2026-10-28
  assert_output 'tokens 2026-10-28: 3.3B context over 28,337 responses'
  run "$SUBJECT" show --date 2026-10-28
  assert_line --index 2 'tokens 2026-10-28: 3.3B context over 28,337 responses'
}

@test "no token-usage snapshot for the day: no tokens field and no row (negative control)" {
  "$SUBJECT" snapshot --date 2026-10-28 >/dev/null
  run rec -c .tokens 2026-10-28
  assert_output 'null'
  run "$SUBJECT" show --date 2026-10-28
  refute_output --partial 'tokens 2026-10-28'
}

# gates_stub: fleet-bench's `rules` serves $SANDBOX/gates (fails with $SANDBOX/gates.fail) and logs its args;
# every other call goes to the setup's bench-stub.
gates_stub() {
  mv "$SANDBOX/bin/bench-stub" "$SANDBOX/bin/bench-orig"
  cat > "$SANDBOX/bin/bench-stub" <<EOF
#!/usr/bin/env bash
[ "\$1" = rules ] || exec bench-orig "\$@"
echo "\$*" >> "$SANDBOX/rules-args"
[ ! -e "$SANDBOX/gates.fail" ] || exit 1
cat "$SANDBOX/gates" 2>/dev/null
EOF
  chmod +x "$SANDBOX/bin/bench-stub"
}

@test "the day carries the gates line fleet-bench rules --new gives for that day, and show prints it under the header" {
  gates_stub
  echo '1 gate added on 2026-10-28, by an agent without your ask: al-x (dotfiles #9). List: fleet-bench rules --new --since 2026-10-28 --until 2026-10-28.' > "$SANDBOX/gates"
  "$SUBJECT" snapshot --date 2026-10-28 >/dev/null
  run cat "$SANDBOX/rules-args"
  assert_output 'rules --new --since 2026-10-28 --until 2026-10-28 --line'
  run rec -r .gates 2026-10-28
  assert_output --partial '1 gate added on 2026-10-28, by an agent without your ask: al-x (dotfiles #9).'
  run "$SUBJECT" show --date 2026-10-28
  assert_line --index 2 '1 gate added on 2026-10-28, by an agent without your ask: al-x (dotfiles #9). List: fleet-bench rules --new --since 2026-10-28 --until 2026-10-28.'
}

@test "an unreadable register keeps the day's last gates line and names it; a day with no new gate prints none" {
  gates_stub
  echo '1 gate added on 2026-10-28, on your ask. List: fleet-bench rules --new --since 2026-10-28 --until 2026-10-28.' > "$SANDBOX/gates"
  "$SUBJECT" snapshot --date 2026-10-28 >/dev/null
  touch "$SANDBOX/gates.fail"
  "$SUBJECT" snapshot --date 2026-10-28 >/dev/null
  run rec -r .gates 2026-10-28
  assert_output --partial '1 gate added on 2026-10-28, on your ask.'
  run rec -c 'any(.unreadable[]; . == "gate register")' 2026-10-28
  assert_output 'true'
  rm "$SANDBOX/gates.fail"; : > "$SANDBOX/gates"
  "$SUBJECT" snapshot --date 2026-10-28 >/dev/null
  run rec -c .gates 2026-10-28
  assert_output 'null'
  run "$SUBJECT" show --date 2026-10-28
  refute_output --partial 'gate added'
}

@test "work: queue flow for the local day, merges per repo and area, plan phases from fleet-bench flow, stages from fleet-sessions" {
  pr game 1 'feat(raiders): one' 2026-10-28T17:00:00Z > "$SANDBOX/p1"
  pr web 3 'docs: three' 2026-10-28T19:00:00Z > "$SANDBOX/p3"
  cat "$SANDBOX/p1" "$SANDBOX/p3" | merged
  "$SUBJECT" snapshot --date 2026-10-28 >/dev/null
  run rec -c '[.schema, .unreadable]' 2026-10-28
  assert_output '[2,[]]'
  run rec -c '.work | [.queue.queued, .queue.done, .queue.lead_minutes.p50, .merges.by_repo, .merges.by_area, .phases.ticked]' 2026-10-28
  assert_output '[4,2,30,{"game":1,"web":1},{"Games":1,"web":1},5]'
  run rec -c '.work.stages | [.stages["NEEDS:ask"].minutes, .ended_no_pr]' 2026-10-28
  assert_output '[60,3]'
  # the day itself, local: stats --flow windows each local day, so no day before it is read (ar-5886)
  run cat "$SANDBOX/queue-args"
  assert_output "stats --json --flow --since 2026-10-28"
  run cat "$SANDBOX/fleet-args"
  assert_output "stages --from $(date -d 2026-10-28 +%s) --to $(date -d 2026-10-29 +%s) --json"
  run "$SUBJECT" show --date 2026-10-28
  assert_output --partial '- Queue: 4 queued, 3 started, 2 done (1 failed); lead p50 30 min, wait p50 10 min'
  assert_output --partial '- Plan phases: 5 ticked, 2 added'
}

@test "board: a row is opened, done or dropped by what its id did across the day, in rows and points" {
  sheet_commit 2026-10-28T02:00:00Z '- [ ] stays #pts/2 <!-- id:dm-1 -->\n- [ ] gets done #pts/3 <!-- id:dm-2 -->\n- [/] gets deleted #pts/5 <!-- id:dm-3 -->\n- [x] was done <!-- id:dm-4 -->\n- [x] done and gone <!-- id:dm-5 -->\n- [ ] gets dropped #pts/8 <!-- id:dm-8 -->'
  sheet_commit 2026-10-28T20:00:00Z '- [ ] stays #pts/2 <!-- id:dm-1 -->\n- [x] gets done #pts/3 <!-- id:dm-2 -->\n- [x] was done <!-- id:dm-4 -->\n- [ ] new #pts/1 <!-- id:dm-6 -->\n- [/] new with an ask #pts/2 <!-- id:dm-7 ask:Ab12 -->\n- [ ] no id yet\n- [x] gets dropped #pts/8 <!-- id:dm-8 dropped: 2026-10-28 -->'
  DAYLOG_NOW=1793300000 "$SUBJECT" snapshot --date 2026-10-28 >/dev/null
  run rec -c '.work.board | del(.by_project)' 2026-10-28
  assert_output '{"opened":2,"closed":3,"done":1,"dropped":2,"open_end":3,"opened_pts":3,"done_pts":3,"dropped_pts":13,"open_pts":5}'
  run rec -c '.work.board.by_project | map(.project)' 2026-10-28
  assert_output '["demo"]'
  run "$SUBJECT" show --date 2026-10-28
  assert_output --partial '- Board: 2 rows opened (3 pts), 1 done (3 pts), 2 dropped (13 pts), 3 open (5 pts)'
}

@test "board: a row done and rolled into a version note the same day reads done, never dropped (negative control)" {
  sheet_commit 2026-10-28T02:00:00Z '- [ ] ships today #pts/5 <!-- id:dm-1 -->\n- [ ] stays <!-- id:dm-2 -->'
  mkdir -p "$DAYLOG_NOTES_DIR/lab/projects/current/demo/agent/versions"
  printf '%s\n' '# v0.1.0' '- ships today #pts/5 <!-- id:dm-1 pr:12 -->' > "$DAYLOG_NOTES_DIR/lab/projects/current/demo/agent/versions/v0.1.0.md"
  sheet_commit 2026-10-28T20:00:00Z '- [ ] stays <!-- id:dm-2 -->'
  DAYLOG_NOW=1793300000 "$SUBJECT" snapshot --date 2026-10-28 >/dev/null
  run rec -c '.work.board | [.done, .done_pts, .dropped, .open_end]' 2026-10-28
  assert_output '[1,5,0,1]'
}

@test "board: a row the one-sheet move carries into README.md stays on the board, and the human's rows there never join it (ar-8201)" {
  local dir="$DAYLOG_NOTES_DIR/lab/projects/current/demo"
  sheet_commit 2026-10-28T02:00:00Z '- [ ] moves #pts/3 <!-- id:dm-1 -->\n- [ ] moves and ships #pts/2 <!-- id:dm-2 -->'
  printf '%s\n' '# demo' '' '## Tasks' '- [ ] moves #pts/3 #owner/agent <!-- id:dm-1 -->' \
    '- [x] moves and ships #pts/2 #owner/agent <!-- id:dm-2 pr:4 -->' '- [ ] the human row #pts/8 <!-- id:dm-3 -->' \
    '- [ ] the human, tagged #pts/5 #owner/human <!-- id:dm-4 -->' > "$dir/README.md"
  git -C "$DAYLOG_NOTES_DIR" rm -q "$dir/agent/README.md"
  git -C "$DAYLOG_NOTES_DIR" add -A
  GIT_COMMITTER_DATE=2026-10-28T20:00:00Z GIT_AUTHOR_DATE=2026-10-28T20:00:00Z git -C "$DAYLOG_NOTES_DIR" -c user.name=t -c user.email=t@t commit -qm move
  DAYLOG_NOW=1793300000 "$SUBJECT" snapshot --date 2026-10-28 >/dev/null
  # NEGATIVE CONTROL: dm-3 and dm-4 are the human's, so nothing opened; the move itself closes nothing.
  run rec -c '.work.board | del(.by_project)' 2026-10-28
  assert_output '{"opened":0,"closed":1,"done":1,"dropped":0,"open_end":1,"opened_pts":0,"done_pts":2,"dropped_pts":0,"open_pts":3}'
}

@test "board: by_project splits the day per sheet project, the most open points first" {
  sheet_commit 2026-10-28T02:00:00Z '- [ ] a #pts/1 <!-- id:dm-1 -->'
  mkdir -p "$DAYLOG_NOTES_DIR/lab/projects/current/big/agent"
  printf '%s\n' '- [ ] b #pts/8 <!-- id:bg-1 -->' '- [ ] c #pts/5 <!-- id:bg-2 -->' > "$DAYLOG_NOTES_DIR/lab/projects/current/big/agent/README.md"
  sheet_commit 2026-10-28T20:00:00Z '- [x] a #pts/1 <!-- id:dm-1 -->'
  DAYLOG_NOW=1793300000 "$SUBJECT" snapshot --date 2026-10-28 >/dev/null
  run rec -c '.work.board.by_project | map([.project, .opened_pts, .done_pts, .open_pts])' 2026-10-28
  assert_output '[["big",13,0,13],["demo",0,1,0]]'
}

@test "board: a day that starts with no ids to join on reads unknown, not all opened (negative control)" {
  rm -rf "$DAYLOG_NOTES_DIR"
  sheet_commit 2026-10-28T02:00:00Z '- [ ] from before ids'
  sheet_commit 2026-10-28T20:00:00Z '- [ ] from before ids #pts/3 <!-- id:dm-1 -->\n- [ ] another <!-- id:dm-2 -->'
  DAYLOG_NOW=1793300000 "$SUBJECT" snapshot --date 2026-10-28 >/dev/null
  run rec -c '.work.board | [.opened, .done, .dropped, .open_end, .open_pts]' 2026-10-28
  assert_output '[null,null,null,2,4]'
  run "$SUBJECT" show --date 2026-10-28
  assert_output --partial '- Board: - rows opened (- pts), - done (- pts), - dropped (- pts), 2 open (4 pts)'
}

@test "board: a notes that cannot weigh names the board unreadable and keeps the rest of the record" {
  printf '#!/usr/bin/env bash\necho "weigh broke" >&2; exit 3\n' > "$SANDBOX/bin/notes-broken"
  chmod +x "$SANDBOX/bin/notes-broken"
  DAYLOG_NOTES_CMD=notes-broken DAYLOG_NOW=1793300000 run "$SUBJECT" snapshot --date 2026-10-28
  assert_success
  run rec -r '.unreadable[]' 2026-10-28
  assert_output --partial 'weigh broke'
}

@test "a source that fails keeps its last value and is named, and the record is still written" {
  "$SUBJECT" snapshot --date 2026-10-28 >/dev/null
  rm "$SANDBOX/queue"
  run "$SUBJECT" snapshot --date 2026-10-28
  assert_success
  run rec -c '[.work.queue.queued, .work.phases.ticked]' 2026-10-28
  assert_output '[4,5]'
  run rec -r '.unreadable[]' 2026-10-28
  assert_output --partial 'agent-queue: '
}

@test "agents: the token snapshot's numbers, by kind and by account; absent is null and not a fault" {
  "$SUBJECT" snapshot --date 2026-10-27 >/dev/null
  run rec -c '[.agents.tokens, .agents.cost_per_merged_pr, .unreadable]' 2026-10-27
  assert_output '[null,null,[]]'
  echo '{"totals":{"context":900,"responses":3,"input":1,"cache_write":2,"cache_read":3,"cost_usd":12.5,"sessions":4},"merged_prs":5,"cost_per_merged_pr":2.5,"by_kind":{"agent":{"sessions":3,"turns":9,"cache_read":1}},"by_account":{"bnb":{"sessions":4,"cost_usd":12.5,"output":1}}}' > "$SANDBOX/tokjson-2026-10-27"
  "$SUBJECT" snapshot --date 2026-10-27 >/dev/null
  run rec -c '.agents | [.sessions, .tokens.context, .cost_usd, .merged_prs, .cost_per_merged_pr, .by_kind, .by_account]' 2026-10-27
  assert_output '[4,900,12.5,5,2.5,{"agent":{"sessions":3,"turns":9}},{"bnb":{"sessions":4,"cost_usd":12.5}}]'
}

@test "agents: outcomes are found by when the session was active, whichever month's file holds the row" {
  mkdir -p "$DAYLOG_OUTCOMES_DIR/game"
  jq -cn --argjson t "$(date -d '2026-09-30 20:00' +%s)" '{session_id: "late", updated_epoch: $t, prs: []}' > "$DAYLOG_OUTCOMES_DIR/game/2026-10.jsonl"
  "$SUBJECT" snapshot --date 2026-09-30 >/dev/null
  run rec -c '.agents.outcomes | [.sessions, .no_pr]' 2026-09-30
  assert_output '[1,1]'
}

@test "agents: outcomes count each session once, newest row, in the window, and only for a finished day" {
  mkdir -p "$DAYLOG_OUTCOMES_DIR/game"
  in_day=$(date -d '2026-10-27 12:00' +%s); before=$(date -d '2026-10-26 12:00' +%s)
  {
    jq -cn --argjson t "$in_day" '{session_id: "a", updated_epoch: $t, prs: [], edits: 1, cost_usd: 9}'
    jq -cn --argjson t "$in_day" '{session_id: "a", updated_epoch: $t, prs: [{number: 1}], prs_merged: 1, edits: 2, cost_usd: 10, corrections: {interrupts: 2}, hard_errors: {denied: 1, tool_errors: 2}, time_use: {work_min: 5}}'
    jq -cn --argjson t "$in_day" '{session_id: "b", updated_epoch: $t, prs: [], edits: 3, cost_usd: 4, time_use: {work_min: 1}}'
    jq -cn --argjson t "$in_day" '{session_id: "c", updated_epoch: $t, prs: [], edits: 0, cost_usd: 1}'
    jq -cn --argjson t "$before" '{session_id: "d", updated_epoch: $t, prs: [], edits: 1, cost_usd: 99}'
  } > "$DAYLOG_OUTCOMES_DIR/game/2026-10.jsonl"
  "$SUBJECT" snapshot --date 2026-10-27 >/dev/null
  run rec -c '.agents.outcomes | [.sessions, .no_pr, .no_pr_with_edits, .no_pr_cost_usd, .prs_merged, .interrupts, .hard_errors, .time_use.work_min]' 2026-10-27
  assert_output '[3,2,1,5,1,2,3,6]'
  "$SUBJECT" snapshot --date 2026-10-28 >/dev/null
  run rec -c .agents.outcomes 2026-10-28
  assert_output 'null'
}

@test "agents: a Codex outcome row's null counts read as 0, not a TypeError that loses the section" {
  mkdir -p "$DAYLOG_OUTCOMES_DIR/game"
  in_day=$(date -d '2026-10-27 12:00' +%s)
  {
    jq -cn --argjson t "$in_day" '{session_id: "a", updated_epoch: $t, prs: [], hard_errors: {denied: 2, tool_errors: 1}}'
    jq -cn --argjson t "$in_day" '{session_id: "b", updated_epoch: $t, prs: [], cost_usd: null, hard_errors: {denied: null, tool_errors: null}, time_use: {gate_min: null}}'
  } > "$DAYLOG_OUTCOMES_DIR/game/2026-10.jsonl"
  "$SUBJECT" snapshot --date 2026-10-27 >/dev/null
  run rec -c '[.agents.outcomes.sessions, .agents.outcomes.hard_errors, [.unreadable[] | select(startswith("outcomes"))]]' 2026-10-27
  assert_output '[2,3,[]]'
}

@test "agents: asks open and their age while the day is live; a past day keeps its last gather" {
  echo '{"sessions":[],"main":[],"asks":[{"id":"a1","project":"game","kind":"choice","question":"q","created":"2026-10-28T20:00:00Z"},{"id":"a2","project":"game","kind":"choice","question":"q","created":"2026-10-28T22:00:00Z"}]}' > "$DAYLOG_STATE"
  "$SUBJECT" snapshot --date 2026-10-28 >/dev/null
  run rec -c .agents.asks 2026-10-28
  assert_output '{"open":2,"age_h_p50":2.0,"age_h_max":3.0}'
  echo '{"sessions":[],"main":[],"asks":[]}' > "$DAYLOG_STATE"
  DAYLOG_NOW=1793300000 "$SUBJECT" snapshot --date 2026-10-28 >/dev/null
  run rec -c .agents.asks 2026-10-28
  assert_output '{"open":2,"age_h_p50":2.0,"age_h_max":3.0}'
}

@test "nightly: CI per repo from ci-failures and ci-cost lands in the record, and a later gather keeps it" {
  ci_clone
  jq '. + [{forge: "forgejo", repo: "o/fj", base: "develop", host: "fj.test", clone: null},
           {forge: "prs-only", repo: "o/work", base: "main", host: null, clone: null}]' "$SANDBOX/ci-repos" > "$SANDBOX/ci-repos.new"
  mv "$SANDBOX/ci-repos.new" "$SANDBOX/ci-repos"   # never handed to the GitHub CI readers
  mkdir -p "$PROM_TEXTFILE_DIR"
  run "$SUBJECT" nightly
  assert_success
  run rec -c '.ci.repos["O/game"] | [.runs, .red, .pass, .main, .workflows.Tests, .workflows.Lint.pass, .cost.hours.pool, .cost.quarantine.open]' 2026-10-27
  assert_output '[10,2,{"runs":9,"green":7,"pass":0.7778},{"runs":4,"red":1},{"runs":8,"green":6,"pass":0.75},1.0,3.5,6]'
  assert_equal "$(cat "$SANDBOX/cif-args")" "--repo O/game --base trunk --days 1.000000 --until 2026-10-28T07:00:00Z --json"
  local since until; since=$(date -d '2026-10-27 00:00' +%s) until=$(date -d '2026-10-28 00:00' +%s)
  assert_equal "$(cat "$SANDBOX/hub-args")" "ci pass --since $since --until $until
ci hosts --since $((until - 7 * 86400)) --until $until --last 50
ci pass --since $since --until $until --branch trunk"
  run cat "$SANDBOX/cost-args"
  assert_output --partial '--days 1.000000 --until 2026-10-28T07:00:00Z --json'
  [ ! -e "$DAYLOG_CI_CACHE/2026-10-27" ]
  "$SUBJECT" snapshot --date 2026-10-27 >/dev/null
  run rec -c '.ci.repos["O/game"].runs' 2026-10-27
  assert_output '10'
  run "$SUBJECT" show --date 2026-10-27
  assert_output --partial '- CI game: 2 red of 10 runs, 1 on main, gate wall p50 40 min, 3.5 runner-hours, 1 branches re-gated'
}

@test "nightly: a Sunday also files the week's gate changes, any other day does not" {
  mkdir -p "$PROM_TEXTFILE_DIR"
  export GATES_ARGS="$SANDBOX/gates-args"
  run "$SUBJECT" nightly --date 2026-10-26   # a Monday
  [ ! -e "$GATES_ARGS" ]
  run "$SUBJECT" nightly --date 2026-10-25   # a Sunday
  assert_equal "$(cat "$GATES_ARGS")" "gates --file --until 2026-10-25"
}

@test "a Sunday's gates report is bounded by DAYLOG_GATES_TIMEOUT, and a timeout names gates as failed" {
  mkdir -p "$PROM_TEXTFILE_DIR"
  GATES_HANG=1 DAYLOG_GATES_TIMEOUT=1 run "$SUBJECT" nightly --date 2026-10-25
  assert_failure 1
  assert_output --partial 'failed:'
  assert_output --partial 'gates'
}

@test "negative control: a failed gates report on a Sunday is named, and the nightly fails" {
  mkdir -p "$PROM_TEXTFILE_DIR"
  GATES_RC=1 run "$SUBJECT" nightly --date 2026-10-25
  assert_failure 1
  assert_output --partial 'failed:'
  assert_output --partial 'gates'
}

@test "negative control: a failed hub ci hosts is named unreadable and records no hosts" {
  mkdir -p "$PROM_TEXTFILE_DIR"
  echo 1 > "$SANDBOX/hosts-rc"
  run "$SUBJECT" nightly
  assert_failure 1
  run rec -c '.ci | [.hosts, [.unreadable[] | select(startswith("hub ci hosts"))]]' 2026-10-27
  assert_output '[null,["hub ci hosts: exit 1"]]'
}

@test "nightly: a failed hub ci pass is named unreadable and leaves the pass out, the ci-failures counts stay" {
  echo 1 > "$SANDBOX/pass-rc"
  mkdir -p "$PROM_TEXTFILE_DIR"
  run "$SUBJECT" nightly
  run rec -c '.ci | [.repos["O/game"] | .runs, has("pass"), has("workflows")], [.unreadable[] | select(startswith("hub ci pass"))]' 2026-10-27
  assert_output '[10,false,false]
["hub ci pass: exit 1"]'
}

@test "negative control: an unreadable CI repo list is named unreadable, the nightly fails, no CI reader runs" {
  rm "$SANDBOX/ci-repos"
  mkdir -p "$PROM_TEXTFILE_DIR"
  run "$SUBJECT" nightly
  assert_failure
  run rec -c '[.ci.repos, [.ci.unreadable[] | select(startswith("schedules-sync repos"))]]' 2026-10-27
  assert_output --regexp '^\[\{\},\["schedules-sync repos: cat: .*ci-repos.*No such file'
  [ ! -e "$SANDBOX/cif-args" ]
}

@test "nightly: main is the base branch's runs from hub ci pass --branch, less the green, never ci-failures' count" {
  jq -c '.base = [9,9]' "$SANDBOX/cif" > "$SANDBOX/cif2"; mv "$SANDBOX/cif2" "$SANDBOX/cif"   # an old ci-failures: ignored
  mkdir -p "$PROM_TEXTFILE_DIR"
  run "$SUBJECT" nightly
  run rec -c '.ci.repos["O/game"] | [.main, .pass.runs]' 2026-10-27
  assert_output '[{"runs":4,"red":1},9]'
}

@test "negative control: a failed hub ci pass --branch is named unreadable and leaves main out, never zero; the day's pass stays" {
  echo 1 > "$SANDBOX/pass-trunk-rc"
  mkdir -p "$PROM_TEXTFILE_DIR"
  run "$SUBJECT" nightly
  run rec -c '.ci | [.repos["O/game"] | has("main"), .pass.runs], [.unreadable[] | select(startswith("hub ci pass"))]' 2026-10-27
  assert_output '[false,9]
["hub ci pass --branch trunk: exit 1"]'
}

@test "nightly: ci-cost runs from the base branch's scripts/ tree, so a file it loads beside it is there" {
  ci_clone
  local origin="$SANDBOX/origin"
  mkdir -p "$origin/scripts/test"
  echo 'POOL = 3.5' > "$origin/scripts/test/train.py"
  cat > "$origin/scripts/ci/ci-cost.py" <<'EOF'
import os
exec(open(os.path.join(os.path.dirname(__file__), "..", "test", "train.py")).read())
print('{"hours":{"pool":%s}}' % POOL)
EOF
  git -C "$origin" add -A
  git -C "$origin" -c user.name=t -c user.email=t@t commit -qm 'ci-cost loads a sibling'
  mkdir -p "$PROM_TEXTFILE_DIR"
  run "$SUBJECT" nightly
  assert_success
  run rec -c '[.ci.repos["O/game"].cost.hours.pool, .ci.unreadable]' 2026-10-27
  assert_output '[3.5,[]]'
}

@test "nightly: the record keeps CI per workflow and host, usage, flow and the week" {
  ci_clone
  mkdir -p "$PROM_TEXTFILE_DIR"
  echo '{"totals":{"context":900,"sessions":4},"cost_per_merged_pr":2.5,"by_kind":{"agent":{"sessions":3}},"by_account":{"bnb":{"sessions":4}}}' > "$SANDBOX/tokjson-2026-10-27"
  # the ledger spells the repo in its own case; a workflow whose runs all cancelled has no pass
  echo '{"github:o/GAME":{"runs":8,"green":6,"pass":0.75,"workflows":{"Tests":{"runs":8,"green":6,"pass":0.75},"Docs":{"runs":0,"green":0,"pass":null}}}}' > "$SANDBOX/pass"
  "$SUBJECT" nightly
  run rec -c '[.ci.repos["O/game"] | .workflows.Tests.pass, .workflows.Docs.pass, .main.red, .cost.regates.branches_regated]' 2026-10-27
  assert_output '[0.75,null,1,1]'
  run rec -c '[.ci.hosts["aws-burst-1-unity-pool"].pass, .ci.hosts["mac-mini-mac"].runs, .agents.by_kind.agent.sessions, .agents.cost_per_merged_pr, .work.phases.ticked]' 2026-10-27
  assert_output '[0.84,3,3,2.5,5]'
  run jq -c '.metrics["ci.game.runs"].value' "$DAYLOG_DIR/weeks/2026-10-27.json"
  assert_output '10'
  [ ! -e "$PROM_TEXTFILE_DIR/day_log_rollup.prom" ]
}

@test "nightly: a repo it cannot read is named, the rest still closes, and the run fails so the runner reports it" {
  echo 1 > "$SANDBOX/cif-rc"
  run "$SUBJECT" nightly
  assert_failure 1
  assert_output --partial 'day-log: nightly 2026-10-27 failed: ci'
  assert_output --partial 'day-log-snapshots: ci: O/game ci-failures'   # the runner's stderr log says why
  run rec -r '.unreadable[]' 2026-10-27
  assert_output --partial 'ci O/game ci-failures'
  [ -s "$DAYLOG_DIR/weeks/2026-10-27.json" ]
}

@test "nightly: a partial ci-failures read is kept, named with the read that failed, and fails the run" {
  echo 3 > "$SANDBOX/cif-rc"
  jq '.partial = true | .partial_why = "gh run view -R: HTTP 502: Bad Gateway"' "$SANDBOX/cif" > "$SANDBOX/cif2"; mv "$SANDBOX/cif2" "$SANDBOX/cif"
  run "$SUBJECT" nightly
  assert_failure 1
  assert_output --partial 'day-log-snapshots: ci: O/game ci-failures: partial: gh run view -R: HTTP 502: Bad Gateway'
  run rec -c '.ci.repos["O/game"].runs' 2026-10-27
  assert_output '10'
  run rec -r '.unreadable[]' 2026-10-27
  assert_output --partial 'ci-failures: partial: gh run view -R: HTTP 502'
}

@test "negative control: a partial read from a ci-failures with no partial_why still names it partial" {
  echo 3 > "$SANDBOX/cif-rc"
  jq '.partial = true' "$SANDBOX/cif" > "$SANDBOX/cif2"; mv "$SANDBOX/cif2" "$SANDBOX/cif"
  run "$SUBJECT" nightly
  assert_failure 1
  assert_output --partial 'day-log-snapshots: ci: O/game ci-failures: partial'
  refute_output --partial 'partial: '
}

@test "nightly refuses a day that is not over" {
  run "$SUBJECT" nightly --date 2026-10-28
  assert_failure 2
  assert_output --partial 'not over yet'
  [ ! -e "$SANDBOX/cif-args" ]
}

week_fixture() {
  mkdir -p "$DAYLOG_DIR"
  for d in 14 15 16 17 18 19 20; do
    day_record 2026-10-$d '.merged = [{}] | .agents.merged_prs = 1 | .agents.cost_usd = 5 | .work.queue = {done: 1, lead_minutes: {p50: 10}} | .work.board = {opened: 1, closed: 0, open_end: 3}
      | .ci.repos["O/game"] = {runs: 10, red: 5, pass: {runs: 10, green: 5}, workflows: {Tests: {runs: 10, green: 5}}}'
  done
  for d in 21 22 23 24 25 26 27; do
    day_record 2026-10-$d ".merged = [{}, {}] | .agents.merged_prs = 2 | .agents.cost_usd = 10 | .work.queue = {done: 2, lead_minutes: {p50: ($d - 20)}} | .work.board = {opened: 2, closed: 1, open_end: $d}
      | .work.stages = {stages: {\"NEEDS:ask\": {minutes: 10}}, prs: {open_to_merged: {p50: $d}}}
      | .ci.repos[\"O/game\"] = {runs: 10, red: 1, pass: {runs: 10, green: 9}, workflows: {Tests: {runs: 10, green: 9}}}"
  done
  # the rollup answers sessions; its $999 cost is never the week's (negative control)
  cat > "$SANDBOX/bin/usage-stub" <<EOF
#!/usr/bin/env bash
echo "\$*" >> "$SANDBOX/rollup-args"
[ "\$1" = rollup ] || exit 0
case "\$3" in
  $(date -d 2026-10-21 +%s)) printf 'game\t3\t1\t1\t999\t0\nTOTAL\t3\t1\t1\t999.00\t0\n' ;;
  *) printf 'TOTAL\t2\t1\t1\t999.00\t0\n' ;;
esac
EOF
}

@test "week: sums, medians of daily values, last gauges, ratios from sums, against the 7 days before" {
  week_fixture
  run "$SUBJECT" week --date 2026-10-27 --json
  assert_success
  v() { jq -c "$1" <<<"$output"; }
  assert_equal "$(v '[.start, .end, .prev_start, .prev_end, .days_present, .prev_days_present]')" '["2026-10-21","2026-10-27","2026-10-14","2026-10-20",7,7]'
  assert_equal "$(v '.metrics.merged | [.value, .prev, .delta, .pct]')" '[14,7,7,100.0]'
  assert_equal "$(v '.metrics["queue.lead_p50_min"] | [.value, .prev, .delta]')" '[4,10,-6]'
  assert_equal "$(v '.metrics["board.open"] | [.value, .prev]')" '[27,3]'
  assert_equal "$(v '.metrics["ci.game.pass"] | [.value, .prev, .delta]')" '[0.9,0.5,0.4]'
  assert_equal "$(v '.metrics["ci.game.pass.Tests"] | [.value, .prev]')" '[0.9,0.5]'
  assert_equal "$(v '[.metrics["stages.ask_min"].value, .metrics["stages.pr_to_merge_p50_min"].value]')" '[70,24]'
  day_record 2026-10-25 '.ci.repos["K/.dotfiles"] = {runs: 4, red: 4}'   # gathered before hub ci pass: left out
  day_record 2026-10-26 '.ci.repos["K/.dotfiles"] = {runs: 4, red: 1, pass: {runs: 4, green: 3}}'
  run "$SUBJECT" week --date 2026-10-27 --line
  assert_output --partial 'dotfiles pass 75%'
}

@test "week: sessions come from one read of the whole window, so a session is not counted once per day; cost is the days' fleet cost summed" {
  week_fixture
  mkdir -p "$DAYLOG_OUTCOMES_DIR/game"
  mon=$(date -d '2026-10-26 12:00' +%s); tue=$(date -d '2026-10-27 12:00' +%s)
  {
    jq -cn --argjson t "$mon" '{session_id: "spans", updated_epoch: $t, observed: 1, prs: []}'
    jq -cn --argjson t "$tue" '{session_id: "spans", updated_epoch: $t, observed: 2, prs: [{number: 1}]}'
    jq -cn --argjson t "$tue" '{session_id: "idle", updated_epoch: $t, observed: 1, prs: []}'
  } > "$DAYLOG_OUTCOMES_DIR/game/2026-10.jsonl"
  run "$SUBJECT" week --date 2026-10-27 --json
  assert_equal "$(jq -c '.metrics["sessions.total"] | [.value, .prev, .delta]' <<<"$output")" '[3,2,1]'
  assert_equal "$(jq -c '.metrics["sessions.no_pr"].value' <<<"$output")" 1
  assert_equal "$(jq -c '.metrics.cost_usd | [.value, .prev, .delta]' <<<"$output")" '[70,35,35]'
  assert_equal "$(jq -c '.metrics.cost_per_merged_pr | [.value, .prev]' <<<"$output")" '[5.0,5.0]'
  assert_equal "$(grep -c '^rollup' "$SANDBOX/rollup-args")" 2
  jq 'del(.agents)' "$DAYLOG_DIR/2026-10-27.json" > "$SANDBOX/r"; mv "$SANDBOX/r" "$DAYLOG_DIR/2026-10-27.json"
  run "$SUBJECT" week --date 2026-10-27 --json
  assert_equal "$(jq -c '.metrics.cost_per_merged_pr | [.value, .prev, .delta]' <<<"$output")" '[null,5.0,null]'
}

@test "week: fewer days read on one side shows the values but no delta (negative control)" {
  week_fixture
  rm "$DAYLOG_DIR/2026-10-14.json"
  jq 'del(.work.queue)' "$DAYLOG_DIR/2026-10-27.json" > "$SANDBOX/r"; mv "$SANDBOX/r" "$DAYLOG_DIR/2026-10-27.json"
  run "$SUBJECT" week --date 2026-10-27 --json
  assert_equal "$(jq -c '.metrics.merged | [.value, .prev, .days, .prev_days, .delta, .pct]' <<<"$output")" '[14,6,7,6,null,null]'
  assert_equal "$(jq -c '.metrics["queue.done"] | [.days, .prev_days, .delta]' <<<"$output")" '[6,6,6]'
}

@test "week: the line and the table say what moved; with no date it reads the newest stored week" {
  week_fixture
  run "$SUBJECT" week --date 2026-10-27 --line
  assert_output 'week to 2026-10-27 (7 of 7 days): 14 merged (+7), 14 queue items done (+7), board +14/-7, $70 (+$35), game pass 90% (+40 pts)'
  run "$SUBJECT" week --date 2026-10-27
  assert_line --index 0 '# What moved, 2026-10-21 to 2026-10-27'
  assert_output --partial '| merged | 14 | 7 | +7 (+100%) |'
  "$SUBJECT" week --date 2026-10-27 --write >/dev/null
  rm "$DAYLOG_DIR/2026-10-2"?.json
  run "$SUBJECT" week --line
  assert_output --partial '14 merged (+7)'
}

@test "nightly under agentctl declares WORKED, so the runner is not promoted to STALLED" {
  ci_clone
  mkdir -p "$PROM_TEXTFILE_DIR"
  AGENTCTL_NAME=token-usage AGENTCTL_STATE_DIR="$SANDBOX/astate" run "$SUBJECT" nightly
  assert_success
  assert_equal "$(cat "$SANDBOX/astate/token-usage/last-outcome")" WORKED
}

@test "nightly under agentctl declares FAILED when a part fails" {
  echo 1 > "$SANDBOX/cif-rc"
  AGENTCTL_NAME=token-usage AGENTCTL_STATE_DIR="$SANDBOX/astate" run "$SUBJECT" nightly
  assert_failure 1
  assert_equal "$(cat "$SANDBOX/astate/token-usage/last-outcome")" FAILED
  run tail -n 1 "$SANDBOX/astate/token-usage/activity.log"
  assert_output --partial 'why: day-log nightly 2026-10-27 rc=1, failed: ci'
}

@test "nightly names every step that failed, in run order" {
  echo 1 > "$SANDBOX/cif-rc"; echo 1 > "$SANDBOX/snap-rc"
  AGENTCTL_NAME=token-usage AGENTCTL_STATE_DIR="$SANDBOX/astate" run "$SUBJECT" nightly
  assert_failure 1
  assert_output --partial 'day-log: nightly 2026-10-27 failed: tokens ci'
  run tail -n 1 "$SANDBOX/astate/token-usage/activity.log"
  assert_output --partial 'rc=1, failed: tokens ci'
}

@test "nightly by hand writes no runner outcome" {
  ci_clone
  mkdir -p "$PROM_TEXTFILE_DIR"
  AGENTCTL_STATE_DIR="$SANDBOX/astate" run env -u AGENTCTL_NAME "$SUBJECT" nightly
  assert_success
  [ ! -e "$SANDBOX/astate" ]
}

@test "agents.runners: every pass from 20:00 to 07:00 in time order, 19:59 and 07:00 left out, priced, its EFFECT and score" {
  night
  "$SUBJECT" snapshot --date 2026-10-28 >/dev/null
  run rec -c .unreadable 2026-10-28
  assert_output '[]'
  run rec -r '.agents.runners | .from, .to' 2026-10-28
  assert_output "$(date -d '2026-10-27 20:00' +%s)
$(date -d '2026-10-28 07:00' +%s)"
  run rec -c '[.agents.runners.passes[] | [(.at | strflocaltime("%H:%M")), .name, .verdict, .cost_usd, .effect, .score]]' 2026-10-28
  assert_output '[["22:00","inbox-triage","NOOP",null,"acts","93% untouched"],["03:04","dream","WORKED",8.22,"acts","-"],["03:42","token-usage","FAILED",null,"none","-"],["05:00","fleet-dispatch","WORKED",null,"acts","-"],["06:30","fleet-dispatch","BLOCKED",null,"acts","-"],["06:59","fleet-dispatch","BLOCKED",null,"acts","-"]]'
  run "$SUBJECT" show --date 2026-10-28
  assert_line '- Asks: 0 open, oldest - h'
  assert_line '- Last night (20:00-07:00): 6 passes, 1 failed, 2 blocked, $8.22 in calls'
  assert_line '  - 22:00 inbox-triage           NOOP      -      acts   93% untouched'
  assert_line '  - 03:04 dream                  WORKED    $8.22  acts   -'
  assert_line '  - 03:42 token-usage            FAILED    -      none   -'
  assert_line '  - 05:00 fleet-dispatch x3      2 BLOCKED, 1 WORKED -      acts   -'
  # Under the Sessions and Asks lines, in the Flow section.
  local asks night
  asks=$(grep -n '^- Asks:' <<<"$output" | cut -d: -f1); night=$(grep -n '^- Last night' <<<"$output" | cut -d: -f1)
  [ "$night" -eq $((asks + 1)) ]
}

@test "agents.runners headline: a night with no bad or waiting verdict says all ok; each flagged class counts in agent-proof.sh's order, a zero left out" {
  mkdir -p "$DAYLOG_AGENTS_DIR"
  run_row '2026-10-27 22:00' dream WORKED
  run_row '2026-10-28 03:00' inbox-triage NOOP
  "$SUBJECT" snapshot --date 2026-10-28 >/dev/null
  run "$SUBJECT" show --date 2026-10-28
  assert_line '- Last night (20:00-07:00): 2 passes, all ok, no call priced'
  run_row '2026-10-28 04:00' dream BLOCKED
  run_row '2026-10-28 05:00' dream STALLED
  "$SUBJECT" snapshot --date 2026-10-28 >/dev/null
  run "$SUBJECT" show --date 2026-10-28
  assert_line '- Last night (20:00-07:00): 4 passes, 1 stalled, 1 blocked, no call priced'
}

@test "agents.runners negative controls: no runs.jsonl is no passes, an unreadable judge-eval is ?, a broken log keeps the last rollup" {
  "$SUBJECT" snapshot --date 2026-10-28 >/dev/null
  run rec -c '[.unreadable, .agents.runners.passes]' 2026-10-28
  assert_output '[[],[]]'
  run "$SUBJECT" show --date 2026-10-28
  assert_line '- Last night: no runner passes'
  night
  rm "$SANDBOX/judge"
  "$SUBJECT" snapshot --date 2026-10-28 >/dev/null
  run rec -c '[.agents.runners.passes[].score] | unique' 2026-10-28
  assert_output '["?"]'
  echo 'not json' >> "$DAYLOG_RUNS"
  "$SUBJECT" snapshot --date 2026-10-28 >/dev/null
  run rec -c '[(.unreadable[] | select(startswith("runners:")) | .[0:8]), (.agents.runners.passes | length)]' 2026-10-28
  assert_output '["runners:",6]'
}

# who_items: a day of queue items, one of each way a PR or a trainee row ends
who_items() {
  { pr game 1 'feat: a claude run' 2026-10-28T20:00:00Z
    pr game 2 'docs: a trainee diff a batch review landed' 2026-10-28T19:00:00Z
    pr game 3 'fix: a trainee PR a lander landed' 2026-10-28T18:00:00Z
    pr game 4 'fix: a trainee row Claude redid' 2026-10-28T17:00:00Z
    pr game 5 'chore: no item carries it' 2026-10-28T16:00:00Z; } | merged
  printf '%s\n' \
    '{"slug":"own","outcome":"landed","pr":"o/game#1","agent":"claude","model":"opus","state":"done","status":"ok","finished":"2026-10-28T20:00:00Z"}' \
    '{"slug":"batched","outcome":"landed","pr":"o/game#2","agent":"ocfree","model":"beam","trainee":"ocfree:beam","state":"done","status":"ok","finished":"2026-10-28T19:00:00Z"}' \
    '{"slug":"landed","outcome":"landed","pr":"o/game#3","agent":"claude","model":"sonnet","trainee":"nim:glm","pr_owner":"land","state":"done","status":"ok","finished":"2026-10-28T18:00:00Z"}' \
    '{"slug":"redone","outcome":"landed","pr":"o/game#4","agent":"claude","model":"sonnet","trainee":"opencode-go:glm","state":"done","status":"ok","finished":"2026-10-28T17:00:00Z"}' \
    '{"slug":"broke","row":"p:ar-9","agent":"nim","model":"glm","trainee":"nim:glm","state":"done","status":"failed","end_reason":"provider","finished":"2026-10-28T15:00:00Z"}' \
    '{"slug":"waits","row":"p:ar-8","agent":"ocfree","model":"beam","trainee":"ocfree:beam","state":"review"}' \
    '{"slug":"old","row":"p:ar-7","agent":"nim","model":"glm","trainee":"nim:glm","state":"done","status":"failed","finished":"2026-10-26T15:00:00Z"}' \
    '{"slug":"trainee-batch-1","tags":"trainee-review trainee-batch","agent":"claude","model":"opus","queued":"2026-10-28T10:00:00Z","task":"Review.\n\n## Queue item batched\n\nThe trainee ran it.\n\n## Queue item waits\n"}' > "$SANDBOX/items"
}

@test "who: a merged PR is credited to its item's harness:model, a trainee diff to the trainee with who reviewed it" {
  who_items
  run "$SUBJECT" snapshot --date 2026-10-28
  assert_success
  run rec -r '.merged | sort_by(.number)[] | [.number, .author, .reviewer] | map(. // "-") | @tsv' 2026-10-28
  assert_output "$(printf '%s\n' '1	claude:opus	-' '2	ocfree:beam	claude:opus' '3	nim:glm	claude:sonnet' \
    '4	claude:sonnet	-' '5	-	-')"
}

@test "who: a trainee row Claude redid is Claude's PR, and the trainee is sent back (negative control for the batch credit)" {
  who_items
  "$SUBJECT" snapshot --date 2026-10-28
  run rec -c '.work.by_agent["opencode-go:glm"], .work.by_agent["claude:sonnet"]' 2026-10-28
  assert_output '{"merged":0,"waiting_review":0,"sent_back":1,"failed":0}
{"merged":1,"waiting_review":0,"sent_back":0,"failed":0}'
}

@test "who: the tally is merged, waiting for review, sent back and failed per agent, a row counted on the day it closed" {
  who_items
  "$SUBJECT" snapshot --date 2026-10-28
  run rec -cS '.work.by_agent' 2026-10-28
  assert_output '{"claude:opus":{"failed":0,"merged":1,"sent_back":0,"waiting_review":0},"claude:sonnet":{"failed":0,"merged":1,"sent_back":0,"waiting_review":0},"nim:glm":{"failed":1,"merged":1,"sent_back":0,"waiting_review":0},"no item":{"failed":0,"merged":1,"sent_back":0,"waiting_review":0},"ocfree:beam":{"failed":0,"merged":1,"sent_back":0,"waiting_review":1},"opencode-go:glm":{"failed":0,"merged":0,"sent_back":1,"waiting_review":0}}'
  run rec -r '.trainee[] | [.row, .outcome, .author, .reviewer, .why] | map(. // "-") | @tsv' 2026-10-28
  assert_output "$(printf '%s\n' 'ar-9	failed	nim:glm	-	provider' 'redone	sent_back	opencode-go:glm	-	-' \
    'landed	merged	nim:glm	claude:sonnet	-' 'batched	merged	ocfree:beam	claude:opus	-' 'ar-8	waiting_review	ocfree:beam	claude:opus	-')"
}

@test "who: a past day keeps the rows it last saw waiting and counts none it was not asked about" {
  who_items
  DAYLOG_NOW=1793127600 "$SUBJECT" snapshot --date 2026-10-27    # noon on the 27th, live
  run rec -c '[.trainee[].outcome]' 2026-10-27
  assert_output '["waiting_review"]'
  DAYLOG_NOW=1793228400 "$SUBJECT" snapshot --date 2026-10-27    # now a past day: the same row, not a new read
  run rec -c '[.trainee[].outcome]' 2026-10-27
  assert_output '["waiting_review"]'
  run rec -c '.work.by_agent["nim:glm"]' 2026-10-27
  assert_output null
}

@test "who: show lists the author on every PR line, the By agent table with the week in brackets, and each trainee row" {
  who_items
  run "$SUBJECT" show --date 2026-10-28
  assert_success
  assert_line --partial '- A trainee diff a batch review landed (12:00, ocfree:beam, batched) [game#2]'
  assert_line --partial '- No item carries it (09:00, no item) [game#5]'
  assert_line '| ocfree:beam | 1 (1) | 1 (1) | 0 (0) | 0 (0) |'
  assert_line '| opencode-go:glm | 0 (0) | 0 (0) | 1 (1) | 0 (0) |'
  assert_line '- ar-9: failed on nim:glm (provider)'
  assert_line '- batched: merged on ocfree:beam, reviewed by claude:opus game#2'
}

@test "who: the week adds the days' merged, sent back and failed, and waiting review is the end day's own" {
  who_items
  "$SUBJECT" snapshot --date 2026-10-28
  jq '.work.by_agent = {"nim:glm": {merged: 2, waiting_review: 3, sent_back: 1, failed: 0}}' "$DAYLOG_DIR/2026-10-28.json" > "$SANDBOX/r"
  cp "$SANDBOX/r" "$DAYLOG_DIR/2026-10-27.json"
  run "$REPO_ROOT/.local/lib/day-log-snapshots.py" agents --date 2026-10-28
  assert_success
  run jq -c '.["nim:glm"]' <<<"$output"
  assert_output '{"merged":3,"waiting_review":0,"sent_back":1,"failed":1}'
}

@test "who: the week metrics carry each agent's counts, a day with no tally is not read and not zero" {
  who_items
  "$SUBJECT" snapshot --date 2026-10-28
  jq 'del(.work.by_agent)' "$DAYLOG_DIR/2026-10-28.json" > "$SANDBOX/r"
  cp "$SANDBOX/r" "$DAYLOG_DIR/2026-10-27.json"
  run "$REPO_ROOT/.local/lib/day-log-snapshots.py" week --date 2026-10-28 --json
  assert_success
  run jq -c '[.metrics["agent.ocfree:beam.merged"].value, .metrics["agent.ocfree:beam.merged"].days]' <<<"$output"
  assert_output '[1,1]'
}

@test "who: a queue that cannot be read keeps the authors the last record held and names it" {
  who_items
  "$SUBJECT" snapshot --date 2026-10-28
  rm "$SANDBOX/items"
  run "$SUBJECT" snapshot --date 2026-10-28
  assert_success
  run rec -c '[[.merged | sort_by(.number)[] | .author], .unreadable, .work.by_agent["ocfree:beam"].merged]' 2026-10-28
  assert_output '[["claude:opus","ocfree:beam","nim:glm","claude:sonnet",null],["queue ledger"],1]'
}

@test "who: a row waiting on a past day's last live record and closed since is one row, not two" {
  who_items
  DAYLOG_NOW=1793214000 "$SUBJECT" snapshot --date 2026-10-28    # live: ar-8 waits
  printf '%s\n' '{"slug":"waits","row":"p:ar-8","agent":"ocfree","model":"beam","trainee":"ocfree:beam","state":"done","status":"failed","finished":"2026-10-28T22:00:00Z"}' >> "$SANDBOX/items"
  grep -v '"slug":"waits".*"state":"review"' "$SANDBOX/items" > "$SANDBOX/i2" && cp "$SANDBOX/i2" "$SANDBOX/items"
  DAYLOG_NOW=1793300000 "$SUBJECT" snapshot --date 2026-10-28
  run rec -c '[.trainee[] | select(.row == "ar-8") | .outcome]' 2026-10-28
  assert_output '["failed"]'
}

@test "who: an item with no model still counts for its trainee pair, and a row Claude is redoing waits on no one" {
  who_items
  printf '%s\n' \
    '{"slug":"bare","row":"p:ar-6","agent":"nim","trainee":"nim:glm","state":"review"}' \
    '{"slug":"redoing","row":"p:ar-5","agent":"claude","model":"sonnet","trainee":"nim:glm","state":"review"}' >> "$SANDBOX/items"
  DAYLOG_NOW=1793214000 "$SUBJECT" snapshot --date 2026-10-28
  run rec -c '[.trainee[] | select(.row == "ar-6" or .row == "ar-5") | .row]' 2026-10-28
  assert_output '["ar-6"]'
}

@test "who: a record from before authors existed shows its PR lines without inventing one" {
  who_items
  "$SUBJECT" snapshot --date 2026-10-28
  jq 'del(.merged[].author)' "$DAYLOG_DIR/2026-10-28.json" > "$DAYLOG_DIR/2026-10-27.json"
  run "$SUBJECT" show --date 2026-10-27
  assert_success
  assert_line --partial '- A claude run (13:00, own) [game#1]'
  refute_line --partial 'no item) [game#1]'
  assert_line --partial '- No item carries it (09:00, no item) [game#5]'
}

@test "week: a week whose records split done from dropped says rows and points of each, never one closed figure" {
  week_fixture
  for f in "$DAYLOG_DIR"/2026-10-2[1-7].json; do
    jq '.work.board += {done: 1, dropped: 0, opened_pts: 3, done_pts: 2, dropped_pts: 0}' "$f" > "$SANDBOX/r"; mv "$SANDBOX/r" "$f"
  done
  run "$SUBJECT" week --date 2026-10-27 --line
  assert_output --partial 'board +14 (21 pts), 7 done (14 pts), 0 dropped (0 pts)'
  refute_output --partial 'board +14/-7'
}

@test "a failed snapshot names the step that failed and gather's stderr, leaves no record and does not exit 0 (ar-7948)" {
  printf '#!/usr/bin/env bash\ncat >/dev/null; echo "boom: enrich could not read x" >&2; exit 3\n' > "$SANDBOX/bin/enrich-fail"
  chmod +x "$SANDBOX/bin/enrich-fail"
  DAYLOG_SNAPSHOTS="$SANDBOX/bin/enrich-fail" run "$SUBJECT" snapshot --date 2026-10-28
  assert_failure
  assert_output --partial 'gather: snapshots enrich'
  assert_output --partial 'exited 3'
  assert_output --partial 'snapshot step gather failed'
  assert_output --partial 'boom: enrich could not read x'
  assert_output --partial 'could not write'
  [ ! -e "$DAYLOG_DIR/2026-10-28.json" ]
  [ -z "$(ls "$DAYLOG_DIR"/*.tmp 2>/dev/null)" ]
  [ -s "$DAYLOG_DIR/2026-10-28.json.err" ]
}

@test "a gather that writes no schema names the schema check, and the next good snapshot clears the stderr file (ar-7948)" {
  printf '#!/usr/bin/env bash\ncat >/dev/null; echo "{}"\n' > "$SANDBOX/bin/enrich-empty"
  chmod +x "$SANDBOX/bin/enrich-empty"
  DAYLOG_SNAPSHOTS="$SANDBOX/bin/enrich-empty" run "$SUBJECT" snapshot --date 2026-10-28
  assert_failure
  assert_output --partial 'snapshot step schema check failed'
  assert_output --partial 'could not write'
  run "$SUBJECT" snapshot --date 2026-10-28
  assert_success
  [ ! -e "$DAYLOG_DIR/2026-10-28.json.err" ]
}

@test "an enrich that dies before reading its input is named, not the jq stage it leaves at SIGPIPE (ar-7948)" {
  printf '#!/usr/bin/env bash\necho "import error" >&2; exit 1\n' > "$SANDBOX/bin/enrich-early"
  chmod +x "$SANDBOX/bin/enrich-early"
  DAYLOG_SNAPSHOTS="$SANDBOX/bin/enrich-early" run "$SUBJECT" snapshot --date 2026-10-28
  assert_failure
  assert_output --partial 'snapshots enrich'
  assert_output --partial 'import error'
}
