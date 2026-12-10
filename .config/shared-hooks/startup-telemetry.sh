# shellcheck shell=bash
# startup-telemetry.sh (sourced) - how long a Claude Code start took, one jsonl row per start.
# The hook calls startup_mark <phase> after each part of its work and startup_record once at
# the end; `fleet-bench startup` reads the log (the KPI and the claude-startup watch): claude-startup.jsonl
# in the telemetry store (store_dir, which the hook sources first), or CLAUDE_STARTUP_LOG.
#   process_ms  claude process start -> this hook's process start (the harness boot)
#   hook_ms     the hook's own wall time; it is the only SessionStart hook, so also the chain's
#   ready_ms    claude process start -> startup_record: the turn-1 context is ready (the TUI's
#               first paint is not visible to a hook)
#   hooks       [{name, ms, phases: {<phase>: ms}}]
#   mcp         [{name, spawn_ms}] per stdio server in the project's .mcp.json, null when its
#               process was not running by the end of the hook
# Process times come from /proc, so they are null on macOS; phases need EPOCHREALTIME (bash 5).
# Builtins only until the one jq that writes the row: this runs on the path it measures.
# Every failure is quiet: a telemetry row must never cost the session its preflight.
# Claude Code starts only: under Codex or OpenCode, which run the same hook, it writes nothing.

_ST_LAST=${EPOCHREALTIME:-} _ST_PHASES='' _ST_TCK=100
_ST_LAST=${_ST_LAST/[.,]/}

# startup_mark <phase> -> the ms since the previous mark, recorded under <phase>
startup_mark() {
  local now=${EPOCHREALTIME:-}
  now=${now/[.,]/}
  [ -n "$now" ] && [ -n "$_ST_LAST" ] || return 0
  _ST_PHASES+="${_ST_PHASES:+,}\"$1\":$(( (now - _ST_LAST) / 1000 ))"
  _ST_LAST=$now
}

# _st_stat <pid> -> the fields of /proc/<pid>/stat after comm, which may hold spaces, in _ST_F:
# _ST_F[1] is the ppid, _ST_F[19] the start time in clock ticks
_st_stat() {
  local s
  [ -r "/proc/$1/stat" ] && read -r s 2>/dev/null <"/proc/$1/stat" || return 1
  read -ra _ST_F <<<"${s##*) }"
  [ -n "${_ST_F[19]:-}" ]
}

