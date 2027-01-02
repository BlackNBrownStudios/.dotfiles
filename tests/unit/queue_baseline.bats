#!/usr/bin/env bats
# queue-baseline: the CPU, call-count and latency numbers the agent-queue Rust port is measured
# against (epic ar-8003, P2). Fixtures stand in for the journal,
# the transcripts and the agent-queue binary; QB_NOW pins the window.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  QB="$REPO_ROOT/.local/bin/queue-baseline"
  export QB_NOW="2026-12-07T12:00:00"
  cat > "$SANDBOX/journal.txt" <<'J'
2026-12-07T11:00:00 host systemd[1]: fleet-state.service: Consumed 1min 6.5s CPU time over 1min 17s wall clock time, 641.2M memory peak.
2026-12-07T11:00:00 host systemd[1]: fleet-state.service: Consumed 3.5s CPU time over 4s wall clock time, 100M memory peak.
2026-12-07T11:00:00 host systemd[1]: agent-web.service: Consumed 1h 2min 500ms CPU time over 2h wall clock time, 2G memory peak.
2026-12-07T11:00:00 host systemd[1]: agent-x-1.scope: Consumed 10s CPU time over 20s wall clock time, 1M memory peak.
2026-12-07T11:00:00 host systemd[1]: agent-x-2.scope: Consumed 5s CPU time over 20s wall clock time, 1M memory peak.
not a consumed line
J
  mkdir -p "$SANDBOX/proj/p1"
  cat > "$SANDBOX/proj/p1/s.jsonl" <<'J'
{"timestamp":"2026-12-07T10:00:00","sessionId":"s1","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"agent-queue show foo && AQ_X=1 agent-queue move foo done"}}]}}
{"timestamp":"2026-12-07T10:00:00","sessionId":"s2","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"agent-queue show foo && AQ_X=1 agent-queue move foo done"}}]}}
{"timestamp":"2026-12-07T10:10:00","sessionId":"s1","message":{"content":[{"type":"tool_use","id":"t2","name":"Bash","input":{"command":"if timeout 5 agent-queue claim a; then ~/.local/bin/agent-queue next; fi"}}]}}
{"timestamp":"2026-12-07T10:20:00","sessionId":"s1","message":{"content":[{"type":"tool_use","id":"t3","name":"Bash","input":{"command":"cat <<'X'\nagent-queue add inside a heredoc\nX\nagent-queue requeue z"}}]}}
{"timestamp":null,"message":{"content":[]}}
{"timestamp":"2026-12-07T10:05:00","message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":"echo 'agent-queue lib is bash'"}}]}}
{"timestamp":"2026-12-05T10:00:00","message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":"agent-queue list"}}]}}
{"timestamp":"2026-12-07T11:00:00","message":{"content":[{"type":"tool_use","name":"Read","input":{"command":"agent-queue set x"}}]}}
J
  printf '#!/usr/bin/env bash\nexit 0\n' > "$SANDBOX/bin/fake-aq"
  chmod +x "$SANDBOX/bin/fake-aq"
}

@test "cpu sums Consumed lines per unit, folds scopes, ranks by CPU" {
  QB_JOURNAL="$SANDBOX/journal.txt" run "$QB" cpu --json
  assert_success
  jq -e '.stopped["fleet-state.service"].cpu_s == 70' <<<"$output"
  [ "$(jq -r '.stopped["fleet-state.service"].runs' <<<"$output")" = 2 ]
  jq -e '.stopped["agent-web.service"].cpu_s == 3720.5' <<<"$output"
  jq -e '.stopped["(session scopes)"].cpu_s == 15' <<<"$output"
  jq -e '.stopped["agent-web.service"].mem_peak_b == 2147483648' <<<"$output"
}

@test "cpu negative control: a unit absent from the journal is absent from the table" {
  QB_JOURNAL="$SANDBOX/journal.txt" run "$QB" cpu --json
  assert_success
  [ "$(jq -r '.stopped | has("sentinel.service")' <<<"$output")" = false ]
}

@test "calls counts command-position calls inside the window, once per tool_use id" {
  QB_PROJECTS="$SANDBOX/proj" run "$QB" calls --hours 24 --json
  assert_success
  jq -e '.calls == 5 and .sessions == 1 and .verbs.show == 1 and .verbs.move == 1' <<<"$output"
  jq -e '.verbs.claim == 1 and .verbs.next == 1 and .verbs.requeue == 1' <<<"$output"
}

@test "calls negative control: prose, a non-Bash tool and an old call are not counted" {
  QB_PROJECTS="$SANDBOX/proj" run "$QB" calls --hours 24 --json
  assert_success
  [ "$(jq -r '.verbs | has("lib") or has("list") or has("set") or has("add")' <<<"$output")" = false ]
}

