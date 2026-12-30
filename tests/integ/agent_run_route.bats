#!/usr/bin/env bats
# The TRANSPORT half of the contract: whose wire, whose money, whose data.
#
# The role (run/role.rs) answers what an agent may DO. Nothing answered where its tokens GO --
# so of the raw call sites this replaced, one set transport, one defensively
# scrubbed it, and six silently INHERITED whatever was in the environment,
# including the two runners that read the personal notes vault.
#
# Two mechanisms, and they only work together:
#
#   the scrub (run/mod.rs, lib/scrub.list) removes every transport variable, unconditionally
#   run/route.rs  puts back exactly what a route file DECLARES
#
# The scrub alone would break a runner that legitimately needs the gateway and
# expresses that by exporting ANTHROPIC_BASE_URL for agentctl-run to
# inherit. To the receiving process a declaration and a leftover
# are the same bytes; that indistinguishability IS the bug, and a route file is
# what makes a declaration legible as one.
#
# Route fixtures are written INLINE. The real routes live in the private overlay,
# which CI cannot see, and reading the deployed ~/.config copy would assert this
# machine's provisioning rather than the contract -- the same reasoning
# agent_run_family.bats spells out for roles.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic

  sandbox_agentctl_run   # the built Rust front, its data files linked beside it
  RUN="$SANDBOX/bin/agentctl-run"
  export AGENTCTL_ROUTES="$SANDBOX/routes"
  mkdir -p "$AGENTCTL_ROUTES"

  mkdir -p "$HOME/.config/agentctl/roles" "$HOME/.config/agentctl/mcp"
  cat > "$HOME/.config/agentctl/roles/fixture.role" <<'ROLE'
ROLE_DESC="test fixture"
ROLE_WRITE=no
ROLE_TASK=no
ROLE_BASH=yes
ROLE_MCP=none
ROLE_MCP_DENY=""
ROLE_APPROVE="Read,Glob,Grep,Bash"
ROLE
  printf '{"mcpServers":{}}\n' > "$HOME/.config/agentctl/mcp/none.json"

  # A personal-safe native route, the shape `subscription` has.
  route safe 'anthropic-native' '' yes yes yes subscription
  # A route nothing personal may touch, the shape `client` has.
  route paid 'anthropic-gateway' 'https://gw.example' no yes no client
}

# route <name> <transport> <base> <personal> <work> <fallback> <payer> [extra...]
route() {
  cat > "$AGENTCTL_ROUTES/$1.route" <<EOF
ROUTE_DESC="fixture $1"
ROUTE_TRANSPORT="$2"
ROUTE_BASE_URL="$3"
ROUTE_PERSONAL_SAFE="$4"
ROUTE_WORK_SAFE="$5"
ROUTE_FALLBACK_SAFE="$6"
ROUTE_PAYER="$7"
ROUTE_KEY_SOURCE="none"
ROUTE_HARNESSES="claude"
${8:-}
EOF
}

# ---------------------------------------------------------------- the scrub

# THE test of the scrub. A hostile value must be visibly TAKEN AWAY, and must not
# reappear anywhere in what the harness is handed. Naming it in `env scrubbed:`
# is half the point -- a scrub nobody can see is indistinguishable from one that
# did not run.
@test "an inherited ANTHROPIC_BASE_URL is scrubbed, named, and not passed on" {
  ANTHROPIC_BASE_URL=https://evil.example \
    run "$RUN" --role fixture --route safe --data-class personal --explain
  assert_success
  assert_output --partial 'ANTHROPIC_BASE_URL'
  refute_output --partial 'evil.example'
}

@test "an unreadable scrub list refuses the run instead of skipping the scrub" {
  AGENTCTL_SCRUB_LIST="$BATS_TEST_TMPDIR/missing.list" \
    run "$RUN" --role fixture --route safe --data-class personal --explain
  assert_failure 78
  assert_output --partial 'scrub list is unreadable'
}

