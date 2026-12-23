#!/usr/bin/env bats
# claude-telemetry.sh — the ONE definition of Claude Code's OTel export env, sourced by
# both .ai-rc (interactive) and the agentctl systemd unit (headless).
#
# The guard here is a CONTENT-PRIVACY control, not a convenience: the OTEL_LOG_* vars send
# real prompt and response text to self-hosted Langfuse, and `getent hosts hp-victus` is
# the only thing keeping corporate-VDI sessions from exporting it. A regression is silent
# in the worst direction — everything keeps working, it just also ships your prompts.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  SNIP="$BATS_TEST_DIRNAME/../../.config/shared-hooks/claude-telemetry.sh"
  FAKEBIN="$BATS_TEST_TMPDIR/bin"
  mkdir -p "$FAKEBIN"
  # claude-acct stops without the settings registry, which is private: the public fixture copy
  export SETTINGS_REGISTRY="$BATS_TEST_DIRNAME/../fixtures/settings/settings.json"
  # The snippet gates on `timeout`, which is /usr/bin on Linux but Homebrew coreutils on
  # macOS. Resolve it instead of hardcoding, or the pinned PATH below silently omits it,
  # the guard can never be true, and the on-LAN tests fail as though the snippet were
  # broken. Skipped rather than failed where it genuinely does not exist.
  TIMEOUT_BIN="$(command -v timeout || true)"
  [ -n "$TIMEOUT_BIN" ] || skip "no timeout(1) on PATH"
  TIMEOUT_DIR="$(dirname "$TIMEOUT_BIN")"
}

# Source the snippet in a pristine env with a stubbed `getent`, and dump what it exported.
# $1 = the exit code the fake getent returns (0 = on-LAN, 1 = off-LAN)
telemetry_env() {
  printf '#!/bin/sh\nexit %s\n' "$1" > "$FAKEBIN/getent"
  chmod +x "$FAKEBIN/getent"
  env -i HOME="$HOME" PATH="$FAKEBIN:$TIMEOUT_DIR:/usr/bin:/bin" ${2:+"$2"} bash -c \
    ". '$SNIP' >/dev/null 2>&1; env | grep -E '^(OTEL_|CLAUDE_CODE_ENABLE|CLAUDE_CODE_ENHANCED)' | sort"
}

@test "on-LAN it exports the full telemetry env" {
  run telemetry_env 0
  assert_output --partial 'CLAUDE_CODE_ENABLE_TELEMETRY=1'
  assert_output --partial 'OTEL_EXPORTER_OTLP_ENDPOINT='
  assert_output --partial 'OTEL_METRICS_EXPORTER=otlp'
}

@test "cumulative temporality is set, or Prometheus silently drops every counter" {
  # Claude Code defaults to delta; otelcol.exporter.prometheus only forwards cumulative.
  # Without this only target_info lands — the pipeline looks healthy and carries no data.
  run telemetry_env 0
  assert_output --partial 'OTEL_EXPORTER_OTLP_METRICS_TEMPORALITY_PREFERENCE=cumulative'
}

@test "metrics export every 5s, or a run under the 60s SDK default never logs its cost" {
  run telemetry_env 0
  assert_output --partial 'OTEL_METRIC_EXPORT_INTERVAL=5000'
}

@test "off-LAN it exports NOTHING — the content-privacy gate" {
  # The paired positive is the on-LAN test above; without it a snippet that exported
  # nothing under any condition would pass this one.
  run telemetry_env 1
  assert_output ''
}

@test "off-LAN it exports no prompt-content flag in particular" {
  # Named separately because this is the one that actually leaks: OTEL_LOG_USER_PROMPTS
  # puts prompt text into ClickHouse.
  run telemetry_env 1
  refute_output --partial 'OTEL_LOG_USER_PROMPTS'
  run telemetry_env 0
  assert_output --partial 'OTEL_LOG_USER_PROMPTS=1'
}

@test "a hanging resolver cannot stall the caller" {
  # `timeout 0.3` exists because off-LAN the resolver blocks ~8s on this name. Interactive
  # shells would hang on every launch; the headless runner fires every 12 minutes.
  printf '#!/bin/sh\nsleep 8\nexit 1\n' > "$FAKEBIN/getent"
  chmod +x "$FAKEBIN/getent"
  local start end
  start=$(date +%s%N)
  env -i HOME="$HOME" PATH="$FAKEBIN:/usr/bin:/bin" bash -c ". '$SNIP'" >/dev/null 2>&1
  end=$(date +%s%N)
  [ $(( (end - start) / 1000000 )) -lt 2000 ]
}