# _st_start_ms <pid> -> how many ms ago <pid> started, from its start ticks and /proc/uptime
_st_start_ms() {
  local up
  _st_stat "$1" && read -r up _ 2>/dev/null </proc/uptime || return 1
  echo $(( ${up%.*} * 1000 + 10#${up#*.} * 10 - _ST_F[19] * 1000 / _ST_TCK ))
}

# _st_claude_pid -> the claude process this hook runs under: the nearest ancestor named claude,
# else CLAUDE_PID. Exit 2 when the nearest is codex or opencode: both run this hook too
# (codex/hooks.json, the private opencode/plugins/preflight.ts) with CLAUDE_* inherited from the
# claude session that launched them, whose age would be logged as this start's process time.
_st_claude_pid() {
  local p=$PPID comm
  for _ in 1 2 3 4 5; do
    [ -r "/proc/$p/comm" ] && read -r comm 2>/dev/null <"/proc/$p/comm" || break
    [ "$comm" = claude ] && { printf '%s' "$p"; return 0; }
    case $comm in codex | opencode) return 2 ;; esac
    _st_stat "$p" || break
    p=${_ST_F[1]}
    [ "$p" -gt 1 ] || break
  done
  [ -n "${CLAUDE_PID:-}" ] && [ -r "/proc/$CLAUDE_PID/stat" ] && printf '%s' "$CLAUDE_PID"
}

# _st_mcp <claude pid> <project dir> -> the mcp array. A server's process is the claude child
# whose command line holds the basename of its last argument (npx and uvx rewrite argv, the
# package or script name survives). spawn_ms subtracts start ticks: two _st_start_ms ages come
# from two uptime reads, and the gap between the reads would come off every offset.
_st_mcp() {
  local cfg="$2/.mcp.json" kids='' c base a
  [ -r "$cfg" ] && _st_stat "$1" || { echo '[]'; return 0; }
  base=${_ST_F[19]}
  for c in $(cat "/proc/$1"/task/*/children 2>/dev/null); do
    _st_stat "$c" && [ -r "/proc/$c/cmdline" ] || continue
    mapfile -d '' -t a 2>/dev/null <"/proc/$c/cmdline"
    kids+="$(( (_ST_F[19] - base) * 1000 / _ST_TCK ))"$'\t'"${a[*]}"$'\n'
  done
  jq -c --arg kids "$kids" '
    [$kids | split("\n")[] | select(. != "") | split("\t") | {ms: (.[0] | tonumber), cmd: (.[1:] | join("\t"))}] as $k
    | [.mcpServers // {} | to_entries[] | select((.value.type // "stdio") == "stdio" and .value.command)
       | (((.value.args // []) | last) // .value.command | split("/") | last) as $tok
       | {name: .key, spawn_ms: ([$k[] | select(.cmd | contains($tok)) | .ms] | min)}]' "$cfg" 2>/dev/null || echo '[]'
}

# startup_record <hook> <session id> <source> <project> -> one row appended to the log
startup_record() {
  command -v jq >/dev/null 2>&1 || return 0
  local hook_age claude claude_age mcp='[]' hook_ms phases="{$_ST_PHASES}" exe=${CLAUDE_CODE_EXECPATH:-}
  local log=${CLAUDE_STARTUP_LOG:-} rc=0 dir
  [ -n "$log" ] || log="$(store_dir telemetry --write 2>/dev/null)/claude-startup.jsonl" || return 0
  dir=${log%/*}
  claude=$(_st_claude_pid) || rc=$?
  [ "$rc" != 2 ] || return 0   # under Codex or OpenCode: no row, the log and its watch are Claude Code's
  _ST_TCK=$(getconf CLK_TCK 2>/dev/null) && [ "${_ST_TCK:-0}" -gt 0 ] 2>/dev/null || _ST_TCK=100
  hook_age=$(_st_start_ms $$) || hook_age=null
  if [ "$rc" = 0 ] && claude_age=$(_st_start_ms "$claude"); then
    # MCP servers spawn once per process, so only a cold start pays for the scan.
    [ "$3" != startup ] || mcp=$(_st_mcp "$claude" "${CLAUDE_PROJECT_DIR:-$PWD}")
  else
    claude_age=null
  fi
  hook_ms=$hook_age
  [ "$hook_ms" != null ] || hook_ms=$(jq -n "$phases | [.[]] | add" 2>/dev/null) || hook_ms=null
  [ -d "$dir" ] || mkdir -p "$dir" 2>/dev/null || return 0
  # bounded: a number or flag with a null or zero default; a number, flag or timestamp
  jq -nc --arg sid "$2" --arg source "$3" --arg project "$4" --arg hook "$1" \
     --slurpfile phases <(printf '%s\n' "$phases") --slurpfile mcp <(printf '%s\n' "$mcp") --argjson hook_ms "${hook_ms:-null}" \
     --slurpfile c <(printf '%s\n' "$claude_age") --argjson h "$hook_age" \
     --arg version "${exe##*/}" --arg entry "${CLAUDE_CODE_ENTRYPOINT:-}" \
     --arg attended "${CLAUDE_CODE_SESSION_ATTENDED:-}" --arg host "${HOSTNAME:-$(uname -n)}" '
    def nz: if . == "" then null else . end;
    {ts: (now | todate), epoch: (now | floor), sid: $sid, source: $source, project: $project,
     host: $host, version: ($version | nz), entry: ($entry | nz), attended: ($attended == "1"),
     process_ms: (if $c[0] != null and $h != null then $c[0] - $h else null end),
     hook_ms: $hook_ms, ready_ms: $c[0],
     hooks: [{name: $hook, ms: $hook_ms, phases: $phases[0]}], mcp: $mcp[0]}' \
    2>/dev/null >>"$log" || true   # 2> first: a failed open is quiet too
}
