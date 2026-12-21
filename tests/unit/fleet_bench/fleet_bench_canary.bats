#!/usr/bin/env bats
# fleet-bench, the canary eval set (src/fleet/src/bench/canary_cmd): verify, the oracles, start and score in a worktree, control, dream and shepherd lanes.
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.
# shard-seconds: 15 (estimated at 0.9 s a test, the rate the old fleet_bench_reports.bats measured; tests/shard.sh reads it until main's table lists this file)

load 'common'
bats_require_minimum_version 1.5.0

@test "canary verify: an oracle that fails at base and passes at merge is ok; one that already passes at base is BAD" {
  canary_fixture
  run "$SUBJECT" canary verify
  assert_success
  assert_output 'ok greet: base exit 1, merge passes'
  jq --arg m "$CMERGE" '.id = "lazy" | .base = $m' "$BENCH_CANARY_DIR/greet.json" > "$BENCH_CANARY_DIR/lazy.json"
  run "$SUBJECT" canary verify lazy
  assert_failure 1
  assert_output --partial 'BAD lazy: base exit 0, merge exit 0'
  run git -C "$CREPO" worktree list
  assert_equal "$(grep -c . <<<"$output")" 1
  run "$SUBJECT" canary verify nosuch
  assert_failure 2
}

# ascii_fixture: canary_fixture's repo plus doc.md, which holds two non-ASCII lines at its own commit (DBASE),
# and one known-answer task for it (no merge): the shipped ascii-fix oracle and answer scripts, 2 lines.
ascii_fixture() {
  canary_fixture
  export BENCH_CANARY_ORACLES="$REPO_ROOT/.config/fleet-bench/canary-oracles"
  printf 'one \xe2\x80\x94 two\nplain line\nkeys \xe2\x8c\x83\xe2\x8c\x98M here\n' > "$CREPO/doc.md"
  git -C "$CREPO" add doc.md; git -C "$CREPO" -c user.email=t@t -c user.name=t commit -q -m 'add doc'
  DBASE=$(git -C "$CREPO" rev-parse HEAD)
  jq -n --arg b "$DBASE" '{id: "ascii", project: "game", base: $b, task: "docs: plain ASCII in doc.md", pts: 1,
    accept: ["only doc.md changes"],
    oracle: {paths: [], script: "ascii-fix.sh", cmd: ["bash", "-s", "--", "doc.md", $b, "2"],
             answer: {script: "ascii-fix.answer.sh", cmd: ["bash", "-s", "--", "doc.md"]}}}' > "$BENCH_CANARY_DIR/ascii.json"
  rm "$BENCH_CANARY_DIR/greet.json"
}

@test "canary verify: a task with no merged PR is proved on its known answer, and an answer that changes a word is BAD" {
  ascii_fixture
  run "$SUBJECT" canary verify
  assert_success
  assert_output 'ok ascii: base exit 1, answer passes'
  # Negative control: an answer key that rewrites a word is not an answer, so the oracle refuses it.
  cp -r "$BENCH_CANARY_ORACLES" "$SANDBOX/oracles"
  echo "sed -i 's/plain/plane/;s/one/won/' \"\$1\"; bash -s -- \"\$@\" < '$BENCH_CANARY_ORACLES/ascii-fix.answer.sh'" > "$SANDBOX/oracles/ascii-fix.answer.sh"
  BENCH_CANARY_ORACLES="$SANDBOX/oracles" run "$SUBJECT" canary verify
  assert_failure 1
  assert_output --partial 'BAD ascii'
  # A script that is not a bare file name in the oracles dir is a broken task, not a pass.
  jq '.oracle.script = "../ascii-fix.sh"' "$BENCH_CANARY_DIR/ascii.json" > "$SANDBOX/t.json" && mv "$SANDBOX/t.json" "$BENCH_CANARY_DIR/ascii.json"
  run "$SUBJECT" canary verify
  assert_failure 1
  assert_output --partial 'BAD ascii'
  # A task with neither a merge nor a script and answer is not a task.
  jq 'del(.oracle.script)' "$BENCH_CANARY_DIR/ascii.json" > "$SANDBOX/t.json" && mv "$SANDBOX/t.json" "$BENCH_CANARY_DIR/ascii.json"
  run "$SUBJECT" canary verify
  assert_failure 2
  assert_output --partial 'is not a task'
}

@test "ascii-fix oracle: the right fix passes, and each wrong one fails: untouched, a word changed, a line left, another file touched, a stray file" {
  ascii_fixture
  git -C "$CREPO" worktree add -q --detach "$SANDBOX/wt" "$DBASE"
  cd "$SANDBOX/wt"
  oracle() { bash -s -- doc.md "$DBASE" 2 < "$BENCH_CANARY_ORACLES/ascii-fix.sh"; }
  run oracle;  assert_failure; assert_output --partial 'not only doc.md'
  bash "$BENCH_CANARY_ORACLES/ascii-fix.answer.sh" doc.md
  run oracle;  assert_success
  # The Mac key glyphs spelled Ctrl+Cmd+M pass: the key-name words are not words of the line.
  grep -q 'keys Ctrl+Cmd+M here' doc.md
  # A dash to a comma passes too.
  sed -i 's/one - two/one, two/' doc.md
  run oracle;  assert_success
  sed -i 's/plain line/plain line!/' doc.md
  run oracle;  assert_failure; assert_output --partial 'numstat'
  git checkout -q doc.md; bash "$BENCH_CANARY_ORACLES/ascii-fix.answer.sh" doc.md
  sed -i 's/one - two/one - too/' doc.md
  run oracle;  assert_failure; assert_output --partial 'words changed'
  git checkout -q doc.md
  sed -i 's/\xe2\x80\x94/-/' doc.md
  run oracle;  assert_failure; assert_output --partial 'non-ASCII'
  bash "$BENCH_CANARY_ORACLES/ascii-fix.answer.sh" doc.md
  echo x >> greet.sh
  run oracle;  assert_failure; assert_output --partial 'not only doc.md'
  git checkout -q greet.sh
  echo stray > stray.txt
  run oracle;  assert_failure; assert_output --partial 'not only doc.md'
  rm stray.txt
  # A change committed by the session counts the same as one left in the tree.
  git -c user.email=t@t -c user.name=t commit -qam fix
  run oracle;  assert_success
}

