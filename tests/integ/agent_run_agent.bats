#!/usr/bin/env bats
# agentctl-run --agent <name>: a model call defined by its conf, recorded in calls.jsonl.
#
# Before this, a judge inside a script ran as `agentctl-run --role observe` with its prompt
# inline: no conf, no record of its own, and its cost and trace filed under whichever session
# or runner called it. The fleet-dispatch runner is ROLE=build, and its judge could inherit it.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  sandbox_agentctl_run   # the built Rust front, its data files linked beside it
  RUN="$SANDBOX/bin/agentctl-run"
  CALLS="$HOME/.local/state/agentctl/calls.jsonl"

  # Inline role fixtures: the real roles live in the private overlay (see agent_run_family.bats).
  mkdir -p "$HOME/.config/agentctl/roles" "$HOME/.config/agentctl/mcp" "$AGENTCTL_CONF_DIR"
  for r in watcher builder; do
    printf 'ROLE_DESC="%s fixture"\nROLE_WRITE=no\nROLE_TASK=no\nROLE_BASH=yes\nROLE_MCP=none\nROLE_MCP_DENY=""\nROLE_APPROVE="Read"\n' "$r" \
      > "$HOME/.config/agentctl/roles/$r.role"
  done
  printf '{"mcpServers":{}}\n' > "$HOME/.config/agentctl/mcp/none.json"

  PROMPT_FILE="$SANDBOX/policy.md"
  printf 'You are the fixture judge.\n' > "$PROMPT_FILE"
  printf 'NAME=judge\nKIND=call\nLANE=observe\nROLE=watcher\nDESCRIPTION=x\nPROMPT="%s"\n' "$PROMPT_FILE" \
    > "$AGENTCTL_CONF_DIR/judge.conf"

  # The harness's exec target: logs argv and env, answers like `claude -p --output-format json`.
  fake_claude "$(cat <<'JSON'
{"type":"result","is_error":false,"result":"VERDICT-OK","session_id":"sess-1","total_cost_usd":0.012,"usage":{"input_tokens":120,"output_tokens":30,"cache_read_input_tokens":5,"cache_creation_input_tokens":0},"modelUsage":{"claude-sonnet-5-5":{}}}
JSON
)"
}

# fake_claude <json reply>: replies <json> to a --output-format json call, "plain" otherwise.
fake_claude() {
  printf '%s\n' "$1" > "$SANDBOX/claude.reply"
  {
    echo '#!/usr/bin/env bash'
    echo "printf '%s\n' \"\$@\" > '$SANDBOX/claude.argv'"
    echo "[ -t 0 ] || cat > '$SANDBOX/claude.stdin'"
    echo "printf 'ENDPOINT=%s\nOTEL=%s\nNAME=%s\nNO_MDS=%s\n' \"\${OTEL_EXPORTER_OTLP_ENDPOINT:-}\" \"\${OTEL_RESOURCE_ATTRIBUTES:-}\" \"\${AGENTCTL_NAME:-}\" \"\${CLAUDE_CODE_DISABLE_CLAUDE_MDS:-}\" > '$SANDBOX/claude.env'"
    echo "case \" \$* \" in *' --output-format json '*) cat '$SANDBOX/claude.reply' ;; *) echo plain ;; esac"
  } > "$SANDBOX/bin/claude"
  chmod +x "$SANDBOX/bin/claude"
}

@test "an agent call prints the plain result, puts the PROMPT file first, and writes one call line" {
  run "$RUN" --agent judge -p "the input"
  assert_success
  assert_output 'VERDICT-OK'
  # one input on stdin: the PROMPT file, a blank line, then the caller's input
  run grep -c 'You are the fixture judge.' "$SANDBOX/claude.stdin"
  assert_output 1
  run grep -A2 'You are the fixture judge.' "$SANDBOX/claude.stdin"
  assert_output "$(printf 'You are the fixture judge.\n\nthe input')"
  run jq -r '[.agent, .role, .exit, .session_id, .cost_usd, ."gen_ai.usage.input_tokens", ."gen_ai.response.model", .raw] | @tsv' "$CALLS"
  assert_output "$(printf 'judge\twatcher\t0\tsess-1\t0.012\t120\tclaude-sonnet-5-5\tVERDICT-OK')"
  assert_equal "$(jq -r .prompt_sha "$CALLS")" "$(git hash-object "$PROMPT_FILE")"
  assert_equal "$(wc -l < "$CALLS")" 1
}

