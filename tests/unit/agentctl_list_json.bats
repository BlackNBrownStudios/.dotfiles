#!/usr/bin/env bats
# agentctl list --json: a runner whose `agentctl-run resolve` fails carries resolve_error naming the
# exit and stderr, so "could not resolve" reads apart from "nothing set" (resolve_error null).
# agent-core (the conf loader) and agentctl-run are stubs on PATH.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  export AGENTCTL_CONF_DIR="$SANDBOX/agents" AGENTCTL_STATE_DIR="$SANDBOX/state"
  mkdir -p "$AGENTCTL_CONF_DIR"
  printf 'ROLE=writer\n' > "$AGENTCTL_CONF_DIR/broken.conf"
  printf 'ROLE=reader\n' > "$AGENTCTL_CONF_DIR/fine.conf"
  printf '#!/usr/bin/env bash\nprintf "ENABLED=yes\\nPRIORITY=5\\n"\n' > "$SANDBOX/bin/agent-core"
  # resolve fails for role writer, with a reason on stderr; any other role resolves.
  cat > "$SANDBOX/bin/agentctl-run" <<'STUB'
#!/usr/bin/env bash
[ "$3" = writer ] && { echo "route table unreadable" >&2; exit 3; }
printf '{"model":"m1","route":"r1"}\n'
STUB
  chmod +x "$SANDBOX/bin/agent-core" "$SANDBOX/bin/agentctl-run"
}

@test "a failed resolve is named in resolve_error; a resolved runner's is null" {
  run "$AGENTCTL_BIN" list --json
  assert_success
  assert_equal "$(jq -r '.[] | select(.name == "broken") | .resolve_error' <<<"$output")" \
    'agentctl-run resolve exited 3: route table unreadable'
  assert_equal "$(jq -r '.[] | select(.name == "broken") | .model' <<<"$output")" null
  assert_equal "$(jq -r '.[] | select(.name == "fine") | .resolve_error' <<<"$output")" null
  assert_equal "$(jq -r '.[] | select(.name == "fine") | .model' <<<"$output")" m1
}

@test "a resolve that fails with nothing on stderr still names its exit" {
  printf '#!/usr/bin/env bash\nexit 2\n' > "$SANDBOX/bin/agentctl-run"
  run "$AGENTCTL_BIN" list --json
  assert_success
  assert_equal "$(jq -r '.[0].resolve_error' <<<"$output")" 'agentctl-run resolve exited 2'
}
