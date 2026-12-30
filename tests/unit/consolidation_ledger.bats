#!/usr/bin/env bats
# fleet-bench ledger: the counts that say whether the fleet is consolidating or growing.
#
# Runners and timers may only shrink, and a direct headless launch needs its PIPELINES.md row.
# `ledger --check` holds them to a committed baseline and that table; every fixture here is a sandbox directory, because the
# live roster lives in the private overlay that CI cannot see.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  SUBJECT="$REPO_ROOT/.local/bin/fleet-bench"
  export FLEET_BENCH_DIR="$HOME/.agent/bench"
  export AGENTCTL_STATE_DIR="$HOME/.local/state/agentctl"
  export BENCH_LIB_DIR="$REPO_ROOT/.local/lib"
  export LEDGER_CONF_DIR="$SANDBOX/confs"
  export LEDGER_SRC="$SANDBOX/src" LEDGER_BASELINE="$SANDBOX/baseline"
  export BENCH_BOARD_CMD=board-stub BENCH_PROFILE=personal
  export BENCH_NEEDS_CMD=needs-stub BENCH_NOW=1793160000
  mkdir -p "$LEDGER_CONF_DIR" "$LEDGER_SRC" "$AGENTCTL_STATE_DIR"
  for n in alpha beta; do
    printf "NAME=%s\nKIND=oneshot\nSCHEDULE='*-*-* 03:00'\n" "$n" > "$LEDGER_CONF_DIR/$n.conf"
  done
  printf 'exec claude "${flags[@]}" "$@"\n' > "$LEDGER_SRC/harness.sh"
  printf 'runners=2\ntimers=2\n' > "$LEDGER_BASELINE"
  # The launch allowlist: PIPELINES.md's table, with no row yet
  export LEDGER_PIPELINES="$SANDBOX/PIPELINES.md"
  printf '# P\n\n## Model calls outside agentctl-run\n\n| File | Pipeline |\n| --- | --- |\n\n## Other\n\n| `runner` | not this table |\n' > "$LEDGER_PIPELINES"
  # One ask filed 20 days before BENCH_NOW, one filed 1 day before.
  # hub needs --json: two asks, 20 days and one day old, and a session row that is no ask
  cat > "$SANDBOX/bin/needs-stub" <<'NS'
#!/usr/bin/env bash
echo '{"errors": [], "needs": [
  {"kind": "ask", "id": "old", "project": "p", "text": {"role": "note", "text": "q"}, "score": {"session": false, "phases": 0, "holds": {"role": "note", "text": ""}, "age_min": 28800}},
  {"kind": "session", "id": "lab/p:1", "project": "p", "text": {"role": "note", "text": "s"}, "score": {"session": true, "phases": 0, "holds": {"role": "note", "text": "session"}, "age_min": 60}},
  {"kind": "ask", "id": "new", "project": "p", "text": {"role": "note", "text": "q"}, "score": {"session": false, "phases": 0, "holds": {"role": "note", "text": ""}, "age_min": 1440}}]}'
NS
  chmod +x "$SANDBOX/bin/needs-stub"
  # the board feed (notes board --json): an open and a started agent row count; a human-lane row,
  # a row in a project with automation off and a row in another profile do not
  # board_days: their weight 3 over the 14 shipped with a PR in 7 days, 2 a day
  jq -cn '{rows: [{profile: "personal", owner: "agent", state: "open", weight: 1}, {profile: "personal", owner: "agent", state: "doing", weight: 2}, {profile: "personal", owner: "human", state: "open", weight: 5},
                   {profile: "personal", owner: "agent", state: "open", automation: false, weight: 5}, {profile: "work", owner: "agent", state: "open", weight: 5}],
           done: [{profile: "personal", owner: "agent", prs: ["o/r#1"], weight: 14}]}' > "$SANDBOX/board.json"
  printf '#!/usr/bin/env bash\ncat %q\n' "$SANDBOX/board.json" > "$SANDBOX/bin/board-stub"
  chmod +x "$SANDBOX/bin/board-stub"
}

@test "counts runners, the ones switched on, timers and direct launches" {
  echo 'ENABLED=no' >> "$LEDGER_CONF_DIR/beta.conf"
  run "$SUBJECT" ledger
  assert_success
  assert_line 'runners=2'
  assert_line 'runners_on=1'
  assert_line 'timers=1'
  assert_line 'launches_direct=0'
}

