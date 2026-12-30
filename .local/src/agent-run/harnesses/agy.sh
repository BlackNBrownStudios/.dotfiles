# shellcheck shell=bash
# harnesses/agy.sh - express the role contract as an `agy -p` call (the Antigravity CLI, headless).
# The role-to-flag table and why each row holds is docs/contract.md "Harness mapping".
# agy has no headless write boundary of its own (it wrote outside its workspace with no prompt,
# measured on 1.5.13), so it runs only inside a lane sandbox, under srt with a cleared env. agy bills
# the AI Pro plan, so its calls.jsonl lines carry tokens and no cost_usd: MAX_CALLS_HOUR binds it.

# AGY_RUNS: where the srt settings and the jail's TMPDIR go, fleet-dispatch's agy run dir, outside
# the jail; harness_sandbox resolves it from the agy store unless a test set it.
# shellcheck source=../../../lib/agent-store.sh
. "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../../../lib/agent-store.sh"

# One argv string is capped at 128 KiB, and agy takes its prompt only as -p's value.
AGY_PROMPT_MAX=120000

harness_supports() {
  if [ -z "${SANDBOX_FILE:-}" ]; then
    echo "agy runs only in a lane sandbox (it has no headless write boundary); set the role's or runner's SANDBOX." >&2
    return 1
  fi
  if [ "$ROLE_WRITE" = no ] || [ "$ROLE_BASH" = no ]; then
    echo "role denies writes or bash; agy cannot remove its write or shell tools for one run." >&2
    return 1
  fi
  # --settings refuses disabledTools, the one key that would turn its subagents off.
  if [ "$ROLE_TASK" = no ]; then
    echo "role denies subagents; agy has no per-run switch for them." >&2
    return 1
  fi
  # Like opencode, agy's MCP set is its own config's, not a command-line choice.
  if [ "$ROLE_MCP" != inherit ]; then
    echo "agentctl-run: note - ROLE_MCP='$ROLE_MCP' is not enforceable per-run on agy;" >&2
    echo "  its server set comes from 'agy mcp list'." >&2
  fi
  return 0
}