@test "latency times each hot read verb" {
  QB_AQ="$SANDBOX/bin/fake-aq" run "$QB" latency --runs 3 --json
  assert_success
  [ "$(jq -r 'keys | length' <<<"$output")" = 4 ]
  [ "$(jq -r '."list --json".runs' <<<"$output")" = 3 ]
}

@test "latency leaves a failing verb out and says so" {
  printf '#!/usr/bin/env bash\n[ "$1" = mine ] && exit 2\nexit 0\n' > "$SANDBOX/bin/half-aq"
  chmod +x "$SANDBOX/bin/half-aq"
  QB_AQ="$SANDBOX/bin/half-aq" run "$QB" latency --runs 2 --json
  assert_success
  jq -e '.mine.runs == 0 and .mine.failed == 2 and (.mine | has("p50_ms") | not) and .["list --json"].runs == 2' <<<"$output"
}

@test "latency exits non-zero when the binary is missing" {
  QB_AQ="$SANDBOX/bin/nope" run "$QB" latency --runs 1
  assert_failure
  assert_output --partial 'cannot run'
}

@test "cpu refuses an empty window instead of printing a zero baseline" {
  : > "$SANDBOX/empty.txt"
  QB_JOURNAL="$SANDBOX/empty.txt" run "$QB" cpu
  assert_failure
  assert_output --partial 'no Consumed lines'
}

@test "cpu reads weeks and months in a systemd timespan" {
  echo '2026-12-07T12:00:00 host systemd[1]: long.service: Consumed 1w 1d CPU time over 2month wall clock time, 1M memory peak.' > "$SANDBOX/long.txt"
  # 1461 hours is the two months, so the whole run is inside the window.
  QB_JOURNAL="$SANDBOX/long.txt" run "$QB" cpu --hours 1461 --json
  assert_success
  jq -e '.stopped["long.service"] | .cpu_s == 691200 and .wall_s == 5259600' <<<"$output"
}

@test "cpu --record appends the run to the perf store, the running instance added to its unit" {
  export AGENT_STORE_DIR="$SANDBOX/store"
  echo '{"agent-web.service":{"uptime_s":3600,"cpu_s":100,"cpu_pct":2.8},"only-up.service":{"uptime_s":60,"cpu_s":6,"cpu_pct":10}}' > "$SANDBOX/running.json"
  QB_JOURNAL="$SANDBOX/journal.txt" QB_RUNNING="$SANDBOX/running.json" run "$QB" cpu --record P91
  assert_success
  f="$SANDBOX/store/perf/cpu.jsonl"
  [ "$(wc -l < "$f")" -eq 1 ]
  # agent-web: the stopped run (3720.5 s over 2h) plus the running one (100 s over 1h).
  jq -e '.label == "P91" and .at == "2026-12-07T12:00:00" and .hours == 24' "$f"
  jq -e '.units["agent-web.service"] | .runs == 2 and .cpu_s == 3820.5 and .wall_s == 10800 and .running' "$f"
  jq -e '.units["only-up.service"] | .runs == 1 and .cpu_s == 6 and .running' "$f"
  # Negative control: a unit with no running instance stays as the journal counted it.
  jq -e '.units["fleet-state.service"] | .runs == 2 and .cpu_s == 70 and (.running | not)' "$f"
}

@test "cpu counts a run that began before the window only for its share inside it" {
  export AGENT_STORE_DIR="$SANDBOX/store"
  # Stopped 12h into the 24h window after 48h up: a quarter of its CPU. The running one is up 240h: a tenth.
  echo '2026-12-07T00:00:00 host systemd[1]: old.service: Consumed 400s CPU time over 2d wall clock time, 1M memory peak.' > "$SANDBOX/old.txt"
  echo '{"up.service":{"uptime_s":864000,"cpu_s":5000,"cpu_pct":0.6}}' > "$SANDBOX/running.json"
  QB_JOURNAL="$SANDBOX/old.txt" QB_RUNNING="$SANDBOX/running.json" run "$QB" cpu --record P41
  assert_success
  f="$SANDBOX/store/perf/cpu.jsonl"
  jq -e '.total_cpu_s == 100' "$f"
  jq -e '.units["old.service"] | .cpu_s == 100 and .wall_s == 43200' "$f"
  jq -e '.units["up.service"] | .cpu_s == 500 and .wall_s == 86400' "$f"
}