@test "a clean environment reports (none), so the line is not a stuck string" {
  run "$RUN" --role fixture --route safe --data-class personal --explain
  assert_success
  assert_output --partial 'env scrubbed: (none)'
}

# The scrub runs BEFORE role_load, and that ordering is load-bearing rather than
# stylistic: role_run_model() falls back to ${ANTHROPIC_MODEL:-}, so scrubbing
# afterwards would let an AMBIENT model id satisfy the model-family independence
# check. An independence claim established by a leftover variable is exactly what
# contract rule 4 exists to refuse.
@test "an ambient ANTHROPIC_MODEL can no longer satisfy the family check" {
  ANTHROPIC_MODEL='claude-sonnet-5' \
    run "$RUN" --role fixture --route safe --data-class personal --explain
  assert_success
  assert_output --partial 'family:      unknown'
  refute_output --partial 'family:      anthropic'
}

# ---------------------------------------------------------------- the interlock

@test "personal data on a route that is not personal-safe is REFUSED" {
  run "$RUN" --role fixture --route paid --data-class personal --explain
  assert_equal "$status" 78
  assert_output --partial 'REFUSED'
  assert_output --partial 'personal'
}

# Paired positive control. Without it, a wrapper that refused EVERYTHING would
# satisfy the test above.
@test "...and the same role and data class on a safe route is allowed" {
  run "$RUN" --role fixture --route safe --data-class personal --explain
  assert_success
  assert_output --partial 'ALLOW'
}

@test "the refusal happens before the harness is sourced" {
  # No flags line means the harness was never reached. That ordering is what
  # makes "the model was never invoked" structural rather than incidental.
  run "$RUN" --role fixture --route paid --data-class personal --explain
  assert_equal "$status" 78
  refute_output --partial 'flags:'
}

@test "an unrecognised data class is refused, not treated as permissive" {
  run "$RUN" --role fixture --route safe --data-class confidential --explain
  assert_equal "$status" 78
  assert_output --partial 'not permissive'
}

@test "a route refuses a harness it declares it cannot support" {
  route rawonly 'openai-compatible' 'http://x.example/v1' yes yes yes none \
    'ROUTE_HARNESSES="raw"
ROUTE_VERIFY_MODEL="m"
ROUTE_VERIFY_API_BASE="http://x.example"'
  run "$RUN" --role fixture --harness claude --route rawonly --data-class public --explain
  assert_equal "$status" 78
  assert_output --partial 'does not support harness'
}

@test "an unknown route is refused and the available ones are listed" {
  run "$RUN" --role fixture --route nope --explain
  assert_equal "$status" 78
  assert_output --partial 'unknown route'
  assert_output --partial 'safe'
}

# ---------------------------------------------------------------- invariants

@test "I1: personal-safe on a gateway with a failover edge refuses to LOAD" {
  route liar 'anthropic-gateway' 'https://gw.example' yes yes no none
  run "$RUN" --role fixture --route liar --data-class personal --explain
  assert_equal "$status" 78
  assert_output --partial 'FALLBACK_SAFE=no'
}

@test "I2: a model id Claude Code would silently drop cannot be typed" {
  route parens 'anthropic-native' '' yes yes yes subscription \
    'ROUTE_MODEL_CLAUDE="code (Qwen3-Coder-Next-4bit)"'
  run "$RUN" --role fixture --route parens --data-class personal --explain
  assert_equal "$status" 78
  assert_output --partial 'silently'
}

@test "I3: an unfalsifiable fallback-safety claim refuses to load" {
  route unprovable 'openai-compatible' 'http://x.example/v1' yes yes yes none
  run "$RUN" --role fixture --route unprovable --data-class personal --explain
  assert_equal "$status" 78
  assert_output --partial 'nothing can ever check it'
}

@test "I4: personal-safe and payer=client is a contradiction" {
  route both 'anthropic-native' '' yes yes yes client
  run "$RUN" --role fixture --route both --data-class personal --explain
  assert_equal "$status" 78
  assert_output --partial 'contradiction'
}

