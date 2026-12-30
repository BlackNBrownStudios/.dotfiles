#!/usr/bin/env bats
# agent-web's deploy check (agent-web-deploy-check, fleet src/web_check.rs): the budgets from its conf, the port
# from the unit, a cold pass and a warm pass of agent-web-shot, and a last line naming each tab over
# budget with its ms. systemctl, curl and agent-web-shot are stubs: no server, no Firefox.

setup() {
  bats_require_minimum_version 1.5.0
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  CHECK="$BATS_TEST_DIRNAME/../../.local/bin/agent-web-deploy-check"
  S="$BATS_TEST_TMPDIR"
  mkdir -p "$S/bin"
  printf 'COLD_MS=1000\nWARM_MS=300\n' >"$S/conf"
  # The unit's environment, a token beside the address, as systemd shows it.
  cat >"$S/bin/systemctl" <<'STUB'
#!/bin/sh
echo "PATH=/usr/bin AGENT_WEB_ADDR=0.0.0.0:8791 AGENT_WEB_HA_TOKEN=secret-token-value"
STUB
  cat >"$S/bin/curl" <<STUB
#!/bin/sh
echo "curl \$*" >>"$S/calls"
exit \$(cat "$S/curl.rc" 2>/dev/null || echo 0)
STUB
  # agent-web-shot: prints \$S/<budget>.out, and exits 1 with \$S/<budget>.err when that exists.
  cat >"$S/shot" <<STUB
#!/bin/sh
echo "shot \$*" >>"$S/calls"
b=\$(echo "\$*" | sed 's/.*--budget \([0-9]*\).*/\1/')
cat "$S/\$b.out"
[ -e "$S/\$b.err" ] && { cat "$S/\$b.err" >&2; exit 1; }
exit 0
STUB
  chmod +x "$S/bin/"* "$S/shot"
  printf '640 agents.example #infra\n180 agents.example #home\n' >"$S/1000.out"
  printf '210 agents.example #infra\n95 agents.example #home\n' >"$S/300.out"
  export AGENT_WEB_DEPLOY_CHECK_CONF="$S/conf" AGENT_WEB_SHOT="$S/shot" PATH="$S/bin:$PATH"
}

@test "deploy-check waits on the unit's own port, runs a cold and a warm pass at their budgets, and names each pass's slowest tab" {
  run "$CHECK"
  assert_success
  assert_line --index 0 '640 agents.example #infra'
  assert_line 'agent-web deploy check: cold under 1000 ms, slowest agents.example #infra 640 ms; warm under 300 ms, slowest agents.example #infra 210 ms'
  run cat "$S/calls"
  assert_line --index 0 --partial 'http://127.0.0.1:8791/healthz'
  assert_line --index 1 'shot --login --kept --time --every-tab --budget 1000'
  assert_line --index 2 'shot --login --kept --time --every-tab --budget 300'
}

@test "deploy-check fails naming each tab over budget with its ms, and never prints the unit's environment" {
  printf 'agent-web-shot: over 300 ms: agents.example #infra 412 ms, ops.example #releases not drawn\nfirefox: a late shutdown line\n' >"$S/300.err"
  run "$CHECK"
  assert_failure 1
  assert_line 'agent-web deploy check: cold under 1000 ms, slowest agents.example #infra 640 ms; warm over 300 ms: agents.example #infra 412 ms, ops.example #releases not drawn'
  refute_output --partial 'secret-token-value'
}

@test "deploy-check exits 2 when it cannot run: no conf numbers, or the server never answers" {
  printf 'COLD_MS=\n' >"$S/conf"
  run "$CHECK"
  assert_failure 2
  assert_output --partial 'sets no numeric COLD_MS and WARM_MS'
  printf 'COLD_MS=1000\nWARM_MS=300\n' >"$S/conf"
  echo 7 >"$S/curl.rc"
  run "$CHECK"
  assert_failure 2
  assert_output 'agent-web deploy check: agent-web did not answer http://127.0.0.1:8791/healthz within 60s of its restart'
  refute_output --partial 'secret-token-value'
}

@test "deploy-check says a pass that could not run, apart from one over budget" {
  echo 'agent-web-shot: --login: on razer: no key' >"$S/1000.err"
  run "$CHECK"
  assert_failure 2
  assert_output --partial 'cold pass could not run: agent-web-shot: --login: on razer: no key'
}

@test "deploy-check exits 2 when a pass could not run, whichever pass was over budget first" {
  echo 'agent-web-shot: over 1000 ms: agents.example #infra 1834 ms' >"$S/1000.err"
  echo 'agent-web-shot: --login: on razer: no key' >"$S/300.err"
  run "$CHECK"
  assert_failure 2
  assert_line 'agent-web deploy check: cold over 1000 ms: agents.example #infra 1834 ms; warm pass could not run: agent-web-shot: --login: on razer: no key'
}

@test "deploy-check waits on agent-web's default port when the unit sets no AGENT_WEB_ADDR" {
  printf '#!/bin/sh\necho "PATH=/usr/bin AGENT_WEB_HA_TOKEN=secret-token-value"\n' >"$S/bin/systemctl"
  run "$CHECK"
  assert_success
  run cat "$S/calls"
  assert_line --index 0 --partial 'http://127.0.0.1:8790/healthz'
}

@test "deploy-check runs in a temp dir of its own, so a TMPDIR its caller's unit removed cannot stop it, and leaves none behind" {
  # fleet-state's TMPDIR, removed when that unit stopped: mktemp under it failed (agent-web P7d).
  export TMPDIR="$S/gone"
  cat >"$S/shot" <<STUB
#!/bin/sh
echo "\$TMPDIR" >>"$S/tmpdirs"
cat "$S/1000.out"
STUB
  chmod +x "$S/shot"
  # mktemp's own stderr ("No such file or directory") is the bug's symptom, which fail-before reads
  # as a missing piece; the check's stdout line is what the fix changes.
  run bash -c '"$1" 2>/dev/null' _ "$CHECK"
  assert_success
  refute_output --partial 'cannot make a temp'
  run cat "$S/tmpdirs"
  assert_line --index 0 --regexp "^/tmp/agent-web-deploy-check\."
  [ ! -e "${lines[0]}" ]
}
