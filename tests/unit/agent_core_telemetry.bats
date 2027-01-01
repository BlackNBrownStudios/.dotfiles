#!/usr/bin/env bats
# agent-core telemetry env (fleet src/core_cli/telemetry.rs): the one definition of Claude Code's launch environment,
# taken by a shell as `eval "$(agent-core telemetry env)"` (.ai-rc, the agentctl unit). The Rust unit tests cover the
# tables; these drive the binary with a fake getent, as a shell gets it.
#
# The LAN guard is a CONTENT-PRIVACY control: the OTEL_LOG_* vars send real prompt and response text to the self-hosted
# Langfuse, and hp-victus.lan resolving to its home address is the only thing keeping a corporate machine from exporting it.
# A regression is silent in the worst direction, so each off-LAN case has its on-LAN pair.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  CORE="$BATS_TEST_DIRNAME/../../.local/bin/agent-core"
  FAKEBIN="$BATS_TEST_TMPDIR/bin"
  mkdir -p "$FAKEBIN"
  export HOME="$BATS_TEST_TMPDIR/home"
  mkdir -p "$HOME/.config/command-center"
  echo 'CC_OTLP_ADDR=10.0.0.9' > "$HOME/.config/command-center/env"
  TIMEOUT_BIN="$(command -v timeout || true)"
  [ -n "$TIMEOUT_BIN" ] || skip "no timeout(1) on PATH"
  TIMEOUT_DIR="$(dirname "$TIMEOUT_BIN")"
}

# getent_does <sh body>: the fake getent runs this; each call appends a line to $BATS_TEST_TMPDIR/asked.
getent_does() {
  printf '#!/bin/sh\necho x >> "%s/asked"\nn=$(wc -l < "%s/asked")\n%s\n' "$BATS_TEST_TMPDIR" "$BATS_TEST_TMPDIR" "$1" > "$FAKEBIN/getent"
  chmod +x "$FAKEBIN/getent"
}
on_lan() { getent_does "echo '10.0.0.9        STREAM hp-victus.lan'"; }
off_lan() { getent_does 'exit 2'; }
asked() { wc -l < "$BATS_TEST_TMPDIR/asked" | tr -d ' '; }

# evaled [VAR=value]...: eval the env verb in a pristine shell, then print what it exported.
evaled() {
  env -i HOME="$HOME" PATH="$FAKEBIN:$TIMEOUT_DIR:/usr/bin:/bin" "$@" bash -c \
    "eval \"\$('$CORE' telemetry env)\"; env | grep -E '^(OTEL_|CLAUDE_|ENABLE_)' | sort"
}

@test "on the LAN it exports the telemetry env: cumulative metrics every 5s, prompts logged" {
  on_lan
  run evaled
  assert_success
  assert_line 'CLAUDE_CODE_ENABLE_TELEMETRY=1'
  assert_line 'OTEL_EXPORTER_OTLP_ENDPOINT=http://hp-victus.lan:4318'
  assert_line 'OTEL_EXPORTER_OTLP_METRICS_TEMPORALITY_PREFERENCE=cumulative'
  assert_line 'OTEL_METRIC_EXPORT_INTERVAL=5000'
  assert_line 'OTEL_LOG_USER_PROMPTS=1'
  assert_line --partial 'OTEL_RESOURCE_ATTRIBUTES=service.name=claude-code'
}

@test "negative control: off the LAN only the launch defaults are set, no OTel and no prompt flag" {
  off_lan
  run evaled
  assert_success
  assert_line 'ENABLE_CLAUDEAI_MCP_SERVERS=false'
  assert_line 'CLAUDE_CODE_ARTIFACT=0'
  assert_line 'CLAUDE_AUTO_DROP_TOOLS=Workflow,ScheduleWakeup,Artifact'
  refute_output --partial 'OTEL_'
  refute_output --partial 'CLAUDE_CODE_ENABLE_TELEMETRY'
  assert_equal "$(asked)" 1
}

@test "an answer with another address, or no home address configured, exports nothing" {
  getent_does "echo '10.0.0.98       STREAM hp-victus.example'"
  run evaled
  refute_output --partial 'OTEL_'
  on_lan
  rm "$HOME/.config/command-center/env"
  run evaled
  refute_output --partial 'OTEL_'
}

# The bare name is Tailscale's to answer, at home and away alike; only the home router answers hp-victus.lan.
@test "on the tailnet the home router's answer turns the export on, and away the tailnet address exports nothing" {
  local tailnet="hp-victus) echo '100.67.175.8    STREAM hp-victus.example.ts.net' ;;"
  getent_does "case \"\$2\" in $tailnet hp-victus.lan) echo '10.0.0.9        STREAM hp-victus.lan' ;; *) exit 2 ;; esac"
  run evaled
  assert_success
  assert_line 'OTEL_EXPORTER_OTLP_ENDPOINT=http://hp-victus.lan:4318'
  getent_does "case \"\$2\" in $tailnet *) exit 2 ;; esac"
  run evaled
  assert_success
  refute_output --partial 'OTEL_'
  refute_output --partial 'CLAUDE_CODE_ENABLE_TELEMETRY'
  # Even a resolver that answers the .lan name with the tailnet address reads away.
  getent_does "echo '100.67.175.8    STREAM hp-victus.example.ts.net'"
  run evaled
  refute_output --partial 'OTEL_'
}

@test "a lookup cut once is asked again and the home address turns the export on; cut twice, nothing" {
  getent_does "[ \"\$n\" -gt 1 ] || exec sleep 60; echo '10.0.0.9   hp-victus.lan'"
  run evaled
  assert_line 'CLAUDE_CODE_ENABLE_TELEMETRY=1'
  assert_equal "$(asked)" 2
  rm "$BATS_TEST_TMPDIR/asked"
  getent_does 'exec sleep 60'
  run evaled
  assert_success
  refute_output --partial 'OTEL_'
  assert_equal "$(asked)" 2
}

@test "a launch-time value wins over a default, and a runner's service name labels it" {
  on_lan
  run evaled ENABLE_CLAUDEAI_MCP_SERVERS=true CLAUDE_AUTO_DROP_TOOLS= CLAUDE_TELEMETRY_SERVICE=claude-agentctl
  assert_line 'ENABLE_CLAUDEAI_MCP_SERVERS=true'
  assert_line 'CLAUDE_AUTO_DROP_TOOLS='
  assert_line --partial 'service.name=claude-agentctl'
}

@test "on the LAN the eval defines claude_telemetry_launch, which labels one start's project and item; off it, none" {
  on_lan
  mkdir -p "$BATS_TEST_TMPDIR/game"
  run env -i HOME="$HOME" PATH="$FAKEBIN:$TIMEOUT_DIR:/usr/bin:/bin" AGENT_QUEUE_ITEM=fix-menu bash -c \
    "eval \"\$('$CORE' telemetry env)\"; claude_telemetry_launch '$BATS_TEST_TMPDIR/game'"
  assert_success
  assert_output --partial 'project=game'
  assert_output --partial 'queue.item=fix-menu'
  off_lan
  run env -i HOME="$HOME" PATH="$FAKEBIN:$TIMEOUT_DIR:/usr/bin:/bin" bash -c \
    "eval \"\$('$CORE' telemetry env)\"; command -v claude_telemetry_launch || echo none"
  assert_output none
}

@test ".ai-rc takes the environment by the one eval line" {
  run grep -c 'eval "$(agent-core telemetry env)"' "$BATS_TEST_DIRNAME/../../.ai-rc"
  assert_output 1
}