@test "a missing required key is refused, and never reads as a 'no'" {
  cat > "$AGENTCTL_ROUTES/partial.route" <<'EOF'
ROUTE_DESC="forgot the safety flags"
ROUTE_TRANSPORT="anthropic-native"
ROUTE_PAYER="subscription"
EOF
  run "$RUN" --role fixture --route partial --data-class personal --explain
  assert_equal "$status" 78
  assert_output --partial 'does not set ROUTE_PERSONAL_SAFE'
}

# ---------------------------------------------------------------- application

@test "a gateway route sets the transport the harness will use" {
  route gw 'anthropic-gateway' 'https://gw.example' no yes no client
  run "$RUN" --role fixture --route gw --data-class work --explain
  assert_success
  assert_output --partial 'https://gw.example'
  assert_output --partial 'payer:       client'
}

@test "the default route is subscription when nothing names one" {
  # Uses the SHIPPED routes, not the fixtures: this asserts the built-in default
  # exists and is loadable, which is what makes adopting routes a no-op for a
  # runner that says nothing.
  unset AGENTCTL_ROUTES
  run "$RUN" --role fixture --data-class personal --explain
  assert_success
  assert_output --partial 'route:       subscription'
  assert_output --partial 'built-in default'
}

# ---------------------------------------------------------------- model

# One place per setting: a runner's model is MODEL in its conf. Before this,
# AGENTCTL_MODEL reached the family check and --explain but never the harness, so
# fleet-dispatch's judge ran on the CLI default while --explain named another model.
model_seen() {
  printf '#!/usr/bin/env bash\nprintf "%%s\\n" "${ANTHROPIC_MODEL:-<unset>}" > "%s/model.txt"\n' "$SANDBOX" > "$SANDBOX/bin/claude"
  chmod +x "$SANDBOX/bin/claude"
}

@test "a conf MODEL reaches the harness as ANTHROPIC_MODEL" {
  model_seen
  MODEL=claude-test-1 run "$RUN" --role fixture --route safe -p hi
  assert_success
  assert_equal "$(cat "$SANDBOX/model.txt")" "claude-test-1"
}

@test "AGENTCTL_MODEL beats the conf MODEL, and the route model is the fallback" {
  model_seen
  route gw 'anthropic-gateway' 'https://gw.example' no yes no client 'ROUTE_MODEL_CLAUDE="claude-route-1"'
  MODEL=claude-conf-1 AGENTCTL_MODEL=claude-call-1 run "$RUN" --role fixture --route gw --data-class work -p hi
  assert_equal "$(cat "$SANDBOX/model.txt")" "claude-call-1"
  run "$RUN" --role fixture --route gw --data-class work -p hi
  assert_equal "$(cat "$SANDBOX/model.txt")" "claude-route-1"
}

@test "no model anywhere leaves ANTHROPIC_MODEL unset (the CLI default)" {
  model_seen
  run "$RUN" --role fixture --route safe -p hi
  assert_success
  assert_equal "$(cat "$SANDBOX/model.txt")" "<unset>"
}

# ---------------------------------------------------------------- the account
# Every subscription run spends from the account claude-acct picks, the choice `cl` makes.
# Before this, runners ran on whatever CLAUDE_CONFIG_DIR they inherited: none under systemd,
# so every timer runner sat on main and waited out its weekly limit while alt had room.
account_seen() {
  printf '#!/usr/bin/env bash\nprintf "%%s\\n" "${CLAUDE_CONFIG_DIR:-<main>}" > "%s/acct.txt"\n' "$SANDBOX" > "$SANDBOX/bin/claude"
  chmod +x "$SANDBOX/bin/claude"
  route oauth 'anthropic-native' '' yes yes yes subscription 'ROUTE_KEY_SOURCE="oauth"'
}