@test "the conf's role wins over a parent runner's ROLE; a --role flag still wins over the conf" {
  ROLE=builder run "$RUN" --agent judge --explain
  assert_success
  assert_line 'role:        watcher'
  assert_line 'agent:       judge (call)'
  assert_line --regexp '^prompt: +.*policy\.md  sha [0-9a-f]{12}$'
  run "$RUN" --agent judge --role builder --explain
  assert_line 'role:        builder'
}

@test "the call is labelled with its own agent in telemetry, keeping the other attributes" {
  OTEL_RESOURCE_ATTRIBUTES='service.name=claude-code,agentctl.runner=fleet-dispatch,host.name=h' \
    AGENTCTL_NAME=fleet-dispatch run "$RUN" --agent judge -p x
  assert_success
  run cat "$SANDBOX/claude.env"
  assert_line 'OTEL=service.name=claude-code,host.name=h,agentctl.runner=judge'
  assert_line 'NAME=judge'
}

@test "a call whose caller exports no telemetry exports its own at home, and none away (ar-13605)" {
  unset "${!OTEL_@}" CLAUDE_CODE_ENABLE_TELEMETRY CLAUDE_TELEMETRY_SERVICE
  mkdir -p "$HOME/.config/command-center"
  echo 'CC_OTLP_ADDR=10.0.0.9' > "$HOME/.config/command-center/env"
  printf '#!/bin/sh\necho "10.0.0.9  STREAM hp-victus.lan"\n' > "$SANDBOX/bin/getent"
  chmod +x "$SANDBOX/bin/getent"
  AGENT_QUEUE_ITEM=ask-resume-x run "$RUN" --agent judge -p x
  assert_success
  run cat "$SANDBOX/claude.env"
  assert_line 'ENDPOINT=http://hp-victus.lan:4318'
  assert_line --regexp '^OTEL=service.name=claude-agentctl,host.name=[^,]+,agentctl.runner=judge,(project=[^,]+,)?queue.item=ask-resume-x$'
  # A caller that turned the export off stays dark at home.
  for off in OTEL_EXPORTER_OTLP_ENDPOINT= CLAUDE_CODE_ENABLE_TELEMETRY=0; do
    run env "$off" "$RUN" --agent judge -p x
    assert_success
    run cat "$SANDBOX/claude.env"
    assert_line 'ENDPOINT='
    assert_line 'OTEL='
  done
  printf '#!/bin/sh\nexit 2\n' > "$SANDBOX/bin/getent"
  run "$RUN" --agent judge -p x
  assert_success
  run cat "$SANDBOX/claude.env"
  assert_line 'ENDPOINT='
  assert_line 'OTEL='
}

@test "a caller's call id links its record to the call line" {
  AGENTCTL_CALL_ID=abc123 run "$RUN" --agent judge -p x
  assert_success
  assert_equal "$(jq -r .id "$CALLS")" abc123
}

@test "a reply that is not a JSON result is passed through and still recorded with its exit" {
  printf '#!/usr/bin/env bash\necho "API Error: overloaded"; exit 3\n' > "$SANDBOX/bin/claude"
  run "$RUN" --agent judge -p x
  assert_failure 3
  assert_output 'API Error: overloaded'
  assert_equal "$(jq -r '[.exit, .raw] | @tsv' "$CALLS")" "$(printf '3\tAPI Error: overloaded')"
}