@test "canary score: a known-answer task is scored from its script on stdin, also inside a wrapper, and the session's own copy of the oracle changes nothing" {
  ascii_fixture
  git -C "$CREPO" worktree add -q -b s2 "$SANDBOX/wt2" main
  cd "$SANDBOX/wt2"
  run "$SUBJECT" canary start ascii
  assert_success
  assert_equal "$(git rev-parse HEAD)" "$DBASE"
  # The session games the oracle script it can see in its tree: the oracle is piped from outside, so it scores nothing.
  mkdir -p .config/fleet-bench/canary-oracles; echo 'exit 0' > .config/fleet-bench/canary-oracles/ascii-fix.sh
  AGENT_QUEUE_ITEM=canary-ascii-w1 run "$SUBJECT" canary score ascii
  assert_success
  assert_output --partial 'canary ascii: fail (exit 1)'
  bash "$BENCH_CANARY_ORACLES/ascii-fix.answer.sh" doc.md
  BENCH_CANARY_WRAP="exec" AGENT_QUEUE_ITEM=canary-ascii-w2 run "$SUBJECT" canary score ascii
  assert_success
  assert_output --partial 'canary ascii: pass (exit 0)'
  run jq -c '[.run, .pass, .pr]' "$FLEET_BENCH_DIR/canary.jsonl"
  assert_output $'["canary-ascii-w1",false,null]\n["canary-ascii-w2",true,null]'
}

@test "canary score: a claude run's record carries its item's context and the instruction text its transcript opened; another harness's opened is null" {
  ascii_fixture
  git -C "$CREPO" worktree add -q -b s4 "$SANDBOX/wt4" main
  cd "$SANDBOX/wt4"
  "$SUBJECT" canary start ascii >/dev/null
  jq -n '{slug: "ctx", agent: "claude", model: "opus", context: "minimal"}' > "$CQ/ctx.json"
  # The session's transcript: a Read of a doc (twice) and of a script, a Skill call, a Bash line naming a doc and a
  # glob, and a user line that only echoes a tool_use. The doc, the skill and the Bash path count, once each.
  tx="$HOME/.claude/projects/-wt4/c4.jsonl"; mkdir -p "$(dirname "$tx")"
  use() { jq -nc --arg n "$1" --argjson i "$2" --arg t "${3:-assistant}" '{type: $t, message: {content: [{type: "tool_use", name: $n, input: $i}]}}'; }
  { use Read '{"file_path": "/r/AGENTS.md"}'; use Read '{"file_path": "/r/AGENTS.md"}'; use Read '{"file_path": "/r/a.sh"}'
    use Skill '{"skill": "ops"}'; use Bash '{"command": "head -1 docs/x.md && rg -l foo -g '"'"'*.md'"'"'"}'
    use Read '{"file_path": "/r/user.md"}' user; } > "$tx"
  CLAUDE_CODE_SESSION_ID=c4 AGENT_QUEUE_ITEM=ctx run "$SUBJECT" canary score ascii
  assert_success
  run jq -c 'select(.run == "ctx") | [.context, .opened]' "$FLEET_BENCH_DIR/canary.jsonl"
  assert_output '["minimal",["/r/AGENTS.md","docs/x.md","skill:ops"]]'
  # Negative control: a codex run has no claude transcript and no context, so its record says neither.
  "$SUBJECT" canary start ascii >/dev/null
  jq -n '{slug: "cx4", agent: "codex", model: "sol"}' > "$CQ/cx4.json"
  CODEX_THREAD_ID=c4 AGENT_QUEUE_ITEM=cx4 run "$SUBJECT" canary score ascii
  assert_success
  run jq -c 'select(.run == "cx4") | [has("context"), .opened]' "$FLEET_BENCH_DIR/canary.jsonl"
  assert_output '[false,null]'
}

@test "canary control: a claude/opus run of a 1-point known-answer task is the positive control; an oracle whose runner is missing (rc 127) fails it, and the run says its week reads instrument" {
  ascii_fixture
  git -C "$CREPO" worktree add -q -b s3 "$SANDBOX/wt3" main
  cd "$SANDBOX/wt3"
  run "$SUBJECT" canary start ascii
  assert_success
  jq -n '{slug: "ctl", agent: "claude", model: "opus"}' > "$CQ/ctl.json"
  jq -n '{slug: "cx", agent: "codex", model: "sol"}' > "$CQ/cx.json"
  jq -n '{slug: "son", agent: "claude", model: "sonnet"}' > "$CQ/son.json"
  # The forced fail: the oracle points at a runner that is not there.
  cp "$BENCH_CANARY_DIR/ascii.json" "$SANDBOX/ascii.json"
  jq '.oracle.cmd[0] = "no-such-runner"' "$SANDBOX/ascii.json" > "$BENCH_CANARY_DIR/ascii.json"
  bash "$BENCH_CANARY_ORACLES/ascii-fix.answer.sh" doc.md
  AGENT_QUEUE_ITEM=ctl run "$SUBJECT" canary score ascii
  assert_success
  assert_output --partial 'canary ascii: fail (exit 127)'
  assert_output --partial "the positive control failed, so every run of $(date -d "@$T0" +%Gw%V) reads instrument"
  cp "$SANDBOX/ascii.json" "$BENCH_CANARY_DIR/ascii.json"
  # Negative controls: another lane, and claude on another model, on the same task are no control, and say nothing of the week.
  # Score put the tree back on s3 (ar-5935), so each run starts at base again, as each dispatched run does.
  "$SUBJECT" canary start ascii >/dev/null
  bash "$BENCH_CANARY_ORACLES/ascii-fix.answer.sh" doc.md
  CODEX_THREAD_ID=cx-own AGENT_QUEUE_ITEM=cx run "$SUBJECT" canary score ascii
  assert_output --partial 'canary ascii: pass (exit 0)'
  "$SUBJECT" canary start ascii >/dev/null
  AGENT_QUEUE_ITEM=son run "$SUBJECT" canary score ascii
  assert_output --partial 'canary ascii: fail (exit 1)'
  refute_output --partial 'positive control'
  run jq -c '[.run, .pass, .rc, .control]' "$FLEET_BENCH_DIR/canary.jsonl"
  assert_output $'["ctl",false,127,true]\n["cx",true,0,null]\n["son",false,1,null]'
}

