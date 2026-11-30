#!/usr/bin/env bats
# swe-task: one SWE-bench task with an agent's attempt, answer key last. Every source is a file
# seeded into the cache and SWE_TASK_OFFLINE=1 is set, so no test reaches the network.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  ST="$REPO_ROOT/.local/bin/swe-task"
  export SWE_TASK_CACHE="$HOME/cache" SWE_TASK_OFFLINE=1
  EXP="raw.githubusercontent.com/SWE-bench/experiments/main/evaluation/verified"
  GH="raw.githubusercontent.com/someone/20260901_mini/main"
  S3="swe-bench-submissions.s3.amazonaws.com/verified/20240620_sweagent"

  seed api.github.com/repos/SWE-bench/experiments/contents/evaluation/verified \
    '[{"name":"20240620_sweagent","type":"dir"},{"name":"20260901_mini","type":"dir"},{"name":"20250101_noassets","type":"dir"},{"name":"README.md","type":"file"}]'
  seed datasets-server.huggingface.co/rows/SWE-bench/SWE-bench_Verified/test.json "$(rows)"

  # The mini run: assets in the submitter's GitHub repo, mini-swe-agent messages.
  seed "$EXP/20260901_mini/metadata.yaml" 'info:
  name: mini
assets:
  repo: https://github.com/someone/20260901_mini
  logs: https://github.com/someone/20260901_mini/tree/main/logs
  trajs: https://github.com/someone/20260901_mini/tree/main/trajs'
  seed "$EXP/20260901_mini/results/results.json" '{"no_generation":["pkg__pkg-3"],"no_logs":[],"resolved":["pkg__pkg-1"]}'
  seed "$GH/logs/pkg__pkg-1/patch.diff" '--- a/pkg/core.py
+++ b/pkg/core.py
-AGENT-OLD
+AGENT-NEW'
  seed "$GH/logs/pkg__pkg-1/report.json" '{"pkg__pkg-1":{"resolved":true,"patch_successfully_applied":true,"tests_status":{"FAIL_TO_PASS":{"success":["t::fails_before"],"failure":[]},"PASS_TO_PASS":{"success":["t::keeps"],"failure":[]}}}}'
  seed "$GH/trajs/pkg__pkg-1.traj.json" "$(mini_traj)"

  # The SWE-agent run: assets in the public S3 bucket, SWE-agent steps.
  seed "$EXP/20240620_sweagent/metadata.yaml" 'assets:
  logs: s3://swe-bench-submissions/verified/20240620_sweagent/logs
  trajs: s3://swe-bench-submissions/verified/20240620_sweagent/trajs
info:
  name: sweagent'
  seed "$EXP/20240620_sweagent/results/results.json" '{"no_generation":["pkg__pkg-3"],"no_logs":[],"resolved":["pkg__pkg-1"]}'
  seed "$S3/logs/pkg__pkg-2/report.json" '{"pkg__pkg-2":{"resolved":false,"patch_successfully_applied":true,"tests_status":{"FAIL_TO_PASS":{"success":[],"failure":["t::still_fails"]},"PASS_TO_PASS":{"success":[],"failure":[]}}}}'
  seed "$S3/trajs/pkg__pkg-2.traj" '{"trajectory":[{"thought":"Reproduce it first.","action":"python repro.py","observation":"Traceback: boom"}],"info":{"submission":"--- a/pkg/x.py\n+++ b/pkg/x.py\n-SUBMITTED-OLD\n+SUBMITTED-NEW"}}'

  seed "$EXP/20250101_noassets/metadata.yaml" 'info:
  name: none'
}

seed() { mkdir -p "$(dirname "$SWE_TASK_CACHE/$1")" && printf '%s\n' "$2" >"$SWE_TASK_CACHE/$1"; }

rows() {
  python3 -I -c '
import json
row = lambda i, extra: dict({"instance_id": i, "repo": "pkg/pkg", "base_commit": "abc123def4567890",
    "problem_statement": "ISSUE-TEXT for " + i, "hints_text": "", "FAIL_TO_PASS": ["t::fails_before"],
    "PASS_TO_PASS": ["t::keep%d" % n for n in range(25)], "test_patch": "TEST-PATCH ``` with a fence",
    "patch": "GOLD-PATCH for " + i}, **extra)
print(json.dumps([row("pkg__pkg-1", {"hints_text": "HINT-TEXT"}),
                  row("pkg__pkg-2", {"FAIL_TO_PASS": "[\"t::still_fails\"]"}),
                  row("pkg__pkg-3", {})]))'
}