@test "a call its caller kills still writes its line, with the signal's exit code" {
  # The fake call says it is up on one fifo, then blocks on another nobody writes: no timing.
  mkfifo "$SANDBOX/started" "$SANDBOX/never"
  printf '#!/usr/bin/env bash\necho $$ > "%s"\nread -r _ < "%s"\n' "$SANDBOX/started" "$SANDBOX/never" > "$SANDBOX/bin/claude"
  "$RUN" --agent judge -p x >/dev/null 2>&1 &
  local pid=$! rc=0 child
  # A guard, not a wait: a run that dies before the call opens the fifo fails here, never hangs.
  child=$(timeout 20 cat "$SANDBOX/started") || fail "the call never started"
  kill -TERM "$pid"
  wait "$pid" || rc=$?
  assert_equal "$rc" 143
  assert_equal "$(jq -r '[.agent, .exit, (.duration_ms | type)] | @tsv' "$CALLS")" "$(printf 'judge\t143\tnumber')"
  # The kill reached the call itself: no orphan keeps running after its record.
  run kill -0 "$child"
  assert_failure
}

# schema_conf: the fixture judge with a SCHEMA key, and a reply that fills it.
schema_conf() {
  printf '{"type":"object","properties":{"call":{"type":"string"}}}\n' > "$SANDBOX/verdict.schema.json"
  printf 'SCHEMA="%s"\n' "$SANDBOX/verdict.schema.json" >> "$AGENTCTL_CONF_DIR/judge.conf"
  fake_claude '{"type":"result","is_error":false,"result":"","structured_output":{"call":"human","reason":"a b"},"session_id":"sess-1"}'
}

@test "an agent with a SCHEMA passes it to claude and prints the structured reply as one JSON line" {
  schema_conf
  run "$RUN" --agent judge -p x
  assert_success
  assert_output '{"call":"human","reason":"a b"}'
  run grep -Fx -A1 -- --json-schema "$SANDBOX/claude.argv"
  assert_line '{"type":"object","properties":{"call":{"type":"string"}}}'
  assert_equal "$(jq -r .raw "$CALLS")" '{"call":"human","reason":"a b"}'
  # one line, newline included: a `read` loop over the reply sees its last line
  run bash -c '"$1" --agent judge -p x | wc -l' _ "$RUN"
  assert_output 1
}

@test "a schema run with no structured_output prints its prose, so the caller's parse fails (negative control)" {
  schema_conf
  fake_claude '{"type":"result","is_error":true,"result":"gave up","session_id":"sess-1"}'
  run "$RUN" --agent judge -p x
  assert_output 'gave up'
}

@test "a call's --schema replaces the conf's SCHEMA for that call only" {
  schema_conf
  printf '{"type":"object","properties":{"call":{"type":"string"}},"minItems":2}\n' > "$SANDBOX/call.schema.json"
  run "$RUN" --agent judge --schema "$SANDBOX/call.schema.json" -p x
  assert_success
  run grep -Fx -A1 -- --json-schema "$SANDBOX/claude.argv"
  assert_line '{"type":"object","properties":{"call":{"type":"string"}},"minItems":2}'
  # negative control: an unreadable one is refused before the harness runs
  rm -f "$SANDBOX/claude.argv"
  run "$RUN" --agent judge --schema "$SANDBOX/missing.json" -p x
  assert_failure
  assert_output --partial 'not a readable JSON file'
  assert [ ! -e "$SANDBOX/claude.argv" ]
}

@test "an agent without a SCHEMA passes no --json-schema (negative control)" {
  run "$RUN" --agent judge -p x
  assert_success
  run grep -Fx -- --json-schema "$SANDBOX/claude.argv"
  assert_failure
}