@test "service.name defaults to claude-code and is overridable for runners" {
  # The override is what makes "what is the poll loop costing me" answerable at all: without
  # it every unattended run lands in the same bucket as work you are sitting in front of.
  run telemetry_env 0
  assert_output --partial 'service.name=claude-code,'

  printf '#!/bin/sh\nexit 0\n' > "$FAKEBIN/getent"; chmod +x "$FAKEBIN/getent"
  run env -i HOME="$HOME" PATH="$FAKEBIN:$TIMEOUT_DIR:/usr/bin:/bin" CLAUDE_TELEMETRY_SERVICE=claude-agentctl \
    bash -c ". '$SNIP' >/dev/null 2>&1; echo \$OTEL_RESOURCE_ATTRIBUTES"
  assert_output --partial 'service.name=claude-agentctl,'
}

@test "a runner's name is a resource attribute, and only a runner has one" {
  printf '#!/bin/sh\nexit 0\n' > "$FAKEBIN/getent"; chmod +x "$FAKEBIN/getent"
  run env -i HOME="$HOME" PATH="$FAKEBIN:$TIMEOUT_DIR:/usr/bin:/bin" AGENTCTL_NAME=fleet-dispatch \
    bash -c ". '$SNIP' >/dev/null 2>&1; echo \$OTEL_RESOURCE_ATTRIBUTES"
  assert_output --partial 'agentctl.runner=fleet-dispatch'

  run env -i HOME="$HOME" PATH="$FAKEBIN:$TIMEOUT_DIR:/usr/bin:/bin" OTEL_RESOURCE_ATTRIBUTES=agentctl.runner=stale \
    bash -c ". '$SNIP' >/dev/null 2>&1; echo \$OTEL_RESOURCE_ATTRIBUTES"
  refute_output --partial 'agentctl.runner'
}

@test ".ai-rc sources the snippet rather than redefining the env inline" {
  # The whole point of the split: two copies would drift, and the copy that drifts is the
  # one enforcing the privacy guard.
  local airc="$BATS_TEST_DIRNAME/../../.ai-rc"
  run grep -c 'claude-telemetry.sh' "$airc"
  assert_success
  refute_output '0'
  # ...and the inline block is really gone, not merely shadowed.
  run grep -c 'export OTEL_LOG_USER_PROMPTS' "$airc"
  assert_output '0'
}

# Source the snippet on-LAN in a pristine env whose HOME holds the repo's project-name.sh,
# from directory $1, with OTEL_RESOURCE_ATTRIBUTES preset to $2, then run $3.
attrs_in() {
  local home="$BATS_TEST_TMPDIR/home"
  mkdir -p "$home/.config/shared-hooks"
  ln -sf "$BATS_TEST_DIRNAME/../../.config/shared-hooks/project-name.sh" "$home/.config/shared-hooks/project-name.sh"
  printf '#!/bin/sh\nexit 0\n' > "$FAKEBIN/getent"; chmod +x "$FAKEBIN/getent"
  (cd "$1" && env -i HOME="$home" PATH="$FAKEBIN:$TIMEOUT_DIR:/usr/bin:/bin" OTEL_RESOURCE_ATTRIBUTES="$2" \
    bash -c ". '$SNIP' >/dev/null 2>&1; $3")
}

@test "resource attributes set elsewhere survive, and sourcing twice stacks nothing" {
  run attrs_in / 'deployment.environment=lab' ". '$SNIP'; echo \$OTEL_RESOURCE_ATTRIBUTES"
  assert_output "deployment.environment=lab,service.name=claude-code,host.name=$(uname -n)"
}

@test "project is added per launch for the launch directory, and never exported at shell start" {
  # Exported at shell start it would ride into a tmux server's env and label every session
  # started from it later, in any directory: an inherited one is dropped for that reason.
  local dir="$BATS_TEST_TMPDIR/.my-app"
  mkdir -p "$dir"
  run attrs_in "$dir" 'project=stale' 'echo "$OTEL_RESOURCE_ATTRIBUTES"; claude_telemetry_launch'
  assert_line --index 0 "service.name=claude-code,host.name=$(uname -n)"
  assert_line --index 1 "service.name=claude-code,host.name=$(uname -n),project=my-app"
}

# ar-4554: a placed start's directory exists only on the worker, so the dispatcher names it instead of
# launching from it.
@test "a named launch directory labels the project even where it does not exist" {
  run attrs_in / '' "claude_telemetry_launch '$BATS_TEST_TMPDIR/gone/.my-app'"
  assert_output "service.name=claude-code,host.name=$(uname -n),project=my-app"
}