mini_traj() {
  python3 -I -c '
import json
print(json.dumps({"trajectory_format": "mini-swe-agent-1.1", "messages": [
  {"role": "system", "content": "SYSTEM-PROMPT"},
  {"role": "user", "content": "Solve it.\n## Overview\nINSTRUCTIONS"},
  {"role": "assistant", "content": [{"type": "text", "text": "I will look."}],
   "tool_calls": [{"function": {"name": "bash", "arguments": "{\"command\": \"grep -n bug pkg/core.py\"}"}}]},
  {"role": "tool", "content": "LONG-OUTPUT " + "x" * 2500 + " TAIL-OF-OUTPUT"},
  {"role": "exit", "content": "done"}]}))'
}

line_of() { grep -n -m1 -F -- "$1" <<<"$output" | cut -d: -f1; }

@test "a named run and instance renders issue, tests, patch, transcript, then the answer key last" {
  run "$ST" --run 20260901_mini --instance pkg__pkg-1
  assert_success
  assert_line 'Again: `swe-task --split verified --run 20260901_mini --instance pkg__pkg-1`'
  local issue tests patch transcript key gold
  issue=$(line_of '## 1. Issue') tests=$(line_of '## 2. Tests') patch=$(line_of '## 3. Agent patch')
  transcript=$(line_of '## 4. Transcript') key=$(line_of '## 5. Answer key') gold=$(line_of 'GOLD-PATCH for pkg__pkg-1')
  [ "$issue" -lt "$tests" ] && [ "$tests" -lt "$patch" ] && [ "$patch" -lt "$transcript" ]
  [ "$transcript" -lt "$key" ] && [ "$key" -lt "$gold" ]
  [ "$(line_of 'ISSUE-TEXT for pkg__pkg-1')" -lt "$tests" ]
  [ "$(line_of 'HINT-TEXT')" -lt "$tests" ]
  [ "$(line_of '+AGENT-NEW')" -gt "$patch" ] && [ "$(line_of '+AGENT-NEW')" -lt "$transcript" ]
  assert_line 'Verdict: RESOLVED (the run'"'"'s report.json).'
  assert_line '- FAIL_TO_PASS: 1 passed, 0 failed'
}

@test "the mini-swe-agent transcript shows messages and commands, quotes prose and drops the system prompt" {
  run "$ST" --run 20260901_mini --instance pkg__pkg-1
  assert_success
  assert_line '_(system prompt, 13 characters, omitted)_'
  refute_output --partial SYSTEM-PROMPT
  assert_line '> ## Overview'
  refute_line '## Overview'
  assert_line '> I will look.'
  assert_line 'grep -n bug pkg/core.py'
  assert_line '#### 4. exit'
}

@test "a transcript block is cut without --full and whole with it; PASS_TO_PASS lists 20 then a count" {
  run "$ST" --run 20260901_mini --instance pkg__pkg-1
  assert_output --partial '[... 527 more characters; --full shows all]'
  refute_output --partial TAIL-OF-OUTPUT
  assert_line '- ... 5 more; --full lists all'
  run "$ST" --run 20260901_mini --instance pkg__pkg-1 --full
  assert_output --partial TAIL-OF-OUTPUT
  assert_line '- `t::keep24`'
}

@test "a test patch holding a fence is wrapped in a longer one" {
  run "$ST" --run 20260901_mini --instance pkg__pkg-1
  assert_line '````diff'
  assert_line 'TEST-PATCH ``` with a fence'
}

@test "an S3 run renders SWE-agent steps, falls back to the trajectory's submission and lists the failed tests" {
  run "$ST" --run 20240620_sweagent --unresolved --seed 1
  assert_success
  assert_line '# SWE-bench verified: pkg__pkg-2'
  assert_line '1 steps (SWE-agent format).'
  assert_line '> Reproduce it first.'
  assert_line 'python repro.py'
  assert_line 'Traceback: boom'
  assert_line 'From `the submission recorded in pkg__pkg-2.traj`.'
  assert_line '+SUBMITTED-NEW'
  assert_line 'Verdict: NOT RESOLVED (the run'"'"'s report.json).'
  assert_line '  - failed `t::still_fails`'
}