# arg_after <flag> -> the argv element after <flag> in the fake claude's argv, or exit 1 when absent
arg_after() {
  local -a a; mapfile -t a < "$SANDBOX/claude.argv"
  local i; for ((i = 0; i + 1 < ${#a[@]}; i++)); do [ "${a[i]}" = "$1" ] && { printf '%s' "${a[i + 1]}"; return 0; }; done
  return 1
}

@test "a CALL_CONTEXT=lean agent drops the skills, the tools and the CLAUDE.md files from its call" {
  printf 'CALL_CONTEXT=lean\n' >> "$AGENTCTL_CONF_DIR/judge.conf"
  run "$RUN" --agent judge -p x
  assert_success
  run arg_after --tools
  assert_success
  assert_output ''
  run grep -Fx -- --disable-slash-commands "$SANDBOX/claude.argv"
  assert_success
  run grep -Fx NO_MDS=1 "$SANDBOX/claude.env"
  assert_success
}

@test "a lean agent with a SCHEMA keeps StructuredOutput, the tool its reply comes back through" {
  schema_conf
  printf 'CALL_CONTEXT=lean\n' >> "$AGENTCTL_CONF_DIR/judge.conf"
  run "$RUN" --agent judge -p x
  assert_success
  assert_output '{"call":"human","reason":"a b"}'
  run arg_after --tools
  assert_output StructuredOutput
}

@test "--context full keeps the tools and the CLAUDE.md files on a lean agent's call" {
  printf 'CALL_CONTEXT=lean\n' >> "$AGENTCTL_CONF_DIR/judge.conf"
  run "$RUN" --agent judge --role watcher --context full -p x
  assert_success
  run grep -Fx -e --tools -e --disable-slash-commands "$SANDBOX/claude.argv"
  assert_failure
  run grep -Fx NO_MDS= "$SANDBOX/claude.env"
  assert_success
}

@test "--context lean trims the call of an agent whose conf sets no CALL_CONTEXT" {
  run "$RUN" --agent judge -p x --context lean
  assert_success
  run arg_after --tools
  assert_success
  assert_output ''
  run grep -Fx NO_MDS=1 "$SANDBOX/claude.env"
  assert_success
}

@test "a --context that is not lean or full is refused before the harness runs (negative control)" {
  run "$RUN" --agent judge --context bare -p x
  assert_failure
  assert_output --partial "--context 'bare' is not lean or full"
  assert [ ! -e "$SANDBOX/claude.argv" ]
}

@test "a lean agent on another harness is refused (negative control)" {
  printf 'CALL_CONTEXT=lean\n' >> "$AGENTCTL_CONF_DIR/judge.conf"
  run "$RUN" --agent judge --harness codex -p x
  assert_failure
  assert_output --partial 'needs the claude harness'
}

@test "an agent without CALL_CONTEXT keeps the full call context, whatever its parent exported (negative control)" {
  AGENT_CALL_CONTEXT=lean CLAUDE_CODE_DISABLE_CLAUDE_MDS=1 run "$RUN" --agent judge -p x
  assert_success
  run grep -Fx -e --tools -e --disable-slash-commands "$SANDBOX/claude.argv"
  assert_failure
  run grep -Fx NO_MDS= "$SANDBOX/claude.env"
  assert_success
}

@test "a CALL_CONTEXT that is not lean is refused before the harness runs (negative control)" {
  printf 'CALL_CONTEXT=bare\n' >> "$AGENTCTL_CONF_DIR/judge.conf"
  run "$RUN" --agent judge -p x
  assert_failure
  assert_output --partial "CALL_CONTEXT='bare' is not empty or lean"
  assert [ ! -e "$SANDBOX/claude.argv" ]
}

@test "a SCHEMA that is not readable JSON is refused before the harness runs (negative control)" {
  printf 'SCHEMA="%s"\n' "$SANDBOX/missing.json" >> "$AGENTCTL_CONF_DIR/judge.conf"
  run "$RUN" --agent judge -p x
  assert_failure
  assert_output --partial 'not a readable JSON file'
  assert [ ! -e "$SANDBOX/claude.argv" ]
}

@test "an unregistered agent is refused before the harness runs (negative control)" {
  run "$RUN" --agent nobody -p x
  assert_failure 78
  assert_output --partial "no agent 'nobody'"
  assert [ ! -e "$SANDBOX/claude.argv" ]
  assert [ ! -e "$CALLS" ]
}

@test "a call without --agent is exec'd as before and writes no call line (negative control)" {
  run "$RUN" --role watcher -p x
  assert_success
  assert_output plain
  assert [ ! -e "$CALLS" ]
}

# An HTTP model call (raw harness) is an agent too: one chat call on its route, recorded the
# same way. notes-version-summary carried its own curl until judges plan phase 7.
raw_agent() {
  mkdir -p "$HOME/.config/agentctl/routes"
  printf 'ROUTE_DESC=fixture\nROUTE_TRANSPORT=openai-compatible\nROUTE_BASE_URL="http://origin.test/v1"\nROUTE_MODEL_RAW="fast (fixture)"\nROUTE_KEY_SOURCE=none\nROUTE_PAYER=none\nROUTE_PERSONAL_SAFE=yes\nROUTE_WORK_SAFE=yes\nROUTE_FALLBACK_SAFE=yes\nROUTE_VERIFY_MODEL=x\nROUTE_VERIFY_API_BASE=http://origin.test\nROUTE_HARNESSES=raw\n' \
    > "$HOME/.config/agentctl/routes/origin.route"
  printf 'NAME=summer\nKIND=call\nLANE=observe\nROLE=watcher\nDESCRIPTION=x\nHARNESS=raw\nROUTE=origin\nMAX_TOKENS=300\nTEMPERATURE=0.2\nPROMPT="%s"\n' "$PROMPT_FILE" \
    > "$AGENTCTL_CONF_DIR/summer.conf"
  printf '%s\n' "$1" > "$SANDBOX/curl.reply"
  # A stand-in for the curl the raw harness runs: it reads the request body from the file named
  # by --data-binary @file, writes the canned reply to the -o file, and prints the -w status.
  {
    echo '#!/usr/bin/env bash'
    echo "printf '%s\n' \"\$@\" > '$SANDBOX/curl.argv'"
    echo 'while [ $# -gt 0 ]; do case "$1" in -o) o=$2; shift ;; --data-binary) b=${2#@}; shift ;; esac; shift; done'
    echo "cat \"\$b\" > '$SANDBOX/curl.body'"
    echo "cat '$SANDBOX/curl.reply' > \"\$o\""
    echo "printf 200"
  } > "$SANDBOX/bin/curl"
  chmod +x "$SANDBOX/bin/curl"
}

@test "a raw agent sends its PROMPT file as the system message and records the chat call" {
  raw_agent '{"model":"fast (fixture)","choices":[{"message":{"content":"SUMMARY-OK"}}],"usage":{"prompt_tokens":40,"completion_tokens":7}}'
  run "$RUN" --agent summer -p "the notes"
  assert_success
  assert_output 'SUMMARY-OK'
  run jq -r '[.model, .temperature, .max_tokens, .messages[0].role, .messages[0].content, .messages[1].role, .messages[1].content] | @tsv' "$SANDBOX/curl.body"
  assert_output "$(printf 'fast (fixture)\t0.2\t300\tsystem\tYou are the fixture judge.\\n\tuser\tthe notes')"
  run grep -x 'http://origin.test/v1/chat/completions' "$SANDBOX/curl.argv"
  assert_success
  run jq -r '[.agent, .harness, .exit, ."gen_ai.request.model", ."gen_ai.usage.input_tokens", ."gen_ai.usage.output_tokens", .raw] | @tsv' "$CALLS"
  assert_output "$(printf 'summer\traw\t0\tfast (fixture)\t40\t7\tSUMMARY-OK')"
  assert_equal "$(jq -r .prompt_sha "$CALLS")" "$(git hash-object "$PROMPT_FILE")"
  assert [ ! -e "$SANDBOX/claude.argv" ]
}

@test "a raw agent reads a large input from stdin, never argv, on the conf's pinned model" {
  raw_agent '{"choices":[{"message":{"content":"ok"}}]}'
  echo 'MODEL="pinned (fixture)"' >> "$AGENTCTL_CONF_DIR/summer.conf"
  head -c 300000 /dev/zero | tr '\0' x > "$SANDBOX/big"
  run "$RUN" --agent summer -p < "$SANDBOX/big"
  assert_success
  assert_equal "$(jq -r '.messages[1].content | length' "$SANDBOX/curl.body")" 300000
  assert_equal "$(jq -r .model "$SANDBOX/curl.body")" 'pinned (fixture)'
  assert_equal "$(jq -r '."gen_ai.request.model"' "$CALLS")" 'pinned (fixture)'
}

@test "a raw agent's error reply fails the call and is recorded as an error (negative control)" {
  raw_agent '{"error":{"message":"model not loaded"}}'
  run "$RUN" --agent summer -p x
  assert_failure 1
  assert_output --partial 'model not loaded'
  refute_output --partial 'SUMMARY-OK'
  assert_equal "$(jq -r '[.exit, .is_error] | @tsv' "$CALLS")" "$(printf '1\ttrue')"
}

# A conf whose PROMPT names two template files, the shape of inbox-triage (route.md:ask.md).
two_prompt_agent() {
  mkdir -p "$SANDBOX/tpl dir/rules"
  printf 'Rule: one row per line.\n' > "$SANDBOX/tpl dir/rules/row.md"
  printf 'Route {{line}}.\n{{> rules/row.md}}\n' > "$SANDBOX/tpl dir/route.md"
  printf 'Ask {{line}}.\n' > "$SANDBOX/tpl dir/ask.md"
  printf 'NAME=tri\nKIND=call\nLANE=observe\nROLE=watcher\nDESCRIPTION=x\nPROMPT="%s:%s"\n' \
    "$SANDBOX/tpl dir/route.md" "$SANDBOX/tpl dir/ask.md" > "$AGENTCTL_CONF_DIR/tri.conf"
}

@test "--rendered-prompt records that file's sha and sends the caller's text alone" {
  two_prompt_agent
  run "$RUN" --agent tri --rendered-prompt "$SANDBOX/tpl dir/ask.md" -p "Ask the row."
  assert_success
  assert_equal "$(cat "$SANDBOX/claude.stdin")" "Ask the row."
  assert_equal "$(jq -r .prompt_sha "$CALLS")" "$(git hash-object "$SANDBOX/tpl dir/ask.md")"
  assert_equal "$(jq -r .prompt "$CALLS")" "$SANDBOX/tpl dir/ask.md"
}

@test "a template's sha covers its includes: an included rule changed is a new prompt version" {
  two_prompt_agent
  run "$RUN" --agent tri --rendered-prompt "$SANDBOX/tpl dir/route.md" -p x
  assert_success
  before="$(jq -r .prompt_sha "$CALLS")"
  assert_equal "$before" "$(printf 'Route {{line}}.\nRule: one row per line.\n' | git hash-object --stdin)"
  printf 'Rule: two rows per line.\n' > "$SANDBOX/tpl dir/rules/row.md"
  run "$RUN" --agent tri --rendered-prompt "$SANDBOX/tpl dir/route.md" -p x
  assert_success
  refute [ "$(tail -1 "$CALLS" | jq -r .prompt_sha)" = "$before" ]
}

@test "--rendered-prompt with a file the conf does not name is refused before the harness runs (negative control)" {
  two_prompt_agent
  printf 'Other.\n' > "$SANDBOX/other.md"
  run "$RUN" --agent tri --rendered-prompt "$SANDBOX/other.md" -p x
  assert_failure
  assert_output --partial 'is not one of agent'
  assert [ ! -e "$SANDBOX/claude.argv" ]
}

@test "a two-PROMPT agent called without --rendered-prompt is refused (negative control)" {
  two_prompt_agent
  run "$RUN" --agent tri -p x
  assert_failure
  assert_output --partial 'names 2 PROMPT files'
  assert [ ! -e "$SANDBOX/claude.argv" ]
}

@test "a template PROMPT is never prepended unfilled (negative control)" {
  printf 'Judge {{line}}.\n' > "$PROMPT_FILE"
  run "$RUN" --agent judge -p x
  assert_failure
  assert_output --partial 'is a template'
  assert [ ! -e "$SANDBOX/claude.argv" ]
}

@test "--rendered-prompt without --agent is refused (negative control)" {
  run "$RUN" --role watcher --rendered-prompt "$PROMPT_FILE" -p x
  assert_failure
  assert_output --partial 'needs --agent'
}