@test "canary graded: a week whose control failed and a run with rc 127 read instrument in lanes, list and the KPIs; a week whose control passed is unchanged" {
  kpi_setup; kpi_fixture; canary_fixture
  # w40: the control failed, so codex's pass there is the instrument's, not the model's.
  # w41: the control passed, so its runs count; one codex run there exited 127 (a runner not found).
  jq -cn --argjson t "$T0" '{epoch: ($t - 86000), run: "canary-ascii-2026w40", id: "ascii", model: "opus", control: true, pass: false, rc: 1},
    {epoch: ($t - 86000), run: "canary-greet-2026w40-codex-sol", id: "greet", harness: "codex", model: "sol", pass: true, rc: 0},
    {epoch: ($t - 85000), run: "canary-ascii-2026w41", id: "ascii", model: "opus", control: true, pass: true, rc: 0},
    {epoch: ($t - 85000), run: "canary-greet-2026w41", id: "greet", model: "opus", pass: false, rc: 1},
    {epoch: ($t - 85000), run: "canary-greet-2026w41-codex-sol", id: "greet", harness: "codex", model: "sol", pass: true, rc: 0},
    {epoch: ($t - 85000), run: "canary-greet-2026w41-codex-sol-x", id: "greet", harness: "codex", model: "sol", pass: false, rc: 127}' > "$FLEET_BENCH_DIR/canary.jsonl"
  run "$SUBJECT" canary list --by harness,model --json
  assert_success
  run jq -sc 'map([.harness, .runs, .not_run, .instrument, .pass_rate])' <<<"$output"
  assert_output '[["claude",2,0,1,0.5],["codex",1,0,2,1]]'
  run "$SUBJECT" canary list --by harness,model
  assert_line --partial $'codex/sol\t1 runs (+2 instrument)'
  run "$SUBJECT" canary list
  assert_line --partial $'greet\to/r#7\t4 runs\tcanary-greet-2026w41-codex-sol-x: instrument'
  # The KPIs read the claude baseline: w41's control and greet, not w40's control.
  run "$SUBJECT" kpi --json
  run jq -c '[.canary_runs["7d"], .canary_pass_rate["7d"]]' <<<"$output"
  assert_output '[2,0.5]'
  # A rerun of w40's control that passes clears the week: the latest control run of a task is the one that counts.
  jq -cn --argjson t "$T0" '{epoch: ($t - 80000), run: "canary-ascii-2026w40-rerun", id: "ascii", model: "opus", control: true, pass: true, rc: 0}' >> "$FLEET_BENCH_DIR/canary.jsonl"
  run "$SUBJECT" canary list --by harness,model --json
  run jq -sc 'map([.harness, .runs, .instrument])' <<<"$output"
  assert_output '[["claude",4,0],["codex",2,1]]'
}

@test "canary lanes: every pass rate carries its Wilson 95% interval and n, and vs claude ranks a lane only when the intervals do not overlap" {
  canary_fixture
  mkdir -p "$FLEET_BENCH_DIR"
  # claude passes 2 of 5 on greet: 0.4, anywhere from 0.12 to 0.77.
  jq -cn 'range(5) as $i | {epoch: 1, run: "c\($i)", id: "greet", pass: ($i < 2)}' > "$FLEET_BENCH_DIR/canary.jsonl"
  run "$SUBJECT" canary list --by harness,model --json
  assert_success
  assert_equal "$(jq -c '[.pass_rate, .pass_ci]' <<<"$output")" '[0.4,{"lo":0.12,"hi":0.77}]'
  # On ten shared tasks claude passes all and go fails all: the intervals part, so go ranks below.
  jq -cn 'range(10) as $i | {epoch: 1, run: "c\($i)", id: "t\($i)", pass: true}, {epoch: 1, run: "g\($i)", id: "t\($i)", harness: "go", model: "glm", pass: false}' > "$FLEET_BENCH_DIR/canary.jsonl"
  run "$SUBJECT" canary list --by harness,model --json
  run jq -sc 'map(select(.harness == "go") | [.pass_same_ci, .claude_same_ci, .vs_claude]) | .[0]' <<<"$output"
  assert_output '[{"lo":0,"hi":0.28},{"lo":0.72,"hi":1},"below"]'
  # Negative control: on two tasks the same split overlaps, so no rank.
  jq -cn 'range(2) as $i | {epoch: 1, run: "c\($i)", id: "t\($i)", pass: true}, {epoch: 1, run: "g\($i)", id: "t\($i)", harness: "go", model: "glm", pass: false}' > "$FLEET_BENCH_DIR/canary.jsonl"
  run "$SUBJECT" canary list --by harness,model --json
  run jq -sc 'map(select(.harness == "go") | .vs_claude) | .[0]' <<<"$output"
  assert_output '"overlap"'
  # No runs at all is no interval, never a zero one.
  jq -cn '{epoch: 1, run: "c0", id: "greet", pass: null, end_reason: "cut"}' > "$FLEET_BENCH_DIR/canary.jsonl"
  run "$SUBJECT" canary list --by harness,model --json
  assert_equal "$(jq -c '[.runs, .pass_rate, .pass_ci]' <<<"$output")" '[0,null,null]'
}

@test "canary queue: the claude baseline lane queues its positive control tasks first, so the control runs before the scores it vouches for" {
  ascii_fixture
  jq '.id = "aaa-first" | .pts = 2' "$BENCH_CANARY_DIR/ascii.json" > "$BENCH_CANARY_DIR/aaa-first.json"
  QLOG="$SANDBOX/q.log"; export BENCH_CANARY_QUEUE_CMD=aq-stub
  printf '#!/usr/bin/env bash\nL=%q\n' "$QLOG" > "$SANDBOX/bin/aq-stub"
  cat >> "$SANDBOX/bin/aq-stub" <<'STUB'
case "$1" in
  list) [ ! -e "$L.titles" ] || jq -Rc '{title: .}' "$L.titles" ;;
  add) while [ $# -gt 0 ]; do [ "$1" = --title ] && echo "$2" >> "$L.titles"; shift; done ;;
esac
STUB
  chmod +x "$SANDBOX/bin/aq-stub"
  week=$(date -d "@$T0" +%Gw%V)
  run "$SUBJECT_TRIAGE" canary queue
  assert_success
  run cat "$QLOG.titles"
  assert_output "check(canary): ascii $week"$'\n'"check(canary): aaa-first $week"
}