@test "a timer is counted where agentctl reload writes one: a switched-on oneshot with a SCHEDULE" {
  printf 'NAME=p\nKIND=persistent\nAUTOSTART=yes\n' > "$LEDGER_CONF_DIR/p.conf"
  printf "NAME=h\nKIND=oneshot\nSCHEDULE=''\n" > "$LEDGER_CONF_DIR/h.conf"
  printf "NAME=q\nKIND='oneshot'\nSCHEDULE=hourly\n" > "$LEDGER_CONF_DIR/q.conf"
  run "$SUBJECT" ledger
  assert_line 'runners=5'
  assert_line 'timers=3'
}

@test "check reads only the roster, so a checkout with no live state counts the same (the ledger workflow)" {
  printf '#!/bin/sh\ntouch "%s"\nexit 1\n' "$SANDBOX/needs-read" > "$SANDBOX/bin/needs-stub"
  run "$SUBJECT" ledger --check
  assert_success
  assert_output ''
  [ ! -e "$SANDBOX/needs-read" ]
  # negative control: the full ledger does read the live asks
  run "$SUBJECT" ledger
  [ -e "$SANDBOX/needs-read" ]
}

@test "asks older than ASK_STALE_DAYS are stale, and open board rows count todo and in-progress" {
  run "$SUBJECT" ledger
  assert_line 'asks_pending=2'
  assert_line 'asks_stale=1'
  assert_line 'board_open=2'
  assert_line 'board_days=1.5'
  # negative control: a feed that cannot be read is ?, never an empty board
  BENCH_BOARD_CMD=false run "$SUBJECT" ledger
  assert_line 'board_open=?'
  assert_line 'board_days=?'
}

@test "verdict words counts the distinct last-outcome verdicts" {
  for n in a b c; do mkdir -p "$AGENTCTL_STATE_DIR/$n"; done
  echo WORKED > "$AGENTCTL_STATE_DIR/a/last-outcome"
  echo WORKED > "$AGENTCTL_STATE_DIR/b/last-outcome"
  echo FAILED > "$AGENTCTL_STATE_DIR/c/last-outcome"
  run "$SUBJECT" ledger
  assert_line 'verdict_words=2'
}

@test "verdict words reads each file on its own: last-outcome has no trailing newline" {
  for n in a b c; do mkdir -p "$AGENTCTL_STATE_DIR/$n"; done
  printf WORKED > "$AGENTCTL_STATE_DIR/a/last-outcome"
  printf NOOP > "$AGENTCTL_STATE_DIR/b/last-outcome"
  printf FAILED > "$AGENTCTL_STATE_DIR/c/last-outcome"
  run "$SUBJECT" ledger
  assert_line 'verdict_words=3'
}

@test "check holds at the baseline" {
  run "$SUBJECT" ledger --check
  assert_success
  assert_output ''
}

@test "a new conf fails the check and names the count that grew (negative control)" {
  printf 'NAME=gamma\nKIND=oneshot\n' > "$LEDGER_CONF_DIR/gamma.conf"
  run "$SUBJECT" ledger --check
  assert_failure
  assert_output 'runners grew: 3 > baseline 2'
}

@test "a new scheduled conf grows runners and timers both" {
  printf "NAME=gamma\nKIND=oneshot\nSCHEDULE=daily\n" > "$LEDGER_CONF_DIR/gamma.conf"
  run "$SUBJECT" ledger --check
  assert_failure
  assert_line 'runners grew: 3 > baseline 2'
  assert_line 'timers grew: 3 > baseline 2'
}

@test "a KIND=call agent is counted as a call, not a runner, and holds the check" {
  printf 'NAME=judge\nKIND=call\nROLE=observe\n' > "$LEDGER_CONF_DIR/judge.conf"
  run "$SUBJECT" ledger
  assert_line 'runners=2'
  assert_line 'agents_call=1'
  run "$SUBJECT" ledger --check
  assert_success
}

@test "a raw HTTP model call fails the check like a direct claude -p" {
  printf '#!/bin/sh\ncurl -s "$URL/chat/completions" -d @q\n' > "$LEDGER_SRC/runner"
  run "$SUBJECT" ledger --check
  assert_failure
  assert_output "launch with no PIPELINES.md row: $LEDGER_SRC/runner"
}