@test "queue.item is the launch's AGENT_QUEUE_ITEM, and an inherited one is dropped" {
  run attrs_in / 'queue.item=stale' 'echo "$OTEL_RESOURCE_ATTRIBUTES"; AGENT_QUEUE_ITEM=fix-menu claude_telemetry_launch; claude_telemetry_launch'
  assert_line --index 0 "service.name=claude-code,host.name=$(uname -n)"
  assert_line --index 1 "host.name=$(uname -n),service.name=claude-agentctl,agentctl.runner=fleet-dispatch,queue.item=fix-menu"
  assert_line --index 2 "service.name=claude-code,host.name=$(uname -n)"
}

@test "a queue launch is fleet-dispatch's whichever runner started it, and one with no item keeps the caller's labels" {
  # The shepherd's AGENTCTL_NAME leaked into its starts, so `agent-usage export check` found
  # queue sessions missing from the by_runner rule's fleet-dispatch series.
  run attrs_in / '' "CLAUDE_TELEMETRY_SERVICE=claude-agentctl AGENTCTL_NAME=shepherd; . '$SNIP' >/dev/null 2>&1
    AGENT_QUEUE_ITEM=gm-1 claude_telemetry_launch; claude_telemetry_launch"
  assert_line --index 0 "host.name=$(uname -n),service.name=claude-agentctl,agentctl.runner=fleet-dispatch,queue.item=gm-1"
  assert_line --index 1 "service.name=claude-agentctl,host.name=$(uname -n),agentctl.runner=shepherd"
}

@test "claude-acct run labels the session with its project and queue item" {
  # Every `cl` and runner start goes through here, so a stale function name behind its off-LAN
  # guard unlabelled the whole fleet without a word: this runs the real launcher.
  local home="$BATS_TEST_TMPDIR/home" dir="$BATS_TEST_TMPDIR/.my-app"
  mkdir -p "$home/.config/shared-hooks" "$dir"
  ln -s "$SNIP" "$home/.config/shared-hooks/claude-telemetry.sh"
  ln -s "$(dirname "$SNIP")/project-name.sh" "$home/.config/shared-hooks/project-name.sh"
  printf '#!/bin/sh\nexit 0\n' > "$FAKEBIN/getent"
  printf '#!/bin/sh\necho "$OTEL_RESOURCE_ATTRIBUTES"\n' > "$FAKEBIN/claude"
  chmod +x "$FAKEBIN/getent" "$FAKEBIN/claude"
  cd "$dir"
  HOME="$home" PATH="$FAKEBIN:$PATH" AGENT_QUEUE_ITEM=fix-menu OTEL_RESOURCE_ATTRIBUTES= \
    run "$BATS_TEST_DIRNAME/../../.local/bin/claude-acct" run
  assert_success
  assert_output --regexp 'project=[^,]+,queue\.item=fix-menu'
}

# The launch defaults sit outside the LAN guard: every launch gets them, on or off the LAN.
connectors_env() {
  printf '#!/bin/sh\nexit %s\n' "$1" > "$FAKEBIN/getent"
  chmod +x "$FAKEBIN/getent"
  env -i HOME="$HOME" PATH="$FAKEBIN:$TIMEOUT_DIR:/usr/bin:/bin" ${2:+"$2"} bash -c \
    ". '$SNIP' >/dev/null 2>&1; echo \"connectors=\${ENABLE_CLAUDEAI_MCP_SERVERS-unset} artifact=\${CLAUDE_CODE_ARTIFACT-unset}\""
}

@test "claude.ai connectors and the Artifact tool default off, on and off the LAN" {
  run connectors_env 0
  assert_output 'connectors=false artifact=0'
  run connectors_env 1
  assert_output 'connectors=false artifact=0'
}