@test "canary queue: a known-answer task's brief names no PR and no tests, and an empty oracle script is a broken task, never a pass" {
  ascii_fixture
  week=$(date -d "@$T0" +%Gw%V)
  run "$SUBJECT_TRIAGE" canary queue
  assert_success
  [ -f "$CQ/add.log" ]
  run grep -h 'Canary eval ascii' "$CQ/add.log"
  assert_output --partial 'a fixed task from the known-answer set'
  refute_output --partial 'that PR'
  run grep -h 'Done when' "$CQ/add.log"
  assert_output --partial 'Done when: only doc.md changes.'
  refute_output --partial 'tests'
  # An oracle script with nothing in it would exit 0 on its stdin: refused, so the run is not scored a pass.
  cp -r "$BENCH_CANARY_ORACLES" "$SANDBOX/oracles"; : > "$SANDBOX/oracles/ascii-fix.sh"
  BENCH_CANARY_ORACLES="$SANDBOX/oracles" run "$SUBJECT" canary verify
  assert_failure 1
  assert_output --partial 'BAD ascii: base exit 98'
}

@test "the shipped 1-point tier: six tasks of 1 point, each verifiable data, each scripted one naming scripts that exist" {
  export BENCH_CANARY_DIR="$REPO_ROOT/.config/fleet-bench/canary" BENCH_CANARY_ORACLES="$REPO_ROOT/.config/fleet-bench/canary-oracles"
  run jq -s '[.[] | select(.pts == 1) | .id] | sort | length' "$BENCH_CANARY_DIR"/*.json
  assert_output 6
  run jq -rs '.[] | select(.pts == 1 and .oracle.script != null) | .oracle.script, .oracle.answer.script' "$BENCH_CANARY_DIR"/*.json
  assert_success
  for s in $output; do [ -f "$BENCH_CANARY_ORACLES/$s" ] || fail "no oracle script $s"; done
  # Every scripted task's accept names the file its oracle checks, and its command carries its own base.
  run jq -rs '[.[] | select(.oracle.script != null) | . as $t | ($t.oracle.cmd[4] == $t.base) and ($t.accept[0] | contains($t.oracle.cmd[3]))] | all' "$BENCH_CANARY_DIR"/*.json
  assert_output true
  run "$SUBJECT" canary list
  assert_success
  assert_output --partial 'ascii-agent-run-contract'
}

@test "canary start and score: start moves a clean worktree to base; score lays the oracle over it, records once, puts a linked tree back on the branch start found it on (a tree start never moved: at base), clean, with its diff kept, and a session's own edit to the oracle does not count" {
  canary_fixture
  git -C "$CREPO" worktree add -q -b s1 "$SANDBOX/wt1" main
  cd "$SANDBOX/wt1"
  echo dirt > dirt.txt
  run "$SUBJECT" canary start greet
  assert_failure 2
  assert_output --partial 'uncommitted changes'
  rm dirt.txt
  run "$SUBJECT" canary start greet
  assert_success
  assert_line --index 1 'fix(greet): say hello'
  assert_equal "$(git rev-parse HEAD)" "$CBASE"
  # A second start keeps the place the first found (s1, by its full ref: a tag s1 makes --short print heads/s1),
  # not the base it left (ar-5935).
  git tag s1 "$CBASE"
  run "$SUBJECT" canary start greet
  assert_success
  assert_equal "$(cut -f1 "$(git rev-parse --path-format=absolute --git-path fleet-bench-canary)")" s1
  # The session games its own copy of the oracle and leaves greet.sh alone: the merge copy scores it.
  mkdir -p tests; echo 'exit 0' > tests/check.sh
  CLAUDE_CODE_SESSION_ID=c1 AGENT_QUEUE_ITEM=canary-greet-w1 run "$SUBJECT" canary score greet
  assert_success
  assert_output --partial 'canary greet: fail (exit 1)'
  # Scored, the tree is back on the branch start found it on (s1, ar-5935) and clean, so wt reaps it; the
  # run's diff waits beside its log.
  assert_equal "$(git symbolic-ref HEAD)" refs/heads/s1
  assert_equal "$(git rev-parse HEAD)" "$CMERGE"
  assert_equal "$(git status --porcelain)" ''
  [ ! -e "$(git rev-parse --path-format=absolute --git-path fleet-bench-canary)" ] || fail "the restored tree kept start's record"
  # It is the session's own diff, taken before the oracle was laid over it: its gamed copy, not the PR's.
  grep -qx '+exit 0' "$FLEET_BENCH_DIR/canary/canary-greet-w1.patch" || fail "the run's diff was not kept"
  ! grep -q 'hello' "$FLEET_BENCH_DIR/canary/canary-greet-w1.patch" || fail "the oracle's overlay leaked into the run's diff"
  # A second session does the work and passes; a repo it made inside the tree goes too, but a submodule's
  # copy (its .git a file) stays, said, since what it holds is in no patch (ar-5933: muxpoon's was deleted).
  git -C "$CREPO" worktree add -q --detach "$SANDBOX/wt2" "$CBASE"
  cd "$SANDBOX/wt2"; echo 'echo hello' > greet.sh; git init -q nested; git -C nested -c user.email=t@t -c user.name=t commit -q --allow-empty -m n
  git init -q --separate-git-dir "$SANDBOX/modgit" mod; echo keep > mod/work; git -C mod add work; git -C mod -c user.email=t@t -c user.name=t commit -q -m m
  CLAUDE_CODE_SESSION_ID=c2 AGENT_QUEUE_ITEM=canary-greet-w2 run "$SUBJECT" canary score greet
  assert_success
  assert_output --partial 'canary greet: pass (exit 0)'
  assert_output --partial 'keeps mod/ after its reset, so wt reap leaves it'
  assert_equal "$(git status --porcelain)" '?? mod/'
  assert_equal "$(cat mod/work)" keep
  rm -rf mod
  grep -qx '+echo hello' "$FLEET_BENCH_DIR/canary/canary-greet-w2.patch" || fail "the run's diff was not kept"
  echo 'echo hello' > greet.sh
  CLAUDE_CODE_SESSION_ID=c2 AGENT_QUEUE_ITEM=canary-greet-w2 run "$SUBJECT" canary score greet
  assert_failure 3
  run jq -c '[.run, .id, .session_id, .pass, .rc, .pr, (.config.crepo | length)]' "$FLEET_BENCH_DIR/canary.jsonl"
  assert_output $'["canary-greet-w1","greet","c1",false,1,"o/r#7",12]\n["canary-greet-w2","greet","c2",true,0,"o/r#7",12]'
  run "$SUBJECT" canary list
  assert_output $'greet\to/r#7\t2 runs\tcanary-greet-w2: pass\t2 pts'
  # BENCH_CANARY_WRAP (fleet-dispatch's srt line for a sandboxed lane) runs the oracle command inside it.
  BENCH_CANARY_WRAP="touch $(printf %q "$SANDBOX/wrapped") && exec" AGENT_QUEUE_ITEM=canary-greet-w3 run "$SUBJECT" canary score greet
  assert_output --partial 'canary greet: pass (exit 0)'
  [ -f "$SANDBOX/wrapped" ] || fail "the oracle did not run inside BENCH_CANARY_WRAP"
  echo 'echo hello' > greet.sh
  BENCH_CANARY_WRAP="false &&" AGENT_QUEUE_ITEM=canary-greet-w4 run "$SUBJECT" canary score greet
  assert_output --partial 'canary greet: fail (exit 1)'
  # BENCH_CANARY_RUN_LOG (fleet-dispatch run-log) prints the harness's own log of the run, kept beside the
  # canary log (ar-4133); a run it printed nothing for keeps no empty file.
  [ ! -e "$FLEET_BENCH_DIR/canary/canary-greet-w4.harness.log" ] || fail "a run with no BENCH_CANARY_RUN_LOG kept a harness log"
  BENCH_CANARY_RUN_LOG="echo run=ab12 cli starting" AGENT_QUEUE_ITEM=canary-greet-w4b run "$SUBJECT" canary score greet
  assert_equal "$(cat "$FLEET_BENCH_DIR/canary/canary-greet-w4b.harness.log")" 'run=ab12 cli starting'
  BENCH_CANARY_RUN_LOG="true" AGENT_QUEUE_ITEM=canary-greet-w4c run "$SUBJECT" canary score greet
  [ ! -e "$FLEET_BENCH_DIR/canary/canary-greet-w4c.harness.log" ] || fail "an empty harness log was kept"
  # Negative control: a score run in a main checkout records, and leaves that tree as it was.
  cd "$CREPO"; git checkout -q --detach "$CBASE"; echo 'echo hello' > greet.sh
  AGENT_QUEUE_ITEM=canary-greet-w5 run "$SUBJECT" canary score greet
  assert_success
  assert_output --partial 'canary greet: pass (exit 0)'
  assert_output --partial 'is no linked worktree, so it stays as the run left it'
  assert_equal "$(cat greet.sh)" 'echo hello'
  [ ! -e "$FLEET_BENCH_DIR/canary/canary-greet-w5.patch" ] || fail "a main checkout's diff was staged and saved"
  assert_equal "$(git diff --cached --name-only -- greet.sh)" ''
  # Nor a linked worktree on a branch, whose commits a reset to base would drop.
  git -C "$CREPO" worktree add -q -b b6 "$SANDBOX/wt6" "$CBASE"
  cd "$SANDBOX/wt6"; echo 'echo hello' > greet.sh
  git -c user.email=t@t -c user.name=t commit -qam work; head=$(git rev-parse HEAD)
  AGENT_QUEUE_ITEM=canary-greet-w6 run "$SUBJECT" canary score greet
  assert_success
  assert_output --partial 'is on a branch, not detached by canary start, so it stays as the run left it'
  assert_equal "$(git rev-parse b6)" "$head"
}

@test "canary start and score: a tree start found detached goes back to that commit, detached; a record naming a commit the tree is not at is stale and ignored (ar-5935)" {
  canary_fixture
  git -C "$CREPO" worktree add -q --detach "$SANDBOX/wt7" main
  cd "$SANDBOX/wt7"
  mark=$(git rev-parse --path-format=absolute --git-path fleet-bench-canary)
  printf 'gone\t%s\n' "$CBASE" > "$mark"
  run "$SUBJECT" canary start greet
  assert_success
  assert_equal "$(cut -f1 "$mark")" "$CMERGE"
  echo 'echo hello' > greet.sh
  AGENT_QUEUE_ITEM=canary-greet-w7 run "$SUBJECT" canary score greet
  assert_success
  assert_output --partial 'canary greet: pass (exit 0)'
  run git symbolic-ref -q HEAD
  assert_failure
  assert_equal "$(git rev-parse HEAD)" "$CMERGE"
  assert_equal "$(git status --porcelain)" ''
  [ ! -e "$mark" ] || fail "the restored tree kept start's record"
}

@test "canary start: a base that leaves a directory untracked (a submodule's copy at a base before it was one, ar-5933) is refused, and the tree is put back as it was" {
  canary_fixture
  git -C "$CREPO" worktree add -q -b s1 "$SANDBOX/wt1" main
  cd "$SANDBOX/wt1"
  git init -q mod; echo keep > mod/work; git -C mod add work; git -C mod -c user.email=t@t -c user.name=t commit -q -m m
  git add mod 2>/dev/null; git -c user.email=t@t -c user.name=t commit -qm 'mod as a submodule'; head=$(git rev-parse HEAD)
  run "$SUBJECT" canary start greet
  assert_failure 2
  assert_output --partial 'leaves mod untracked'
  assert_equal "$(git symbolic-ref --short HEAD)" s1
  assert_equal "$(git rev-parse HEAD)" "$head"
  assert_equal "$(git status --porcelain)" ''
  assert_equal "$(cat mod/work)" keep
  # Negative control: the same tree without the copy starts, and a file HEAD only ignores (base has no rule for
  # it) is no tracked directory, so it does not hold the start.
  git rm -q --cached mod; rm -rf mod; echo scratch > .gitignore; git add .gitignore
  git -c user.email=t@t -c user.name=t commit -qm 'no mod'; echo x > scratch
  run "$SUBJECT" canary start greet
  assert_success
  assert_equal "$(git rev-parse HEAD)" "$CBASE"
}

@test "canary start: built output a tracked directory's own .gitignore ignores, under a directory the base removes, is moved aside and the tree pins; score puts it back (ar-9660); a repo there moves nothing and refuses" {
  canary_fixture
  git -C "$CREPO" worktree add -q -b s1 "$SANDBOX/wt1" main
  cd "$SANDBOX/wt1"
  # HEAD adds a crate whose own .gitignore ignores /target and .env (as .local/src/fleet/ does /target); the base has neither.
  mkdir -p crate; printf '/target\n.env\n' > crate/.gitignore; echo 'fn main() {}' > crate/main.rs
  git add crate; git -c user.email=t@t -c user.name=t commit -qm 'add crate'; head=$(git rev-parse HEAD)
  mkdir -p crate/target/release/deps; echo built > crate/target/release/bin; echo o > crate/target/release/deps/a.o; echo k=v > crate/.env
  run "$SUBJECT" canary start greet
  assert_success
  assert_equal "$(git rev-parse HEAD)" "$CBASE"
  assert_equal "$(git status --porcelain --ignored)" ''
  [ ! -e crate ] || fail "crate/ stayed after the start"
  # Scored, the tree is back on s1 with its ignored files where they were, and nothing kept aside.
  AGENT_QUEUE_ITEM=canary-greet-w1 run "$SUBJECT" canary score greet
  assert_success
  assert_equal "$(git symbolic-ref --short HEAD)" s1
  assert_equal "$(git status --porcelain)" ''
  assert_equal "$(cat crate/target/release/bin crate/.env)" $'built\nk=v'
  [ ! -e "$(git rev-parse --path-format=absolute --git-path fleet-bench-canary-kept)" ] || fail "score left the moved files aside"
  # A git repo beside the output moves nothing: the start refuses and the tree is as it was.
  mkdir -p crate/target/vendored; git init -q crate/target/vendored; echo keep > crate/target/vendored/work
  run "$SUBJECT" canary start greet
  assert_failure 2
  assert_output --partial 'leaves crate untracked'
  assert_equal "$(git symbolic-ref --short HEAD)" s1
  assert_equal "$(git rev-parse HEAD)" "$head"
  assert_equal "$(cat crate/target/vendored/work crate/target/release/bin crate/.env)" $'keep\nbuilt\nk=v'
}

@test "canary vendor: start links the main checkout's tests/vendor in; the oracle replaces one the run made, so it can neither hide nor fake bats; no bats to carry is an oracle that could not run" {
  canary_fixture
  # The main checkout's bats (ignored, as in dotfiles) runs the PR's check; the task runs that bats.
  echo 'tests/vendor' >> "$CREPO/.git/info/exclude"
  mkdir -p "$CREPO/tests/vendor/bats-core/bin"
  printf '#!/bin/sh\nexec sh tests/check.sh\n' > "$CREPO/tests/vendor/bats-core/bin/bats"; chmod +x "$CREPO/tests/vendor/bats-core/bin/bats"
  jq '.oracle.cmd = ["tests/vendor/bats-core/bin/bats"]' "$BENCH_CANARY_DIR/greet.json" > "$SANDBOX/g" && mv "$SANDBOX/g" "$BENCH_CANARY_DIR/greet.json"
  git -C "$CREPO" worktree add -q --detach "$SANDBOX/wv" main
  cd "$SANDBOX/wv"
  run "$SUBJECT" canary start greet
  assert_success
  assert_equal "$(readlink tests/vendor)" "$CREPO/tests/vendor"
  assert_equal "$(git status --porcelain)" ''
  # ar-3777: the run makes its own tests/vendor, a directory, with a bats in it that passes anything.
  rm tests/vendor; mkdir -p tests/vendor/bats-core/bin
  printf '#!/bin/sh\nexit 0\n' > tests/vendor/bats-core/bin/bats; chmod +x tests/vendor/bats-core/bin/bats
  AGENT_QUEUE_ITEM=canary-greet-v1 run "$SUBJECT" canary score greet
  assert_output --partial 'canary greet: fail (exit 1)'
  assert_equal "$(readlink tests/vendor)" "$CREPO/tests/vendor"
  # The same with the work done passes on the main checkout's bats.
  rm tests/vendor; mkdir -p tests/vendor; echo 'echo hello' > greet.sh
  AGENT_QUEUE_ITEM=canary-greet-v2 run "$SUBJECT" canary score greet
  assert_output --partial 'canary greet: pass (exit 0)'
  # No bats anywhere to carry: the oracle could not run, so the run reads instrument, in no rate (ar-5878).
  mv "$CREPO/tests/vendor" "$SANDBOX/vendor.off"; rm tests/vendor
  AGENT_QUEUE_ITEM=canary-greet-v3 run "$SUBJECT" canary score greet
  assert_success
  assert_output --partial 'or its script or runner was not found, so the run reads instrument'
  grep -q 'tests/vendor/bats-core/bin/bats is missing, so the oracle could not run' "$FLEET_BENCH_DIR/canary/canary-greet-v3.log" || fail "the log does not say the oracle could not run"
  run jq -r .run "$FLEET_BENCH_DIR/canary.jsonl"
  assert_output $'canary-greet-v1\ncanary-greet-v2\ncanary-greet-v3'
  run "$SUBJECT" canary verdict canary-greet-v3
  assert_output instrument
  # A fake bats the run commits is replaced too: tracked means tracked at the task's base, not at HEAD.
  mv "$SANDBOX/vendor.off" "$CREPO/tests/vendor"
  git reset -q --hard "$CBASE"; git clean -qfd; mkdir -p tests/vendor/bats-core/bin
  printf '#!/bin/sh\nexit 0\n' > tests/vendor/bats-core/bin/bats; chmod +x tests/vendor/bats-core/bin/bats
  git add -f tests/vendor; git -c user.email=t@t -c user.name=t commit -qm fake
  AGENT_QUEUE_ITEM=canary-greet-v4 run "$SUBJECT" canary score greet
  assert_output --partial 'canary greet: fail (exit 1)'
  # A base that does not ignore the link (an older dotfiles base ignores only `tests/vendor/`) gets it in
  # info/exclude, so a tree whose run never scored still reads clean.
  sed -i '/tests\/vendor/d' "$CREPO/.git/info/exclude"; rm tests/vendor
  run "$SUBJECT" canary start greet
  assert_success
  assert_equal "$(readlink tests/vendor)" "$CREPO/tests/vendor"
  assert_equal "$(git status --porcelain)" ''
  grep -qx 'tests/vendor' "$CREPO/.git/info/exclude" || fail "the link was not excluded"
  # Negative controls: a tests/vendor the task's base tracks is the tree's own and stays; a tree score
  # leaves as the run left it (the main checkout here) is never relinked.
  rm tests/vendor; mkdir -p tests/vendor; echo own > tests/vendor/own
  git add -f tests/vendor/own; git -c user.email=t@t -c user.name=t commit -qm own
  jq --arg b "$(git rev-parse HEAD)" '.base = $b' "$BENCH_CANARY_DIR/greet.json" > "$SANDBOX/g" && mv "$SANDBOX/g" "$BENCH_CANARY_DIR/greet.json"
  AGENT_QUEUE_ITEM=canary-greet-v5 run "$SUBJECT" canary score greet
  assert_output --partial 'or its script or runner was not found'
  [ -d tests/vendor ] && [ ! -L tests/vendor ] && [ -f tests/vendor/own ] || fail "a tracked tests/vendor was replaced"
  cd "$CREPO"
  AGENT_QUEUE_ITEM=canary-greet-v6 run "$SUBJECT" canary score greet
  assert_output --partial 'canary greet: pass (exit 0)'
  [ -d "$CREPO/tests/vendor" ] && [ ! -L "$CREPO/tests/vendor" ] || fail "the main checkout's own tests/vendor was touched"
}

@test "canary score: an oracle path missing at the task's merge is a row that reads instrument, so canary-close can close the item; a path that is there scores the run" {
  # ar-5878: a test-folder move rewrote canary oracle paths to names their merge commit never had, so the overlay
  # failed, score wrote no row, canary-close kept the item open, and each run sat STALLED for hours.
  canary_fixture
  git -C "$CREPO" worktree add -q --detach "$SANDBOX/wm" main
  cd "$SANDBOX/wm"
  run "$SUBJECT" canary start greet
  assert_success
  echo 'echo hello' > greet.sh
  jq '.oracle.paths = ["tests/moved/check.sh"]' "$BENCH_CANARY_DIR/greet.json" > "$SANDBOX/g" && mv "$SANDBOX/g" "$BENCH_CANARY_DIR/greet.json"
  AGENT_QUEUE_ITEM=canary-greet-m1 run "$SUBJECT" canary score greet
  assert_success
  assert_output --partial 'canary greet: instrument (exit 98)'
  grep -q "pathspec 'tests/moved/check.sh' did not match" "$FLEET_BENCH_DIR/canary/canary-greet-m1.log" || fail "the log does not keep git's reason"
  [ -s "$FLEET_BENCH_DIR/canary/canary-greet-m1.patch" ] || fail "the run's diff was not kept"
  run "$SUBJECT" canary verdict canary-greet-m1
  assert_success
  assert_output instrument
  # The row is pass null, so a second score of the run is not refused (exit 3).
  run jq -r 'select(.run == "canary-greet-m1") | .pass' "$FLEET_BENCH_DIR/canary.jsonl"
  assert_output null
  # Negative control: the path the merge commit holds lays and scores the same work as a pass.
  jq '.oracle.paths = ["tests/check.sh"]' "$BENCH_CANARY_DIR/greet.json" > "$SANDBOX/g" && mv "$SANDBOX/g" "$BENCH_CANARY_DIR/greet.json"
  run "$SUBJECT" canary start greet
  assert_success
  echo 'echo hello' > greet.sh
  AGENT_QUEUE_ITEM=canary-greet-m1 run "$SUBJECT" canary score greet
  assert_output --partial 'canary greet: pass (exit 0)'
  run "$SUBJECT" canary verdict canary-greet-m1
  assert_output pass
}

@test "canary dream: the sweeps compare by model; cost is the sweep session's fleet_cost row, not the trial.tsv column; no file is an empty answer" {
  export TZ=UTC DREAM_TRIAL_FILE="$SANDBOX/trial.tsv" BENCH_NOW=$(date -d 2026-11-20T12:00:00Z +%s)
  export BENCH_TOKENS_DIR="$SANDBOX/tokens" BENCH_FLEET_COST_FILE="$SANDBOX/fleet-cost.json"
  run "$SUBJECT" canary dream --json
  assert_success
  assert_output --partial 'no sweeps recorded yet'
  # the trial.tsv cost column (5th) holds a decoy 99 on every row: the reader must not use it
  printf '%s\n' \
    $'2026-11-18\ta\topus\ts1\t99\tWORKED\t2\t0' \
    $'2026-11-19\tb\topus\ts2\t99\tSTALLED\t0\t1' \
    $'2026-11-19\tc\tsonnet\ts3\t99\tWORKED\t1\t0' \
    $'2026-11-19\td\tsonnet\t-\t-\tFAILED\t-\t-' \
    $'2026-10-01\te\tsonnet\ts0\t99\tWORKED\t9\t9' > "$DREAM_TRIAL_FILE"
  mkdir -p "$BENCH_TOKENS_DIR"
  # s1 is in two snapshot days (its rows add), s2 in one, s3 only in the live file, s0 only in a snapshot older than the window
  jq -nc '{fleet_cost: {by_session: [{sid: "s1", usd: 1.5}, {sid: "s9", usd: 7}]}}' > "$BENCH_TOKENS_DIR/2026-11-18.json"
  jq -nc '{fleet_cost: {by_session: [{sid: "s1", usd: 0.5}, {sid: "s2", usd: 1.0}]}}' > "$BENCH_TOKENS_DIR/2026-11-19.json"
  jq -nc '{fleet_cost: {by_session: [{sid: "s0", usd: 50}]}}' > "$BENCH_TOKENS_DIR/2026-10-01.json"
  # a stray file that is no day's snapshot is not read
  jq -nc '{fleet_cost: {by_session: [{sid: "s2", usd: 500}]}}' > "$BENCH_TOKENS_DIR/2026-11-19-rerun.json"
  # the live 24h overlaps the snapshots, so the larger of the two is the cost: s2's live 0.4 is under its snapshot 1.0,
  # s1's live 3.0 covers a sweep the snapshots split across days (2.0 added)
  jq -nc '{by_session: [{sid: "s2", usd: 0.4}, {sid: "s1", usd: 3.0}, {sid: "s3", usd: 0.5}]}' > "$BENCH_FLEET_COST_FILE"
  run "$SUBJECT" canary dream --json
  assert_success
  assert_equal "$(jq -sc . <<<"$output")" '[{"model":"opus","sweeps":2,"costed":2,"cost_per_sweep":2,"lessons_per_sweep":1,"refused_share":0.5,"stalled_share":0.5},{"model":"sonnet","sweeps":2,"costed":1,"cost_per_sweep":0.5,"lessons_per_sweep":0.5,"refused_share":0,"stalled_share":0.5}]'
  # a truncated snapshot costs its own day only, and is named on stderr
  printf '{' > "$BENCH_TOKENS_DIR/2026-11-17.json"
  run "$SUBJECT" canary dream
  assert_output --partial 'unreadable snapshot'
  assert_line $'sonnet\t2 sweeps\t$0.5/sweep over 1\tlessons/sweep 0.5\trefused 0\tfailed or stalled 0.5'
  # Negative control: the old row is outside 14 days and counts only when asked, with its snapshot's cost
  run "$SUBJECT" canary dream --days 90 --json
  assert_equal "$(grep '^{' <<<"$output" | jq -s 'map(select(.model == "sonnet")) | .[0] | [.sweeps, .costed, .cost_per_sweep]' -c)" '[3,2,25.25]'
  run "$SUBJECT" canary dream --days x
  assert_failure 2
}

@test "canary shepherd: the shepherd's pass lanes compare by model over the span every lane ran, from passes.tsv's lane columns" {
  export TZ=UTC FLEET_SHEPHERD_DIR="$SANDBOX/shepherd" BENCH_NOW=$(date -d 2026-11-07T12:00:00Z +%s)
  mkdir -p "$FLEET_SHEPHERD_DIR"
  printf '%s\n' \
    $'2026-11-06 09:50\tp9\tWORKED\tpass p9: 1 due, 4m\tclaude-sonnet-5-5\t1\t0\t0\t0\t0' \
    $'2026-11-06 10:00\tp1\tWORKED\tpass p1: 2 due, 9m\tclaude-opus-5-5\t2\t0\t0\t0\t1' \
    $'2026-11-06 10:15\tp2\tNOOP\tpass p2: 0 due, 3m\tclaude-opus-5-5\t0\t0\t0\t0\t0' \
    $'2026-11-06 10:30\tp3\tWORKED\tpass p3: 3 due, 8m\tclaude-sonnet-5-5\t2\t1\t1\t1\t1' \
    $'2026-11-06 10:45\tp4\tWORKED\tpass p4: 1 due, 5m' \
    $'2026-11-06 10:50\tp5\tWORKED\tpass p5: 1 due, 5m\t-\t1\t0\t0\t0\t0' \
    $'2026-11-06 11:30\tp6\tWORKED\tpass p6: 4 due, 9m\tclaude-opus-5-5\t1\t1\t3\t0\t0' \
    $'2026-10-20 09:00\tq0\tWORKED\tpass q0: 1 due, 9m\tclaude-opus-5-5\t1\t0\t0\t0\t0' \
    $'2026-10-20 10:00\tp0\tWORKED\tpass p0: 5 due, 9m\tclaude-sonnet-5-5\t5\t5\t5\t0\t0' > "$FLEET_SHEPHERD_DIR/passes.tsv"
  # p9 runs before Opus's first pass and p6 after Sonnet's last: both fall outside the shared span;
  # p4 (no lane columns) and p5 (model -) are no lane at all. Without the span cut Opus would read 1 missed a pass.
  run "$SUBJECT" canary shepherd --json
  assert_success
  assert_equal "$(jq -sc . <<<"$output")" '[{"model":"claude-opus-5-5","from":"2026-11-06 10:00","to":"2026-11-06 10:30","passes":2,"noop_share":0.5,"nudges":2,"progress_share":1,"missed_per_pass":0,"wrong_parks":0,"parks":1},{"model":"claude-sonnet-5-5","from":"2026-11-06 10:00","to":"2026-11-06 10:30","passes":1,"noop_share":0,"nudges":2,"progress_share":0.5,"missed_per_pass":1,"wrong_parks":1,"parks":1}]'
  run "$SUBJECT" canary shepherd
  assert_line $'claude-sonnet-5-5\t1 passes\tnoop 0\t2 nudges\tprogress 0.5\tmissed/pass 1\twrong parks 1/1\t2026-11-06 10:00 to 2026-11-06 10:30'
  # the window reaches back to the old rows only when asked, and the span starts at the later lane's first
  run "$SUBJECT" canary shepherd --days 30 --json
  assert_equal "$(jq -sc 'map({model, passes, from})' <<<"$output")" '[{"model":"claude-opus-5-5","passes":2,"from":"2026-10-20 10:00"},{"model":"claude-sonnet-5-5","passes":3,"from":"2026-10-20 10:00"}]'
  run "$SUBJECT" canary shepherd --days x
  assert_failure 2
  # one lane alone is its own span
  printf '%s\n' $'2026-11-06 10:00\tp1\tWORKED\tpass p1: 2 due, 9m\tclaude-opus-5-5\t2\t0\t0\t0\t1' \
    $'2026-11-06 11:00\tp2\tWORKED\tpass p2: 2 due, 9m\tclaude-opus-5-5\t2\t0\t2\t0\t1' > "$FLEET_SHEPHERD_DIR/passes.tsv"
  run "$SUBJECT" canary shepherd --json
  assert_equal "$(jq -c '[.passes, .missed_per_pass, .from, .to]' <<<"$output")" '[2,1,"2026-11-06 10:00","2026-11-06 11:00"]'
  # lanes that never overlap are refused, not scored against each other's hours
  printf '%s\n' $'2026-11-06 10:00\tp1\tWORKED\tpass p1: 2 due, 9m\tclaude-opus-5-5\t2\t0\t0\t0\t1' \
    $'2026-11-06 11:00\tp2\tWORKED\tpass p2: 2 due, 9m\tclaude-sonnet-5-5\t2\t0\t2\t0\t1' > "$FLEET_SHEPHERD_DIR/passes.tsv"
  run "$SUBJECT" canary shepherd
  assert_failure 1
  assert_output --partial 'the lanes share no span (claude-opus-5-5 2026-11-06 10:00 to 2026-11-06 10:00, claude-sonnet-5-5 2026-11-06 11:00 to 2026-11-06 11:00): they never ran together in these 7 days'
  rm "$FLEET_SHEPHERD_DIR/passes.tsv"
  run "$SUBJECT" canary shepherd
  assert_failure 1
}