# agy_tmp_prune <dir>: the jail's TMPDIR is shared by every agy run on this host and nothing else empties it: 194 MB
# sat in it on 2026-12-20 (ar-10961). A run is capped at the harness's timeout_min (180), so an entry with nothing
# modified in AGY_TMP_KEEP_H hours is a finished run's. An unreadable keep prunes nothing and says so on stderr.
# Called before a run by harness_sandbox (agentctl-run) and by agent-agy (every run fleet-dispatch starts, ar-12060).
agy_tmp_prune() {
  # mechanism: 24 h is well past the harness's 180 min run cap, a bound on a shared tmp dir; the env wins, for a test
  local e keep="${AGY_TMP_KEEP_H:-24}"
  [[ "$keep" =~ ^[1-9][0-9]*$ ]] || { echo "agy: AGY_TMP_KEEP_H is not a whole number above 0; $1 not pruned" >&2; return 0; }
  for e in "$1"/* "$1"/.[!.]* "$1"/..?*; do
    [ -e "$e" ] || [ -L "$e" ] || continue
    [ -z "$(find "$e" -mmin "-$((keep * 60))" -print -quit 2>/dev/null)" ] || continue
    rm -rf -- "$e" 2>/dev/null || true
  done
}

# harness_sandbox - build the srt settings once, before the run: the profile's, plus agy's binary,
# its state dir (the login) and the jail's tmp. A missing srt tool or agy refuses. The settings go on exit.
harness_sandbox() {
  local store why
  [ -n "${AGY_RUNS:-}" ] || { store="$(store_dir agy --write)" && AGY_RUNS="$store/runs"; } || { SANDBOX_WHY="no agy run dir: the store registry has none (store_dir agy)"; return 1; }
  mkdir -p "$AGY_RUNS/tmp" || { SANDBOX_WHY="no run dir $AGY_RUNS"; return 1; }
  agy_tmp_prune "$AGY_RUNS/tmp"
  AGY_SRT_SETTINGS="$(mktemp "$AGY_RUNS/srt-run.XXXXXX")" || { SANDBOX_WHY="no settings file in $AGY_RUNS"; return 1; }
  trap 'rm -f -- "$AGY_SRT_SETTINGS"' EXIT
  agent-core sandbox agy-settings "$SANDBOX_FILE" "$AGY_RUNS/tmp" >"$AGY_SRT_SETTINGS" ||
    { why="$(cat "$AGY_SRT_SETTINGS")"; SANDBOX_WHY=${why:-its srt settings did not build}; return 1; }
}

# _agy_result <agy line...> -> one JSON object folded from the stream-json events, the shape
# calls_record reads: result (the final response), structured_output when a schema was asked,
# session_id (the conversation), usage (input without its cached part, as claude counts it), model.
_agy_result() {
  "$@" 2>/dev/null | jq -cnR --arg schema "${AGENT_SCHEMA:-}" '
    [inputs | fromjson? | objects] as $ev
    | ($ev | map(select(.event == "init")) | first) as $i
    | ($ev | map(select(.event == "result")) | last | .result // {}) as $r
    | ($r.usage // {}) as $u
    | {result: ($r.response // $r.error // ""),
       session_id: (($r.conversation_id // "") | if . == "" then $i.conversation_id else . end),
       is_error: ($r.status != "SUCCESS"),
       model: ($i.init.model // null),
       usage: {input_tokens: (if $u.input_tokens then $u.input_tokens - ($u.cache_read_tokens // 0) else null end),
               output_tokens: (if $u.output_tokens then $u.output_tokens + ($u.thinking_tokens // 0) else null end),
               cache_read_input_tokens: $u.cache_read_tokens}}
    + (if $schema != "" then {structured_output: ($r.response // "" | fromjson? // null)} else {} end)'
}

harness_exec() {
  local flags=(--dangerously-skip-permissions) model="${ANTHROPIC_MODEL:-}" v
  [ -n "$model" ] && flags+=(--model "$model")
  [ -n "${AGENT_SCHEMA:-}" ] && flags+=(--json-schema "$AGENT_SCHEMA")

  # Callers speak claude's dialect (-p "<prompt>"); the prompt, with the headless rule, is -p's
  # value, so it goes last.
  harness_prompt "$@"
  local input="$HARNESS_INPUT" rest=("${HARNESS_REST[@]+"${HARNESS_REST[@]}"}")
  local bytes; bytes=$(printf %s "$input" | wc -c)
  if [ "$bytes" -gt "$AGY_PROMPT_MAX" ]; then
    echo "agentctl-run: the prompt is $bytes bytes; agy takes it as one argument, capped near 128 KiB." >&2
    exit 2
  fi

  # The jail: srt, under env -i keeping only the sandbox's env-keep list, so no key or socket
  # reaches agy.
  local jail=(env -i) keep bin
  keep="$(agent-core sandbox env-keep)" && bin="$(agent-core sandbox agy-bin)" || exit $?
  for v in $keep; do jail+=("$v=${!v-}"); done
  jail+=("TMPDIR=$AGY_RUNS/tmp" "CLAUDE_CODE_TMPDIR=$AGY_RUNS/tmp" srt --settings "$AGY_SRT_SETTINGS" -- "$bin")

  if [ -n "${AGENTCTL_EXPLAIN:-}" ]; then
    printf 'harness:     agy\nflags:      '
    printf ' %q' "${flags[@]}" "${rest[@]+"${rest[@]}"}"
    printf '\n'
    return 0
  fi

  local rc=0
  if [ -n "$(calls_name)" ]; then
    calls_record agy _agy_result "${jail[@]}" --output-format stream-json "${flags[@]}" "${rest[@]+"${rest[@]}"}" -p "$input" </dev/null || rc=$?
  else
    "${jail[@]}" --output-format text "${flags[@]}" "${rest[@]+"${rest[@]}"}" -p "$input" </dev/null || rc=$?
  fi
  exit "$rc"
}