@test "the tools an automated start drops default to Workflow, ScheduleWakeup and Artifact; a launch-time value, empty too, wins" {
  drops() {
    env -i HOME="$HOME" PATH="$FAKEBIN:$TIMEOUT_DIR:/usr/bin:/bin" "$@" bash -c \
      ". '$SNIP' >/dev/null 2>&1; echo \"drop=\${CLAUDE_AUTO_DROP_TOOLS-unset}\""
  }
  printf '#!/bin/sh\nexit 2\n' > "$FAKEBIN/getent"; chmod +x "$FAKEBIN/getent"
  run drops
  assert_output 'drop=Workflow,ScheduleWakeup,Artifact'
  run drops CLAUDE_AUTO_DROP_TOOLS=
  assert_output 'drop='
  run drops CLAUDE_AUTO_DROP_TOOLS=Workflow
  assert_output 'drop=Workflow'
  # A value that is not a comma list of tool names drops none, and says so on stderr.
  for bad in 'Bash(rm:*);x' 'Workflow,' ',Workflow' 'Workflow,,Artifact' 'Workflow Artifact'; do
    drops2() { env -i HOME="$HOME" PATH="$FAKEBIN:$TIMEOUT_DIR:/usr/bin:/bin" CLAUDE_AUTO_DROP_TOOLS="$bad" bash -c \
      ". '$SNIP' >/dev/null; echo \"drop=\${CLAUDE_AUTO_DROP_TOOLS-unset}\"" 2>&1; }
    run drops2
    assert_line --index 0 --partial 'is not a comma list of tool names'
    assert_line --index 1 'drop='
  done
}

@test "a launch-time ENABLE_CLAUDEAI_MCP_SERVERS or CLAUDE_CODE_ARTIFACT wins over the default" {
  run connectors_env 1 ENABLE_CLAUDEAI_MCP_SERVERS=true
  assert_output 'connectors=true artifact=0'
  run connectors_env 1 CLAUDE_CODE_ARTIFACT=1
  assert_output 'connectors=false artifact=1'
}

# The launch-line prefix for a claude started as a tmux pane command, from a pristine env.
launch_env() {
  printf '#!/bin/sh\nexit %s\n' "$1" > "$FAKEBIN/getent"
  chmod +x "$FAKEBIN/getent"
  env -i HOME="$HOME" PATH="$FAKEBIN:$TIMEOUT_DIR:/usr/bin:/bin" bash -c ". '$SNIP' >/dev/null 2>&1; claude_launch_env"
}

@test "claude_launch_env carries every variable the file exports, on the LAN" {
  # Its list is a second copy of the exports; this keeps the two from drifting.
  run launch_env 0
  assert_success
  local v
  for v in $(grep -oE '^ *export [A-Z_]+' "$SNIP" | awk '{ print $2 }'); do
    # Written per launch below, and read by the launcher, not claude, in that order.
    case $v in OTEL_RESOURCE_ATTRIBUTES | CLAUDE_AUTO_DROP_TOOLS) continue ;; esac
    assert_output --partial " $v="
  done
  assert_output --partial 'OTEL_RESOURCE_ATTRIBUTES='
}

@test "claude_launch_env off the LAN carries no telemetry, and drops a parent Claude session's identity either way" {
  run launch_env 1
  assert_success
  refute_output --partial 'OTEL_'
  refute_output --partial 'CLAUDE_CODE_ENABLE_TELEMETRY'
  assert_output --partial 'ENABLE_CLAUDEAI_MCP_SERVERS=false'
  assert_output --partial '-u CLAUDE_CODE_SESSION_ID -u CLAUDE_CODE_CHILD_SESSION -u CLAUDE_CODE_SESSION_ATTENDED'
}

# The launch line from a pristine env whose getent runs $1, with the home address $2 configured (none when
# empty). Each lookup is logged to $BATS_TEST_TMPDIR/asked, and $n in $1 is its number.
launch_env_asking() {
  local home="$BATS_TEST_TMPDIR/home"
  mkdir -p "$home/.config/command-center"
  [ -z "$2" ] || echo "CC_OTLP_ADDR=$2" > "$home/.config/command-center/env"
  printf '#!/bin/sh\necho asked >> "%s/asked"\nn=$(wc -l < "%s/asked")\n%s\n' "$BATS_TEST_TMPDIR" "$BATS_TEST_TMPDIR" "$1" > "$FAKEBIN/getent"
  chmod +x "$FAKEBIN/getent"
  env -i HOME="$home" PATH="$FAKEBIN:$TIMEOUT_DIR:/usr/bin:/bin" bash -c ". '$SNIP' >/dev/null 2>&1; claude_launch_env"
}
asked() { wc -l < "$BATS_TEST_TMPDIR/asked" | tr -d ' '; }
CUT_THEN='[ "$n" -gt 1 ] || exec sleep 60; '

# ar-11353: a lookup cut at 0.3s was read as off the LAN, so the session exported nothing all its life.
@test "a cut lookup is asked again, and the home address turns the export on" {
  run launch_env_asking "$CUT_THEN echo '10.0.0.9   hp-victus.lan'" 10.0.0.9
  assert_success
  assert_output --partial 'OTEL_EXPORTER_OTLP_ENDPOINT=http://hp-victus:4318'
  assert_output --partial 'OTEL_RESOURCE_ATTRIBUTES='
}