@test "cpu reads the UTC offset journalctl prints, and refuses a line with no time" {
  # 12:00 at +00:00 in a UTC run is the window's end: a 48h run has half its life inside.
  echo '2026-12-07T14:00:00+02:00 host systemd[1]: old.service: Consumed 400s CPU time over 2d wall clock time.' > "$SANDBOX/tz.txt"
  TZ=UTC QB_JOURNAL="$SANDBOX/tz.txt" run "$QB" cpu --json
  assert_success
  jq -e '.stopped["old.service"].cpu_s == 200' <<<"$output"
  echo 'old.service: Consumed 400s CPU time over 2d wall clock time.' > "$SANDBOX/bare.txt"
  QB_JOURNAL="$SANDBOX/bare.txt" run "$QB" cpu --json
  assert_failure
  assert_output --partial 'no ISO time'
}

@test "cpu --from-json records a saved run, and refuses one with no label" {
  export AGENT_STORE_DIR="$SANDBOX/store"
  echo '{"hours":24,"total_cpu_s":583950,"note":"from the doc","stopped":{"agent-web.service":{"runs":54,"cpu_s":80564.5}}}' > "$SANDBOX/p2.json"
  QB_NOW="2026-12-07T11:47:00" QB_JOURNAL="$SANDBOX/empty-unread.txt" run "$QB" cpu --from-json "$SANDBOX/p2.json" --record P2
  assert_success
  jq -e '.label == "P2" and .note == "from the doc" and .units["agent-web.service"].wall_s == 0' "$SANDBOX/store/perf/cpu.jsonl"
  run "$QB" cpu --from-json "$SANDBOX/p2.json"
  assert_failure
  assert_output --partial 'needs --record'
}