@test "a direct claude -p fails the check until its file has a row in the launch table" {
  printf '#!/bin/sh\nclaude -p "do it"\n' > "$LEDGER_SRC/runner"
  run "$SUBJECT" ledger --check
  assert_failure
  assert_output "launch with no PIPELINES.md row: $LEDGER_SRC/runner"
  # a row in another section is no allowlist row; one in the launch table is, with any note after the name
  sed -i 's/^| --- | --- |$/&\n| `runner` (its probe) | a hand run |/' "$LEDGER_PIPELINES"
  run "$SUBJECT" ledger --check
  assert_success
  assert_output ''
  # the count stays a reading
  run "$SUBJECT" ledger
  assert_line 'launches_direct=1'
}

@test "a launch table row whose file no longer launches fails the check (negative control)" {
  sed -i 's/^| --- | --- |$/&\n| `gone.sh` | retired |/' "$LEDGER_PIPELINES"
  run "$SUBJECT" ledger --check
  assert_failure
  assert_output 'PIPELINES.md row with no launch: gone.sh'
  run "$SUBJECT" ledger --unlisted
  assert_failure
  assert_output 'PIPELINES.md row with no launch: gone.sh'
}

@test "no launch table fails rather than reading as held" {
  rm "$LEDGER_PIPELINES"
  run "$SUBJECT" ledger --check
  assert_equal "$status" 2
  assert_output --partial 'no launch table'
  printf '# P\n\n## Timers\n' > "$LEDGER_PIPELINES"
  run "$SUBJECT" ledger --check
  assert_equal "$status" 2
  assert_output --partial "no '## Model calls outside agentctl-run' section"
}

@test "the default scan reaches a launch owned by a skill in either repo" {
  unset LEDGER_SRC
  mkdir -p "$HOME/.dotfiles/.claude/skills/a" "$HOME/.dotfiles-private/.claude/skills/b"
  printf 'claude -p "x"\n' > "$HOME/.dotfiles/.claude/skills/a/run.sh"
  printf 'curl "$U/chat/completions"\n' > "$HOME/.dotfiles-private/.claude/skills/b/run.sh"
  # a route config naming the endpoint and a doc quoting a launch are not launches
  printf 'url: https://h/v1/chat/completions\n' > "$HOME/.dotfiles-private/.claude/skills/b/lanes.yaml"
  printf 'claude -p "x"\n' > "$HOME/.dotfiles-private/.claude/skills/b/SKILL.md"
  run "$SUBJECT" ledger
  assert_line 'launches_direct=2'
}

@test "a caller that reads its model URL from config is found by its chat body" {
  # model-lane's shape: the URL lives in lanes.yaml, the code only builds the payload
  printf 'body = json.dumps({"model": llm["model"], "messages": [m]})\nurllib.request.Request(llm["url"], body)\n' > "$LEDGER_SRC/lane.py"
  printf 'url: https://h/v1/chat/completions\n' > "$LEDGER_SRC/lanes.yaml"
  # a per-model stats row (messages is a count, not a list) and a commented payload are not calls
  printf 'row = {"model": m, "messages": n}\n# {"model": m, "messages": []}\n' > "$LEDGER_SRC/stats.py"
  run "$SUBJECT" ledger --launches "$LEDGER_SRC"
  assert_output "$LEDGER_SRC/lane.py:1:body = json.dumps({\"model\": llm[\"model\"], \"messages\": [m]})"
}

@test "a missing baseline fails rather than reading as held" {
  rm "$LEDGER_BASELINE"
  run "$SUBJECT" ledger --check
  assert_equal "$status" 2
}

@test "a gated key the roster has no count for fails rather than reading as held" {
  echo 'bogus=5' >> "$LEDGER_BASELINE"
  LEDGER_GATED="runners bogus" run "$SUBJECT" ledger --check
  assert_failure
  assert_output --partial 'no single count for bogus'
  LEDGER_GATED="runners" run "$SUBJECT" ledger --check
  assert_success
}

@test "a baseline value that is not a number fails rather than reading as held" {
  sed -i 's/^runners=.*/runners=0 # note/' "$LEDGER_BASELINE"
  run "$SUBJECT" ledger --check
  assert_failure
  assert_output --partial 'baseline has no number for runners'
}