@test "with no run, a random pick skips runs without assets and instances with no generation" {
  seed "$GH/trajs/pkg__pkg-2.traj.json" "$(mini_traj)"
  for seed in 1 2 3 4 5 6 7 8; do
    run "$ST" --seed "$seed"
    assert_success
    refute_output --partial 'pkg__pkg-3'
    refute_output --partial '20250101_noassets'
    assert_output --partial 'Source: `pkg__pkg-'
  done
}

@test "a random pick passes over a run with no trajectory for its instance" {
  for seed in 1 2 3 4 5 6 7 8; do
    run "$ST" --resolved --seed "$seed"
    assert_success
    assert_output --partial 'run `20260901_mini`'
  done
}

@test "--resolved narrows to the run's resolved set, and a run with no logs or trajectory says so" {
  run "$ST" --run 20240620_sweagent --resolved
  assert_success
  assert_line '# SWE-bench verified: pkg__pkg-1'
  assert_line '_This run recorded no patch for this instance._'
  assert_line '_No trajectory found for this instance in this run._'
  assert_line 'Verdict: RESOLVED (the run'"'"'s results.json; no per-test report.json).'
}

@test "--list-runs prints the split's run directories newest first" {
  run "$ST" --list-runs
  assert_success
  assert_output $'20260901_mini\n20250101_noassets\n20240620_sweagent'
}

@test "an unknown instance, a run with nothing matching and an offline cache miss each exit 1" {
  run "$ST" --instance nope__nope-1
  assert_failure 1
  assert_output --partial 'nope__nope-1 is not in SWE-bench/SWE-bench_Verified'
  run "$ST" --run 20250101_noassets
  assert_failure 1
  assert_output --partial 'no run with logs or trajectories has an instance'
  run "$ST" --split lite --run x
  assert_failure 1
  assert_output --partial 'not found'
  run "$ST" --resolved --unresolved
  assert_failure 2
}

@test "a malformed report.json falls back to results.json; a malformed results.json fails and is dropped from the cache" {
  seed "$GH/logs/pkg__pkg-1/report.json" '{"pkg__pkg-1": {"resol'
  run "$ST" --run 20260901_mini --instance pkg__pkg-1
  assert_success
  assert_line 'Verdict: RESOLVED (the run'"'"'s results.json; no per-test report.json).'
  seed "$EXP/20260901_mini/results/results.json" 'not json'
  run "$ST" --run 20260901_mini --instance pkg__pkg-1
  assert_failure 1
  assert_output --partial 'results.json: not valid JSON'
  [ ! -e "$SWE_TASK_CACHE/$EXP/20260901_mini/results/results.json" ]
}

@test "the issue is quoted, so a heading inside it cannot open a section of its own" {
  python3 -I - "$SWE_TASK_CACHE/datasets-server.huggingface.co/rows/SWE-bench/SWE-bench_Verified/test.json" <<'PY'
import json, sys
rows = json.load(open(sys.argv[1]))
rows[0]["problem_statement"] = "Broken.\n## 2. Tests\nnot a section"
json.dump(rows, open(sys.argv[1], "w"))
PY
  run "$ST" --run 20260901_mini --instance pkg__pkg-1
  assert_success
  assert_line '> ## 2. Tests'
  [ "$(grep -c '^## 2. Tests$' <<<"$output")" -eq 1 ]
}

@test "a run whose assets live somewhere unreadable counts as having none" {
  seed "$EXP/20250101_noassets/metadata.yaml" 'assets:
  logs: https://drive.example.com/logs
  trajs: https://drive.example.com/trajs'
  run "$ST" --run 20250101_noassets
  assert_failure 1
  assert_output --partial 'no run with logs or trajectories has an instance; tried 20250101_noassets'
}

@test "a missing or failing gh exits 1 with a message, never a traceback" {
  unset SWE_TASK_OFFLINE
  mkdir -p "$HOME/onlypy" && ln -s "$(command -v python3)" "$HOME/onlypy/python3"
  PATH="$HOME/onlypy" run "$ST" --list-runs --split lite
  assert_failure 1
  assert_output --partial 'swe-task: gh api repos/SWE-bench/experiments/contents/evaluation/lite'
  refute_output --partial Traceback
  mkdir -p "$HOME/bin" && printf '#!/bin/sh\necho "HTTP 502: bad gateway" >&2\nexit 1\n' >"$HOME/bin/gh" && chmod +x "$HOME/bin/gh"
  PATH="$HOME/bin:$PATH" run "$ST" --list-runs --split lite
  assert_failure 1
  assert_output --partial 'HTTP 502: bad gateway'
}