# runtime and load (stages.md evidence, ar-6544): fakes log their HOME and argv, so a test sees which
# home each write went to.
qb_fakes() {
  mkdir -p "$SANDBOX/live/.config/agentctl" "$SANDBOX/tmp"
  echo '{"live":1}' > "$SANDBOX/live/.config/agentctl/settings.json"
  cat > "$SANDBOX/bin/log-aq" <<'F'
#!/usr/bin/env bash
echo "$HOME|${AGENT_QUEUE_ITEM:-}|$*" >> "$QB_LOG"
[ -f "$HOME/.config/agentctl/settings.json" ] || exit 9
[ "$1" = move ] && [ -n "${QB_FAIL_CLOSE:-}" ] && exit 4
exit 0
F
  printf '#!/usr/bin/env bash\necho "$*" >> "$QB_LOG.reads"\nexit 0\n' > "$SANDBOX/bin/ok"
  # notes: a project is a dir under $HOME/fake-notes, its rows the task lines of its README.md.
  cat > "$SANDBOX/bin/fake-notes" <<'F'
#!/usr/bin/env bash
d="$HOME/fake-notes"; mkdir -p "$d"
case "$1 $2" in
  "projects --stats") for p in "$d"/*/; do [ -d "$p" ] || continue
      n=$(grep -c '^- \[' "$p/README.md"); jq -n --arg n "$(basename "$p")" --arg d "${p%/}" --argjson r "$n" \
        '{name:$n, dir:$d, open:0, done:0, progress:{open:$r, done:0}}'
    done | jq -s . ;;
  "projects --new") mkdir -p "$d/$3"; printf '# board\n### Done\n' > "$d/$3/README.md" ;;
  *) exit 7 ;;
esac
F
  chmod +x "$SANDBOX/bin/log-aq" "$SANDBOX/bin/ok" "$SANDBOX/bin/fake-notes"
  export QB_AQ="$SANDBOX/bin/log-aq" QB_HUB="$SANDBOX/bin/ok" QB_DISPATCH="$SANDBOX/bin/ok" QB_NOTES="$SANDBOX/bin/fake-notes"
  export QB_LOG="$SANDBOX/aq.log" QB_LIVE_HOME="$SANDBOX/live" TMPDIR="$SANDBOX/tmp" AGENT_QUEUE_ITEM=ar-live
}

@test "runtime times each op and writes the queue only in a scratch home it removes" {
  qb_fakes
  run "$QB" runtime --runs 2 --project demo --json
  assert_success
  jq -e '.ops | length == 4 and all(.runs == 2 and .failed == 0)' <<<"$output"
  jq -e '.host != null and .date != null and (.ops | has("hub projects --page demo"))' <<<"$output"
  [ "$(grep -c '^' "$QB_LOG")" = 6 ]
  refute grep -q "^$SANDBOX/live|" "$QB_LOG"
  refute grep -q '|ar-live|' "$QB_LOG"
  grep -q 'run --dry-run' "$QB_LOG.reads"
  [ -z "$(ls -A "$SANDBOX/tmp")" ]
}

@test "runtime negative control: a failed close counts the cycle failed, not timed" {
  qb_fakes
  QB_FAIL_CLOSE=1 run "$QB" runtime --runs 2 --json
  assert_success
  jq -e '.ops["queue add + close (scratch store)"] | .runs == 0 and .failed == 2' <<<"$output"
}

@test "load raises a copy to the target, times the reads under writers, reports reached" {
  qb_fakes
  mkdir -p "$SANDBOX/live/.notes/lab/x" "$SANDBOX/live/.agent/plans/p" "$SANDBOX/live/.agent/queue"
  echo live > "$SANDBOX/live/.notes/lab/x/README.md"
  touch "$SANDBOX/live/.agent/plans/p/a.md"
  mkdir -p "$SANDBOX/load/fake-notes/big"
  printf '# board\n- [ ] a\n- [ ] b\n### Done\n- [x] old\n' > "$SANDBOX/load/fake-notes/big/README.md"
  run "$QB" load --home "$SANDBOX/load" --projects 3 --rows 5 --plans 4 --runs 2 --writers 2 --json
  assert_success
  jq -e '.reached | .projects == 3 and .biggest == "big" and .biggest_rows == 5 and .plans == 4' <<<"$output"
  jq -e '.before.projects == 1 and .target.rows == 5 and .project == "big" and .held == true' <<<"$output"
  jq -e '.ops["queue add + close x2 writers"].failed == 0' <<<"$output"
  # the synthetic rows go above the Done section, so they read as open board rows
  [ "$(sed -n '/^### Done/,$p' "$SANDBOX/load/fake-notes/big/README.md" | grep -c '^- \[')" = 1 ]
  [ "$(cat "$SANDBOX/load/.notes/lab/x/README.md")" = live ]
  refute grep -q "^$SANDBOX/live|" "$QB_LOG"
}

@test "load refuses to run on the live home" {
  qb_fakes
  run "$QB" load --home "$SANDBOX/live" --runs 1
  assert_failure
  assert_output --partial 'runs on a copy'
}

# unit_runs <"cpu mem" per run>: the journal as those runs of x.service, beside a costly run of a unit whose name holds it
unit_runs() {
  { echo '2026-12-07T11:00:00 host systemd[1]: big-x.service: Consumed 90s CPU time over 90s wall clock time, 9G memory peak.'
    for r in "$@"; do echo "2026-12-07T11:00:00 host systemd[1]: x.service: Consumed ${r% *} CPU time over 2s wall clock time, ${r#* } memory peak."; done
  } > "$SANDBOX/unit.txt"
  export QB_JOURNAL="$SANDBOX/unit.txt"
}

@test "unit-cost passes while the median run is under both budgets, one slow run or not" {
  unit_runs '1.5s 200M' '2s 210M' '40s 3G'
  run "$QB" unit-cost x.service --max-cpu 3 --max-mem 400M --hours 3
  assert_success
  assert_output 'x.service: 3 runs in 3h, median 2.0s CPU (max 3), 210M peak (max 400M): ok'
}

@test "unit-cost fails when the median run is over its CPU or its memory budget, and names which" {
  unit_runs '9.6s 200M' '9.1s 210M' '1s 220M'
  run "$QB" unit-cost x.service --max-cpu 3 --max-mem 400M
  assert_failure 1
  assert_output --partial '210M peak (max 400M): over on CPU'
  unit_runs '1s 1.4G' '1s 900M' '1s 100M'
  run "$QB" unit-cost x.service --max-cpu 3 --max-mem 400M --json
  assert_failure 1
  [ "$(jq -c '[.runs, .over]' <<<"$output")" = '[3,["memory"]]' ]
}

@test "unit-cost with no run to judge, or a run with no memory peak, is exit 2 and never a pass" {
  unit_runs
  run "$QB" unit-cost x.service --max-cpu 3 --max-mem 400M
  assert_failure 2
  assert_output --partial 'no run of x.service'
  echo '2026-12-07T11:00:00 host systemd[1]: x.service: Consumed 1s CPU time.' > "$SANDBOX/unit.txt"
  run "$QB" unit-cost x.service --max-cpu 3 --max-mem 400M
  assert_failure 2
  assert_output --partial 'no memory peak'
}

@test "unit-cost counts no run from before the watch's fix (SENTINEL_SINCE)" {
  unit_runs '9s 1G' '9s 1G'
  echo '2026-12-07T11:30:00 host systemd[1]: x.service: Consumed 1s CPU time over 2s wall clock time, 200M memory peak.' >> "$QB_JOURNAL"
  SENTINEL_SINCE="$(date -d 2026-12-07T11:15:00 +%s)" run "$QB" unit-cost x.service --max-cpu 3 --max-mem 400M
  assert_success
  assert_output --partial 'x.service: 1 runs'
}