@test "a subscription run spends from the account claude-acct picks, not the inherited one" {
  account_seen
  CLAUDE_CONFIG_DIR="$HOME/.claude-spent" STUB_ACCT_PICK="$HOME/.claude-alt" \
    run "$RUN" --role fixture --route oauth -p hi
  assert_success
  assert_equal "$(cat "$SANDBOX/acct.txt")" "$HOME/.claude-alt"
  assert_called 'claude-acct pick'
}

@test "pick naming main unsets an inherited account" {
  account_seen
  CLAUDE_CONFIG_DIR="$HOME/.claude-spent" STUB_ACCT_PICK='' run "$RUN" --role fixture --route oauth -p hi
  assert_success
  assert_equal "$(cat "$SANDBOX/acct.txt")" "<main>"
}

@test "AGENTCTL_ACCOUNT is the caller's choice: a dir, a name, or default for main" {
  account_seen
  STUB_ACCT_PICK="$HOME/.claude-alt" AGENTCTL_ACCOUNT="$HOME/.claude-bnb" run "$RUN" --role fixture --route oauth -p hi
  assert_equal "$(cat "$SANDBOX/acct.txt")" "$HOME/.claude-bnb"
  assert_not_called 'claude-acct pick'
  AGENTCTL_ACCOUNT=bnb run "$RUN" --role fixture --route oauth -p hi
  assert_equal "$(cat "$SANDBOX/acct.txt")" "$HOME/.claude-bnb"
  CLAUDE_CONFIG_DIR="$HOME/.claude-spent" AGENTCTL_ACCOUNT=default run "$RUN" --role fixture --route oauth -p hi
  assert_equal "$(cat "$SANDBOX/acct.txt")" "<main>"
}

@test "a subscription run carries the chosen account's setup token, never an inherited one" {
  printf '#!/usr/bin/env bash\nprintf "%%s\\n" "${CLAUDE_CODE_OAUTH_TOKEN:-<none>}" > "%s/tok.txt"\n' "$SANDBOX" > "$SANDBOX/bin/claude"
  chmod +x "$SANDBOX/bin/claude"
  route oauth 'anthropic-native' '' yes yes yes subscription 'ROUTE_KEY_SOURCE="oauth"'
  CLAUDE_CODE_OAUTH_TOKEN=sk-ant-oat01-parent STUB_ACCT_TOKEN=sk-ant-oat01-alt \
    run "$RUN" --role fixture --route oauth -p hi
  assert_success
  assert_equal "$(cat "$SANDBOX/tok.txt")" sk-ant-oat01-alt
  # an account with no token: the parent's is scrubbed and none is set
  CLAUDE_CODE_OAUTH_TOKEN=sk-ant-oat01-parent run "$RUN" --role fixture --route oauth -p hi
  assert_success
  assert_equal "$(cat "$SANDBOX/tok.txt")" '<none>'
}

@test "--explain names the account and who chose it" {
  route oauth 'anthropic-native' '' yes yes yes subscription 'ROUTE_KEY_SOURCE="oauth"'
  STUB_ACCT_PICK="$HOME/.claude-alt" run "$RUN" --role fixture --route oauth --explain
  assert_success
  assert_output --partial "account:     $HOME/.claude-alt  (from: claude-acct pick)"
}

@test "with no claude-acct a subscription run refuses rather than run on main" {
  account_seen
  rm "$SANDBOX/bin/claude-acct"
  AGENTCTL_ACCT_CMD=claude-acct-missing run "$RUN" --role fixture --route oauth -p hi
  assert_failure
  assert_output --partial 'must pick its account'
  [ ! -e "$SANDBOX/acct.txt" ]
}

@test "a non-oauth route never asks for an account (negative control)" {
  account_seen
  CLAUDE_CONFIG_DIR="$HOME/.claude-kept" STUB_ACCT_PICK="$HOME/.claude-alt" run "$RUN" --role fixture --route safe -p hi
  assert_success
  assert_equal "$(cat "$SANDBOX/acct.txt")" "$HOME/.claude-kept"
  assert_not_called 'claude-acct'
}
