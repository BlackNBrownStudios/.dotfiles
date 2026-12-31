#!/usr/bin/env bats
# unity-batch-guard.py: an agent session on the workstation starts no Unity -batchmode or -runTests by hand
# (ask NA0W2F, ucp-4967). Pure command parsing: no Unity starts. The host is set per test.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  GUARD="$BATS_TEST_DIRNAME/../../.claude/hooks/unity-batch-guard.py"
  export UNITY_BATCH_GUARD_HOST=cachyos-x8664-main
}

at() { jq -nc --arg c "$1" '{tool_name:"Bash", cwd:"/tmp", tool_input:{command:$c}}' | python3 "$GUARD"; }

denied() { assert_success; assert_output --partial '"deny"'; assert_output --partial 'unity-batch-guard:'; }
allowed() { assert_success; assert_output ''; }

@test "a raw Unity -batchmode in an agent shell on the workstation is denied and names the pool routes" {
  run at '/home/u/Unity/Hub/Editor/6000.0.58f2/Editor/Unity -batchmode -projectPath /x -executeMethod IngestCli.IngestNamedCli -profiles P'
  denied
  assert_output --partial 'Unity -batchmode'
  assert_output --partial 'ingest.yml'
  assert_output --partial 'scripts/test/probe.sh'
  assert_output --partial 'unity-session.sh start'
}

@test "every way to start a batch or test editor by hand is denied" {
  local c
  for c in "Unity -batchmode" "Unity -runTests -testPlatform EditMode" "unity-editor -batchMode -quit" \
    "Unity.exe -BATCHMODE" "cd /w && Unity -batchmode" "nice -n 19 Unity -batchmode" \
    "timeout 3600 nice -n 19 /opt/Editor/Unity -batchmode" "taskset -c 2-5 Unity -runTests" \
    "xvfb-run -a Unity -batchmode" "env HOME=/x Unity -batchmode" "bash -c 'Unity -batchmode -quit'" \
    "nohup Unity -batchmode > log 2>&1 &" "ls; Unity -batchmode" "systemd-run --user --scope Unity -batchmode"; do
    run at "$c"
    denied
  done
}

@test "unity-session.sh start, the repo's scripts, an editor with no batch flag and reads pass (negative control)" {
  local c
  for c in "scripts/editor/unity-session.sh start clone_0" "scripts/editor/unity-session.sh restart main --force" \
    "scripts/test/run.sh -f X" "scripts/test/probe.sh --ref b -f classes=affected" "Unity -projectPath /w" \
    "rg -n 'Unity -batchmode' docs" "git commit -m 'Unity -batchmode'" "pgrep -af 'Unity -batchmode'" \
    "ssh razer-laptop Unity -batchmode -quit" "echo Unity -batchmode" "unityhub --headless help"; do
    run at "$c"
    allowed
  done
}

@test "the same command passes on another host" {
  UNITY_BATCH_GUARD_HOST=razer-laptop run at 'Unity -batchmode'
  allowed
}

@test "walker-guards.py runs it with the others" {
  run env UNITY_BATCH_GUARD_HOST=cachyos-x8664-main bash -c "jq -nc '{tool_name:\"Bash\", cwd:\"/tmp\", tool_input:{command:\"Unity -batchmode\"}}' | python3 '$BATS_TEST_DIRNAME/../../.claude/hooks/walker-guards.py'"
  assert_success
  assert_output --partial 'unity-batch-guard:'
}