@test "dated delta lines after the last count add to it, so two PRs that each add one union-merge (ar-4471)" {
  printf 'NAME=gamma\nKIND=oneshot\n' > "$LEDGER_CONF_DIR/gamma.conf"
  printf 'NAME=delta\nKIND=oneshot\n' > "$LEDGER_CONF_DIR/delta.conf"
  printf 'runners+=1 2026-11-22 gamma: why\n' >> "$LEDGER_BASELINE"
  run "$SUBJECT" ledger --check
  assert_failure
  assert_output 'runners grew: 4 > baseline 3'
  printf 'runners+=1 2026-11-22 delta: why\n' >> "$LEDGER_BASELINE"
  run "$SUBJECT" ledger --check
  assert_success
  # a retirement subtracts; a count written after the deltas starts over from it
  printf 'runners-=1 2026-11-23 delta retired\n' >> "$LEDGER_BASELINE"
  run "$SUBJECT" ledger --check
  assert_output 'runners grew: 4 > baseline 3'
  printf 'runners=4\n' >> "$LEDGER_BASELINE"
  run "$SUBJECT" ledger --check
  assert_success
}

@test "a delta line with no date fails rather than reading as held (ar-4471)" {
  printf 'runners+=5\n' >> "$LEDGER_BASELINE"
  run "$SUBJECT" ledger --check
  assert_failure
  assert_output --partial 'baseline has no number for runners'
}

@test "the scan skips gitignored build output" {
  mkdir -p "$LEDGER_SRC/target"
  printf 'claude -p x\n' > "$LEDGER_SRC/target/built"
  printf 'target/\n' > "$LEDGER_SRC/.gitignore"
  run "$SUBJECT" ledger --launches "$LEDGER_SRC"
  assert_output ''
}

@test "--json is one object with numeric counts" {
  run bash -c '"$0" ledger --json | jq -e ".runners == 2 and .timers == 2"' "$SUBJECT"
  assert_success
}

@test "ledger is a kept read: a later read answers from the first until --live reads now (kept_run.rs, ar-7988)" {
  export BENCH_KEPT_MAX_S=86400 BENCH_KEPT_DIR="$SANDBOX/kept"
  run bash -c '"$0" ledger --json 2>/dev/null | jq -c "[.runners, .timers]"' "$SUBJECT"
  assert_output '[2,2]'
  printf "NAME=gamma\nKIND=oneshot\nSCHEDULE='*-*-* 04:00'\n" > "$LEDGER_CONF_DIR/gamma.conf"
  run bash -c '"$0" ledger --json 2>/dev/null | jq -c "[.runners, .timers]"' "$SUBJECT"
  assert_output '[2,2]'
  # The negative control: --live reads the third runner now.
  run bash -c '"$0" ledger --json --live 2>/dev/null | jq -c "[.runners, .timers]"' "$SUBJECT"
  assert_output '[3,3]'
}

@test "a launch in a tool folder's lib is held by its file's row or its tool's row, and another tool's row does not hold it" {
  mkdir -p "$LEDGER_SRC/.local/src/runner/lib" "$LEDGER_SRC/.local/src/other/lib"
  printf '#!/bin/sh\nclaude -p "do it"\n' > "$LEDGER_SRC/.local/src/runner/lib/launch.sh"
  run "$SUBJECT" ledger --unlisted
  assert_failure
  assert_output --partial "launch with no PIPELINES.md row: $LEDGER_SRC/.local/src/runner/lib/launch.sh"
  sed -i 's/^| --- | --- |$/&\n| `other` (its probe) | a hand run |/' "$LEDGER_PIPELINES"
  run "$SUBJECT" ledger --unlisted
  assert_failure
  assert_output --partial "launch with no PIPELINES.md row: $LEDGER_SRC/.local/src/runner/lib/launch.sh"
  sed -i 's/^| --- | --- |$/&\n| `runner` (its probe) | a hand run |/' "$LEDGER_PIPELINES"
  run "$SUBJECT" ledger --unlisted
  refute_output --partial "runner/lib/launch.sh"
  sed -i '/^| `runner` (its probe)/d; s/^| --- | --- |$/&\n| `launch.sh` (its probe) | a hand run |/' "$LEDGER_PIPELINES"
  run "$SUBJECT" ledger --unlisted
  refute_output --partial "runner/lib/launch.sh"
}