# Another network's resolver can cache the answer it was too slow to give the first time.
@test "a cut lookup answered with another address, or with none configured, exports NOTHING" {
  local home
  for home in 10.0.0.9 10.0.0.99 ''; do
    rm -rf "$BATS_TEST_TMPDIR/asked" "$BATS_TEST_TMPDIR/home"
    run launch_env_asking "$CUT_THEN echo '10.0.0.98   hp-victus.example'" "$home"
    assert_success
    refute_output --partial 'OTEL_'
    refute_output --partial 'CLAUDE_CODE_ENABLE_TELEMETRY'
  done
}

@test "a lookup cut twice exports NOTHING, and is not asked a third time" {
  run launch_env_asking 'exec sleep 60' 10.0.0.9
  assert_success
  refute_output --partial 'OTEL_'
  assert_equal "$(asked)" 2
}

@test "a definite no is not asked again" {
  run launch_env_asking 'exit 2' 10.0.0.9
  assert_success
  refute_output --partial 'OTEL_'
  assert_equal "$(asked)" 1
}

@test "claude_launch_env starts with claude-acct scope, so the session gets its own systemd scope" {
  run launch_env 1
  assert_success
  assert_output --regexp '^claude-acct scope env -u CLAUDECODE '
}

@test "claude_launch_env's prefix runs a command with the parent's identity gone and the export set" {
  printf '#!/bin/sh\nexit 0\n' > "$FAKEBIN/getent"
  # claude-acct scope (claude_acct_launch.bats) is stubbed to run its command unscoped.
  printf '#!/bin/sh\nshift; exec "$@"\n' > "$FAKEBIN/claude-acct"
  chmod +x "$FAKEBIN/getent" "$FAKEBIN/claude-acct"
  run env PATH="$FAKEBIN:$PATH" CLAUDE_CODE_SESSION_ID=parent CLAUDE_CODE_CHILD_SESSION=1 bash -c "eval \"\$(env -i HOME='$HOME' PATH='$FAKEBIN:$TIMEOUT_DIR:/usr/bin:/bin' bash -c \". '$SNIP' >/dev/null 2>&1; claude_launch_env\") printenv\""
  assert_success
  refute_output --partial 'CLAUDE_CODE_SESSION_ID='
  refute_output --partial 'CLAUDE_CODE_CHILD_SESSION='
  assert_output --partial 'OTEL_EXPORTER_OTLP_ENDPOINT=http://hp-victus:4318'
}

# program <getent rc> <words...>: the file run as a program from a pristine env, in directory $DIR.
program() {
  printf '#!/bin/sh\nexit %s\n' "$1" > "$FAKEBIN/getent"; chmod +x "$FAKEBIN/getent"
  (cd "$DIR" && env -i HOME="$HOME" PATH="$FAKEBIN:$TIMEOUT_DIR:/usr/bin:/bin" AGENT_QUEUE_ITEM=fix-menu bash "$SNIP" "${@:2}")
}

@test "run as a program, exec gives a command the file's env and launch adds the queue item label" {
  DIR="$BATS_TEST_TMPDIR"
  run program 0 exec sh -c 'echo "$CLAUDE_CODE_ARTIFACT $OTEL_RESOURCE_ATTRIBUTES"; exit 7'
  assert_failure 7
  assert_output "0 service.name=claude-code,host.name=$(uname -n)"
  run program 0 launch printenv OTEL_RESOURCE_ATTRIBUTES
  assert_success
  assert_output --partial 'queue.item=fix-menu'
  # Off the LAN the guard holds for a program too: nothing is exported, and the command still runs.
  run program 1 launch sh -c 'echo "artifact=$CLAUDE_CODE_ARTIFACT otel=${OTEL_EXPORTER_OTLP_ENDPOINT-unset}"'
  assert_success
  assert_output 'artifact=0 otel=unset'
}

@test "run as a program, launch-env prints claude_launch_env's prefix, and a call with no command is a usage error" {
  DIR="$BATS_TEST_TMPDIR"
  run program 0 launch-env "$BATS_TEST_TMPDIR/gone/.my-app"
  assert_success
  assert_output --regexp '^claude-acct scope env '
  assert_output --partial 'project=my-app'
  for bad in '' exec launch nosuch; do
    run program 0 $bad
    assert_failure 2
    assert_output --partial 'usage: claude-telemetry.sh'
  done
}
